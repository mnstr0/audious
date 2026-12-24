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

/// Card index and output number of a raw ALSA device id: `(2, 0)` for `alsa:hw:CARD=2,DEV=0`.
pub(crate) fn raw_output(id: &str) -> Option<(u32, u32)> {
	let rest = id.strip_prefix("alsa:")?;
	let rest = rest
		.strip_prefix("hw:")
		.or_else(|| rest.strip_prefix("plughw:"))?;
	let rest = rest.strip_prefix("CARD=")?;
	// ALSA means device 0 when none is named.
	let (card, device) = rest.split_once(",DEV=").unwrap_or((rest, "0"));
	Some((card.parse().ok()?, device.parse().ok()?))
}

fn busy_holder(id: &str) -> Option<String> {
	#[cfg(target_os = "linux")]
	{
		let (card, device) = raw_output(id)?;
		crate::exclusive::holder(card, device).map(|h| h.to_string())
	}
	#[cfg(not(target_os = "linux"))]
	{
		let _ = raw_output(id);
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
	/// stored in 4. Only exclusive mode on Linux and Windows uses this.
	pub packed: bool,
}

/// The result of asking the system what a sound card was actually set to (exclusive mode).
///
/// We ask ALSA (Linux) or Core Audio (macOS) for a rate and sample format, but it may pick a
/// "nearest" one, and the audio library doesn't tell us what it got. So after opening the
/// device we read the system's own report and compare.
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
			// Who reported it: the kernel's ALSA driver on Linux, Core Audio on macOS,
			// Windows' audio driver on Windows.
			DeviceCheck::Confirmed if cfg!(target_os = "macos") => "confirmed by Core Audio",
			DeviceCheck::Confirmed if cfg!(target_os = "windows") => "confirmed by Windows",
			DeviceCheck::Confirmed => "confirmed by ALSA",
			DeviceCheck::Mismatch => "MISMATCH: the card is not running at these settings",
		})
	}
}

/// Target device period, for both outputs (cpal and exclusive ALSA). Small enough for
/// responsive pause and seek, large enough to be safe at 192 kHz.
pub(crate) const PERIOD_MS: u32 = 20;

fn period_for(rate: u32, range: &cpal::SupportedBufferSize) -> Option<u32> {
	let want = rate * PERIOD_MS / 1000;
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
///
/// Float comes first. It holds every sample of our own `f32` pipeline exactly, so the integer
/// formats have nothing to add, and it alone can carry peaks above full scale (see
/// [`to_device_range`]).
fn format_rank(fmt: SampleFormat) -> u32 {
	match fmt {
		SampleFormat::F32 => 6,
		SampleFormat::I32 => 5,
		SampleFormat::I24 => 4,
		SampleFormat::I16 => 3,
		_ => 0, // unsupported by our callback
	}
}

/// Bits of precision our internal `f32` sample pipeline keeps (the f32 mantissa).
pub(crate) const PIPELINE_BITS: u32 = 24;

/// Bit depth assumed for a source that doesn't report one.
pub(crate) const ASSUMED_SOURCE_BITS: u32 = 24;

/// How well a device configuration suits `spec`; the highest score wins. Channel match counts
/// first, then whether the format holds the precision that reaches it, then format preference.
fn config_score(spec: &StreamSpec, channels: u16, fmt: SampleFormat) -> (u32, bool, u32) {
	let channel_score = if channels == spec.channels {
		2
	} else if channels >= 2 && spec.channels <= 2 {
		1
	} else {
		0
	};
	// A 32-bit file has only `PIPELINE_BITS` left by the time it gets here.
	let bits = spec
		.bits_per_sample
		.unwrap_or(ASSUMED_SOURCE_BITS)
		.min(PIPELINE_BITS);
	(channel_score, format_bits(fmt) >= bits, format_rank(fmt))
}

/// Pick the best device configuration for `spec`: the native rate if any config supports it,
/// otherwise the device's default rate (requires resampling). Whether the result is bit-perfect
/// for a given track is decided by [`crate::SignalPath`].
pub fn choose_format(device: &cpal::Device, spec: &StreamSpec) -> Result<OutputFormat> {
	let configs: Vec<_> = device
		.supported_output_configs()
		.map_err(device_err)?
		.filter(|c| format_rank(c.sample_format()) > 0)
		.collect();

	// The best config that supports `rate`, if any.
	let best_at = |rate: u32| {
		configs
			.iter()
			.filter(|c| c.min_sample_rate() <= rate && rate <= c.max_sample_rate())
			.max_by_key(|c| config_score(spec, c.channels(), c.sample_format()))
	};
	let output_format =
		|rate, channels, sample_format, buffer_range: &cpal::SupportedBufferSize| OutputFormat {
			sample_rate: rate,
			channels,
			sample_format,
			period_frames: period_for(rate, buffer_range),
			check: DeviceCheck::Unverified,
			packed: false,
		};

	if let Some(c) = best_at(spec.sample_rate) {
		return Ok(output_format(
			spec.sample_rate,
			c.channels(),
			c.sample_format(),
			c.buffer_size(),
		));
	}

	// Fall back to the device default rate and resample.
	let default = device.default_output_config().map_err(device_err)?;
	let rate = default.sample_rate();
	let (channels, sample_format, buffer_range) = match best_at(rate) {
		Some(c) => (c.channels(), c.sample_format(), c.buffer_size()),
		None => (
			default.channels(),
			default.sample_format(),
			default.buffer_size(),
		),
	};
	if format_rank(sample_format) == 0 {
		return Err(Error::Device(format!(
			"unsupported device sample format {sample_format}"
		)));
	}
	Ok(output_format(rate, channels, sample_format, buffer_range))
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
	/// Set by the engine at a flush: while true, the output plays silence without taking anything
	/// from the queue, so the new track can build up a head start (see `PRIME` in the engine).
	pub priming: AtomicBool,
	/// Set by the engine while the track being played is bit-perfect (see
	/// [`crate::SignalPath::is_bit_perfect`]). The output then leaves out its anti-click fades on
	/// pause, seek and skip: they would change samples that the status says are untouched.
	pub bit_perfect: AtomicBool,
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

	/// What the output should do to every sample right now.
	pub fn level(&self) -> Level {
		Level {
			volume: self.volume(),
		}
	}
}

/// What the output does to every sample on its way to the device: the volume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
	/// Linear volume, `1.0` = 100%.
	pub volume: f32,
}

impl Level {
	/// Full volume: samples pass through untouched.
	pub const UNTOUCHED: Self = Self { volume: 1.0 };

	/// One sample with the volume applied, ready for conversion to the device format `T`.
	fn apply<T: SizedSample>(self, s: f32) -> f32 {
		to_device_range::<T>(s * self.volume)
	}
}

/// The two ways of reaching a sound card.
enum Backend {
	/// Through cpal (shared mode, and always on macOS).
	Cpal(cpal::Stream),
	/// Straight to ALSA (exclusive mode).
	#[cfg(target_os = "linux")]
	Alsa(crate::alsa_out::AlsaStream),
	/// Straight to Windows' audio driver (exclusive mode).
	#[cfg(target_os = "windows")]
	Wasapi(crate::wasapi_exclusive::WasapiStream),
}

/// An output stream. Created stopped; call [`Output::start`] once the ring buffer is primed.
/// Dropping it stops playback.
pub struct Output {
	backend: Backend,
	started: bool,
	/// Set by cpal's error callback, on another thread, when the stream has ended for good.
	/// Each output has its own flag, so a late error from an old one can't stop a new one.
	failed: Arc<AtomicBool>,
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
		let failed = Arc::new(AtomicBool::new(false));
		// The callback gets its own handle to the flag (`clone` copies the handle, not the flag).
		let on_failure = failed.clone();
		let stream = match format.sample_format {
			SampleFormat::I32 => build::<i32>(device, &config, consumer, shared, on_failure),
			SampleFormat::I24 => build::<I24>(device, &config, consumer, shared, on_failure),
			SampleFormat::F32 => build::<f32>(device, &config, consumer, shared, on_failure),
			SampleFormat::I16 => build::<i16>(device, &config, consumer, shared, on_failure),
			other => return Err(Error::Device(format!("unsupported sample format {other}"))),
		}?;
		Ok(Output {
			backend: Backend::Cpal(stream),
			started: false,
			failed,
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
			failed: Arc::default(),
			format,
		}
	}

	/// Wrap a stream that [`crate::wasapi_exclusive::WasapiStream::open`] has opened. Its samples
	/// will come from `consumer`.
	#[cfg(target_os = "windows")]
	pub fn from_wasapi(
		mut stream: crate::wasapi_exclusive::WasapiStream,
		consumer: rtrb::Consumer<f32>,
		shared: Arc<Shared>,
	) -> Self {
		let format = stream.format();
		stream.feed_from(consumer, shared);
		Output {
			backend: Backend::Wasapi(stream),
			started: false,
			failed: Arc::default(),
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
				#[cfg(target_os = "windows")]
				Backend::Wasapi(stream) => stream.start()?,
			}
			self.started = true;
		}
		Ok(())
	}

	/// Whether the output has ended by itself and will never play again, e.g. because the sound
	/// card was unplugged. It has to be opened anew.
	pub fn has_failed(&self) -> bool {
		self.failed.load(Ordering::Acquire)
			|| match &self.backend {
				Backend::Cpal(_) => false,
				#[cfg(target_os = "linux")]
				Backend::Alsa(stream) => stream.has_failed(),
				#[cfg(target_os = "windows")]
				Backend::Wasapi(stream) => stream.has_failed(),
			}
	}

	/// Pretend the sound card was unplugged. Only the Linux tests use it.
	#[cfg(all(test, target_os = "linux"))]
	pub(crate) fn simulate_failure(&self) {
		self.failed.store(true, Ordering::Release);
	}

	/// Wait until the sound card has played everything handed to it so far.
	///
	/// The engine calls this when the audio ran out by itself (the end of the queue, or just
	/// before the card is reopened for a track at another sample rate), so that closing the
	/// output doesn't cut off the end of the track. Only exclusive mode needs it: there the
	/// card still holds a few periods, which closing it throws away. Through cpal this does
	/// nothing.
	pub fn play_out(&self) {
		match &self.backend {
			Backend::Cpal(_) => {}
			#[cfg(target_os = "linux")]
			Backend::Alsa(stream) => stream.play_out(),
			#[cfg(target_os = "windows")]
			Backend::Wasapi(stream) => stream.play_out(),
		}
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
	failed: Arc<AtomicBool>,
) -> Result<cpal::Stream>
where
	T: SizedSample + FromSample<f32> + Send + 'static,
{
	let channels = config.channels as usize;
	let mut state = PeriodState::new(config.sample_rate, &shared);
	// cpal runs the callback on its own thread; ask for that thread to be raised the first
	// time the callback runs on it.
	let mut raised = false;

	let sample_rate = config.sample_rate;
	let callback = move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
		if !raised {
			raised = true;
			crate::priority::raise_current_thread("audio output");
		}
		// How long until the first frame of `data` is heard, for the visualizers.
		let times = info.timestamp();
		let delay = times.playback.duration_since(times.callback);
		// Zero means the sound system didn't say.
		if !delay.is_zero() {
			shared.scope.set_delay(delay, sample_rate);
		}
		fill_period(&mut consumer, &shared, &mut state, data, channels);
	};

	let err_fn = move |e: cpal::Error| {
		log::warn!("output stream: {e}");
		if ends_stream(e.kind()) {
			failed.store(true, Ordering::Release);
		}
	};
	device
		.build_output_stream(*config, callback, err_fn, None)
		.map_err(device_err)
}

/// Whether an error from a running cpal stream means it won't play again until it is reopened.
/// The others are passing trouble (an underrun) or just news (the system moved the stream to
/// another device, where it plays on).
fn ends_stream(kind: cpal::ErrorKind) -> bool {
	use cpal::ErrorKind::{DeviceNotAvailable, HostUnavailable, StreamInvalidated};
	matches!(
		kind,
		DeviceNotAvailable | HostUnavailable | StreamInvalidated
	)
}

/// How long a volume change takes to glide from the old level to the new one, in seconds.
/// Changing it in one jump puts a small step in the waveform, and dragging the slider makes a
/// row of them, heard as a faint crackle ("zipper noise").
const VOLUME_GLIDE_SECONDS: f64 = 0.025;

/// The software volume on its way from one level to another, moving a little every frame.
#[derive(Debug, Clone, Copy)]
struct VolumeGlide {
	from: f32,
	to: f32,
	/// Frames of the glide already played, out of `total`.
	done: usize,
	total: usize,
}

impl VolumeGlide {
	/// Resting at `volume`; later changes take `total` frames (`0` = at once).
	fn new(volume: f32, total: usize) -> Self {
		Self {
			from: volume,
			to: volume,
			done: total,
			total,
		}
	}

	/// The volume after `frames` frames of the glide. Ends on exactly `to`, so that at 100% the
	/// samples are untouched again.
	fn at(&self, frames: usize) -> f32 {
		if frames >= self.total {
			self.to
		} else {
			self.from + (self.to - self.from) * (frames as f32 / self.total as f32)
		}
	}

	fn now(&self) -> f32 {
		self.at(self.done)
	}

	/// The volume for the frame `frame` places ahead of the ones already played.
	fn gain(&self, frame: usize) -> f32 {
		self.at(self.done + frame + 1)
	}

	/// Start gliding to `volume` from wherever the volume is now, unless already going there.
	fn aim(&mut self, volume: f32) {
		if volume != self.to {
			self.from = self.now();
			self.to = volume;
			self.done = 0;
		}
	}

	/// Go to `volume` at once, for when nothing is being heard.
	fn snap(&mut self, volume: f32) {
		*self = Self::new(volume, self.total);
	}

	fn advance(&mut self, frames: usize) {
		self.done = (self.done + frames).min(self.total);
	}

	fn frames_left(&self) -> usize {
		self.total - self.done
	}
}

/// Length of the short fades that keep pause, resume, seek and skip from clicking, in seconds.
/// Far too short to hear as a fade, but long enough that the waveform no longer jumps.
pub(crate) const DECLICK_SECONDS: f64 = 0.01;

/// Number of frames in [`DECLICK_SECONDS`] at `sample_rate`.
pub(crate) fn declick_frames(sample_rate: u32) -> usize {
	(f64::from(sample_rate) * DECLICK_SECONDS).round() as usize
}

/// What an output remembers from one device buffer to the next: the last flush it handled, and
/// the short fades that stop the sound from clicking when it is cut off or starts mid-track.
///
/// Stopping a waveform dead (or starting one part-way through) makes it jump to or from zero,
/// which is heard as a click. So audio that is cut off (pause, seek, skip, stop) fades out over
/// [`DECLICK_SECONDS`] first, and audio that resumes after one of those fades in. Track changes
/// that happen by themselves (gapless or crossfaded) are not touched.
///
/// Bit-perfect playback ([`Shared::bit_perfect`]) gets no fades at all: it is cut off and
/// resumed exactly as it is, so every sample that plays is the file's own. The price is that a
/// pause, seek or skip may click.
pub(crate) struct PeriodState {
	/// The last flush request handled.
	flush_seen: u64,
	/// True if the previous buffer was silent because playback was paused.
	was_paused: bool,
	/// Length of a fade, in frames.
	fade_frames: usize,
	/// Frames of fade-in still to apply to the audio that plays next. `0` = none.
	fade_in_left: usize,
	/// The volume being applied, which follows [`Shared::volume`] smoothly.
	volume: VolumeGlide,
}

impl PeriodState {
	/// State for a new output at `sample_rate`. An output opened while paused fades in when
	/// playback resumes, since what is queued may start part-way through a track.
	pub(crate) fn new(sample_rate: u32, shared: &Shared) -> Self {
		let glide_frames = (f64::from(sample_rate) * VOLUME_GLIDE_SECONDS).round() as usize;
		Self {
			volume: VolumeGlide::new(shared.volume(), glide_frames),
			..Self::with_fade_frames(declick_frames(sample_rate), shared)
		}
	}

	/// State with fades of `fade_frames` frames (`0` turns them off) and no volume glide.
	fn with_fade_frames(fade_frames: usize, shared: &Shared) -> Self {
		let paused = shared.paused.load(Ordering::Relaxed);
		Self {
			flush_seen: shared.flush_done.load(Ordering::Acquire),
			was_paused: paused,
			fade_frames,
			fade_in_left: if paused { fade_frames } else { 0 },
			volume: VolumeGlide::new(shared.volume(), 0),
		}
	}
}

/// Part of a fade: gives the gain for each frame of it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ramp {
	/// Frames of the fade already done before this part.
	pub(crate) start: usize,
	/// Length of the whole fade, in frames.
	pub(crate) total: usize,
	/// True for a fade-in (0 up to 1), false for a fade-out (1 down to 0).
	pub(crate) rising: bool,
}

impl Ramp {
	/// Gain for frame `frame` of this part. The curve is half a cosine wave, so it starts and
	/// ends gently rather than with a corner (a corner can itself be heard as a faint click).
	pub(crate) fn gain(&self, frame: usize) -> f32 {
		let t = ((self.start + frame) as f32 + 0.5) / self.total.max(1) as f32;
		let rise = 0.5 - 0.5 * (std::f32::consts::PI * t.min(1.0)).cos();
		if self.rising { rise } else { 1.0 - rise }
	}
}

/// Like [`read_into`], but moves at most `max_frames` frames and multiplies each by what `gain`
/// gives for it (frame 0 is the first one moved). Returns the number of samples written.
fn read_ramped<T>(
	consumer: &mut rtrb::Consumer<f32>,
	data: &mut [T],
	channels: usize,
	level: Level,
	gain: impl Fn(usize) -> f32,
	max_frames: usize,
) -> usize
where
	T: SizedSample + FromSample<f32>,
{
	let frames = (data.len() / channels)
		.min(consumer.slots() / channels)
		.min(max_frames);
	let n = frames * channels;
	let Ok(chunk) = consumer.read_chunk(n) else {
		return 0;
	};
	let (first, second) = chunk.as_slices();
	for (i, (out, &s)) in data[..n]
		.iter_mut()
		.zip(first.iter().chain(second))
		.enumerate()
	{
		*out = T::from_sample(quantise::<T>(level.apply::<T>(s * gain(i / channels))));
	}
	chunk.commit_all();
	n
}

/// Fade out the audio about to be cut off: the next frames from the queue go into `data`,
/// going from full level to silence. The fade fits in this one buffer (shorter if the buffer or
/// the queue is), so the cut-off never has to wait. Returns the number of samples written; they
/// count as played.
///
/// Bit-perfect playback isn't faded: nothing is taken from the queue and 0 is returned.
fn fade_out<T>(
	consumer: &mut rtrb::Consumer<f32>,
	shared: &Shared,
	state: &PeriodState,
	data: &mut [T],
	channels: usize,
) -> usize
where
	T: SizedSample + FromSample<f32>,
{
	if shared.bit_perfect.load(Ordering::Relaxed) {
		return 0;
	}
	let frames = state
		.fade_frames
		.min(data.len() / channels)
		.min(consumer.slots() / channels);
	let ramp = Ramp {
		start: 0,
		total: frames,
		rising: false,
	};
	// A volume change still on its way stays where it is: this fades to silence anyway.
	let level = Level {
		volume: state.volume.now(),
	};
	let n = read_ramped(consumer, data, channels, level, |i| ramp.gain(i), frames);
	shared
		.frames_played
		.fetch_add((n / channels) as u64, Ordering::Relaxed);
	n
}

/// Fill one device buffer. Both outputs (the cpal callback and the ALSA writer thread) call
/// this, so they behave the same:
///
/// 1. if the engine asked for a flush (seek / skip / stop), fade out what was playing, throw
///    away the rest of the queue, and fade in whatever plays next;
/// 2. if paused, output silence (after fading out what was playing, on the first paused
///    buffer);
/// 3. if the engine is still priming (a head start after a flush), output silence and leave the
///    queue alone: nothing is played, so nothing is counted, and no underrun is possible;
/// 4. otherwise copy as many whole frames as are ready (fading them in after a pause or flush),
///    pad the rest with silence, and count an underrun if the buffer was only partly filled.
///
/// While playback is bit-perfect ([`Shared::bit_perfect`]) the fades in steps 1, 2 and 4 are
/// left out.
pub(crate) fn fill_period<T>(
	consumer: &mut rtrb::Consumer<f32>,
	shared: &Shared,
	state: &mut PeriodState,
	data: &mut [T],
	channels: usize,
) where
	T: SizedSample + FromSample<f32>,
{
	let silence = T::from_sample(0.0f32);
	let paused = shared.paused.load(Ordering::Relaxed);

	// The engine asked for the queue to be thrown away (seek / skip / stop).
	let flush = shared.flush_requested.load(Ordering::Acquire);
	if flush != state.flush_seen {
		// Audio that was being heard fades out instead of stopping dead. While paused,
		// silence was playing, so there is nothing to fade (the fade-in is already set).
		let n = if state.was_paused {
			0
		} else {
			let n = fade_out(consumer, shared, state, data, channels);
			// Whatever plays next starts part-way through, so it fades in. If nothing was
			// playing (the queue was empty), the next track simply starts.
			state.fade_in_left = if n > 0 { state.fade_frames } else { 0 };
			n
		};
		data[n..].fill(silence);
		let rest = consumer.slots();
		if let Ok(chunk) = consumer.read_chunk(rest) {
			chunk.commit_all();
		}
		state.flush_seen = flush;
		state.was_paused = paused;
		state.volume.snap(shared.volume());
		shared.scope.clear();
		shared.flush_done.store(flush, Ordering::Release);
		return;
	}

	if paused {
		let n = if state.was_paused {
			0
		} else {
			// Just paused: fade out, and fade back in on resume.
			state.fade_in_left = state.fade_frames;
			fade_out(consumer, shared, state, data, channels)
		};
		data[n..].fill(silence);
		state.volume.snap(shared.volume());
		state.was_paused = true;
		return;
	}
	state.was_paused = false;

	// Waiting for the engine to queue a head start after a flush. The fade-in set up by the
	// flush stays pending and runs once audio flows.
	if shared.priming.load(Ordering::Acquire) {
		state.volume.snap(shared.volume());
		data.fill(silence);
		return;
	}

	let want = data.len();
	let level = shared.level();
	state.volume.aim(level.volume);
	show_to_scope(consumer, &shared.scope, want, channels);
	let mut n = 0;
	// Bit-perfect audio starts exactly as it is. Checked here rather than where the fade-in is
	// set up, because what plays next may be a different track from the one that was cut off.
	if state.fade_in_left > 0 && shared.bit_perfect.load(Ordering::Relaxed) {
		state.fade_in_left = 0;
	}
	// Frames that need a gain of their own: a fade-in, a volume change, or both at once.
	let shaped = state.fade_in_left.max(state.volume.frames_left());
	if shaped > 0 {
		let fade_in = (state.fade_in_left > 0).then(|| Ramp {
			start: state.fade_frames - state.fade_in_left,
			total: state.fade_frames,
			rising: true,
		});
		let volume = state.volume;
		let gain = |i| fade_in.map_or(1.0, |ramp| ramp.gain(i)) * volume.gain(i);
		// `gain` includes the volume.
		let level = Level { volume: 1.0 };
		n = read_ramped(consumer, data, channels, level, gain, shaped);
		state.fade_in_left = state.fade_in_left.saturating_sub(n / channels);
		state.volume.advance(n / channels);
	}
	// Everything after that plays at one steady level.
	if n / channels == shaped {
		n += read_into(consumer, &mut data[n..], channels, level);
	}
	if n == 0 {
		// Nothing was heard, so there is nothing to keep smooth.
		state.volume.snap(level.volume);
	}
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
/// applying `level` and converting each sample to the device's sample type `T`. Returns the
/// number of samples written; the rest of `data` is left untouched.
///
/// This is the last thing that happens to the audio before the sound card. It lives outside the
/// stream callback so tests can run it without audio hardware (see `tests/bit_perfect.rs`).
pub fn read_into<T>(
	consumer: &mut rtrb::Consumer<f32>,
	data: &mut [T],
	channels: usize,
	level: Level,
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
	convert(first, out_first, level);
	convert(second, out_second, level);
	chunk.commit_all();
	n
}

/// Convert pipeline samples to device samples, one for one.
fn convert<T>(src: &[f32], out: &mut [T], level: Level)
where
	T: SizedSample + FromSample<f32>,
{
	if level == Level::UNTOUCHED {
		// Bit-perfect path: a sample the device can hold exactly goes through as it is (the
		// clamp never changes a sample that came from a 16- or 24-bit source). Anything else
		// was altered earlier (ReplayGain, resampling, a lossy file, ...) or has more bits than
		// the device, so it is rounded. Judging each sample by itself keeps this right where a
		// bit-perfect track and an altered one meet in the queue.
		for (o, &s) in out.iter_mut().zip(src) {
			let s = to_device_range::<T>(s);
			let s = if is_whole_step::<T>(s) {
				s
			} else {
				quantise::<T>(s)
			};
			*o = T::from_sample(s);
		}
	} else {
		for (o, &s) in out.iter_mut().zip(src) {
			*o = T::from_sample(quantise::<T>(level.apply::<T>(s)));
		}
	}
}

/// True if the device format `T` can hold `s` exactly, so there is nothing to round.
fn is_whole_step<T: SizedSample>(s: f32) -> bool {
	if is_float::<T>() {
		return true;
	}
	let bits = format_bits(T::FORMAT);
	// Multiplying by a power of two is exact, so a fraction here is really in the sample.
	bits == 0 || (s * (1u64 << (bits - 1)) as f32).fract() == 0.0
}

/// Round a processed sample to the nearest step of the device format `T`, with dither on
/// 16-bit devices.
///
/// cpal's conversion to integers cuts off the fraction (rounding toward zero), which after a
/// volume change, ReplayGain or a fade leaves an error of up to one step, always toward
/// silence: a faint distortion in quiet passages. Rounding first leaves nothing for it to cut
/// off. Multiplying and dividing by a power of two is exact in `f32`, so this adds no error of
/// its own. Float devices take the sample as it is.
///
/// On devices of [`DITHER_MAX_BITS`] or fewer, a little noise is added before rounding (see
/// [`tpdf_noise`]).
fn quantise<T: SizedSample>(s: f32) -> f32 {
	if is_float::<T>() {
		return s;
	}
	let bits = format_bits(T::FORMAT);
	if bits == 0 {
		return s;
	}
	// Exact silence stays silent, so the gaps between tracks don't hiss.
	let noise = if bits <= DITHER_MAX_BITS && s != 0.0 {
		tpdf_noise()
	} else {
		0.0
	};
	round_to_step(s, bits, noise)
}

/// Devices with this many bits or fewer get dither. On 24- and 32-bit devices the rounding
/// error is already far below anything audible, so they don't need it.
const DITHER_MAX_BITS: u32 = 16;

/// Round `s` to the nearest step of a `bits`-bit integer format, after adding `noise` (in
/// steps), and keep it within full scale.
fn round_to_step(s: f32, bits: u32, noise: f32) -> f32 {
	// Number of steps between 0 and full scale, e.g. 32 768 for 16-bit.
	let steps = (1u64 << (bits - 1)) as f32;
	let top = (steps - 1.0) / steps;
	((s * steps + noise).round() / steps).clamp(-1.0, top)
}

/// Dither noise for one sample, in steps: the difference of two random numbers between 0 and 1,
/// so between -1 and +1, most often near 0 ("triangular", or TPDF, dither).
///
/// Rounding a changed sample always leaves a small error. Without dither that error follows
/// the music, which is heard as distortion on quiet sounds and fade-outs. Adding this noise
/// before rounding turns the error into a steady, very faint hiss (about -96 dB on a 16-bit
/// device) that has nothing to do with the music. It is the standard way to reduce audio to
/// 16 bits.
fn tpdf_noise() -> f32 {
	random_unit() - random_unit()
}

/// A random number from 0 up to (not including) 1, from a tiny xorshift generator. Not
/// suitable for anything secret, but plenty random for noise, and cheap enough to call twice
/// per sample in the audio callback.
///
/// The generator's state lives in a `thread_local!`: every thread gets its own copy, so the
/// audio thread can use it without locks.
fn random_unit() -> f32 {
	thread_local!(static STATE: std::cell::Cell<u32> = const { std::cell::Cell::new(0x9E37_79B9) });
	STATE.with(|state| {
		let mut x = state.get();
		x ^= x << 13;
		x ^= x >> 17;
		x ^= x << 5;
		state.set(x);
		// The top 24 bits fit an `f32` exactly.
		(x >> 8) as f32 / (1u32 << 24) as f32
	})
}

fn device_err(e: impl fmt::Display) -> Error {
	Error::Device(e.to_string())
}

/// Core Audio's "there is no such object" error (`kAudioHardwareBadObjectError`): the letters
/// `!obj` read as one number.
const CORE_AUDIO_BAD_OBJECT: u32 = u32::from_be_bytes(*b"!obj");

/// Whether `error` means that the system doesn't know the device we tried to use (any more).
/// Only macOS reports this. cpal passes Core Audio's number on only inside its message, so that
/// is where we look for it.
pub(crate) fn is_unknown_device(error: &Error) -> bool {
	matches!(error, Error::Device(message) if message.contains(&CORE_AUDIO_BAD_OBJECT.to_string()))
}

/// True if `T` is a floating-point format.
fn is_float<T: SizedSample>() -> bool {
	matches!(T::FORMAT, SampleFormat::F32 | SampleFormat::F64)
}

/// Largest sample value that still fits in every integer device format. It equals the biggest
/// 24-bit value (`8_388_607 / 2^23`) and is exactly representable as an `f32`.
const MAX_SAMPLE: f32 = 8_388_607.0 / 8_388_608.0;

/// Clamp a sample into the range the conversion to the device format `T` can handle.
///
/// cpal's `f32 -> I24` conversion doesn't clamp, so a sample at or above `1.0` (from the
/// resampler, a lossy decoder or a float WAV) would wrap around into a loud click. Samples
/// from 16- and 24-bit sources are always inside the range, so they pass through unchanged.
///
/// Float formats can hold louder samples, so those are left alone. Loud MP3s often decode to
/// peaks a little above full scale, and the sound server may still turn them down to where they
/// fit; cut off here, they would be lost for good. What doesn't fit in the end is cut off by the
/// sound server.
fn to_device_range<T: SizedSample>(s: f32) -> f32 {
	if is_float::<T>() {
		return s;
	}
	s.clamp(-1.0, MAX_SAMPLE)
}

#[cfg(test)]
mod tests {
	use super::*;
	use cpal::Sample;

	#[test]
	fn a_device_macos_no_longer_knows_is_recognised() {
		// What cpal says when a device disappeared between finding and opening it.
		let gone =
			device_err("An error unknown to the coreaudio-rs API occurred, OSStatus: 560947818");
		assert!(is_unknown_device(&gone));
		assert!(!is_unknown_device(&device_err("no default output device")));
		assert!(!is_unknown_device(&Error::NoAudioTrack));
	}

	#[test]
	fn overs_do_not_wrap_in_24_bit() {
		for s in [1.0f32, 1.5, 100.0] {
			let v = <I24 as Sample>::from_sample(to_device_range::<I24>(s)).inner();
			assert_eq!(v, (1 << 23) - 1, "sample {s}");
		}
		for s in [-1.0f32, -1.5, -100.0] {
			let v = <I24 as Sample>::from_sample(to_device_range::<I24>(s)).inner();
			assert_eq!(v, -(1 << 23), "sample {s}");
		}
	}

	/// Peaks above full scale reach a float device as they are, at full volume and below it, and
	/// are still cut off for an integer device.
	#[test]
	fn overs_survive_on_float_devices_only() {
		let peaks = [1.5f32, -1.25, 1.0, 0.5];
		for (volume, expected) in [(1.0, peaks), (0.5, [0.75, -0.625, 0.5, 0.25])] {
			let mut out = [0.0f32; 4];
			convert(&peaks, &mut out, Level { volume });
			assert_eq!(out, expected, "float at volume {volume}");
		}
		let mut out = [0i32; 4];
		convert(&peaks, &mut out, Level::UNTOUCHED);
		assert!(out[0] > i32::MAX - 256, "cut off at the top: {}", out[0]);
		assert_eq!(out[1], i32::MIN, "cut off at the bottom");
	}

	/// A sound server that takes everything gets float, whatever the file; a sound card without
	/// float gets the integer format with the most bits.
	#[test]
	fn float_is_preferred_where_there_is_a_choice() {
		let best = |bits, formats: &[SampleFormat]| {
			let spec = StreamSpec {
				sample_rate: 44_100,
				channels: 2,
				bits_per_sample: bits,
			};
			formats
				.iter()
				.copied()
				.max_by_key(|&fmt| config_score(&spec, 2, fmt))
		};
		use SampleFormat::{F32, I16, I24, I32};
		for bits in [None, Some(16), Some(24), Some(32)] {
			assert_eq!(best(bits, &[F32, I16, I24, I32]), Some(F32), "{bits:?}");
			assert_eq!(best(bits, &[I16, I24, I32]), Some(I32), "{bits:?}");
		}
	}

	#[test]
	fn clamp_keeps_every_24_bit_value_exact() {
		// Step through the whole 24-bit range (with a stride to keep the test fast).
		let mut v = -(1i32 << 23);
		while v < (1 << 23) {
			let f = v as f32 / (1u32 << 23) as f32;
			assert_eq!(to_device_range::<I24>(f), f, "value {v}");
			v += 997;
		}
		let top = ((1i32 << 23) - 1) as f32 / (1u32 << 23) as f32;
		assert_eq!(to_device_range::<I24>(top), top);
	}

	#[test]
	fn only_lasting_errors_end_a_stream() {
		use cpal::ErrorKind;
		assert!(ends_stream(ErrorKind::DeviceNotAvailable), "unplugged");
		assert!(ends_stream(ErrorKind::StreamInvalidated));
		assert!(ends_stream(ErrorKind::HostUnavailable));
		assert!(!ends_stream(ErrorKind::Xrun), "a gap, then it plays on");
		assert!(
			!ends_stream(ErrorKind::DeviceChanged),
			"the system moved it to another device"
		);
		assert!(!ends_stream(ErrorKind::RealtimeDenied));
	}

	/// State for the volume tests: changes glide over 4 frames.
	fn gliding(shared: &Shared) -> PeriodState {
		PeriodState {
			volume: VolumeGlide::new(shared.volume(), 4),
			..PeriodState::with_fade_frames(0, shared)
		}
	}

	#[test]
	fn a_volume_change_glides_and_lands_exactly() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::new(64);
		for _ in 0..12 {
			producer.push(0.5f32).expect("room");
			producer.push(-0.5f32).expect("room");
		}
		let shared = Shared::new(0.0);
		let mut state = gliding(&shared);
		shared.volume.store(1.0f32.to_bits(), Ordering::Relaxed);

		// The glide carries on from one buffer to the next, both channels alike.
		let mut out = [0.0f32; 4];
		fill_period(&mut consumer, &shared, &mut state, &mut out, 2);
		assert_eq!(out, [0.125, -0.125, 0.25, -0.25]);
		let mut out = [0.0f32; 8];
		fill_period(&mut consumer, &shared, &mut state, &mut out, 2);
		assert_eq!(
			out,
			[0.375, -0.375, 0.5, -0.5, 0.5, -0.5, 0.5, -0.5],
			"untouched again once at 100%"
		);
	}

	#[test]
	fn a_new_volume_part_way_starts_from_where_the_glide_is() {
		let mut glide = VolumeGlide::new(1.0, 4);
		glide.aim(0.0);
		glide.advance(2);
		assert_eq!(glide.now(), 0.5);
		glide.aim(1.0);
		assert_eq!(glide.now(), 0.5, "no jump");
		assert_eq!(glide.gain(0), 0.625);
		assert_eq!(glide.gain(3), 1.0);
	}

	#[test]
	fn a_volume_change_while_paused_applies_at_once() {
		let (_producer, mut consumer) = level_queue(8);
		let shared = Shared::new(1.0);
		let mut state = gliding(&shared);
		shared.paused.store(true, Ordering::Relaxed);
		shared.volume.store(0.5f32.to_bits(), Ordering::Relaxed);
		let mut out = [0.0f32; 2];
		fill_period(&mut consumer, &shared, &mut state, &mut out, 1);
		shared.paused.store(false, Ordering::Relaxed);
		fill_period(&mut consumer, &shared, &mut state, &mut out, 1);
		assert_eq!(out, [LEVEL * 0.5; 2]);
	}

	#[test]
	fn raw_output_reads_the_card_and_output_number() {
		assert_eq!(raw_output("alsa:hw:CARD=2,DEV=0"), Some((2, 0)));
		assert_eq!(raw_output("alsa:plughw:CARD=0,DEV=7"), Some((0, 7)));
		assert_eq!(raw_output("alsa:hw:CARD=1"), Some((1, 0)));
		assert_eq!(raw_output("alsa:pipewire"), None);
		assert_eq!(raw_output("coreaudio:BuiltInSpeakerDevice"), None);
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
		assert_eq!(read_into(&mut consumer, &mut data, 2, Level::UNTOUCHED), 6);
		assert_eq!(data[..6], [1, 2, 3, 4, 5, 6]);

		// Seven samples in stereo are three frames and half of a fourth.
		for v in [10, -11, 12, -13, 14, -15, 16] {
			producer.push(sample(v)).expect("room");
		}
		let mut data = [0i16; 8];
		assert_eq!(
			read_into(&mut consumer, &mut data, 2, Level::UNTOUCHED),
			6,
			"whole frames only"
		);
		assert_eq!(data, [10, -11, 12, -13, 14, -15, 0, 0]);

		// The half frame waits for its other channel.
		assert_eq!(read_into(&mut consumer, &mut data, 2, Level::UNTOUCHED), 0);
		producer.push(sample(-17)).expect("room");
		assert_eq!(read_into(&mut consumer, &mut data, 2, Level::UNTOUCHED), 2);
		assert_eq!(data[..2], [16, -17]);
	}

	#[test]
	fn read_into_fills_at_most_the_device_buffer() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(8);
		for v in [1, 2, 3, 4, 5, 6] {
			producer.push(sample(v)).expect("room");
		}
		let mut data = [0i16; 4];
		assert_eq!(read_into(&mut consumer, &mut data, 2, Level::UNTOUCHED), 4);
		assert_eq!(data, [1, 2, 3, 4]);
		assert_eq!(consumer.slots(), 2, "the rest stays queued");
	}

	/// The steps every output shares: silence while paused, silence padding with an underrun
	/// counted when the decoder falls behind, and discarding queued audio on a flush.
	#[test]
	fn fill_period_pauses_pads_and_flushes() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(16);
		let shared = Shared::new(1.0);
		// Fades off, so the plain steps are visible (the fades have their own tests).
		let mut state = PeriodState::with_fade_frames(0, &shared);
		for v in [1, 2, 3, 4, 5, 6] {
			producer.push(sample(v)).expect("room");
		}

		// Paused: silence, and nothing is taken from the queue.
		shared.paused.store(true, Ordering::Relaxed);
		let mut data = [9i16; 4];
		fill_period(&mut consumer, &shared, &mut state, &mut data, 2);
		assert_eq!(data, [0; 4]);
		assert_eq!(consumer.slots(), 6);
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 0);

		// Playing: a full buffer, counted as two stereo frames.
		shared.paused.store(false, Ordering::Relaxed);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 2);
		assert_eq!(data, [1, 2, 3, 4]);
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 2);
		assert_eq!(shared.underruns.load(Ordering::Relaxed), 0);

		// Only one frame left: the rest is silence and counts as an underrun.
		fill_period(&mut consumer, &shared, &mut state, &mut data, 2);
		assert_eq!(data, [5, 6, 0, 0]);
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 3);
		assert_eq!(shared.underruns.load(Ordering::Relaxed), 1);

		// Nothing queued at all is just idle, not an underrun.
		fill_period(&mut consumer, &shared, &mut state, &mut data, 2);
		assert_eq!(data, [0; 4]);
		assert_eq!(shared.underruns.load(Ordering::Relaxed), 1);

		// A flush request discards what's queued and is acknowledged.
		for v in [7, 8] {
			producer.push(sample(v)).expect("room");
		}
		shared.flush_requested.store(1, Ordering::Release);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 2);
		assert_eq!(data, [0; 4]);
		assert_eq!(shared.flush_done.load(Ordering::Acquire), 1);
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 3);
	}

	/// While the engine is priming (AUD-128), the output plays silence and leaves the queue
	/// alone: no frames counted, no underrun, even with less than a full buffer queued.
	#[test]
	fn priming_holds_the_queue_without_counting_underruns() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(16);
		let shared = Shared::new(1.0);
		let mut state = PeriodState::with_fade_frames(0, &shared);
		for v in [1, 2, 3, 4, 5, 6] {
			producer.push(sample(v)).expect("room");
		}

		shared.priming.store(true, Ordering::Release);
		let mut data = [9i16; 8];
		fill_period(&mut consumer, &shared, &mut state, &mut data, 2);
		assert_eq!(data, [0; 8]);
		assert_eq!(consumer.slots(), 6, "nothing is taken from the queue");
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 0);
		assert_eq!(shared.underruns.load(Ordering::Relaxed), 0);

		// Priming over: the queued frames play (a short buffer is then a real underrun).
		shared.priming.store(false, Ordering::Release);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 2);
		assert_eq!(data, [1, 2, 3, 4, 5, 6, 0, 0]);
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 3);
		assert_eq!(shared.underruns.load(Ordering::Relaxed), 1);
	}

	/// Played frames reach the visualizer's scope (as mono), and a flush clears it.
	#[test]
	fn fill_period_feeds_the_scope() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(16);
		let shared = Shared::new(1.0);
		let mut state = PeriodState::with_fade_frames(0, &shared);
		for v in [0.5, 0.25, -0.5, -0.25] {
			producer.push(v).expect("room");
		}
		let mut data = [0.0f32; 4];
		fill_period(&mut consumer, &shared, &mut state, &mut data, 2);
		assert_eq!(data, [0.5, 0.25, -0.5, -0.25], "playback is unchanged");
		let mut seen = [0.0; 2];
		shared.scope.snapshot(&mut seen);
		assert_eq!(seen, [0.375, -0.375]);

		shared.flush_requested.store(1, Ordering::Release);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 2);
		shared.scope.snapshot(&mut seen);
		assert_eq!(seen, [0.0, 0.0]);
	}

	/// Level of the test samples: below full scale, which the device range clamp would change.
	const LEVEL: f32 = 0.5;

	/// A mono queue of `n` samples at [`LEVEL`], so each played sample shows the fade's gain.
	fn level_queue(n: usize) -> (rtrb::Producer<f32>, rtrb::Consumer<f32>) {
		let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(64);
		for _ in 0..n {
			producer.push(LEVEL).expect("room");
		}
		(producer, consumer)
	}

	fn falls(samples: &[f32]) -> bool {
		samples.windows(2).all(|w| w[0] > w[1])
	}

	fn rises(samples: &[f32]) -> bool {
		samples.windows(2).all(|w| w[0] < w[1])
	}

	#[test]
	fn ramps_go_smoothly_between_silence_and_full_level() {
		let fade_in = Ramp {
			start: 0,
			total: 100,
			rising: true,
		};
		let fade_out = Ramp {
			rising: false,
			..fade_in
		};
		let ins: Vec<f32> = (0..100).map(|i| fade_in.gain(i)).collect();
		let outs: Vec<f32> = (0..100).map(|i| fade_out.gain(i)).collect();
		assert!(rises(&ins) && falls(&outs));
		assert!(
			ins[0] < 0.001 && ins[99] > 0.999,
			"starts near 0, ends near 1"
		);
		assert!(
			outs[0] > 0.999 && outs[99] < 0.001,
			"starts near 1, ends near 0"
		);
	}

	#[test]
	fn pausing_fades_out_and_resuming_fades_in() {
		let (_producer, mut consumer) = level_queue(20);
		let shared = Shared::new(1.0);
		let mut state = PeriodState::with_fade_frames(4, &shared);
		let mut data = [9.0f32; 6];

		// The first paused buffer fades out over four frames, then is silent.
		shared.paused.store(true, Ordering::Relaxed);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert!(
			falls(&data[..4]) && data[0] > 0.9 * LEVEL,
			"fade-out {data:?}"
		);
		assert_eq!(data[4..], [0.0, 0.0]);
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 4);

		// Later paused buffers are silent and take nothing.
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [0.0; 6]);
		assert_eq!(consumer.slots(), 16);

		// Resuming fades in over four frames, then plays at full level.
		shared.paused.store(false, Ordering::Relaxed);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert!(
			rises(&data[..4]) && data[0] < 0.1 * LEVEL,
			"fade-in {data:?}"
		);
		assert_eq!(data[4..], [LEVEL, LEVEL]);
	}

	#[test]
	fn a_flush_fades_out_what_was_playing_and_fades_in_what_follows() {
		let (mut producer, mut consumer) = level_queue(20);
		let shared = Shared::new(1.0);
		let mut state = PeriodState::with_fade_frames(4, &shared);
		let mut data = [9.0f32; 6];
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [LEVEL; 6], "plain playback is untouched");

		shared.flush_requested.store(1, Ordering::Release);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert!(
			falls(&data[..4]) && data[0] > 0.9 * LEVEL,
			"fade-out {data:?}"
		);
		assert_eq!(data[4..], [0.0, 0.0]);
		assert_eq!(consumer.slots(), 0, "the rest of the queue is thrown away");
		assert_eq!(shared.flush_done.load(Ordering::Acquire), 1);
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 10);

		// The audio from the new position fades in.
		for _ in 0..6 {
			producer.push(LEVEL).expect("room");
		}
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert!(
			rises(&data[..4]) && data[0] < 0.1 * LEVEL,
			"fade-in {data:?}"
		);
		assert_eq!(data[4..], [LEVEL, LEVEL]);
	}

	/// A mono queue holding the 16-bit values `values`, each one different, so a sample that
	/// is lost, repeated or changed shows up.
	fn counting_queue(
		values: std::ops::RangeInclusive<i16>,
	) -> (rtrb::Producer<f32>, rtrb::Consumer<f32>) {
		let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(64);
		for v in values {
			producer.push(sample(v)).expect("room");
		}
		(producer, consumer)
	}

	/// Bit-perfect playback: a pause puts silence between two samples and changes nothing else.
	/// With the fades, samples 5 to 8 and 9 to 12 used to be turned down.
	#[test]
	fn bit_perfect_playback_pauses_and_resumes_without_fades() {
		let (_producer, mut consumer) = counting_queue(1..=16);
		let shared = Shared::new(1.0);
		shared.bit_perfect.store(true, Ordering::Relaxed);
		let mut state = PeriodState::with_fade_frames(4, &shared);
		let mut data = [9i16; 4];
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [1, 2, 3, 4]);

		shared.paused.store(true, Ordering::Relaxed);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [0; 4], "silence at once, no fade-out");
		assert_eq!(consumer.slots(), 12, "nothing is taken from the queue");
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 4);

		shared.paused.store(false, Ordering::Relaxed);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [5, 6, 7, 8], "carries on with the very next sample");
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [9, 10, 11, 12]);
	}

	/// Bit-perfect playback: a seek or skip cuts the old audio off as it is, and what follows
	/// starts with its first sample untouched.
	#[test]
	fn bit_perfect_playback_is_cut_off_and_restarted_without_fades() {
		let (mut producer, mut consumer) = counting_queue(1..=16);
		let shared = Shared::new(1.0);
		shared.bit_perfect.store(true, Ordering::Relaxed);
		let mut state = PeriodState::with_fade_frames(4, &shared);
		let mut data = [9i16; 4];
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [1, 2, 3, 4]);

		shared.flush_requested.store(1, Ordering::Release);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [0; 4], "silence at once, no fade-out");
		assert_eq!(consumer.slots(), 0, "the queue is thrown away");
		assert_eq!(shared.flush_done.load(Ordering::Acquire), 1);
		assert_eq!(
			shared.frames_played.load(Ordering::Relaxed),
			4,
			"nothing more counts as played"
		);

		for v in 101..=104 {
			producer.push(sample(v)).expect("room");
		}
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [101, 102, 103, 104], "no fade-in");
	}

	/// The fade-in goes by what plays next, not by what was cut off: skipping from a track with
	/// an effect on to a bit-perfect one fades the first out and starts the second untouched.
	#[test]
	fn a_pending_fade_in_is_dropped_when_bit_perfect_audio_follows() {
		let (mut producer, mut consumer) = counting_queue(1000..=1015);
		let shared = Shared::new(1.0);
		let mut state = PeriodState::with_fade_frames(4, &shared);
		let mut data = [9i16; 4];
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);

		shared.flush_requested.store(1, Ordering::Release);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert!(
			data[0] > data[3] && data[3] < 500,
			"the old track fades out {data:?}"
		);

		shared.bit_perfect.store(true, Ordering::Relaxed);
		for v in 101..=104 {
			producer.push(sample(v)).expect("room");
		}
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [101, 102, 103, 104]);

		// And the other way round: bit-perfect audio that is cut off, followed by audio that
		// isn't. Nothing was faded out, so nothing fades in (the new track starts at its start).
		shared.flush_requested.store(2, Ordering::Release);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		shared.bit_perfect.store(false, Ordering::Relaxed);
		for v in 201..=204 {
			producer.push(sample(v)).expect("room");
		}
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [201, 202, 203, 204]);
	}

	/// An output opened while paused has a fade-in waiting; bit-perfect playback skips it.
	#[test]
	fn bit_perfect_playback_started_paused_begins_untouched() {
		let (_producer, mut consumer) = counting_queue(1..=8);
		let shared = Shared::new(1.0);
		shared.bit_perfect.store(true, Ordering::Relaxed);
		shared.paused.store(true, Ordering::Relaxed);
		let mut state = PeriodState::with_fade_frames(4, &shared);
		let mut data = [9i16; 4];
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [0; 4]);

		shared.paused.store(false, Ordering::Relaxed);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [1, 2, 3, 4]);
	}

	#[test]
	fn a_flush_while_idle_lets_the_next_track_start_untouched() {
		let (mut producer, mut consumer) = level_queue(0);
		let shared = Shared::new(1.0);
		let mut state = PeriodState::with_fade_frames(4, &shared);
		let mut data = [9.0f32; 6];
		shared.flush_requested.store(1, Ordering::Release);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [0.0; 6]);

		for _ in 0..6 {
			producer.push(LEVEL).expect("room");
		}
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [LEVEL; 6], "a track started from idle isn't faded in");
	}

	#[test]
	fn seeking_while_paused_fades_in_on_resume() {
		let (mut producer, mut consumer) = level_queue(10);
		let shared = Shared::new(1.0);
		shared.paused.store(true, Ordering::Relaxed);
		// Opened while paused: nothing has been heard, so there is nothing to fade out.
		let mut state = PeriodState::with_fade_frames(4, &shared);
		let mut data = [9.0f32; 6];
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [0.0; 6]);

		shared.flush_requested.store(1, Ordering::Release);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert_eq!(data, [0.0; 6], "silence was playing: no fade-out");
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), 0);

		for _ in 0..6 {
			producer.push(LEVEL).expect("room");
		}
		shared.paused.store(false, Ordering::Relaxed);
		fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
		assert!(
			rises(&data[..4]) && data[0] < 0.1 * LEVEL,
			"fade-in {data:?}"
		);
		assert_eq!(data[4..], [LEVEL, LEVEL]);
	}

	#[test]
	fn a_fade_in_can_span_several_buffers() {
		let resume_with = |sizes: &[usize]| -> Vec<f32> {
			let (_producer, mut consumer) = level_queue(12);
			let shared = Shared::new(1.0);
			shared.paused.store(true, Ordering::Relaxed);
			let mut state = PeriodState::with_fade_frames(6, &shared);
			shared.paused.store(false, Ordering::Relaxed);
			let mut out = Vec::new();
			for &size in sizes {
				let mut data = vec![9.0f32; size];
				fill_period(&mut consumer, &shared, &mut state, &mut data, 1);
				out.extend(data);
			}
			out
		};
		let whole = resume_with(&[8]);
		assert_eq!(resume_with(&[2, 3, 3]), whole);
		assert!(rises(&whole[..6]));
		assert_eq!(whole[6..], [LEVEL, LEVEL]);
	}

	#[test]
	fn fades_keep_stereo_frames_together() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(16);
		for _ in 0..4 {
			producer.push(1.0).expect("room");
			producer.push(-1.0).expect("room");
		}
		let shared = Shared::new(1.0);
		let mut state = PeriodState::with_fade_frames(4, &shared);
		shared.paused.store(true, Ordering::Relaxed);
		let mut data = [9.0f32; 8];
		fill_period(&mut consumer, &shared, &mut state, &mut data, 2);
		for frame in data.chunks(2) {
			assert_eq!(frame[0], -frame[1], "both channels get the same gain");
		}
	}

	#[test]
	fn volume_scales_samples() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(4);
		for v in [1000, -2000] {
			producer.push(sample(v)).expect("room");
		}
		// A 32-bit device: 16-bit devices add dither, which would blur the exact values.
		let mut data = [0i32; 2];
		let half_volume = Level { volume: 0.5 };
		assert_eq!(read_into(&mut consumer, &mut data, 2, half_volume), 2);
		assert_eq!(data, [500 << 16, -1000 << 16]);
	}

	/// Processed samples round to the nearest device step instead of being cut toward zero.
	/// (On a 24-bit device; 16-bit ones add dither, which has its own tests.)
	#[test]
	fn processed_samples_round_to_the_nearest_step() {
		let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(4);
		for v in [1001, -1001] {
			producer.push(v as f32 / 8_388_608.0).expect("room");
		}
		let mut data = [I24::EQUILIBRIUM; 2];
		let half_volume = Level { volume: 0.5 };
		read_into(&mut consumer, &mut data, 2, half_volume);
		// 500.5 and -500.5: cutting off the fraction would give 500 and -500.
		assert_eq!(data.map(|v| v.inner()), [501, -501]);
	}

	/// ReplayGain, the equalizer, resampling and lossy decoding change the samples before they get
	/// here, so they need rounding at 100% volume too.
	#[test]
	fn altered_samples_are_rounded_at_full_volume() {
		let step = 1.0 / 8_388_608.0;
		let mut out = [I24::EQUILIBRIUM; 4];
		let altered = [0.6 * step, -0.6 * step, 700.7 * step, -700.7 * step];
		convert(&altered, &mut out, Level::UNTOUCHED);
		assert_eq!(out.map(|v| v.inner()), [1, -1, 701, -701]);
	}

	/// A sound quieter than one 16-bit step survives at 100% volume, thanks to dither.
	#[test]
	fn altered_samples_are_dithered_on_16_bit_devices_at_full_volume() {
		let n = 200_000;
		let quiet = vec![0.25 / 32_768.0; n];
		let mut out = vec![0i16; n];
		convert(&quiet, &mut out, Level::UNTOUCHED);
		let mean = out.iter().map(|&v| f64::from(v)).sum::<f64>() / n as f64;
		assert!(
			(mean - 0.25).abs() < 0.02,
			"average {mean} steps, wanted 0.25"
		);
	}

	/// Every possible 16-bit sample reaches 16-, 24- and 32-bit devices exactly, with no dither.
	#[test]
	fn every_16_bit_sample_passes_untouched() {
		let values: Vec<i16> = (i16::MIN..=i16::MAX).collect();
		let samples: Vec<f32> = values.iter().map(|&v| f32::from(v) / 32_768.0).collect();
		let mut as_16 = vec![0i16; values.len()];
		let mut as_24 = vec![I24::EQUILIBRIUM; values.len()];
		let mut as_32 = vec![0i32; values.len()];
		convert(&samples, &mut as_16, Level::UNTOUCHED);
		convert(&samples, &mut as_24, Level::UNTOUCHED);
		convert(&samples, &mut as_32, Level::UNTOUCHED);
		assert!(as_16 == values, "16-bit samples changed");
		for ((&v, a), b) in values.iter().zip(as_24).zip(as_32) {
			assert_eq!(a.inner(), i32::from(v) << 8);
			assert_eq!(b, i32::from(v) << 16);
		}
	}

	#[test]
	fn quantise_rounds_fractions_of_a_step() {
		let step = 1.0 / 8_388_608.0;
		let to_i24 = |s: f32| <I24 as Sample>::from_sample(quantise::<I24>(s)).inner();
		assert_eq!(to_i24(0.4 * step), 0);
		assert_eq!(to_i24(-0.4 * step), 0);
		assert_eq!(to_i24(0.6 * step), 1);
		assert_eq!(to_i24(-0.6 * step), -1, "cutting toward zero would give 0");
		// The same rounding without noise, at 16 bits.
		let step16 = 1.0 / 32_768.0;
		assert_eq!(round_to_step(-0.6 * step16, 16, 0.0), -step16);
		assert_eq!(round_to_step(0.4 * step16, 16, 0.0), 0.0);
	}

	/// With dither, a sound quieter than one 16-bit step still comes through on average,
	/// instead of rounding away to silence every time.
	#[test]
	fn dither_keeps_sounds_below_one_16_bit_step() {
		let step = 1.0 / 32_768.0;
		let quiet = 0.25 * step;
		assert_eq!(
			round_to_step(quiet, 16, 0.0),
			0.0,
			"without dither it vanishes"
		);
		let n = 200_000;
		let mean = (0..n)
			.map(|_| <i16 as Sample>::from_sample(quantise::<i16>(quiet)) as f64)
			.sum::<f64>()
			/ n as f64;
		assert!(
			(mean - 0.25).abs() < 0.02,
			"average {mean} steps, wanted 0.25"
		);
	}

	#[test]
	fn dither_noise_stays_within_one_step_and_averages_zero() {
		let n = 200_000;
		let mut sum = 0.0f64;
		for _ in 0..n {
			let noise = tpdf_noise();
			assert!((-1.0..=1.0).contains(&noise), "noise {noise}");
			sum += noise as f64;
		}
		assert!((sum / n as f64).abs() < 0.01, "average {}", sum / n as f64);
	}

	#[test]
	fn dither_is_only_for_16_bit_devices_and_leaves_silence_alone() {
		// Exact silence stays exact.
		for _ in 0..1000 {
			assert_eq!(quantise::<i16>(0.0), 0.0);
		}
		// 24- and 32-bit devices are never dithered: a whole step stays put.
		let v = 1_234_567.0 / 8_388_608.0;
		for _ in 0..1000 {
			assert_eq!(quantise::<I24>(v), v);
		}
		// A 16-bit device is: a whole 16-bit step sometimes moves by one.
		let w = 1000.0 / 32_768.0;
		let moved = (0..1000).filter(|_| quantise::<i16>(w) != w).count();
		assert!(moved > 0, "a 16-bit device should be dithered");
	}

	#[test]
	fn quantise_never_wraps_at_full_scale() {
		for s in [MAX_SAMPLE, 1.0, -1.0] {
			let want_top = s > 0.0;
			// The rounding without dither noise, so the 16-bit result is exact (dithered 16-bit
			// output has its own test below).
			let v16 =
				<i16 as Sample>::from_sample(round_to_step(to_device_range::<i16>(s), 16, 0.0));
			let v24 = <I24 as Sample>::from_sample(quantise::<I24>(s)).inner();
			let v32 = <i32 as Sample>::from_sample(quantise::<i32>(s));
			if want_top {
				assert_eq!(v16, i16::MAX, "i16 for {s}");
				assert_eq!(v24, (1 << 23) - 1, "i24 for {s}");
				assert!(v32 > 0, "i32 for {s} wrapped to {v32}");
			} else {
				assert_eq!(v16, i16::MIN);
				assert_eq!(v24, -(1 << 23));
				assert_eq!(v32, i32::MIN);
			}
		}
	}

	/// Dithered 16-bit output at full scale may land one step inside it, but never wraps
	/// around to the other extreme. Repeated, since the result depends on the noise.
	#[test]
	fn dithered_16_bit_full_scale_never_wraps() {
		for _ in 0..2000 {
			for s in [MAX_SAMPLE, 1.0] {
				let v = <i16 as Sample>::from_sample(quantise::<i16>(to_device_range::<i16>(s)));
				assert!(v >= i16::MAX - 1, "{s} gave {v}");
			}
			let v = <i16 as Sample>::from_sample(quantise::<i16>(-1.0));
			assert!(v <= i16::MIN + 1, "-1.0 gave {v}");
		}
	}

	#[test]
	fn quantise_leaves_float_devices_and_whole_steps_alone() {
		assert_eq!(quantise::<f32>(0.123_456_7), 0.123_456_7);
		// A 24-bit value is already a whole step for 24- and 32-bit devices.
		let v = 1_234_567.0 / 8_388_608.0;
		assert_eq!(quantise::<I24>(v), v);
		assert_eq!(quantise::<i32>(v), v);
	}
}
