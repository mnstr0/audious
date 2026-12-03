//! Audio output: device enumeration, bit-perfect config selection and the real-time callback.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

pub use cpal::SampleFormat;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, I24, SizedSample, StreamConfig};

use crate::error::{Error, Result};
use crate::format::StreamSpec;
use crate::scope::Scope;

/// A device and the configurations it supports.
#[derive(Debug, Clone)]
pub struct DeviceInfo {
	pub id: String,
	pub name: String,
	pub is_default: bool,
	pub configs: Vec<ConfigRange>,
	/// For raw `hw:`/`plughw:` devices that couldn't be queried: who holds the card.
	pub busy: Option<String>,
}

/// Card index of a raw ALSA device id like `alsa:hw:CARD=2,DEV=0`.
pub(crate) fn raw_card_index(id: &str) -> Option<u32> {
	let rest = id.strip_prefix("alsa:")?;
	let rest = rest
		.strip_prefix("hw:")
		.or_else(|| rest.strip_prefix("plughw:"))?;
	rest.strip_prefix("CARD=")?.split(',').next()?.parse().ok()
}

fn busy_holder(id: &str) -> Option<String> {
	#[cfg(target_os = "linux")]
	{
		let index = raw_card_index(id)?;
		crate::exclusive::holder(index).map(|h| h.to_string())
	}
	#[cfg(not(target_os = "linux"))]
	{
		let _ = raw_card_index(id);
		None
	}
}

#[derive(Debug, Clone)]
pub struct ConfigRange {
	pub channels: u16,
	pub min_rate: u32,
	pub max_rate: u32,
	pub sample_format: SampleFormat,
}

/// Route ALSA's library error messages (printed to stderr while probing plugins that can't
/// open) into a buffer instead. Thread-local; idempotent.
pub fn quiet_alsa_errors() {
	#[cfg(target_os = "linux")]
	{
		thread_local!(static INSTALLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
		if !INSTALLED.get() {
			let _ = alsa::Output::local_error_handler();
			INSTALLED.set(true);
		}
	}
}

/// List all output devices on the default host.
pub fn list_devices() -> Result<Vec<DeviceInfo>> {
	quiet_alsa_errors();
	let host = cpal::default_host();
	let default_id = host
		.default_output_device()
		.and_then(|d| d.id().ok())
		.map(|id| id.to_string());
	let devices = host.output_devices().map_err(device_err)?;
	Ok(devices
		.map(|d| {
			let id = d.id().map(|id| id.to_string()).unwrap_or_default();
			let name = d
				.description()
				.map(|desc| desc.to_string())
				.unwrap_or_else(|_| id.clone());
			let configs: Vec<ConfigRange> = d
				.supported_output_configs()
				.map(|cfgs| {
					cfgs.map(|c| ConfigRange {
						channels: c.channels(),
						min_rate: c.min_sample_rate(),
						max_rate: c.max_sample_rate(),
						sample_format: c.sample_format(),
					})
					.collect()
				})
				.unwrap_or_default();
			let busy = if configs.is_empty() {
				busy_holder(&id)
			} else {
				None
			};
			DeviceInfo {
				is_default: Some(&id) == default_id.as_ref(),
				busy,
				id,
				name,
				configs,
			}
		})
		.collect())
}

/// Find an output device. `selector` matches a device id exactly, or a substring of its id or
/// name (case-insensitive). `None` picks the system default.
pub fn find_device(selector: Option<&str>) -> Result<cpal::Device> {
	quiet_alsa_errors();
	let host = cpal::default_host();
	let Some(sel) = selector else {
		return host
			.default_output_device()
			.ok_or_else(|| Error::Device("no default output device".into()));
	};
	let sel_lower = sel.to_lowercase();
	let mut fallback = None;
	for d in host.output_devices().map_err(device_err)? {
		let id = d.id().map(|id| id.to_string()).unwrap_or_default();
		if id == sel {
			return Ok(d);
		}
		let name = d
			.description()
			.map(|desc| desc.to_string())
			.unwrap_or_default();
		if fallback.is_none()
			&& (id.to_lowercase().contains(&sel_lower) || name.to_lowercase().contains(&sel_lower))
		{
			fallback = Some(d);
		}
	}
	fallback.ok_or_else(|| Error::Device(format!("no output device matching '{sel}'")))
}

/// The output configuration chosen for a source stream.
#[derive(Debug, Clone, Copy)]
pub struct OutputFormat {
	pub sample_rate: u32,
	pub channels: u16,
	pub sample_format: SampleFormat,
	/// Requested device period in frames (`None` = driver default).
	pub period_frames: Option<u32>,
	/// Whether the kernel confirmed that the sound card really runs with these settings. Filled
	/// in by the engine after the stream is opened.
	pub check: DeviceCheck,
	/// True when 24-bit samples are packed into 3 bytes each (ALSA's `S24_3LE`) instead of being
	/// stored in 4. Only the direct ALSA output (exclusive mode) uses this.
	pub packed: bool,
}

/// The result of asking the kernel what a sound card was actually set to (exclusive mode).
///
/// We ask ALSA for a rate and sample format, but it may pick a "nearest" one, and the audio
/// library doesn't tell us what it got. So after opening the device we read the kernel's own
/// report and compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeviceCheck {
	/// Not checked: a sound server sits in between (shared mode), or the kernel's report
	/// couldn't be read.
	#[default]
	Unverified,
	/// The card runs with exactly the rate, sample format and channels we asked for.
	Confirmed,
	/// The card runs with different settings than we asked for.
	Mismatch,
}

impl fmt::Display for DeviceCheck {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(match self {
			DeviceCheck::Unverified => "not checked",
			DeviceCheck::Confirmed => "confirmed by ALSA",
			DeviceCheck::Mismatch => "MISMATCH: the card is not running at these settings",
		})
	}
}

/// Target device period. Small enough for responsive pause/seek, large enough to be safe
/// at 192 kHz.
const TARGET_PERIOD_MS: u32 = 20;

fn period_for(rate: u32, range: &cpal::SupportedBufferSize) -> Option<u32> {
	let want = rate * TARGET_PERIOD_MS / 1000;
	match *range {
		cpal::SupportedBufferSize::Range { min, max } => Some(want.clamp(min, max)),
		cpal::SupportedBufferSize::Unknown => None,
	}
}

impl fmt::Display for OutputFormat {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			f,
			"{} Hz / {} ch / {}",
			self.sample_rate, self.channels, self.sample_format
		)?;
		if self.packed {
			f.write_str(" (packed)")?;
		}
		Ok(())
	}
}

/// Effective integer precision of a device sample format, in bits.
pub(crate) fn format_bits(fmt: SampleFormat) -> u32 {
	match fmt {
		SampleFormat::I8 | SampleFormat::U8 => 8,
		SampleFormat::I16 | SampleFormat::U16 => 16,
		// f32 carries a 24-bit mantissa.
		SampleFormat::I24 | SampleFormat::U24 | SampleFormat::F32 => 24,
		SampleFormat::I32 | SampleFormat::U32 | SampleFormat::F64 => 32,
		SampleFormat::I64 | SampleFormat::U64 => 64,
		_ => 0,
	}
}

/// Preference order among the sample formats we can drive.
fn format_rank(fmt: SampleFormat) -> u32 {
	match fmt {
		SampleFormat::I32 => 6,
		SampleFormat::I24 => 5,
		SampleFormat::F32 => 4,
		SampleFormat::I16 => 3,
		_ => 0, // unsupported by our callback
	}
}

/// Bits of precision our internal `f32` sample pipeline keeps (the f32 mantissa).
pub(crate) const PIPELINE_BITS: u32 = 24;

/// Bit depth assumed for a source that doesn't report one.
pub(crate) const ASSUMED_SOURCE_BITS: u32 = 24;

/// Pick the best device configuration for `spec`: the native rate if any config supports it,
/// otherwise the device's default rate (requires resampling). Whether the result is bit-perfect
/// for a given track is decided by [`crate::SignalPath`].
pub fn choose_format(device: &cpal::Device, spec: &StreamSpec) -> Result<OutputFormat> {
	let configs: Vec<_> = device
		.supported_output_configs()
		.map_err(device_err)?
		.filter(|c| format_rank(c.sample_format()) > 0)
		.collect();
	let source_bits = spec.bits_per_sample.unwrap_or(ASSUMED_SOURCE_BITS);

	// Score: channel match first, then whether the format holds the source's precision, then
	// format preference.
	let score = |ch: u16, fmt: SampleFormat| {
		let ch_score = if ch == spec.channels {
			2
		} else if ch >= 2 && spec.channels <= 2 {
			1
		} else {
			0
		};
		(ch_score, format_bits(fmt) >= source_bits, format_rank(fmt))
	};

	let native = configs
		.iter()
		.filter(|c| {
			c.min_sample_rate() <= spec.sample_rate && spec.sample_rate <= c.max_sample_rate()
		})
		.max_by_key(|c| score(c.channels(), c.sample_format()));

	if let Some(c) = native {
		return Ok(OutputFormat {
			sample_rate: spec.sample_rate,
			channels: c.channels(),
			sample_format: c.sample_format(),
			period_frames: period_for(spec.sample_rate, c.buffer_size()),
			check: DeviceCheck::Unverified,
			packed: false,
		});
	}

	// Fall back to the device default rate and resample.
	let default = device.default_output_config().map_err(device_err)?;
	let rate = default.sample_rate();
	let best = configs
		.iter()
		.filter(|c| c.min_sample_rate() <= rate && rate <= c.max_sample_rate())
		.max_by_key(|c| score(c.channels(), c.sample_format()));
	let (channels, sample_format, buffer_range) = match best {
		Some(c) => (c.channels(), c.sample_format(), *c.buffer_size()),
		None => (
			default.channels(),
			default.sample_format(),
			*default.buffer_size(),
		),
	};
	if format_rank(sample_format) == 0 {
		return Err(Error::Device(format!(
			"unsupported device sample format {sample_format}"
		)));
	}
	Ok(OutputFormat {
		sample_rate: rate,
		channels,
		sample_format,
		period_frames: period_for(rate, &buffer_range),
		check: DeviceCheck::Unverified,
		packed: false,
	})
}

/// State shared between the engine thread and the real-time callback. Lock-free.
#[derive(Debug, Default)]
pub struct Shared {
	pub paused: AtomicBool,
	/// `f32` bits of the linear volume.
	pub volume: AtomicU32,
	/// Frames handed to the device since the output was opened.
	pub frames_played: AtomicU64,
	/// Incremented by the engine to ask the callback to discard everything in the ring buffer.
	pub flush_requested: AtomicU64,
	/// Set by the callback to `flush_requested` once the discard is done.
	pub flush_done: AtomicU64,
	/// Number of callbacks that ran out of samples part-way through a buffer.
	pub underruns: AtomicU64,
	/// The audio just played, for the visualizer. Shared with the UI through [`crate::Player::scope`].
	pub scope: Arc<Scope>,
}

impl Shared {
	pub fn new(volume: f32) -> Self {
		let s = Self::default();
		s.volume.store(volume.to_bits(), Ordering::Relaxed);
		s
	}

	pub fn volume(&self) -> f32 {
		f32::from_bits(self.volume.load(Ordering::Relaxed))
	}
}

/// The two ways of reaching a sound card.
enum Backend {
	/// Through cpal (shared mode, and every non-Linux system).
	Cpal(cpal::Stream),
	/// Straight to ALSA (exclusive mode).
	#[cfg(target_os = "linux")]
	Alsa(crate::alsa_out::AlsaStream),
}

/// An output stream. Created stopped; call [`Output::start`] once the ring buffer is primed.
/// Dropping it stops playback.
pub struct Output {
	backend: Backend,
	started: bool,
	pub format: OutputFormat,
}

impl Output {
	pub fn open(
		device: &cpal::Device,
		format: OutputFormat,
		consumer: rtrb::Consumer<f32>,
		shared: Arc<Shared>,
	) -> Result<Self> {
		let mut config = StreamConfig {
			channels: format.channels,
			sample_rate: format.sample_rate,
			buffer_size: match format.period_frames {
				Some(n) => cpal::BufferSize::Fixed(n),
				None => cpal::BufferSize::Default,
			},
		};
		// The consumer moves into the callback, so a failed build can't be retried with it.
		// Probe the fixed period first and fall back to the driver default.
		if format.period_frames.is_some() && !probe(device, &config, format.sample_format) {
			log::debug!("fixed period rejected; using driver default buffer");
			config.buffer_size = cpal::BufferSize::Default;
		}
		let stream = match format.sample_format {
			SampleFormat::I32 => build::<i32>(device, &config, consumer, shared),
			SampleFormat::I24 => build::<I24>(device, &config, consumer, shared),
			SampleFormat::F32 => build::<f32>(device, &config, consumer, shared),
			SampleFormat::I16 => build::<i16>(device, &config, consumer, shared),
			other => return Err(Error::Device(format!("unsupported sample format {other}"))),
		}?;
		Ok(Output {
			backend: Backend::Cpal(stream),
			started: false,
			format,
		})
	}

	/// Wrap an ALSA device that [`crate::alsa_out::configure`] has already set up for `format`.
	#[cfg(target_os = "linux")]
	pub fn from_alsa(
		pcm: alsa::pcm::PCM,
		format: OutputFormat,
		consumer: rtrb::Consumer<f32>,
		shared: Arc<Shared>,
	) -> Self {
		let stream = crate::alsa_out::AlsaStream::new(pcm, format, consumer, shared);
		Output {
			backend: Backend::Alsa(stream),
			started: false,
			format,
		}
	}

	/// Start the device pulling audio (no-op if already running).
	pub fn start(&mut self) -> Result<()> {
		if !self.started {
			match &mut self.backend {
				Backend::Cpal(stream) => stream.play().map_err(device_err)?,
				#[cfg(target_os = "linux")]
				Backend::Alsa(stream) => stream.start()?,
			}
			self.started = true;
		}
		Ok(())
	}
}

/// Check that a stream with `config` can be built, without keeping it.
fn probe(device: &cpal::Device, config: &StreamConfig, fmt: SampleFormat) -> bool {
	fn try_build<T: SizedSample + Send + 'static>(d: &cpal::Device, c: &StreamConfig) -> bool {
		d.build_output_stream(
			*c,
			|_: &mut [T], _: &cpal::OutputCallbackInfo| {},
			|_| {},
			None,
		)
		.is_ok()
	}
	match fmt {
		SampleFormat::I32 => try_build::<i32>(device, config),
		SampleFormat::I24 => try_build::<I24>(device, config),
		SampleFormat::F32 => try_build::<f32>(device, config),
		SampleFormat::I16 => try_build::<i16>(device, config),
		_ => false,
	}
}

fn build<T>(
	device: &cpal::Device,
	config: &StreamConfig,
	mut consumer: rtrb::Consumer<f32>,
	shared: Arc<Shared>,
) -> Result<cpal::Stream>
where
	T: SizedSample + FromSample<f32> + Send + 'static,
{
	let channels = config.channels as usize;
	let mut flush_seen = 0u64;

	let callback = move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
		fill_period(&mut consumer, &shared, &mut flush_seen, data, channels);
	};

	let err_fn = |e: cpal::Error| log::warn!("output stream: {e}");
	device
		.build_output_stream(*config, callback, err_fn, None)
		.map_err(device_err)
}

/// Fill one device buffer. Both outputs (the cpal callback and the ALSA writer thread) call
/// this, so they behave the same:
///
/// 1. if the engine asked for a flush (seek / stop), throw away everything queued;
/// 2. if paused, output silence;
/// 3. otherwise copy as many whole frames as are ready, pad the rest with silence, and count
///    an underrun if the buffer was only partly filled.
///
/// `flush_seen` is the caller's memory of the last flush request it handled.
pub(crate) fn fill_period<T>(
	consumer: &mut rtrb::Consumer<f32>,
	shared: &Shared,
	flush_seen: &mut u64,
	data: &mut [T],
	channels: usize,
) where
	T: SizedSample + FromSample<f32>,
{
	let silence = T::from_sample(0.0f32);

	// Discard queued audio if the engine asked for it (seek / stop).
	let flush = shared.flush_requested.load(Ordering::Acquire);
	if flush != *flush_seen {
		let n = consumer.slots();
		if let Ok(chunk) = consumer.read_chunk(n) {
			chunk.commit_all();
		}
		*flush_seen = flush;
		shared.scope.clear();
		shared.flush_done.store(flush, Ordering::Release);
	}

	if shared.paused.load(Ordering::Relaxed) {
		data.fill(silence);
		return;
	}

	let want = data.len();
	show_to_scope(consumer, &shared.scope, want, channels);
	let n = read_into(consumer, data, channels, shared.volume());
	if n < want {
		data[n..].fill(silence);
		// A partially filled buffer means the decoder fell behind mid-stream (an empty one
		// is just idle / end of queue).
		if n > 0 {
			shared.underruns.fetch_add(1, Ordering::Relaxed);
		}
	}
	shared
		.frames_played
		.fetch_add((n / channels) as u64, Ordering::Relaxed);
}

/// Copy the frames about to be played (at most `want` samples) into the visualizer's scope.
/// This only peeks: the chunk is dropped without `commit`, so the frames stay queued for
/// [`read_into`], which plays them unchanged.
fn show_to_scope(consumer: &mut rtrb::Consumer<f32>, scope: &Scope, want: usize, channels: usize) {
	let n = (consumer.slots() / channels * channels).min(want);
	if let Ok(chunk) = consumer.read_chunk(n) {
		let (first, second) = chunk.as_slices();
		scope.push(first.iter().chain(second).copied(), channels);
	}
}

/// Move as many whole frames as fit from the ring buffer into the device buffer `data`,
/// converting each sample to the device's sample type `T`. Returns the number of samples
/// written; the rest of `data` is left untouched.
///
/// This is the last thing that happens to the audio before the sound card. It lives outside the
/// stream callback so tests can run it without audio hardware (see `tests/bit_perfect.rs`).
pub fn read_into<T>(
	consumer: &mut rtrb::Consumer<f32>,
	data: &mut [T],
	channels: usize,
	volume: f32,
) -> usize
where
	T: SizedSample + FromSample<f32>,
{
	// Only whole frames, so channels never get out of step.
	let available = consumer.slots() / channels * channels;
	let n = data.len().min(available);
	let Ok(chunk) = consumer.read_chunk(n) else {
		return 0;
	};
	// What's stored in a ring buffer can wrap around its end, so it arrives as two slices.
	let (first, second) = chunk.as_slices();
	let (out_first, out_second) = data[..n].split_at_mut(first.len());
	convert(first, out_first, volume);
	convert(second, out_second, volume);
	chunk.commit_all();
	n
}

/// Convert pipeline samples to device samples, one for one.
fn convert<T>(src: &[f32], out: &mut [T], volume: f32)
where
	T: SizedSample + FromSample<f32>,
{
	if volume == 1.0 {
		// Bit-perfect path: no arithmetic on the samples (the clamp never changes a sample
		// that came from a 16- or 24-bit source).
		for (o, &s) in out.iter_mut().zip(src) {
			*o = T::from_sample(to_device_range(s));
		}
	} else {
		for (o, &s) in out.iter_mut().zip(src) {
			*o = T::from_sample(to_device_range(s * volume));
		}
	}
}

fn device_err(e: impl fmt::Display) -> Error {
	Error::Device(e.to_string())
}

/// Largest sample value that still fits in every integer device format. It equals the biggest
/// 24-bit value (`8_388_607 / 2^23`) and is exactly representable as an `f32`.
const MAX_SAMPLE: f32 = 8_388_607.0 / 8_388_608.0;

/// Clamp a sample into the range the device conversion can handle.
///
/// cpal's `f32 -> I24` conversion doesn't clamp, so a sample at or above `1.0` (from the
/// resampler, a lossy decoder or a float WAV) would wrap around into a loud click. Samples
/// from 16- and 24-bit sources are always inside the range, so they pass through unchanged.
fn to_device_range(s: f32) -> f32 {
	s.clamp(-1.0, MAX_SAMPLE)
}

#[cfg(test)]
mod tests {
	use super::*;
	use cpal::Sample;

	#[test]
	fn overs_do_not_wrap_in_24_bit() {
		for s in [1.0f32, 1.5, 100.0] {
			let v = <I24 as Sample>::from_sample(to_device_range(s)).inner();
			assert_eq!(v, (1 << 23) - 1, "sample {s}");
		}
		for s in [-1.0f32, -1.5, -100.0] {
			let v = <I24 as Sample>::from_sample(to_device_range(s)).inner();
			assert_eq!(v, -(1 << 23), "sample {s}");
		}
	}

	#[test]
	fn clamp_keeps_every_24_bit_value_exact() {
		// Step through the whole 24-bit range (with a stride to keep the test fast).
		let mut v = -(1i32 << 23);
		while v < (1 << 23) {
			let f = v as f32 / (1u32 << 23) as f32;
			assert_eq!(to_device_range(f), f, "value {v}");
			v += 997;
		}
		let top = ((1i32 << 23) - 1) as f32 / (1u32 << 23) as f32;
		assert_eq!(to_device_range(top), top);
	}

	/// 16-bit value `v` as a pipeline sample.
	fn sample(v: i16) -> f32 {
		v as f32 / 32_768.0
	}

	#[test]
	fn read_into_handles_wrap_around_and_partial_frames() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(8);
		let mut data = [0i16; 8];

		// Fill and empty part of the ring so the next write wraps around its end.
		for v in [1, 2, 3, 4, 5, 6] {
			producer.push(sample(v)).expect("room");
		}
		assert_eq!(read_into(&mut consumer, &mut data, 2, 1.0), 6);
		assert_eq!(data[..6], [1, 2, 3, 4, 5, 6]);

		// Seven samples in stereo are three frames and half of a fourth.
		for v in [10, -11, 12, -13, 14, -15, 16] {
			producer.push(sample(v)).expect("room");
		}
		let mut data = [0i16; 8];
		assert_eq!(
			read_into(&mut consumer, &mut data, 2, 1.0),
			6,
			"whole frames only"
		);
		assert_eq!(data, [10, -11, 12, -13, 14, -15, 0, 0]);

		// The half frame waits for its other channel.
		assert_eq!(read_into(&mut consumer, &mut data, 2, 1.0), 0);
		producer.push(sample(-17)).expect("room");
		assert_eq!(read_into(&mut consumer, &mut data, 2, 1.0), 2);
		assert_eq!(data[..2], [16, -17]);
	}

	#[test]
	fn read_into_fills_at_most_the_device_buffer() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(8);
		for v in [1, 2, 3, 4, 5, 6] {
			producer.push(sample(v)).expect("room");
		}
		let mut data = [0i16; 4];
		assert_eq!(read_into(&mut consumer, &mut data, 2, 1.0), 4);
		assert_eq!(data, [1, 2, 3, 4]);
		assert_eq!(consumer.slots(), 2, "the rest stays queued");
	}

	/// The steps every output shares: silence while paused, silence padding with an underrun
	/// counted when the decoder falls behind, and discarding queued audio on a flush.
	#[test]
	fn fill_period_pauses_pads_and_flushes() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(16);
		let shared = Shared::new(1.0);
		let mut flush_seen = 0u64;
		for v in [1, 2, 3, 4, 5, 6] {
			producer.push(sample(v)).expect("room");
		}

		// Paused: silence, and nothing is taken from the queue.
		shared.paused.store(true, Ordering::Relaxed);
		let mut data = [9i16; 4];
		fill_period(&mut consumer, &shared, &mut flush_seen, &mut data, 2);
		assert_eq!(data, [0; 4]);
		assert_eq!(consumer.slots(), 6);
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 0);

		// Playing: a full buffer, counted as two stereo frames.
		shared.paused.store(false, Ordering::Relaxed);
		fill_period(&mut consumer, &shared, &mut flush_seen, &mut data, 2);
		assert_eq!(data, [1, 2, 3, 4]);
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 2);
		assert_eq!(shared.underruns.load(Ordering::Relaxed), 0);

		// Only one frame left: the rest is silence and counts as an underrun.
		fill_period(&mut consumer, &shared, &mut flush_seen, &mut data, 2);
		assert_eq!(data, [5, 6, 0, 0]);
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 3);
		assert_eq!(shared.underruns.load(Ordering::Relaxed), 1);

		// Nothing queued at all is just idle, not an underrun.
		fill_period(&mut consumer, &shared, &mut flush_seen, &mut data, 2);
		assert_eq!(data, [0; 4]);
		assert_eq!(shared.underruns.load(Ordering::Relaxed), 1);

		// A flush request discards what's queued and is acknowledged.
		for v in [7, 8] {
			producer.push(sample(v)).expect("room");
		}
		shared.flush_requested.store(1, Ordering::Release);
		fill_period(&mut consumer, &shared, &mut flush_seen, &mut data, 2);
		assert_eq!(data, [0; 4]);
		assert_eq!(shared.flush_done.load(Ordering::Acquire), 1);
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 3);
	}

	/// Played frames reach the visualizer's scope (as mono), and a flush clears it.
	#[test]
	fn fill_period_feeds_the_scope() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(16);
		let shared = Shared::new(1.0);
		let mut flush_seen = 0u64;
		for v in [0.5, 0.25, -0.5, -0.25] {
			producer.push(v).expect("room");
		}
		let mut data = [0.0f32; 4];
		fill_period(&mut consumer, &shared, &mut flush_seen, &mut data, 2);
		assert_eq!(data, [0.5, 0.25, -0.5, -0.25], "playback is unchanged");
		let mut seen = [0.0; 2];
		shared.scope.snapshot(&mut seen);
		assert_eq!(seen, [0.375, -0.375]);

		shared.flush_requested.store(1, Ordering::Release);
		fill_period(&mut consumer, &shared, &mut flush_seen, &mut data, 2);
		shared.scope.snapshot(&mut seen);
		assert_eq!(seen, [0.0, 0.0]);
	}

	#[test]
	fn volume_scales_samples() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(4);
		for v in [1000, -2000] {
			producer.push(sample(v)).expect("room");
		}
		let mut data = [0i16; 2];
		assert_eq!(read_into(&mut consumer, &mut data, 2, 0.5), 2);
		assert_eq!(data, [500, -1000]);
	}
}
