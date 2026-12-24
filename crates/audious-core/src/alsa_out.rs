//! Direct ALSA output for exclusive mode (Linux).
//!
//! cpal can't use ALSA's packed 24-bit format `S24_3LE` (24 bits in 3 bytes), so a DAC offering
//! only that and 16-bit would have 24-bit files cut down to 16 bits. Here we talk to the card
//! ourselves: [`configure`] picks the settings, and an [`AlsaStream`] runs a thread that writes
//! one period (a small block, about 20 ms) of audio at a time.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use alsa::pcm::{Access, Format, Frames, HwParams, PCM};
use alsa::{Direction, ValueOr};
use cpal::{I24, Sample};

use crate::error::{Error, Result};
use crate::format::StreamSpec;
use crate::output::{self, DeviceCheck, OutputFormat, PERIOD_MS, SampleFormat, Shared};

/// Environment variable that forces one sample format (see [`configure`]).
const FORMAT_ENV: &str = "AUDIOUS_ALSA_FORMAT";

/// How many periods the card's own buffer holds. More is safer against dropouts but makes
/// pause and seek react later.
const BUFFER_PERIODS: Frames = 4;

/// One sample format we can write: its name in ALSA and how the rest of the player sees it.
#[derive(Debug, Clone, Copy)]
struct FormatChoice {
	/// ALSA's name, as accepted in `AUDIOUS_ALSA_FORMAT`.
	name: &'static str,
	alsa: Format,
	sample: SampleFormat,
	packed: bool,
}

/// The formats we can write, best first.
const CANDIDATES: [FormatChoice; 4] = [
	FormatChoice {
		name: "S32_LE",
		alsa: Format::S32LE,
		sample: SampleFormat::I32,
		packed: false,
	},
	FormatChoice {
		name: "S24_LE",
		alsa: Format::S24LE,
		sample: SampleFormat::I24,
		packed: false,
	},
	FormatChoice {
		name: "S24_3LE",
		alsa: Format::S243LE,
		sample: SampleFormat::I24,
		packed: true,
	},
	FormatChoice {
		name: "S16_LE",
		alsa: Format::S16LE,
		sample: SampleFormat::I16,
		packed: false,
	},
];

fn alsa_err(what: &str, e: alsa::Error) -> Error {
	Error::Device(format!("{what}: {e}"))
}

/// Open the raw ALSA device `pcm_name` (e.g. `hw:CARD=2,DEV=0`) and set it up for `spec`.
///
/// Uses the file's own rate and channel count when the card supports them, and the best sample
/// format the card offers: 32-bit, 24-bit, packed 24-bit, then 16-bit.
///
/// For testing: set the environment variable `AUDIOUS_ALSA_FORMAT` to `S32_LE`, `S24_LE`,
/// `S24_3LE` or `S16_LE` to allow only that format. That makes it possible to try the packed
/// 24-bit path on a DAC that also offers other formats.
pub fn configure(pcm_name: &str, spec: &StreamSpec) -> Result<(PCM, OutputFormat)> {
	let only = format_override(std::env::var(FORMAT_ENV).ok().as_deref());
	configure_with(pcm_name, spec, only)
}

/// [`configure`], with the forced format (if any) passed in instead of read from the environment.
fn configure_with(
	pcm_name: &str,
	spec: &StreamSpec,
	only: Option<FormatChoice>,
) -> Result<(PCM, OutputFormat)> {
	// `false` = blocking: a write waits until the card has room, which paces the writer thread.
	let pcm = PCM::new(pcm_name, Direction::Playback, false)
		.map_err(|e| alsa_err(&format!("can't open {pcm_name}"), e))?;
	let format = apply_settings(&pcm, spec, only)?;
	Ok((pcm, format))
}

/// Work out which format `AUDIOUS_ALSA_FORMAT` asks for. `None` when unset or not recognised.
fn format_override(value: Option<&str>) -> Option<FormatChoice> {
	let value = value?;
	let found = CANDIDATES.iter().copied().find(|c| c.name == value);
	if found.is_none() {
		log::warn!("{FORMAT_ENV}={value} is not a format this player knows; ignoring it");
	}
	found
}

/// Choose and apply rate, channels, sample format and buffering.
///
/// The `HwParams` object borrows the device (it holds a reference to it), so it stays inside this
/// function and is gone before the device moves to the writer thread.
fn apply_settings(
	pcm: &PCM,
	spec: &StreamSpec,
	only: Option<FormatChoice>,
) -> Result<OutputFormat> {
	let hwp = HwParams::any(pcm).map_err(|e| alsa_err("can't query the sound card", e))?;
	hwp.set_access(Access::RWInterleaved)
		.map_err(|e| alsa_err("can't set interleaved access", e))?;

	let choice = choose_sample_format(only, |f| hwp.test_format(f).is_ok())?;
	hwp.set_format(choice.alsa)
		.map_err(|e| alsa_err("can't set the sample format", e))?;

	let max_channels = hwp
		.get_channels_max()
		.map_err(|e| alsa_err("can't read the channel range", e))?;
	let channels = choose_channels(spec.channels as u32, max_channels, |c| {
		hwp.test_channels(c).is_ok()
	});
	hwp.set_channels(channels)
		.map_err(|e| alsa_err("can't set the channel count", e))?;

	let max_rate = hwp
		.get_rate_max()
		.map_err(|e| alsa_err("can't read the rate range", e))?;
	let rate = choose_rate(spec.sample_rate, max_rate, |r| hwp.test_rate(r).is_ok());
	hwp.set_rate(rate, ValueOr::Nearest)
		.map_err(|e| alsa_err("can't set the sample rate", e))?;

	let period = hwp
		.set_period_size_near((rate * PERIOD_MS / 1000) as Frames, ValueOr::Nearest)
		.map_err(|e| alsa_err("can't set the period size", e))?;
	hwp.set_buffer_size_near(period * BUFFER_PERIODS)
		.map_err(|e| alsa_err("can't set the buffer size", e))?;
	pcm.hw_params(&hwp)
		.map_err(|e| alsa_err("the sound card rejected the settings", e))?;

	// Read back what the card really got: ALSA is allowed to pick nearby values.
	let current = pcm
		.hw_params_current()
		.map_err(|e| alsa_err("can't read back the settings", e))?;
	let actual_rate = current
		.get_rate()
		.map_err(|e| alsa_err("can't read back the rate", e))?;
	if actual_rate != rate {
		return Err(Error::Device(format!(
			"asked the sound card for {rate} Hz but it chose {actual_rate} Hz"
		)));
	}
	let period = current
		.get_period_size()
		.map_err(|e| alsa_err("can't read back the period size", e))?;
	let period_frames = u32::try_from(period)
		.ok()
		.filter(|&frames| frames > 0)
		.ok_or_else(|| Error::Device(format!("the sound card reported a period of {period}")))?;
	start_after_two_periods(pcm, period)?;

	Ok(OutputFormat {
		sample_rate: rate,
		channels: channels as u16,
		sample_format: choice.sample,
		period_frames: Some(period_frames),
		check: DeviceCheck::Unverified,
		packed: choice.packed,
	})
}

/// Have the card start playing once two periods are queued rather than at the first sample,
/// so it doesn't run dry straight away.
fn start_after_two_periods(pcm: &PCM, period: Frames) -> Result<()> {
	let swp = pcm
		.sw_params_current()
		.map_err(|e| alsa_err("can't read the software settings", e))?;
	swp.set_start_threshold(period * 2)
		.map_err(|e| alsa_err("can't set the start threshold", e))?;
	pcm.sw_params(&swp)
		.map_err(|e| alsa_err("can't apply the software settings", e))
}

/// The best format the card supports, or `only` if one was forced.
fn choose_sample_format(
	only: Option<FormatChoice>,
	supports: impl Fn(Format) -> bool,
) -> Result<FormatChoice> {
	if let Some(choice) = only {
		if supports(choice.alsa) {
			return Ok(choice);
		}
		return Err(Error::Device(format!(
			"{FORMAT_ENV}={} but the sound card doesn't support that format",
			choice.name
		)));
	}
	CANDIDATES
		.iter()
		.copied()
		.find(|c| supports(c.alsa))
		.ok_or_else(|| {
			Error::Device(
				"the sound card supports none of S32_LE, S24_LE, S24_3LE or S16_LE".into(),
			)
		})
}

/// The usual sample rates, highest first. Each belongs to the 44.1 kHz family (CD and its
/// multiples) or the 48 kHz family (video, DAT and their multiples).
const STANDARD_RATES: [u32; 12] = [
	768_000, 705_600, 384_000, 352_800, 192_000, 176_400, 96_000, 88_200, 48_000, 44_100, 32_000,
	22_050,
];

/// True if `a` and `b` belong to the same family: one is a whole multiple of the other (e.g.
/// 88.2 kHz and 44.1 kHz). Converting within a family is a simpler, cleaner ratio.
fn same_family(a: u32, b: u32) -> bool {
	a > 0 && b > 0 && (a.is_multiple_of(b) || b.is_multiple_of(a))
}

/// The rate to open the card at for a file at `want` Hz. When the card can't run at `want`
/// the engine resamples, so the choice keeps as much of the file as it can:
///
/// 1. `want` itself;
/// 2. the highest supported rate of the same family at or below `want` (a 176.4 kHz file on a
///    card that tops out at 96 kHz gets 88.2 kHz, half the rate);
/// 3. the nearest supported rate of the same family above it;
/// 4. the highest supported standard rate at or below `want`;
/// 5. the card's highest rate.
fn choose_rate(want: u32, max: u32, supports: impl Fn(u32) -> bool) -> u32 {
	if supports(want) {
		return want;
	}
	let supported: Vec<u32> = STANDARD_RATES
		.into_iter()
		.filter(|&rate| supports(rate))
		.collect();
	let family_below = supported
		.iter()
		.find(|&&rate| rate <= want && same_family(rate, want));
	let family_above = supported
		.iter()
		.rev()
		.find(|&&rate| rate > want && same_family(rate, want));
	let any_below = supported.iter().find(|&&rate| rate <= want);
	family_below
		.or(family_above)
		.or(any_below)
		.copied()
		.unwrap_or(max)
}

/// The wanted channel count if supported; otherwise the next larger supported count; otherwise
/// the card's maximum.
fn choose_channels(want: u32, max: u32, supports: impl Fn(u32) -> bool) -> u32 {
	if supports(want) {
		return want;
	}
	((want + 1)..=max.min(64))
		.find(|&count| supports(count))
		.unwrap_or(max)
}

/// Write 16-bit samples as little-endian bytes into `out`, replacing its contents.
pub fn encode_i16(samples: &[i16], out: &mut Vec<u8>) {
	out.clear();
	for sample in samples {
		out.extend_from_slice(&sample.to_le_bytes());
	}
}

/// Write 32-bit samples as little-endian bytes into `out`, replacing its contents.
pub fn encode_i32(samples: &[i32], out: &mut Vec<u8>) {
	out.clear();
	for sample in samples {
		out.extend_from_slice(&sample.to_le_bytes());
	}
}

/// Write 24-bit samples as little-endian bytes into `out`, replacing its contents.
///
/// `packed` gives 3 bytes per sample (`S24_3LE`); otherwise 4 bytes, sign-extended (`S24_LE`).
pub fn encode_i24(samples: &[I24], packed: bool, out: &mut Vec<u8>) {
	out.clear();
	for sample in samples {
		let bytes = sample.inner().to_le_bytes();
		if packed {
			// The lowest three bytes hold the whole 24-bit value.
			out.extend_from_slice(&bytes[..3]);
		} else {
			out.extend_from_slice(&bytes);
		}
	}
}

/// One period of samples in the device's type, reused for every write.
enum Scratch {
	I16(Vec<i16>),
	I24(Vec<I24>),
	I32(Vec<i32>),
}

impl Scratch {
	fn new(format: SampleFormat, samples: usize) -> Option<Self> {
		match format {
			SampleFormat::I16 => Some(Scratch::I16(vec![0; samples])),
			SampleFormat::I24 => Some(Scratch::I24(vec![I24::EQUILIBRIUM; samples])),
			SampleFormat::I32 => Some(Scratch::I32(vec![0; samples])),
			_ => None,
		}
	}

	/// Fetch one period from the ring buffer and turn it into the bytes the card expects.
	fn fill(
		&mut self,
		parts: &mut Parts,
		state: &mut output::PeriodState,
		format: &OutputFormat,
		bytes: &mut Vec<u8>,
	) {
		let channels = format.channels as usize;
		let (consumer, shared) = (&mut parts.consumer, &parts.shared);
		match self {
			Scratch::I16(data) => {
				output::fill_period(consumer, shared, state, data, channels);
				encode_i16(data, bytes);
			}
			Scratch::I24(data) => {
				output::fill_period(consumer, shared, state, data, channels);
				encode_i24(data, format.packed, bytes);
			}
			Scratch::I32(data) => {
				output::fill_period(consumer, shared, state, data, channels);
				encode_i32(data, bytes);
			}
		}
	}
}

/// What the writer thread needs; handed over when playback starts.
struct Parts {
	pcm: PCM,
	consumer: rtrb::Consumer<f32>,
	shared: Arc<Shared>,
}

/// A playback thread writing to an ALSA device. Created stopped; dropping it stops the sound
/// and closes the device.
pub struct AlsaStream {
	format: OutputFormat,
	/// Present until [`AlsaStream::start`] moves it into the thread.
	parts: Option<Parts>,
	/// Set to ask the thread to finish. An `Arc<AtomicBool>` is a flag that two threads can
	/// share safely without a lock.
	stop: Arc<AtomicBool>,
	/// Set to ask the thread to let the card play everything it holds; the thread clears it
	/// once that is done (see [`AlsaStream::play_out`]).
	play_out_requested: Arc<AtomicBool>,
	thread: Option<JoinHandle<()>>,
}

impl AlsaStream {
	/// Keep everything ready; nothing plays until [`AlsaStream::start`].
	pub fn new(
		pcm: PCM,
		format: OutputFormat,
		consumer: rtrb::Consumer<f32>,
		shared: Arc<Shared>,
	) -> Self {
		Self {
			format,
			parts: Some(Parts {
				pcm,
				consumer,
				shared,
			}),
			stop: Arc::new(AtomicBool::new(false)),
			play_out_requested: Arc::new(AtomicBool::new(false)),
			thread: None,
		}
	}

	/// Start the writer thread (no-op if already running).
	pub fn start(&mut self) -> Result<()> {
		let Some(parts) = self.parts.take() else {
			return Ok(());
		};
		// The thread gets its own handle to each flag (`clone` on an `Arc` copies the handle,
		// not the flag), so both sides see the same two flags.
		let (format, stop) = (self.format, self.stop.clone());
		let play_out = self.play_out_requested.clone();
		let thread = std::thread::Builder::new()
			.name("audious-alsa".into())
			.spawn(move || write_loop(parts, format, &stop, &play_out))
			.map_err(|e| Error::Device(format!("failed to spawn ALSA thread: {e}")))?;
		self.thread = Some(thread);
		Ok(())
	}

	/// Whether the writer thread gave up because the card stopped working (unplugged, say).
	/// It only ends by itself after an error.
	pub fn has_failed(&self) -> bool {
		self.thread.as_ref().is_some_and(JoinHandle::is_finished)
	}

	/// Wait until the card has played everything written to it so far.
	///
	/// The card always holds a few periods it hasn't played yet. Dropping this stream throws
	/// them away, which is right after a skip or a stop, but would cut off the end of a track
	/// that played through to its last sample. So the engine calls this first when the audio
	/// ran out by itself. The stream keeps working afterwards. Does nothing if it was never
	/// started.
	pub fn play_out(&self) {
		let Some(thread) = self.thread.as_ref() else {
			return;
		};
		self.play_out_requested.store(true, Ordering::Release);
		let deadline = Instant::now() + PLAY_OUT_TIMEOUT;
		// `is_finished`: a thread that gave up after a device error will never answer.
		while self.play_out_requested.load(Ordering::Acquire) && !thread.is_finished() {
			if Instant::now() >= deadline {
				log::warn!(
					"ALSA output: the card didn't finish playing within {} ms; carrying on anyway",
					PLAY_OUT_TIMEOUT.as_millis()
				);
				// Withdraw the request, so it isn't carried out later in the middle of a track.
				self.play_out_requested.store(false, Ordering::Release);
				return;
			}
			std::thread::sleep(Duration::from_millis(1));
		}
	}
}

/// How long [`AlsaStream::play_out`] waits for the card. It normally takes about as long as
/// the card's buffer ([`BUFFER_PERIODS`] periods, under a tenth of a second).
const PLAY_OUT_TIMEOUT: Duration = Duration::from_secs(2);

impl Drop for AlsaStream {
	fn drop(&mut self) {
		self.stop.store(true, Ordering::Relaxed);
		if let Some(thread) = self.thread.take() {
			let _ = thread.join();
		}
	}
}

/// Body of the writer thread: one period at a time until asked to stop.
fn write_loop(mut parts: Parts, format: OutputFormat, stop: &AtomicBool, play_out: &AtomicBool) {
	crate::priority::raise_current_thread("audious-alsa");
	let channels = format.channels as usize;
	let period = format
		.period_frames
		.unwrap_or(format.sample_rate * PERIOD_MS / 1000)
		.max(1) as usize;
	let Some(mut scratch) = Scratch::new(format.sample_format, period * channels) else {
		log::error!(
			"ALSA output: unsupported sample format {}",
			format.sample_format
		);
		return;
	};
	let mut bytes = Vec::new();
	let mut state = output::PeriodState::new(format.sample_rate, &parts.shared);

	while !stop.load(Ordering::Relaxed) {
		if play_out.load(Ordering::Acquire) {
			play_out_buffered(&parts.pcm);
			play_out.store(false, Ordering::Release);
		}
		scratch.fill(&mut parts, &mut state, &format, &mut bytes);
		let frame_bytes = bytes.len() / period;
		let started = Instant::now();
		let (pcm, io) = (&parts.pcm, parts.pcm.io_bytes());
		let written = write_all(
			&bytes,
			frame_bytes,
			|rest| io.writei(rest),
			|e| {
				// Usually an underrun: the card ran dry. `try_recover` gets it going again.
				log::warn!("ALSA output: recovering after: {e}");
				pcm.try_recover(e, true)
			},
		);
		log_slow_write(started.elapsed());
		match written {
			Ok(restarts) => {
				// How much the card still has to play before the next period, for the visualizers.
				if let Ok(queued) = pcm.delay() {
					let seconds = queued.max(0) as f64 / f64::from(format.sample_rate.max(1));
					parts
						.shared
						.scope
						.set_delay(Duration::from_secs_f64(seconds), format.sample_rate);
				}
				parts
					.shared
					.underruns
					.fetch_add(restarts, Ordering::Relaxed);
			}
			Err(e) => {
				log::error!("ALSA output stopped: {e}");
				break;
			}
		}
	}
	// Stop the sound right away instead of playing out what's still buffered. (When the audio
	// ran out by itself, `AlsaStream::play_out` has already let the card finish.)
	let _ = parts.pcm.drop();
}

/// Let the card play everything it holds (`drain` waits until it has), then get it ready to
/// take audio again.
fn play_out_buffered(pcm: &PCM) {
	if let Err(e) = pcm.drain() {
		log::warn!("ALSA output: couldn't play out the card's buffer: {e}");
	}

	// Draining leaves the card stopped; `prepare` makes it accept writes again.
	if let Err(e) = pcm.prepare() {
		log::warn!("ALSA output: couldn't restart the card after playing out: {e}");
	}
}

/// A write to the card taking longer than this is logged. Each write normally waits at most
/// about one period ([`PERIOD_MS`]) for the card to make room.
const SLOW_WRITE: Duration = Duration::from_millis(100);

/// Diagnostic: log a write that blocked long enough to be heard as a gap. While a write is
/// blocked the thread can't answer the engine's flush requests either.
fn log_slow_write(waited: Duration) {
	if waited > SLOW_WRITE {
		log::warn!(
			"ALSA output: the card took {} ms to accept one period",
			waited.as_millis()
		);
	}
}

/// After the card has been restarted this many times during one period, the rest of that
/// period is given up on, so a card that keeps failing can't trap the thread in a loop.
const MAX_RESTARTS: u64 = 3;

/// Write every byte of one period. Returns how many times the card had to be restarted.
///
/// `write` hands bytes to the card and returns how many frames it took; one call may accept
/// only part of them. When it fails (usually an underrun), `recover` restarts the card and the
/// rest of the period is written after all: the listener hears a gap, but no audio is left
/// out. An error `recover` can't fix is returned.
///
/// The two steps are passed in as closures (small functions made on the spot) so the tests can
/// stand in for the sound card. `E` is whatever error type they use.
fn write_all<E>(
	bytes: &[u8],
	frame_bytes: usize,
	mut write: impl FnMut(&[u8]) -> Result<usize, E>,
	mut recover: impl FnMut(E) -> Result<(), E>,
) -> Result<u64, E> {
	let mut rest = bytes;
	let mut restarts = 0;
	while !rest.is_empty() {
		match write(rest) {
			Ok(0) => break,
			Ok(frames) => rest = &rest[(frames * frame_bytes).min(rest.len())..],
			Err(e) => {
				recover(e)?;
				restarts += 1;
				if restarts == MAX_RESTARTS {
					break;
				}
			}
		}
	}
	Ok(restarts)
}

#[cfg(test)]
mod tests {
	use std::time::{Duration, Instant};

	use super::*;

	fn i24(value: i32) -> I24 {
		I24::new(value).expect("value fits in 24 bits")
	}

	#[test]
	fn encodes_24_bit_packed_and_unpacked() {
		let samples = [i24(8_388_607), i24(-8_388_608), i24(-1)];
		let mut bytes = vec![0xAA]; // old contents must be replaced
		encode_i24(&samples, true, &mut bytes);
		assert_eq!(
			bytes,
			[0xFF, 0xFF, 0x7F, 0x00, 0x00, 0x80, 0xFF, 0xFF, 0xFF]
		);
		encode_i24(&samples, false, &mut bytes);
		assert_eq!(
			bytes,
			[
				0xFF, 0xFF, 0x7F, 0x00, 0x00, 0x00, 0x80, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF
			]
		);
	}

	#[test]
	fn encodes_16_and_32_bit() {
		let mut bytes = Vec::new();
		encode_i16(&[258, -2, i16::MIN], &mut bytes);
		assert_eq!(bytes, [0x02, 0x01, 0xFE, 0xFF, 0x00, 0x80]);
		encode_i32(&[0x0102_0304, -1, i32::MIN], &mut bytes);
		assert_eq!(
			bytes,
			[
				0x04, 0x03, 0x02, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x80
			]
		);
	}

	#[test]
	fn format_override_accepts_only_known_names() {
		let name = |value| format_override(value).map(|c| c.name);
		assert_eq!(name(None), None);
		assert_eq!(name(Some("S24_3LE")), Some("S24_3LE"));
		assert_eq!(name(Some("S16_LE")), Some("S16_LE"));
		assert_eq!(name(Some("FLOAT_LE")), None);
		assert_eq!(name(Some("")), None);
		let packed = format_override(Some("S24_3LE")).expect("known format");
		assert!(packed.packed);
		assert_eq!(packed.sample, SampleFormat::I24);
	}

	#[test]
	fn picks_the_best_supported_sample_format() {
		let pick = |only, supported: &[Format]| {
			choose_sample_format(only, |f| supported.contains(&f)).map(|c| c.name)
		};
		let all = [Format::S32LE, Format::S24LE, Format::S243LE, Format::S16LE];
		assert_eq!(pick(None, &all).ok(), Some("S32_LE"));
		// The kind of DAC this module exists for: packed 24-bit and 16-bit only.
		let dac = [Format::S243LE, Format::S16LE];
		assert_eq!(pick(None, &dac).ok(), Some("S24_3LE"));
		assert!(pick(None, &[]).is_err());
		assert_eq!(
			pick(format_override(Some("S16_LE")), &all).ok(),
			Some("S16_LE")
		);
		assert!(pick(format_override(Some("S32_LE")), &dac).is_err());
	}

	#[test]
	fn picks_rate_and_channels() {
		let rates = [44_100, 48_000, 96_000];
		let rate = |want| choose_rate(want, 96_000, |r| rates.contains(&r));
		assert_eq!(rate(96_000), 96_000);
		// Half the rate, rather than the 48 kHz this used to fall back to.
		assert_eq!(rate(192_000), 96_000);
		assert_eq!(choose_rate(192_000, 32_000, |r| r == 32_000), 32_000);
		assert_eq!(choose_rate(88_200, 44_100, |r| r == 44_100), 44_100);

		// A card with only the two base rates: stay in the file's family.
		let base = [44_100, 48_000];
		let base_rate = |want| choose_rate(want, 48_000, |r| base.contains(&r));
		assert_eq!(base_rate(88_200), 44_100);
		assert_eq!(base_rate(176_400), 44_100);
		assert_eq!(base_rate(96_000), 48_000);

		// A card that tops out at 192 kHz keeps as much of a higher-rate file as it can.
		let hires = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];
		let hires_rate = |want| choose_rate(want, 192_000, |r| hires.contains(&r));
		assert_eq!(hires_rate(384_000), 192_000);
		assert_eq!(hires_rate(352_800), 176_400);
		assert_eq!(hires_rate(705_600), 176_400);

		// No rate of the file's family below it: the nearest one above.
		assert_eq!(
			choose_rate(22_050, 88_200, |r| r == 44_100 || r == 88_200),
			44_100
		);
		// No family match at all: the highest standard rate below the file's.
		assert_eq!(choose_rate(96_000, 44_100, |r| r == 44_100), 44_100);

		assert_eq!(choose_channels(2, 8, |c| c == 2 || c == 8), 2);
		assert_eq!(choose_channels(1, 8, |c| c == 2 || c == 8), 2);
		assert_eq!(choose_channels(6, 8, |c| c == 2 || c == 8), 8);
		assert_eq!(choose_channels(6, 2, |c| c == 2), 2);
	}

	/// The whole output, minus a sound card: ALSA's built-in `null` device accepts any settings
	/// and throws the audio away. Opens it for packed 24-bit, plays a little, and shuts down.
	#[test]
	fn plays_packed_24_bit_into_the_null_device() {
		let spec = StreamSpec {
			sample_rate: 96_000,
			channels: 2,
			bits_per_sample: Some(24),
		};
		let only = format_override(Some("S24_3LE"));
		let (pcm, format) = match configure_with("null", &spec, only) {
			Ok(opened) => opened,
			Err(e) => {
				eprintln!("skipping: ALSA's null device isn't available ({e})");
				return;
			}
		};
		assert_eq!((format.sample_rate, format.channels), (96_000, 2));
		assert_eq!(format.sample_format, SampleFormat::I24);
		assert!(format.packed);
		assert!(format.period_frames.is_some_and(|frames| frames > 0));

		let frames = 9_600u64;
		let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(frames as usize * 2);
		for i in 0..frames * 2 {
			producer.push(i as f32 / 65_536.0).expect("room");
		}
		let shared = Arc::new(Shared::new(1.0));
		let mut stream = AlsaStream::new(pcm, format, consumer, shared.clone());
		stream.start().expect("start");
		stream.start().expect("starting twice is harmless");

		let deadline = Instant::now() + Duration::from_secs(5);
		while shared.frames_played.load(Ordering::Relaxed) < frames {
			assert!(
				Instant::now() < deadline,
				"the writer thread made no progress"
			);
			std::thread::sleep(Duration::from_millis(1));
		}
		assert_eq!(shared.frames_played.load(Ordering::Relaxed), frames);
		// Dropping must stop the thread rather than hang.
		drop(stream);
	}

	/// Wait until the writer thread has taken `frames` frames from the ring buffer.
	fn wait_until_played(shared: &Shared, frames: u64) {
		let deadline = Instant::now() + Duration::from_secs(5);
		while shared.frames_played.load(Ordering::Relaxed) < frames {
			assert!(
				Instant::now() < deadline,
				"the writer thread made no progress"
			);
			std::thread::sleep(Duration::from_millis(1));
		}
	}

	/// At the end of the queue the engine lets the card play what it still holds before closing
	/// it. That must return (the `null` device has nothing to wait for) and leave the stream
	/// able to play more.
	#[test]
	fn playing_out_returns_and_the_stream_keeps_working() {
		let spec = StreamSpec {
			sample_rate: 44_100,
			channels: 2,
			bits_per_sample: Some(16),
		};
		let Ok((pcm, format)) = configure_with("null", &spec, None) else {
			eprintln!("skipping: ALSA's null device isn't available");
			return;
		};
		let frames = 4_410u64;
		let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(frames as usize * 2);
		let shared = Arc::new(Shared::new(1.0));
		let mut stream = AlsaStream::new(pcm, format, consumer, shared.clone());

		// Before the stream is started there is nothing to wait for.
		stream.play_out();

		for _ in 0..frames * 2 {
			producer.push(0.25).expect("room");
		}
		stream.start().expect("start");
		wait_until_played(&shared, frames);

		let asked = Instant::now();
		stream.play_out();
		assert!(
			asked.elapsed() < PLAY_OUT_TIMEOUT,
			"the writer thread never confirmed"
		);
		assert!(!stream.play_out_requested.load(Ordering::Acquire));

		// The same stream plays what comes next.
		for _ in 0..frames * 2 {
			producer.push(0.25).expect("room");
		}
		wait_until_played(&shared, frames * 2);
	}

	/// A sound card for [`write_all`] to write to: it takes at most two frames at a time, and
	/// fails on the calls numbered in `failing` (counting from 0).
	struct FakeCard {
		calls: usize,
		failing: Vec<usize>,
		received: Vec<u8>,
	}

	impl FakeCard {
		fn new(failing: &[usize]) -> Self {
			Self {
				calls: 0,
				failing: failing.to_vec(),
				received: Vec::new(),
			}
		}

		/// Take up to two frames of `frame_bytes` bytes each. Returns the number of frames.
		fn write(
			&mut self,
			bytes: &[u8],
			frame_bytes: usize,
		) -> std::result::Result<usize, &'static str> {
			let call = self.calls;
			self.calls += 1;
			if self.failing.contains(&call) {
				return Err("underrun");
			}
			let frames = (bytes.len() / frame_bytes).min(2);
			self.received
				.extend_from_slice(&bytes[..frames * frame_bytes]);
			Ok(frames)
		}
	}

	/// One period of five 4-byte frames, every byte different.
	fn period_bytes() -> Vec<u8> {
		(0..20).collect()
	}

	#[test]
	fn a_period_is_written_whole_even_in_several_parts() {
		let mut card = FakeCard::new(&[]);
		let restarts = write_all(&period_bytes(), 4, |rest| card.write(rest, 4), Err);
		assert_eq!(restarts, Ok(0));
		assert_eq!(card.received, period_bytes());
	}

	/// The card runs dry part-way through a period. After it is restarted the rest of the period
	/// must still be written: it used to be thrown away, leaving a hole in the music.
	#[test]
	fn after_an_underrun_the_rest_of_the_period_is_still_written() {
		let mut card = FakeCard::new(&[1]);
		let mut recovered = 0;
		let restarts = write_all(
			&period_bytes(),
			4,
			|rest| card.write(rest, 4),
			|_| {
				recovered += 1;
				Ok(())
			},
		);
		assert_eq!(restarts, Ok(1));
		assert_eq!(recovered, 1);
		assert_eq!(card.received, period_bytes(), "every byte once, in order");
	}

	#[test]
	fn an_error_the_card_cannot_recover_from_is_returned() {
		let mut card = FakeCard::new(&[1]);
		let result = write_all(
			&period_bytes(),
			4,
			|rest| card.write(rest, 4),
			|_| Err("unplugged"),
		);
		assert_eq!(result, Err("unplugged"));
	}

	/// A card that fails again after every restart must not trap the writer thread.
	#[test]
	fn a_card_that_keeps_failing_is_given_up_on() {
		let mut card = FakeCard::new(&[0, 1, 2, 3, 4, 5, 6, 7]);
		let restarts = write_all(&period_bytes(), 4, |rest| card.write(rest, 4), |_| Ok(()));
		assert_eq!(restarts, Ok(MAX_RESTARTS));
		assert!(card.received.is_empty());
	}

	/// A stream that was never started must still close cleanly.
	#[test]
	fn unstarted_stream_drops_cleanly() {
		let spec = StreamSpec {
			sample_rate: 44_100,
			channels: 2,
			bits_per_sample: Some(16),
		};
		let Ok((pcm, format)) = configure_with("null", &spec, None) else {
			eprintln!("skipping: ALSA's null device isn't available");
			return;
		};
		let (_producer, consumer) = rtrb::RingBuffer::<f32>::new(64);
		drop(AlsaStream::new(
			pcm,
			format,
			consumer,
			Arc::new(Shared::new(1.0)),
		));
	}
}
