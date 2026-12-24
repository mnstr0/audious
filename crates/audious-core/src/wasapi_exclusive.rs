//! Exclusive access to a sound card on Windows, through WASAPI (Windows' audio interface).
//!
//! The Windows counterpart of `exclusive.rs` and `alsa_out.rs`. Opening a card in WASAPI's
//! exclusive mode bypasses Windows' mixer: no other program can play on it, and it runs at each
//! file's own sample rate. cpal only offers the shared mode, so we talk to WASAPI ourselves.
//!
//! The card tells us when it wants more audio, by setting an *event* (a flag that a thread can
//! sleep on). Each time, we hand it one period: a small block of about 20 ms. The card plays one
//! period while we fill the next.
//!
//! Everything happens on one thread, made by [`WasapiStream::open`], since WASAPI's objects
//! shouldn't move between threads. WASAPI is a C-style interface, so calls into it are `unsafe`:
//! Rust can't check the pointers and handles we give it. Each block says why it is used correctly.
//!
//! The volume is applied to the samples here: a card's own volume control isn't used yet.

use std::cell::Cell;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait};
use windows::Win32::Foundation::{HANDLE, S_OK, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
	AUDCLNT_E_BUFFER_SIZE_ERROR, AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_IN_USE,
	AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED, AUDCLNT_E_INVALID_DEVICE_PERIOD,
	AUDCLNT_E_UNSUPPORTED_FORMAT, AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
	IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
	WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::System::Com::{
	CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Threading::{
	AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
	WaitForSingleObject,
};
use windows::core::{HRESULT, HSTRING, Owned, w};

use crate::device_samples::{Scratch, choose_channels, choose_rate};
use crate::error::{Error, Result};
use crate::format::StreamSpec;
use crate::output::{DeviceCheck, OutputFormat, PERIOD_MS, PeriodState, SampleFormat, Shared};

/// The start of cpal's id for a Windows device; the rest is Windows' own id for it.
const CPAL_PREFIX: &str = "wasapi:";

/// WASAPI counts time in steps of 100 nanoseconds: this many to a second.
const TICKS_PER_SECOND: i64 = 10_000_000;

/// How long to wait for the card to ask for audio before deciding it has stopped working. It
/// normally asks every [`PERIOD_MS`].
const CARD_TIMEOUT_MS: u32 = 2_000;

/// How long [`WasapiStream::play_out`] waits for the card at most.
const PLAY_OUT_TIMEOUT: Duration = Duration::from_secs(2);

/// Most channels to look for when a card doesn't take the file's own number.
const MAX_CHANNELS: u32 = 8;

// ----- Finding cards -----

/// A Windows output device that exclusive mode can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
	/// Windows' id for the device. Stays the same from one session to the next, so it is what
	/// the settings remember.
	pub id: String,
	/// The device's name, e.g. `Speakers (Schiit Unison USB)`.
	pub name: String,
}

impl Card {
	/// The id cpal knows the device by (see [`crate::output::find_device`]).
	pub fn device_id(&self) -> String {
		format!("{CPAL_PREFIX}{}", self.id)
	}

	/// This same device, after it was unplugged and plugged back in. Never settles for another
	/// one, unlike [`resolve_card`].
	pub fn find_again(&self) -> Result<Self> {
		cards()?
			.into_iter()
			.find(|c| c.id == self.id)
			.ok_or_else(|| Error::Device(format!("{} isn't connected", self.name)))
	}

	/// The name of the card's own volume control that the slider moves in exclusive mode. Always
	/// `None`: on Windows the volume is turned down in software.
	pub fn volume_control(&self) -> Option<String> {
		None
	}
}

impl fmt::Display for Card {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.name)
	}
}

/// All output devices, as cpal lists them.
pub fn cards() -> Result<Vec<Card>> {
	let devices = cpal::default_host()
		.output_devices()
		.map_err(|e| Error::Device(e.to_string()))?;
	Ok(devices
		.filter_map(|d| {
			let id = d.id().ok()?.to_string();
			let id = id.strip_prefix(CPAL_PREFIX)?.to_string();
			let name = d
				.description()
				.map(|desc| desc.to_string())
				.unwrap_or_else(|_| id.clone());
			Some(Card { id, name })
		})
		.collect())
}

/// Find a card by its id, or a case-insensitive part of its name (`schiit`).
pub fn resolve_card(selector: &str) -> Result<Card> {
	let cards = cards()?;
	find_card(&cards, selector).cloned().ok_or_else(|| {
		let list: Vec<String> = cards.iter().map(|c| format!("  {}", c.name)).collect();
		Error::Device(format!(
			"no sound device matching '{}'. Available devices:\n{}",
			selector.trim(),
			list.join("\n")
		))
	})
}

/// The card `selector` means (see [`resolve_card`]), out of `cards`.
fn find_card<'a>(cards: &'a [Card], selector: &str) -> Option<&'a Card> {
	let selector = selector.trim();
	let lower = selector.to_lowercase();
	cards.iter().find(|c| c.id == selector).or_else(|| {
		cards
			.iter()
			.find(|c| c.name.to_lowercase().contains(&lower))
	})
}

// ----- Choosing a format -----

/// One sample layout we can write.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Layout {
	sample: SampleFormat,
	/// Bits each sample takes up, and how many of them carry sound.
	container_bits: u16,
	valid_bits: u16,
}

/// The layouts we can write, best first: 32-bit, 24-bit in 4 bytes, 24-bit in 3, 16-bit.
const LAYOUTS: [Layout; 4] = [
	Layout {
		sample: SampleFormat::I32,
		container_bits: 32,
		valid_bits: 32,
	},
	Layout {
		sample: SampleFormat::I24,
		container_bits: 32,
		valid_bits: 24,
	},
	Layout {
		sample: SampleFormat::I24,
		container_bits: 24,
		valid_bits: 24,
	},
	Layout {
		sample: SampleFormat::I16,
		container_bits: 16,
		valid_bits: 16,
	},
];

/// The rate, channel count and layout to open a card with.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Choice {
	rate: u32,
	channels: u16,
	layout: Layout,
}

impl Choice {
	/// Bytes of one frame: one sample for every channel.
	fn frame_bytes(&self) -> u16 {
		self.channels * (self.layout.container_bits / 8)
	}

	/// Windows' description of this format.
	fn to_wave_format(self) -> WAVEFORMATEXTENSIBLE {
		WAVEFORMATEXTENSIBLE {
			Format: WAVEFORMATEX {
				wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
				nChannels: self.channels,
				nSamplesPerSec: self.rate,
				nAvgBytesPerSec: self.rate * u32::from(self.frame_bytes()),
				nBlockAlign: self.frame_bytes(),
				wBitsPerSample: self.layout.container_bits,
				// The size of everything after this first part.
				cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
			},
			Samples: WAVEFORMATEXTENSIBLE_0 {
				wValidBitsPerSample: self.layout.valid_bits,
			},
			dwChannelMask: channel_mask(self.channels),
			SubFormat: KSDATAFORMAT_SUBTYPE_PCM,
		}
	}
}

/// Which speakers the channels are for, as Windows' bit pattern. 0 leaves it to the driver.
fn channel_mask(channels: u16) -> u32 {
	match channels {
		1 => 0x4,   // front centre
		2 => 0x3,   // front left and right
		4 => 0x33,  // front and back pairs
		6 => 0x3F,  // 5.1
		8 => 0x63F, // 7.1
		_ => 0,
	}
}

/// The best way to play `spec` on a card that `supports` some choices: the file's own rate and
/// channel count if possible, then the layout with the most bits. `None` if nothing works.
fn choose(spec: &StreamSpec, supports: impl Fn(Choice) -> bool) -> Option<Choice> {
	let best_layout = |rate, channels: u32| {
		LAYOUTS
			.into_iter()
			.map(|layout| Choice {
				rate,
				channels: channels as u16,
				layout,
			})
			.find(|&choice| supports(choice))
	};
	let best_at = |rate| {
		// Stereo stands in when neither the file's channel count nor a larger one works.
		let channels = choose_channels(u32::from(spec.channels), MAX_CHANNELS, |c| {
			best_layout(rate, c).is_some()
		});
		best_layout(rate, channels).or_else(|| best_layout(rate, 2))
	};
	let rate = choose_rate(spec.sample_rate, spec.sample_rate, |r| best_at(r).is_some());
	best_at(rate)
}

// ----- The stream -----

/// Where the thread gets its audio from.
struct Source {
	consumer: rtrb::Consumer<f32>,
	shared: Arc<Shared>,
}

/// What the player and the thread tell each other while playing. `Atomic` values can be read
/// and changed by two threads at once without a lock.
#[derive(Default)]
struct Signals {
	/// Set to ask the thread to finish.
	stop: AtomicBool,
	/// How many periods have been handed to the card.
	periods: AtomicU64,
}

/// A thread playing to a card opened exclusively. Dropping it stops the sound and hands the card
/// back to Windows.
pub struct WasapiStream {
	format: OutputFormat,
	/// Set by [`WasapiStream::feed_from`], until [`WasapiStream::start`] sends it to the thread.
	source: Option<Source>,
	/// Starts the thread's playing. Dropped unused, it tells the thread to give up waiting.
	start: Option<Sender<Source>>,
	signals: Arc<Signals>,
	thread: Option<JoinHandle<()>>,
}

impl WasapiStream {
	/// Take `card` for ourselves and set it up for `spec`. Nothing plays until
	/// [`WasapiStream::start`].
	pub fn open(card: &Card, spec: &StreamSpec) -> Result<Self> {
		let (opened_tx, opened) = channel();
		let (start, start_rx) = channel();
		let signals = Arc::new(Signals::default());
		// The thread needs its own copies: it may outlive what `card` and `spec` point to.
		let (card, spec, thread_signals) = (card.clone(), *spec, signals.clone());
		let thread = std::thread::Builder::new()
			.name("audious-wasapi".into())
			.spawn(move || run(&card, &spec, &opened_tx, &start_rx, &thread_signals))
			.map_err(|e| Error::Device(format!("failed to spawn the audio thread: {e}")))?;
		// Wait for the thread to say how opening went.
		let format = opened
			.recv()
			.map_err(|_| Error::Device("the audio thread ended unexpectedly".into()))??;
		Ok(Self {
			format,
			source: None,
			start: Some(start),
			signals,
			thread: Some(thread),
		})
	}

	/// The format the card was opened with.
	pub fn format(&self) -> OutputFormat {
		self.format
	}

	/// Set where the audio comes from. Call it before [`WasapiStream::start`].
	pub(crate) fn feed_from(&mut self, consumer: rtrb::Consumer<f32>, shared: Arc<Shared>) {
		self.source = Some(Source { consumer, shared });
	}

	/// Start playing (no-op if already playing).
	pub fn start(&mut self) -> Result<()> {
		let Some(source) = self.source.take() else {
			return Ok(());
		};
		let sent = self.start.take().map(|start| start.send(source));
		match sent {
			Some(Ok(())) => Ok(()),
			_ => Err(Error::Device("the audio thread has ended".into())),
		}
	}

	/// Whether the thread gave up because the card stopped working (unplugged, say). It only
	/// ends by itself after an error.
	pub fn has_failed(&self) -> bool {
		self.thread.as_ref().is_some_and(JoinHandle::is_finished)
	}

	/// Wait until the card has played everything handed to it so far, so that closing it doesn't
	/// cut off the end of a track. Does nothing if it was never started.
	pub fn play_out(&self) {
		if self.start.is_some() {
			return;
		}
		// The card holds two periods, and one may be on its way. Once three more have been
		// handed over (silence, as the audio has run out), all of those have been played.
		let target = self.signals.periods.load(Ordering::Acquire) + 3;
		let deadline = Instant::now() + PLAY_OUT_TIMEOUT;
		while self.signals.periods.load(Ordering::Acquire) < target && !self.has_failed() {
			if Instant::now() >= deadline {
				log::warn!("WASAPI output: the card didn't finish playing in time; carrying on");
				return;
			}
			std::thread::sleep(Duration::from_millis(1));
		}
	}
}

impl Drop for WasapiStream {
	fn drop(&mut self) {
		self.signals.stop.store(true, Ordering::Relaxed);
		self.start = None;
		if let Some(thread) = self.thread.take() {
			// Waiting for it means the card is free again once we return.
			let _ = thread.join();
		}
	}
}

/// Body of the thread: open the card, say how that went, wait for the start, then play.
fn run(
	card: &Card,
	spec: &StreamSpec,
	opened: &Sender<Result<OutputFormat>>,
	start: &Receiver<Source>,
	signals: &Signals,
) {
	// Rust drops variables in reverse order, so `_com`, made first, goes last. Windows requires
	// that: everything from COM must be gone before COM is shut down.
	let _com = match ComThread::new() {
		Ok(com) => com,
		Err(e) => {
			// Fails only if the player is gone already.
			let _ = opened.send(Err(e));
			return;
		}
	};
	let device = match OpenCard::open(card, spec) {
		Ok(device) => device,
		Err(e) => {
			let _ = opened.send(Err(e));
			return;
		}
	};
	if opened.send(Ok(device.format)).is_err() {
		return;
	}
	// An error here means the stream was dropped without being started.
	let Ok(source) = start.recv() else {
		return;
	};
	if let Err(e) = device.play(source, signals) {
		log::error!("WASAPI output stopped: {e}");
	}
}

/// While alive, this thread may use COM, the system through which Windows offers WASAPI.
struct ComThread;

impl ComThread {
	fn new() -> Result<Self> {
		// SAFETY: no arguments that could be wrong. It is undone once, by `drop`, on the same
		// thread: only `run` makes a `ComThread`, and keeps it.
		unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
			.ok()
			.map_err(|e| Error::Device(format!("can't start Windows audio: {e}")))?;
		Ok(Self)
	}
}

impl Drop for ComThread {
	fn drop(&mut self) {
		// SAFETY: matches the successful `CoInitializeEx` in `new`.
		unsafe { CoUninitialize() };
	}
}

/// A card opened exclusively, ready to play.
struct OpenCard {
	client: IAudioClient,
	render: IAudioRenderClient,
	/// Set by Windows whenever the card wants the next period. `Owned` closes it when dropped.
	wants_audio: Owned<HANDLE>,
	format: OutputFormat,
	period_frames: u32,
	frame_bytes: usize,
}

impl OpenCard {
	fn open(card: &Card, spec: &StreamSpec) -> Result<Self> {
		let failed = |e: windows::core::Error| explain(card, e.code());
		let device = find_device(&card.id).map_err(failed)?;
		let probe = new_client(&device).map_err(failed)?;

		// Remembers why Windows refused, when it isn't about the format itself.
		let refusal = Cell::new(AUDCLNT_E_UNSUPPORTED_FORMAT);
		let choice = choose(spec, |choice| {
			let answer = is_supported(&probe, choice);
			if answer != S_OK && answer != AUDCLNT_E_UNSUPPORTED_FORMAT {
				refusal.set(answer);
			}
			answer == S_OK
		})
		.ok_or_else(|| explain(card, refusal.get()))?;

		let client = initialize(&device, choice).map_err(failed)?;
		// SAFETY: plain calls on a client that `initialize` has set up. The event is a fresh
		// one that we own and that lives as long as the client (both are in `OpenCard`).
		let (render, wants_audio, period_frames) = unsafe {
			let event = CreateEventW(None, false, false, None).map_err(failed)?;
			let event = Owned::new(event);
			client.SetEventHandle(*event).map_err(failed)?;
			let render: IAudioRenderClient = client.GetService().map_err(failed)?;
			(render, event, client.GetBufferSize().map_err(failed)?)
		};
		let format = OutputFormat {
			sample_rate: choice.rate,
			channels: choice.channels,
			sample_format: choice.layout.sample,
			period_frames: Some(period_frames),
			check: DeviceCheck::Unverified,
			packed: choice.layout.container_bits == 24,
		};
		log::info!("{card}: opened exclusively at {format}, {period_frames} frames at a time");
		Ok(Self {
			client,
			render,
			wants_audio,
			format,
			period_frames,
			frame_bytes: usize::from(choice.frame_bytes()),
		})
	}

	/// Hand the card one period after another until asked to stop.
	fn play(&self, mut source: Source, signals: &Signals) -> Result<()> {
		let failed = |e: windows::core::Error| Error::Device(e.to_string());
		let _priority = AudioPriority::raise();
		let samples = self.period_frames as usize * usize::from(self.format.channels);
		let mut scratch = Scratch::new(self.format.sample_format, samples).ok_or_else(|| {
			Error::Device(format!(
				"unsupported sample format {}",
				self.format.sample_format
			))
		})?;
		let mut state = PeriodState::new(self.format.sample_rate, &source.shared);
		let mut bytes = Vec::new();
		// A period is heard once the one before it has finished, for the visualizers.
		let delay = Duration::from_secs_f64(
			f64::from(self.period_frames) / f64::from(self.format.sample_rate.max(1)),
		);
		let mut playing = false;
		while !signals.stop.load(Ordering::Relaxed) {
			scratch.fill(
				&mut source.consumer,
				&source.shared,
				&mut state,
				&self.format,
				&mut bytes,
			);
			self.write_period(&bytes).map_err(failed)?;
			source
				.shared
				.scope
				.set_delay(delay, self.format.sample_rate);
			signals.periods.fetch_add(1, Ordering::Release);
			// The card needs its first period before it starts.
			if !playing {
				// SAFETY: a plain call on a client that has been set up.
				unsafe { self.client.Start() }.map_err(failed)?;
				playing = true;
			}
			// SAFETY: the event is open for as long as `self` is.
			let woken = unsafe { WaitForSingleObject(*self.wants_audio, CARD_TIMEOUT_MS) };
			if woken != WAIT_OBJECT_0 {
				return Err(Error::Device("the card stopped asking for audio".into()));
			}
		}
		// SAFETY: a plain call on a client that has been set up.
		unsafe { self.client.Stop() }.map_err(failed)
	}

	/// Copy one period into the card's buffer.
	fn write_period(&self, bytes: &[u8]) -> windows::core::Result<()> {
		let room = self.period_frames as usize * self.frame_bytes;
		debug_assert_eq!(bytes.len(), room, "a period must fill the buffer exactly");
		// SAFETY: for `period_frames` frames, `GetBuffer` returns memory of `period_frames`
		// times the frame size we opened the card with, which is `room` bytes. Nobody else
		// touches it until `ReleaseBuffer`, and `buffer` isn't used after that.
		unsafe {
			let start = self.render.GetBuffer(self.period_frames)?;
			let buffer = std::slice::from_raw_parts_mut(start, room);
			let length = bytes.len().min(room);
			buffer[..length].copy_from_slice(&bytes[..length]);
			buffer[length..].fill(0);
			self.render.ReleaseBuffer(self.period_frames, 0)
		}
	}
}

/// The device with Windows' id `id`.
fn find_device(id: &str) -> windows::core::Result<IMMDevice> {
	// SAFETY: COM is ready on this thread (see `run`), and the id is a valid Windows string for
	// the length of the call.
	unsafe {
		let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
		devices.GetDevice(&HSTRING::from(id))
	}
}

/// A new, not yet set up connection to `device`.
fn new_client(device: &IMMDevice) -> windows::core::Result<IAudioClient> {
	// SAFETY: asks for the interface named by the return type, without extra parameters.
	unsafe { device.Activate(CLSCTX_ALL, None) }
}

/// Windows' answer to whether the card can be opened exclusively with `choice`.
fn is_supported(client: &IAudioClient, choice: Choice) -> HRESULT {
	let wave = choice.to_wave_format();
	// SAFETY: the pointer is to a whole `WAVEFORMATEXTENSIBLE` that outlives the call, and its
	// `cbSize` tells Windows that it is one. Exclusive mode suggests no other format, so there
	// is no pointer for that.
	unsafe { client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, (&raw const wave).cast(), None) }
}

/// Open `device` exclusively with `choice`, about [`PERIOD_MS`] of audio at a time.
fn initialize(device: &IMMDevice, choice: Choice) -> windows::core::Result<IAudioClient> {
	let wave = choice.to_wave_format();
	let mut client = new_client(device)?;
	let (mut usual, mut shortest) = (0, 0);
	// SAFETY: both pointers are to numbers that outlive the call.
	unsafe { client.GetDevicePeriod(Some(&mut usual), Some(&mut shortest)) }?;
	let mut period = (TICKS_PER_SECOND * i64::from(PERIOD_MS) / 1000).max(shortest);
	// Twice, Windows may want another length: a period the card can do, and one that fits the
	// hardware's blocks.
	for _ in 0..2 {
		let Err(e) = open_with_period(&client, &wave, period) else {
			return Ok(client);
		};
		period = match e.code() {
			AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED => {
				// SAFETY: a plain call; Windows documents it as allowed after this error.
				aligned_period(unsafe { client.GetBufferSize() }?, choice.rate)
			}
			AUDCLNT_E_INVALID_DEVICE_PERIOD | AUDCLNT_E_BUFFER_SIZE_ERROR => usual,
			_ => return Err(e),
		};
		// A client that failed to open can't be used again.
		client = new_client(device)?;
	}
	open_with_period(&client, &wave, period)?;
	Ok(client)
}

/// Open the card exclusively, to be handed `period` (in WASAPI's time steps) of audio each time
/// it sets its event.
fn open_with_period(
	client: &IAudioClient,
	wave: &WAVEFORMATEXTENSIBLE,
	period: i64,
) -> windows::core::Result<()> {
	// SAFETY: as in `is_supported`, the pointer is to a whole `WAVEFORMATEXTENSIBLE`. With events
	// in exclusive mode, Windows requires the buffer to be exactly one period long.
	unsafe {
		client.Initialize(
			AUDCLNT_SHAREMODE_EXCLUSIVE,
			AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
			period,
			period,
			std::ptr::from_ref(wave).cast(),
			None,
		)
	}
}

/// The length of `frames` frames at `rate`, in WASAPI's time steps, rounded to the nearest.
fn aligned_period(frames: u32, rate: u32) -> i64 {
	let rate = i64::from(rate.max(1));
	(TICKS_PER_SECOND * i64::from(frames) + rate / 2) / rate
}

/// A message the user can act on for an error from opening `card`.
fn explain(card: &Card, code: HRESULT) -> Error {
	match code {
		AUDCLNT_E_DEVICE_IN_USE => Error::DeviceBusy {
			device: card.name.clone(),
			holder: None,
		},
		AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED => Error::Device(format!(
			"Windows doesn't allow exclusive access to {card}. Turn on \"Allow applications to \
			 take exclusive control of this device\" in its sound properties, under Advanced"
		)),
		AUDCLNT_E_UNSUPPORTED_FORMAT => Error::Device(format!(
			"{card} offers no format for exclusive output that Audious can use"
		)),
		code => Error::Device(format!(
			"can't open {card} exclusively: {}",
			windows::core::Error::from(code)
		)),
	}
}

/// While alive, Windows runs this thread ahead of ordinary work, as it does for other audio
/// programs. Without it playback still works, but is easier to interrupt.
struct AudioPriority(HANDLE);

impl AudioPriority {
	fn raise() -> Option<Self> {
		let mut task = 0;
		// SAFETY: the name is a fixed Windows string, and `task` outlives the call.
		unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) }
			.inspect_err(|e| log::debug!("audio priority: {e}"))
			.ok()
			.map(Self)
	}
}

impl Drop for AudioPriority {
	fn drop(&mut self) {
		// SAFETY: the handle comes from the call in `raise`, on this same thread, and is given
		// back only here.
		let _ = unsafe { AvRevertMmThreadCharacteristics(self.0) };
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn spec(sample_rate: u32, channels: u16) -> StreamSpec {
		StreamSpec {
			sample_rate,
			channels,
			bits_per_sample: Some(24),
		}
	}

	#[test]
	fn takes_the_files_own_format_when_it_can() {
		let choice = choose(&spec(96_000, 2), |_| true).expect("everything works");
		assert_eq!((choice.rate, choice.channels), (96_000, 2));
		assert_eq!(choice.layout, LAYOUTS[0]);
	}

	#[test]
	fn falls_back_to_what_the_card_offers() {
		// A stereo card with packed 24-bit and 16-bit samples, up to 96 kHz.
		let card = |c: Choice| {
			c.channels == 2
				&& c.layout.container_bits <= 24
				&& [44_100, 48_000, 88_200, 96_000].contains(&c.rate)
		};
		let choice = choose(&spec(176_400, 1), card).expect("stereo at half the rate");
		assert_eq!((choice.rate, choice.channels), (88_200, 2));
		assert_eq!(choice.layout.container_bits, 24);
		let surround = choose(&spec(48_000, 6), card).expect("stereo");
		assert_eq!((surround.rate, surround.channels), (48_000, 2));
		assert_eq!(choose(&spec(48_000, 2), |_| false), None);
	}

	#[test]
	fn describes_formats_the_way_windows_does() {
		let choice = Choice {
			rate: 96_000,
			channels: 2,
			layout: LAYOUTS[1],
		};
		let wave = choice.to_wave_format();
		// Copied out first: the fields of this packed struct can't be borrowed.
		let (size, align, bytes) = (
			wave.Format.cbSize,
			wave.Format.nBlockAlign,
			wave.Format.nAvgBytesPerSec,
		);
		assert_eq!((size, align, bytes), (22, 8, 768_000));
	}

	#[test]
	fn aligned_periods_round_to_the_nearest_step() {
		assert_eq!(aligned_period(480, 48_000), 100_000);
		// 448 frames at 44.1 kHz last 10.15873 ms.
		assert_eq!(aligned_period(448, 44_100), 101_587);
	}

	#[test]
	fn finds_cards_by_id_or_part_of_the_name() {
		let card = |id: &str, name: &str| Card {
			id: id.into(),
			name: name.into(),
		};
		let cards = [card("{1}", "Speakers (Realtek)"), card("{2}", "Schiit DAC")];
		assert_eq!(find_card(&cards, "{2}"), Some(&cards[1]));
		assert_eq!(find_card(&cards, "realtek"), Some(&cards[0]));
		assert_eq!(find_card(&cards, "bifrost"), None);
	}
}
