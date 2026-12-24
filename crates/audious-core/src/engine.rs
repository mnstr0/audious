//! The playback engine: a dedicated thread that decodes, converts and feeds the output.
//!
//! ```text
//!  Player (any thread) --Command--> engine thread --f32 ring buffer--> cpal RT callback
//!                      <--Event---
//! ```

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

use crate::background_music::BackgroundMusic;
use crate::crossfade::{Fade, HeldTail, TailHold};
use crate::decode::{Decoder, TrackInfo};
use crate::equalizer::{Equalizer, EqualizerSettings};
use crate::error::{Error, Result};
use crate::extra_stereo::{ExtraStereo, ExtraStereoSettings};
use crate::format::{StreamSpec, remap_channels};
use crate::glide::Glide;
use crate::limiter::Limiter;
use crate::output::{self, DeviceCheck, Output, OutputFormat, Shared};
use crate::pass_timer::SlowestPass;
use crate::preload::Preload;
use crate::replay_gain::{ReplayGainSettings, ReplayGainTags};
use crate::resample::Resampler;
use crate::scope::Scope;
use crate::signal::SignalPath;
use crate::silence::SilenceSkipper;

/// Taking a sound card for ourselves, on the systems that have it. The modules offer the same
/// functions and types, so the engine doesn't care which one it uses.
#[cfg(target_os = "macos")]
use crate::coreaudio_exclusive as card_api;
#[cfg(target_os = "linux")]
use crate::exclusive as card_api;
#[cfg(target_os = "windows")]
use crate::wasapi_exclusive as card_api;

/// The sound card used in exclusive mode.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
type Card = card_api::Card;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
type Card = ();

/// Keeps other programs off the [`Card`] until it is dropped. Windows needs no such thing: there,
/// opening the card exclusively is what keeps the others off.
#[cfg(target_os = "linux")]
type CardHold = card_api::Reservation;
#[cfg(target_os = "macos")]
type CardHold = card_api::Hog;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
type CardHold = ();

/// Take `card` for ourselves, if exclusive mode uses one. Reports a refusal to the UI and
/// returns `None`; playback then goes on without it.
fn hold_card(card: Option<&Card>, events: &Sender<Event>) -> Option<CardHold> {
	#[cfg(any(target_os = "linux", target_os = "macos"))]
	{
		let then = if cfg!(target_os = "macos") {
			"playing without exclusive access"
		} else {
			"trying to open the card anyway"
		};
		CardHold::acquire(card?)
			.map_err(|e| {
				let _ = events.send(Event::Error {
					path: None,
					message: format!("{e}; {then}"),
				});
			})
			.ok()
	}
	#[cfg(not(any(target_os = "linux", target_os = "macos")))]
	{
		let _ = (card, events);
		None
	}
}

/// Requests sent to the engine.
#[derive(Debug, Clone)]
pub enum Command {
	/// Append files to the queue. Starts playback if the engine is idle.
	Enqueue(Vec<PathBuf>),
	/// Replace the queue and start playing entry `start`, optionally at `position`.
	SetQueue {
		paths: Vec<PathBuf>,
		start: usize,
		position: Option<Duration>,
	},
	/// The queue was edited (reordered, items added or removed) while playing. Swaps in the new
	/// queue without interrupting the current track. `playing` says where that track is now.
	UpdateQueue {
		paths: Vec<PathBuf>,
		playing: PlayingIndex,
	},
	Play,
	Pause,
	TogglePause,
	/// Stop playback and release the audio device. The queue is kept.
	Stop,
	Next,
	/// Restart the current track, or go to the previous one if near the start.
	Previous,
	/// Seek within the current track.
	Seek(Duration),
	/// Linear gain in `0.0..=1.0`. Anything other than 1.0 disables bit-perfect output (the
	/// engine reports that with [`Event::PathChanged`]).
	SetVolume(f32),
	/// What happens when a track ends: stop at the end of the queue, wrap around, or repeat
	/// the track. Both repeats are gapless.
	SetRepeat(RepeatMode),
	/// Change how ReplayGain is applied. Takes effect from the next decoded audio, so the
	/// change is heard after the half second or so already buffered has played; it then glides
	/// in, so it doesn't click.
	SetReplayGain(ReplayGainSettings),
	/// ReplayGain values measured by the library's ReplayGain scan, by file. When a file is
	/// opened, any values its tags lack are taken from here; tags always win. Takes effect from
	/// the next file opened. Shared (`Arc`) because the map can hold thousands of files.
	SetMeasuredGains(Arc<HashMap<PathBuf, ReplayGainTags>>),
	/// Turn skip silence on or off: the quiet stretch at the start and end of each track is
	/// dropped. Applies to the playing track straight away (its end, and the start of tracks
	/// after it).
	SetSkipSilence(bool),
	/// Crossfade length, or `None` for no crossfade. When a track ends by itself, its last
	/// seconds are mixed into the start of the next one. Skipping (Next, Previous, seeking or
	/// picking a track) changes track at once. If the next track has another sample rate or
	/// channel count, the output is reopened during the fade: the outgoing tail is held, then
	/// converted to the new format and mixed in, with a short silence while the device reopens.
	SetCrossfade(Option<Duration>),
	/// Change the equalizer. Like ReplayGain, the change is heard once the half second or so
	/// already buffered has played; it then glides in, so it doesn't click. While it is off or
	/// completely flat the samples are left untouched, so bit-perfect output is kept.
	SetEqualizer(EqualizerSettings),
	/// Change the extra stereo effect (a wider or narrower stereo image). Glides in once the
	/// half second or so already buffered has played. While it is off, at intensity 1, or the music
	/// isn't stereo, the samples are left untouched, so bit-perfect output is kept.
	SetExtraStereo(ExtraStereoSettings),
	/// Turn mono on or off: both channels play the average of left and right. Glides in once
	/// the half second or so already buffered has played. While it is off, or the music isn't
	/// stereo, the samples are left untouched, so bit-perfect output is kept.
	SetMono(bool),
	/// Turn background music on or off: the volume is kept even, within each track and from
	/// one track to the next. Heard once the half second or so already buffered has played.
	/// Switching it off hands over the audio it was holding back, so nothing is skipped.
	SetBackgroundMusic(bool),
	/// Turn the limiter on or off: the volume is turned down for a moment when a peak is too
	/// loud to fit, instead of the peak being cut off flat. Heard once the half second or so
	/// already buffered has played. Switching it off hands over the audio it was holding back.
	SetLimiter(bool),
}

/// Repeat behavior (see [`Command::SetRepeat`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
	#[default]
	Off,
	/// After the last track, start again from the first.
	All,
	/// Repeat the current track.
	One,
}

/// Where the currently playing track is in an updated queue (see [`Command::UpdateQueue`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayingIndex {
	/// The playing track is now at this index.
	At(usize),
	/// The playing track was removed. It plays to the end, then playback continues at `next`
	/// (normally the track that followed it).
	Removed { next: usize },
}

/// Notifications from the engine.
#[derive(Debug, Clone)]
pub enum Event {
	/// A track became audible.
	TrackStarted {
		index: usize,
		info: Box<TrackInfo>,
		output: OutputFormat,
		/// What happens to this track's samples on the way to the device.
		path: SignalPath,
	},
	/// The signal path of the playing track changed (volume moved to or away from 100%, or
	/// ReplayGain, the equalizer or background music was turned on or off).
	PathChanged(SignalPath),
	Position {
		position: Duration,
		duration: Option<Duration>,
		/// Buffer underruns since the output was opened.
		underruns: u64,
	},
	Paused(bool),
	Stopped,
	/// Every queued track has finished playing.
	QueueFinished,
	Error {
		path: Option<PathBuf>,
		message: String,
	},
	/// A file couldn't be read because its network location is unreachable (network or
	/// server down). Sent instead of [`Event::Error`] so the UI can explain it as an outage.
	Unreachable {
		path: PathBuf,
		message: String,
	},
	/// The engine set the volume itself (linear, 0.0 to 1.0), so the UI's slider should move
	/// to match. Sent when exclusive mode starts on a card with its own volume control: the
	/// slider takes the card's current level, so the card never jumps to the slider's.
	VolumeChanged(f32),
}

/// How often [`Event::Position`] is sent while playing.
const POSITION_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone)]
pub struct PlayerConfig {
	/// Output device selector (see [`output::find_device`]). `None` = system default.
	pub device: Option<String>,
	pub volume: f32,
	/// Ring buffer length in milliseconds.
	pub buffer_ms: u32,
	/// Play exclusively to this sound card, bypassing the sound server (Linux: an ALSA card's
	/// index, id or name substring) or keeping other apps off it (macOS and Windows: a
	/// device's id or name substring). Overrides `device`.
	pub exclusive: Option<String>,
	/// ReplayGain settings to start with (see [`Command::SetReplayGain`]).
	pub replay_gain: ReplayGainSettings,
	/// Whether skip silence starts on (see [`Command::SetSkipSilence`]).
	pub skip_silence: bool,
	/// Crossfade length to start with (see [`Command::SetCrossfade`]).
	pub crossfade: Option<Duration>,
	/// Equalizer settings to start with (see [`Command::SetEqualizer`]).
	pub equalizer: EqualizerSettings,
	/// Extra stereo settings to start with (see [`Command::SetExtraStereo`]).
	pub extra_stereo: ExtraStereoSettings,
	/// Whether mono starts on (see [`Command::SetMono`]).
	pub mono: bool,
	/// Whether background music starts on (see [`Command::SetBackgroundMusic`]).
	pub background_music: bool,
	/// Whether the limiter starts on (see [`Command::SetLimiter`]).
	pub limiter: bool,
}

impl Default for PlayerConfig {
	fn default() -> Self {
		Self {
			device: None,
			volume: 1.0,
			buffer_ms: 500,
			exclusive: None,
			replay_gain: ReplayGainSettings::default(),
			skip_silence: false,
			crossfade: None,
			equalizer: EqualizerSettings::default(),
			extra_stereo: ExtraStereoSettings::default(),
			mono: false,
			background_music: false,
			limiter: false,
		}
	}
}

/// Handle to the engine thread. Dropping it shuts the engine down.
pub struct Player {
	commands: Option<Sender<Command>>,
	events: Receiver<Event>,
	thread: Option<JoinHandle<()>>,
	exclusive: Option<ExclusiveInfo>,
	/// The audio being played, for visualizers.
	scope: Arc<Scope>,
}

/// Details of an exclusive-mode session.
#[derive(Debug, Clone)]
pub struct ExclusiveInfo {
	/// Human-readable card description.
	pub card: String,
	/// The card's full name (e.g. `Schiit Bifrost 2 Unison USB`), the same from one session
	/// to the next. Used to remember settings per card.
	pub name: String,
	/// The card's own volume control that the volume slider moves (e.g. `PCM`), so the samples
	/// stay untouched. `None` if the card has none and the volume is applied in software.
	pub hardware_volume: Option<String>,
}

impl Player {
	pub fn new(config: PlayerConfig) -> Result<Self> {
		let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
		let (evt_tx, evt_rx) = crossbeam_channel::unbounded();
		// `Arc` lets the engine thread (which writes the scope) and the UI (which reads it)
		// share one scope; it is freed when both have let go of it.
		let scope = Arc::new(Scope::new());
		let engine_scope = scope.clone();

		// Only work out which card is meant here; taking it from the sound server can block, so
		// that happens on the engine thread. Exclusive mode points `config.device` at the card,
		// so only the systems that have it need `config` to be changeable.
		#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
		let mut config = config;
		#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
		let (exclusive, card) = match config.exclusive.as_deref() {
			Some(sel) => {
				let card = card_api::resolve_card(sel)?;
				config.device = Some(card.device_id());
				let info = ExclusiveInfo {
					card: card.to_string(),
					name: card.name.clone(),
					hardware_volume: card.volume_control(),
				};
				(Some(info), Some(card))
			}
			None => (None, None),
		};
		#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
		let (exclusive, card) = match config.exclusive {
			Some(_) => {
				return Err(Error::Unsupported(
					"exclusive mode needs Linux, macOS or Windows".into(),
				));
			}
			None => (None, None),
		};

		// Resolve the device up front so a bad selector is reported to the caller.
		output::find_device(config.device.as_deref())?;
		let thread = std::thread::Builder::new()
			.name("audious-engine".into())
			.spawn(move || {
				// Decoding is playback's own work, so it runs before ordinary work (drawing).
				crate::priority::raise_current_thread("audious-engine");
				// Exclusive mode: take the card from the sound server before touching it.
				let card_hold = hold_card(card.as_ref(), &evt_tx);
				// cpal devices/streams aren't Send on every platform, so they live on this thread.
				let device = match output::find_device(config.device.as_deref()) {
					Ok(d) => d,
					Err(e) => {
						let _ = evt_tx.send(Event::Error {
							path: None,
							message: e.to_string(),
						});
						return;
					}
				};
				Engine::new(device, config, card, card_hold, evt_tx, engine_scope).run(cmd_rx);
			})
			.map_err(|e| Error::Device(format!("failed to spawn engine thread: {e}")))?;
		Ok(Self {
			commands: Some(cmd_tx),
			events: evt_rx,
			thread: Some(thread),
			exclusive,
			scope,
		})
	}

	/// Set when playing in exclusive mode.
	pub fn exclusive(&self) -> Option<&ExclusiveInfo> {
		self.exclusive.as_ref()
	}

	pub fn send(&self, cmd: Command) -> Result<()> {
		self.commands
			.as_ref()
			.ok_or(Error::EngineGone)?
			.send(cmd)
			.map_err(|_| Error::EngineGone)
	}

	/// The most recent audio sent to the sound card, for visualizers. Stays valid across
	/// tracks and output changes for the life of this player.
	pub fn scope(&self) -> Arc<Scope> {
		self.scope.clone()
	}

	pub fn events(&self) -> &Receiver<Event> {
		&self.events
	}
}

impl Drop for Player {
	fn drop(&mut self) {
		// Closing the channel tells the engine to exit.
		self.commands.take();
		if let Some(t) = self.thread.take() {
			let _ = t.join();
		}
	}
}

/// An open output stream plus everything needed to feed it.
///
/// When replacing an open sink with a new one, pass the background music memory on (see
/// [`Engine::ensure_sink`]): take [`BackgroundMusic::memory`] from the old sink and give it to
/// the new one with [`BackgroundMusic::carry_on_from`]. Otherwise the levelling quietly starts
/// over, and the volume surges for a moment at the change.
struct Sink {
	output: Output,
	producer: rtrb::Producer<f32>,
	/// The source spec this sink was opened for.
	source: StreamSpec,
	resampler: Option<Resampler>,
	/// Runs on the output stream, after the resampler (see [`Engine::apply_output_effects`]).
	equalizer: Equalizer,
	/// Extra stereo and mono. Runs on the output stream, after the equalizer and before
	/// background music.
	extra_stereo: ExtraStereo,
	/// Runs on the output stream, after extra stereo. Holds back a little audio while it
	/// measures ahead (see [`Engine::effects_backlog`]).
	background_music: BackgroundMusic,
	/// Runs last, so it catches what every other effect turned up. Holds back a little audio
	/// too.
	limiter: Limiter,
}

impl Sink {
	/// Run the limiter on the samples of `pending` from index `start` on. It may hold some of
	/// them back, so `pending` can end up shorter.
	fn limit(&mut self, pending: &mut Vec<f32>, start: usize) {
		let ready = self.limiter.process(&mut pending[start..]);
		pending.truncate(start + ready);
	}
}

/// A track instance being decoded. `id` distinguishes instances even when the same file is
/// queued twice; `index` is its queue position (`None` once removed from the queue).
struct Decoding {
	id: u64,
	index: Option<usize>,
	dec: Decoder,
	/// The ReplayGain factor its samples are multiplied by. It starts at the track's own gain and
	/// only glides when the ReplayGain settings change while the track plays.
	gain: Glide,
	/// Trims this track's leading and trailing silence (passes everything when skip silence
	/// is off).
	silence: SilenceSkipper,
	/// Holds back this track's last seconds for a crossfade (passes everything when crossfade
	/// is off).
	tail: TailHold,
}

/// A point in the output stream where a new track becomes audible.
struct Boundary {
	id: u64,
	frame: u64,
	index: Option<usize>,
	info: TrackInfo,
	base_pos: Duration,
	/// Output frames after `frame` during which the previous track's tail is mixed in. `0`
	/// when the track doesn't start with a crossfade.
	crossfade_frames: u64,
}

/// The track currently coming out of the speakers.
struct Audible {
	id: u64,
	index: Option<usize>,
	info: TrackInfo,
	start_frame: u64,
	base_pos: Duration,
	/// While a crossfade into this track is being heard: the output frame where it ends.
	crossfade_until: Option<u64>,
}

struct Engine {
	device: cpal::Device,
	config: PlayerConfig,
	/// Whether we really have the sound card to ourselves, which `config.exclusive` only asks
	/// for (see [`has_exclusive_access`]).
	exclusive_access: bool,
	/// In shared mode, the rate the sound server runs the sound card at, if we can tell, and
	/// when we last looked (see [`Engine::watch_server_rate`]).
	server_rate: Option<u32>,
	server_rate_checked: Instant,
	shared: Arc<Shared>,
	events: Sender<Event>,
	/// In exclusive mode, the sound card's own volume control, if it has one. The volume
	/// slider moves it, so the samples stay untouched (see [`crate::hw_volume`]). Dropping it
	/// puts the control back to how it was found.
	#[cfg(target_os = "linux")]
	hw_volume: Option<crate::hw_volume::HardwareVolume>,
	/// The same on macOS (see [`crate::coreaudio_exclusive::DeviceVolume`]).
	#[cfg(target_os = "macos")]
	hw_volume: Option<crate::coreaudio_exclusive::DeviceVolume>,

	queue: Vec<PathBuf>,
	sink: Option<Sink>,
	/// The track being decoded. When gapless, this runs ahead of the audible track.
	decoding: Option<Decoding>,
	/// Next track opened but needing a different output config; starts once the ring drains.
	waiting: Option<(usize, Decoder)>,
	/// Queue index to continue at after the current track, overriding "current + 1". Set when the
	/// playing track was removed from the queue.
	follow: Option<usize>,
	repeat: RepeatMode,
	/// How many tracks have ended since one last gave any sound, that one included (see
	/// [`queue_is_soundless`]).
	ended_since_sound: usize,
	/// The last position sent while paused (so a paused position is reported once, not 10×/s).
	last_sent_position: Option<Duration>,
	/// Converted samples not yet in the ring buffer.
	pending: Vec<f32>,
	pending_off: usize,
	stage: Vec<f32>,
	frames_pushed: u64,
	/// True when the last `fill` stopped because the ring buffer was full. The engine can then
	/// wait a little longer before topping it up again (fewer wake-ups while paused or playing).
	ring_full: bool,
	boundaries: VecDeque<Boundary>,
	audible: Option<Audible>,
	next_id: u64,
	last_position: Instant,
	/// Underruns already reported in the log (see [`Engine::log_new_underruns`]).
	underruns_logged: u64,
	/// When the current pass of the engine loop began, and the longest recent passes. Both are
	/// reported with an underrun, to show whether the engine stalled.
	pass_started: Instant,
	slowest_pass: SlowestPass,
	/// See [`Command::SetMeasuredGains`].
	measured_gains: Arc<HashMap<PathBuf, ReplayGainTags>>,
	/// Background copies into memory of the current track and the one after it, so a slow disk
	/// or network can't interrupt playback. See [`Engine::keep_next_preloaded`].
	preloads: Vec<Preload>,
	/// The previous track's tail, being mixed into the start of the track now decoding.
	fade: Option<Fade>,
	/// The previous track's tail, kept while the output is reopened for a next track with
	/// another sample rate or channel count, then faded into it (see [`Engine::place_held_tail`]).
	held_tail: Option<HeldTail>,
	/// The volume last asked for, whether the card or software applies it.
	volume: f32,
	/// The sound card stopped working (it was unplugged, say), so it must be looked up again
	/// before the output can be opened. Playback stays paused until that works.
	output_lost: bool,
	/// Where the current track continues once a lost output is back (see
	/// [`Engine::lose_output`]). `None` while the output is fine.
	resume_at: Option<Duration>,
	/// In exclusive mode, the card we play on.
	card: Option<Card>,
	/// Keeps others off that card. Rust drops fields in the order they are declared, so this
	/// must stay last: the stream (in `sink`) closes before the card is handed back.
	card_hold: Option<CardHold>,
}

impl Engine {
	fn new(
		device: cpal::Device,
		config: PlayerConfig,
		card: Option<Card>,
		card_hold: Option<CardHold>,
		events: Sender<Event>,
		scope: Arc<Scope>,
	) -> Self {
		let mut shared = Shared::new(config.volume);
		shared.scope = scope;
		let volume = config.volume;
		let mut engine = Self {
			device,
			shared: Arc::new(shared),
			config,
			exclusive_access: false,
			server_rate: None,
			server_rate_checked: Instant::now(),
			events,
			#[cfg(any(target_os = "linux", target_os = "macos"))]
			hw_volume: None,
			queue: Vec::new(),
			sink: None,
			decoding: None,
			waiting: None,
			follow: None,
			repeat: RepeatMode::Off,
			last_sent_position: None,
			pending: Vec::new(),
			pending_off: 0,
			stage: Vec::new(),
			frames_pushed: 0,
			ended_since_sound: 0,
			ring_full: false,
			boundaries: VecDeque::new(),
			audible: None,
			next_id: 0,
			last_position: Instant::now(),
			underruns_logged: 0,
			pass_started: Instant::now(),
			slowest_pass: SlowestPass::new(Instant::now()),
			measured_gains: Arc::default(),
			preloads: Vec::new(),
			fade: None,
			held_tail: None,
			volume,
			output_lost: false,
			resume_at: None,
			card,
			card_hold,
		};
		engine.set_up_card();
		engine.adopt_card_volume();
		engine
	}

	/// After taking a card (or not): note whether we have it to ourselves, and open its own
	/// volume control if it has one.
	fn set_up_card(&mut self) {
		self.exclusive_access = has_exclusive_access(
			self.config.exclusive.is_some(),
			self.card_hold.is_some(),
			cfg!(target_os = "macos"),
		);
		let raw_device = self
			.config
			.device
			.as_deref()
			.filter(|_| self.config.exclusive.is_some());
		#[cfg(target_os = "linux")]
		{
			self.hw_volume = raw_device
				.and_then(output::raw_output)
				.filter(|&(_, device)| crate::exclusive::has_card_volume(device))
				.and_then(|(card, _)| crate::hw_volume::HardwareVolume::open(card));
		}
		#[cfg(target_os = "macos")]
		{
			self.hw_volume = raw_device.and_then(crate::coreaudio_exclusive::DeviceVolume::open);
		}
		#[cfg(not(any(target_os = "linux", target_os = "macos")))]
		let _ = raw_device;
	}

	/// Let go of the exclusive card, so other programs can use it.
	fn release_card(&mut self) {
		#[cfg(any(target_os = "linux", target_os = "macos"))]
		{
			self.hw_volume = None;
		}
		self.card_hold = None;
	}

	/// If the output ended by itself (the sound card was unplugged, the sound server quit), say
	/// so and pause. Playback isn't moved to another device: music suddenly coming out of other
	/// speakers would be an unpleasant surprise. Pressing play tries again.
	fn check_output(&mut self) {
		if self.sink.as_ref().is_some_and(|s| s.output.has_failed()) {
			self.lose_output();
		}
	}

	/// Close the broken output and keep only what is needed to continue the current track later:
	/// which one it is and where it was.
	fn lose_output(&mut self) {
		let current = self.current_id();
		// A track not heard yet has its start position in its boundary.
		let position = self
			.position()
			.or_else(|| self.boundaries.front().map(|b| b.base_pos))
			.unwrap_or_default();
		if self.current_index().is_none() {
			// The current track was removed from the queue: remember what follows it, which the
			// tracks lined up (dropped below) would otherwise tell.
			self.follow = self.next_index();
		}
		// Closed before `flush`, which would wait for an answer that never comes.
		self.sink = None;
		self.flush();
		self.waiting = None;
		self.held_tail = None;
		if self.decoding.as_ref().map(|d| d.id) != current {
			self.decoding = None;
		}
		self.output_lost = true;
		self.resume_at = current.map(|_| position);
		self.release_card();
		self.emit_error(None, lost_output_message(self.card_name()));
		self.set_paused(true);
	}

	/// The name of the card used in exclusive mode.
	fn card_name(&self) -> Option<&str> {
		#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
		return self.card.as_ref().map(|c| c.name.as_str());
		// There is never a card here: see the stand-in `Card` type.
		#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
		self.card.as_ref().map(|()| "the sound card")
	}

	/// Look up the output device again after it was lost, and in exclusive mode take the card
	/// again.
	fn find_output_again(&mut self) -> Result<()> {
		#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
		if let Some(card) = &self.card {
			let card = card.find_again()?;
			self.config.device = Some(card.device_id());
			self.card = Some(card);
			self.card_hold = hold_card(self.card.as_ref(), &self.events);
		}
		self.device = output::find_device(self.config.device.as_deref())?;
		self.set_up_card();
		// A replugged card may have gone back to full volume: set the level that was in use.
		self.set_volume(self.volume);
		Ok(())
	}

	/// Continue the current track where a lost output left it. Returns false if the output still
	/// can't be opened (the user has been told why); playback then stays paused.
	fn resume_output(&mut self) -> bool {
		let Some(position) = self.resume_at else {
			return true;
		};
		self.restart_current_at(position);
		if let Some(path) = self.audible_path() {
			self.emit(Event::PathChanged(path));
		}
		self.sink.is_some()
	}

	/// The output is lost and can't be opened yet: keep `dec` as the current track, to start at
	/// `position` when the user presses play.
	fn wait_for_output(&mut self, id: u64, index: Option<usize>, dec: Decoder, position: Duration) {
		self.decoding = Some(self.new_decoding(id, index, dec, position));
		self.resume_at = Some(position);
	}

	/// In exclusive mode on a card with its own volume control, take the card's current level
	/// as the volume (and tell the UI), instead of setting the card to the slider's level: a
	/// slider left at 100% would otherwise send the card to full volume without warning.
	fn adopt_card_volume(&mut self) {
		#[cfg(any(target_os = "linux", target_os = "macos"))]
		if let Some(level) = self.hw_volume.as_ref().and_then(|hw| hw.level()) {
			// The card covers the whole level by itself: the samples are untouched.
			self.shared
				.volume
				.store(1.0f32.to_bits(), Ordering::Relaxed);
			self.volume = level;
			self.emit(Event::VolumeChanged(level));
		}
	}

	/// Set the volume to `volume` (0.0 to 1.0): on the card's own control in exclusive mode
	/// (see [`crate::hw_volume`]), otherwise by scaling the samples.
	fn set_volume(&mut self, volume: f32) {
		let volume = volume.clamp(0.0, 1.0);
		self.volume = volume;
		let was_full = self.shared.volume() == 1.0;
		let software = self.card_volume(volume);
		self.shared
			.volume
			.store(software.to_bits(), Ordering::Relaxed);
		// Crossing 100% in software switches between untouched and scaled samples.
		if was_full != (software == 1.0)
			&& let Some(path) = self.audible_path()
		{
			self.emit(Event::PathChanged(path));
		}
	}

	/// Move the card's own volume control to `volume`, if there is one, and return the gain
	/// software still has to apply (all of `volume` without a control).
	fn card_volume(&self, volume: f32) -> f32 {
		#[cfg(any(target_os = "linux", target_os = "macos"))]
		if let Some(hw) = &self.hw_volume {
			return hw.set(volume);
		}
		volume
	}

	fn run(mut self, commands: Receiver<Command>) {
		loop {
			let timeout = self.wait_time();
			let received = commands.recv_timeout(timeout);
			// The pass starts once the wait is over: waiting for a command isn't work.
			self.pass_started = Instant::now();
			self.check_output();
			match received {
				Ok(cmd) => {
					// Take everything already waiting, so a burst of seeks (an arrow key held
					// down) is carried out as one jump instead of a backlog.
					let mut batch = vec![cmd];
					batch.extend(commands.try_iter());
					let mut batch = coalesce_seeks(batch);
					while !batch.is_empty() {
						// A run of identical Next or Previous presses (the mouse thumb
						// buttons, a held key) is one jump, not one track opening each.
						let run = skip_run_length(&batch);
						// `drain` moves the run's commands out of the batch (no copying); only
						// the first one is needed.
						match batch.drain(..run).next() {
							Some(Command::Next) => self.skip_forward(run),
							Some(Command::Previous) => self.skip_back(run),
							Some(other) => self.handle(other),
							None => break,
						}
					}
				}
				Err(RecvTimeoutError::Timeout) => {}
				Err(RecvTimeoutError::Disconnected) => break,
			}
			// Before `pump` lets a newly started track through to the output.
			self.tell_output_if_bit_perfect();
			self.pump();
			self.tick();
			self.keep_next_preloaded();
			let now = Instant::now();
			self.slowest_pass
				.record(now.saturating_duration_since(self.pass_started), now);
		}
	}

	/// Once the current track is fully copied into memory, start copying the next one, so it
	/// can begin gaplessly even if the disk or network is slow by then. Copies of any other
	/// track are dropped, which keeps memory use to about two files. Copying one file at a time
	/// gives the current track all the bandwidth first.
	fn keep_next_preloaded(&mut self) {
		let next = self.next_index().and_then(|i| self.queue.get(i));
		// Like `current_path`, but borrowing the path instead of copying it: this runs on every
		// pass of the engine loop.
		let current = match &self.audible {
			Some(a) => Some(a.info.path.as_path()),
			None => self.decoding.as_ref().map(|d| d.dec.info().path.as_path()),
		};
		self.preloads
			.retain(|p| Some(p.path()) == current || Some(p.path()) == next.map(PathBuf::as_path));
		let Some(next) = next else {
			return;
		};
		let current_done = self
			.preloads
			.iter()
			.find(|p| Some(p.path()) == current)
			.is_none_or(Preload::is_finished);
		let next_started = self.preloads.iter().any(|p| p.path() == next);
		if current_done && !next_started {
			self.preloads.push(Preload::start(next));
		}
	}

	/// How long to wait for a command before doing housekeeping again. Commands always wake the
	/// engine at once; this only paces refilling the ring buffer.
	fn wait_time(&self) -> Duration {
		let ms = if self.sink.is_none() {
			200 // nothing playing
		} else if self.ring_full {
			// Buffer full (or paused). Waiting at most a quarter of the buffer length leaves plenty
			// of audio queued, so the output never runs dry.
			20.min(self.config.buffer_ms.max(50) as u64 / 4)
		} else {
			5 // buffer has room: keep decoding
		};
		Duration::from_millis(ms)
	}

	/// Diagnostic: log when the output had to play silence because the buffer ran short
	/// (usually the decoder falling behind, e.g. a slow read). Logged here rather than in the
	/// audio thread, which must never wait on anything. `position` is how far into the playing
	/// track the output is. See [`underrun_message`] for how to read the warning.
	fn log_new_underruns(&mut self, underruns: u64, position: Duration) {
		if underruns <= self.underruns_logged {
			return;
		}
		self.underruns_logged = underruns;
		// The pass running now counts too: it may be the one that stalled.
		let longest_pass = self
			.slowest_pass
			.longest(Instant::now())
			.max(self.pass_started.elapsed());
		let path = self.audible.as_ref().map(|a| a.info.path.as_path());
		let copy = path.map_or(MemoryCopy::NotStarted, |path| {
			memory_copy_state(&self.preloads, path)
		});
		let file_name = path
			.and_then(Path::file_name)
			.map(|n| n.to_string_lossy())
			.unwrap_or_default();
		log::warn!(
			"{}",
			underrun_message(
				underruns,
				self.config.buffer_ms,
				longest_pass,
				position,
				&file_name,
				copy,
			)
		);
	}

	fn emit(&self, event: Event) {
		let _ = self.events.send(event);
	}

	fn emit_error(&self, path: Option<PathBuf>, err: impl std::fmt::Display) {
		self.emit(Event::Error {
			path,
			message: err.to_string(),
		});
	}

	/// Report that `path` couldn't be opened or read, as [`Event::Unreachable`] if the cause is
	/// a network outage, otherwise as [`Event::Error`].
	fn emit_file_error(&self, path: PathBuf, err: Error) {
		if err.is_unreachable() {
			self.emit(Event::Unreachable {
				path,
				message: err.to_string(),
			});
		} else {
			self.emit_error(Some(path), err);
		}
	}

	fn handle(&mut self, cmd: Command) {
		match cmd {
			Command::Enqueue(paths) => {
				let first_new = self.queue.len();
				self.queue.extend(paths);
				if first_new == self.queue.len() {
					return;
				}
				if self.is_idle() {
					self.play_from(first_new, None);
				} else {
					// The last track may already be fully decoded; line up the new ones.
					self.prepare_next();
				}
			}
			Command::SetQueue {
				paths,
				start,
				position,
			} => {
				self.queue = paths;
				self.play_from(start, position);
			}
			Command::UpdateQueue { paths, playing } => self.update_queue(paths, playing),
			Command::Play => {
				if !self.resume_output() {
					return;
				}
				if self.is_idle() && !self.queue.is_empty() {
					self.play_from(0, None);
					if self.resume_at.is_some() {
						return; // the output is still missing
					}
				}
				self.set_paused(false);
			}
			Command::Pause => self.set_paused(true),
			Command::TogglePause => {
				let paused = self.shared.paused.load(Ordering::Relaxed);
				if paused && !self.resume_output() {
					return;
				}
				self.set_paused(!paused);
			}
			Command::Stop => {
				self.stop();
				self.emit(Event::Stopped);
			}
			Command::Next => self.skip_forward(1),
			Command::Previous => self.skip_back(1),
			Command::Seek(pos) => self.seek(pos),
			Command::SetVolume(v) => self.set_volume(v),
			Command::SetMeasuredGains(gains) => self.measured_gains = gains,
			Command::SetSkipSilence(on) => {
				self.config.skip_silence = on;
				if let Some(d) = self.decoding.as_mut() {
					d.silence.set_enabled(on);
				}
			}
			Command::SetCrossfade(fade) => {
				self.config.crossfade = fade;
				if let Some(d) = self.decoding.as_mut() {
					d.tail.set_fade(fade);
				}
			}
			Command::SetReplayGain(settings) => {
				self.changing_path(|e| e.config.replay_gain = settings)
			}
			Command::SetEqualizer(settings) => self.changing_path(|e| {
				e.config.equalizer = settings;
				if let Some(sink) = e.sink.as_mut() {
					sink.equalizer.set(settings);
				}
			}),
			Command::SetExtraStereo(settings) => self.changing_path(|e| {
				e.config.extra_stereo = settings;
				if let Some(sink) = e.sink.as_mut() {
					sink.extra_stereo.set(settings, e.config.mono);
				}
			}),
			Command::SetMono(on) => self.changing_path(|e| {
				e.config.mono = on;
				if let Some(sink) = e.sink.as_mut() {
					sink.extra_stereo.set(e.config.extra_stereo, on);
				}
			}),
			Command::SetBackgroundMusic(on) => self.changing_path(|e| {
				e.config.background_music = on;
				if let Some(sink) = e.sink.as_mut() {
					// Turning it off hands back the audio it held, queued after what is pending.
					let start = e.pending.len();
					sink.background_music.set_enabled(on, &mut e.pending);
					sink.limit(&mut e.pending, start);
				}
			}),
			Command::SetLimiter(on) => self.changing_path(|e| {
				e.config.limiter = on;
				if let Some(sink) = e.sink.as_mut() {
					sink.limiter.set_enabled(on, &mut e.pending);
				}
			}),
			Command::SetRepeat(mode) => {
				if mode == self.repeat {
					return;
				}
				self.repeat = mode;
				// The track lined up after the current one may now be wrong; re-run the queue
				// logic, which replaces it if needed.
				if let Some(i) = self.current_index() {
					self.replan_queue(PlayingIndex::At(i));
				}
			}
		}
	}

	/// Tell the UI about the playing track's signal path if it differs from `before`.
	fn emit_if_path_changed(&self, before: Option<SignalPath>) {
		let after = self.audible_path();
		if after != before
			&& let Some(path) = after
		{
			self.emit(Event::PathChanged(path));
		}
	}

	/// Move on `count` tracks (`count` presses of Next that arrived together), opening only the
	/// track where that ends up. At the end of the queue it stops on the last track reachable.
	fn skip_forward(&mut self, count: usize) {
		// With "repeat one" the lined-up track is the same one; Next still moves on.
		let first = match self.repeat {
			RepeatMode::One => self.current_index().and_then(|i| self.step_forward(i)),
			_ => self.next_index(),
		};
		let Some(first) = first else {
			return;
		};
		let wrap = self.repeat == RepeatMode::All;
		let target = advance_index(first, count.saturating_sub(1), self.queue.len(), wrap);
		self.play_from(target.unwrap_or(first), None);
	}

	/// Go back `count` tracks (`count` presses of Previous that arrived together). Like a single
	/// press, the first one only restarts the track if it has played for more than 3 seconds.
	fn skip_back(&mut self, mut count: usize) {
		if self.current_id().is_none() {
			return;
		}
		if self.position().is_some_and(|p| p > Duration::from_secs(3)) {
			if count == 1 {
				self.restart_current_at(Duration::ZERO);
				return;
			}
			count -= 1;
		}
		if let Some(idx) = self.current_index() {
			self.play_from(idx.saturating_sub(count), None);
		} else if let Some(next) = self.next_index() {
			// The playing track was removed: go to the one before where it was.
			self.play_from(next.saturating_sub(count), None);
		}
	}

	/// The next queue entry after `index` when moving forward, wrapping with "repeat all".
	fn step_forward(&self, index: usize) -> Option<usize> {
		advance_index(index, 1, self.queue.len(), self.repeat == RepeatMode::All)
	}

	/// The entry that plays after `index` finishes, under the current repeat mode.
	fn successor(&self, index: usize) -> Option<usize> {
		match self.repeat {
			RepeatMode::One => Some(index),
			_ => self.step_forward(index),
		}
	}

	fn set_paused(&mut self, paused: bool) {
		let was = self.shared.paused.swap(paused, Ordering::Relaxed);
		if was != paused {
			self.emit(Event::Paused(paused));
		}
	}

	fn is_idle(&self) -> bool {
		self.decoding.is_none() && self.waiting.is_none() && self.audible.is_none()
	}

	/// The track the listener perceives as current: the audible one, or the one being decoded
	/// before it becomes audible (at startup).
	fn current_id(&self) -> Option<u64> {
		self.audible
			.as_ref()
			.map(|a| a.id)
			.or(self.decoding.as_ref().map(|d| d.id))
	}

	fn current_index(&self) -> Option<usize> {
		match &self.audible {
			Some(a) => a.index,
			None => self.decoding.as_ref().and_then(|d| d.index),
		}
	}

	fn current_path(&self) -> Option<PathBuf> {
		match &self.audible {
			Some(a) => Some(a.info.path.clone()),
			None => self.decoding.as_ref().map(|d| d.dec.info().path.clone()),
		}
	}

	/// Run `change` (which may alter what is done to the sound), then announce the signal path
	/// if that changed what the listener hears (see [`Event::PathChanged`]).
	fn changing_path(&mut self, change: impl FnOnce(&mut Self)) {
		let before = self.audible_path();
		change(self);
		self.emit_if_path_changed(before);
	}

	/// The track that follows the current one, if any.
	fn next_index(&self) -> Option<usize> {
		let current = self.current_id()?;
		if let Some(f) = self.follow {
			return Some(f);
		}
		if let Some(d) = self.decoding.as_ref().filter(|d| d.id != current) {
			return d.index;
		}
		if let Some((i, _)) = &self.waiting {
			return Some(*i);
		}
		self.current_index().and_then(|i| self.successor(i))
	}

	fn frames_played(&self) -> u64 {
		self.shared.frames_played.load(Ordering::Relaxed)
	}

	/// What the open output does to `info`'s samples right now. `None` if no output is open.
	fn signal_path(&self, info: &TrackInfo) -> Option<SignalPath> {
		let sink = self.sink.as_ref()?;
		let mut path = SignalPath::new(
			&info.spec,
			info.lossless,
			&sink.output.format,
			self.shared.volume(),
			self.exclusive_access,
		);
		path.replay_gain = self.replay_gain_factor(info) != 1.0;
		path.equalizer = self.config.equalizer.alters_audio();
		path.mono = self.config.mono && sink.output.format.channels == 2;
		// Mono leaves nothing for extra stereo to widen, so it isn't applied (or reported) then.
		path.extra_stereo = !self.config.mono
			&& self.config.extra_stereo.alters_audio()
			&& sink.output.format.channels == 2;
		path.background_music = sink.background_music.is_enabled();
		path.limiter = self.config.limiter;
		let sent = sink.output.format.sample_rate;
		path.server_resampling = self
			.server_rate
			.filter(|&rate| rate != sent)
			.map(|rate| (sent, rate));
		Some(path)
	}

	/// Tell the output whether the track it plays is bit-perfect, so it leaves out the short
	/// fades on pause, seek and skip that would change the samples (see
	/// [`output::Shared::bit_perfect`]).
	///
	/// That track is the one being heard, or, when nothing is heard yet (a track was just
	/// started), the one being decoded.
	fn tell_output_if_bit_perfect(&self) {
		let path = match (&self.audible, &self.decoding) {
			(Some(_), _) => self.audible_path(),
			(None, Some(d)) => self.signal_path(d.dec.info()),
			(None, None) => None,
		};
		let bit_perfect = path.is_some_and(|p| p.is_bit_perfect());
		self.shared
			.bit_perfect
			.store(bit_perfect, Ordering::Relaxed);
	}

	/// The signal path of the track being heard, if any.
	fn audible_path(&self) -> Option<SignalPath> {
		let audible = self.audible.as_ref()?;
		let mut path = self.signal_path(&audible.info)?;
		path.crossfade = audible.crossfade_until.is_some();
		Some(path)
	}

	/// What ReplayGain multiplies `info`'s samples by (`1.0` = unchanged).
	fn replay_gain_factor(&self, info: &TrackInfo) -> f32 {
		info.replay_gain.factor(self.config.replay_gain)
	}

	fn position(&self) -> Option<Duration> {
		let a = self.audible.as_ref()?;
		let Some(sink) = self.sink.as_ref() else {
			return self.resume_at;
		};
		let rate = sink.output.format.sample_rate as f64;
		let frames = self.frames_played().saturating_sub(a.start_frame);
		Some(a.base_pos + Duration::from_secs_f64(frames as f64 / rate))
	}

	/// Discard everything queued for output, including audio held inside the resampler.
	fn flush(&mut self) {
		// A setting changed just before this (in the same batch of commands) counts for how the
		// playing track is cut off.
		self.tell_output_if_bit_perfect();
		self.pending.clear();
		self.pending_off = 0;
		self.boundaries.clear();
		self.fade = None;
		// A crossfade being heard is cut short: the track now plays on its own.
		if self
			.audible
			.as_mut()
			.is_some_and(|a| a.crossfade_until.take().is_some())
			&& let Some(path) = self.audible_path()
		{
			self.emit(Event::PathChanged(path));
		}
		let Some(sink) = self.sink.as_mut() else {
			return;
		};
		if let Some(r) = sink.resampler.as_mut() {
			r.reset();
		}
		sink.equalizer.reset();
		sink.extra_stereo.reset();
		sink.background_music.reset();
		sink.limiter.reset();
		// Set before the request, so the output never sees a flushed, un-primed queue. `fill`
		// clears it once the new audio has a head start.
		self.shared.priming.store(true, Ordering::Release);
		let req = self.shared.flush_requested.fetch_add(1, Ordering::AcqRel) + 1;
		let started = Instant::now();
		let deadline = started + FLUSH_TIMEOUT;
		while self.shared.flush_done.load(Ordering::Acquire) < req && Instant::now() < deadline {
			std::thread::sleep(Duration::from_millis(1));
		}
		log_slow_flush(
			started.elapsed(),
			self.shared.flush_done.load(Ordering::Acquire) >= req,
		);
		self.frames_pushed = self.frames_played();
	}

	/// Forget every track: the one playing, the one being decoded and any lined up next.
	fn clear_tracks(&mut self) {
		self.decoding = None;
		self.waiting = None;
		self.held_tail = None;
		self.follow = None;
		self.audible = None;
		self.resume_at = None;
		self.ended_since_sound = 0;
	}

	fn stop(&mut self) {
		self.flush();
		self.clear_tracks();
		self.sink = None;
	}

	/// Start playing queue entry `index` (skipping unplayable files), optionally at `start`.
	fn play_from(&mut self, mut index: usize, start: Option<Duration>) {
		self.flush();
		self.clear_tracks();
		while index < self.queue.len() {
			release_other_preloads(&mut self.preloads, &self.queue[index]);
			match open_at(
				&mut self.preloads,
				&self.measured_gains,
				&self.queue[index],
				start,
			) {
				Ok((dec, pos)) => {
					self.start_track(Some(index), dec, pos);
					return;
				}
				Err(e) => {
					self.emit_file_error(self.queue[index].clone(), e);
					index += 1;
				}
			}
		}
		self.stop();
		self.emit(Event::QueueFinished);
	}

	/// Begin decoding `dec` as a new track instance, reconfiguring the output if its format
	/// differs. It becomes audible (and is announced) when playback reaches its first sample.
	fn start_track(&mut self, index: Option<usize>, dec: Decoder, base_pos: Duration) {
		self.next_id += 1;
		let id = self.next_id;
		if !self.ensure_sink(dec.info()) {
			if self.output_lost {
				self.wait_for_output(id, index, dec, base_pos);
			}
			return;
		}
		self.boundaries.push_back(Boundary {
			id,
			// Audio of the previous track still inside the resampler plays first.
			frame: self.frames_pushed
				+ self.pending_frames()
				+ self.resampler_backlog()
				+ self.effects_backlog(),
			index,
			info: dec.info().clone(),
			base_pos,
			crossfade_frames: 0,
		});
		self.decoding = Some(self.new_decoding(id, index, dec, base_pos));
	}

	/// A new [`Decoding`] for `dec`, decoded from `start`, with its silence skipper and
	/// crossfade tail hold set up for that position.
	fn new_decoding(
		&self,
		id: u64,
		index: Option<usize>,
		dec: Decoder,
		start: Duration,
	) -> Decoding {
		Decoding {
			id,
			index,
			gain: Glide::new(
				self.replay_gain_factor(dec.info()),
				dec.info().spec.sample_rate,
			),
			silence: self.silence_skipper(dec.info(), start),
			tail: self.tail_hold(dec.info(), start),
			dec,
		}
	}

	/// After a seek or a restart (which flushed the output), when the track being decoded
	/// continues from `pos`: if it is already audible it carries on from there without a new
	/// announcement; if not (startup), its boundary is added back, as the flush dropped it.
	fn continue_after_jump(&mut self, pos: Duration) {
		match self.audible.as_mut() {
			Some(a) => {
				a.base_pos = pos;
				a.start_frame = self.frames_pushed;
			}
			None => {
				if let Some(d) = &self.decoding {
					self.boundaries.push_back(Boundary {
						id: d.id,
						frame: self.frames_pushed,
						index: d.index,
						info: d.dec.info().clone(),
						base_pos: pos,
						crossfade_frames: 0,
					});
				}
			}
		}
	}

	/// Make sure the open output can play `info`'s format, reopening it if not.
	fn ensure_sink(&mut self, info: &TrackInfo) -> bool {
		let spec = info.spec;
		if self
			.sink
			.as_ref()
			.is_some_and(|s| s.source.is_compatible(&spec))
		{
			return true;
		}
		// The new stream's background music carries on from what the old one measured.
		let loudness = self.sink.as_ref().and_then(|s| s.background_music.memory());
		self.sink = None;
		if self.output_lost
			&& let Err(e) = self.find_output_again()
		{
			self.release_card();
			self.emit_error(None, e);
			return false;
		}
		match self.open_sink(spec) {
			Ok(mut sink) => {
				if let Some(memory) = loudness {
					sink.background_music.carry_on_from(memory);
				}
				self.sink = Some(sink);
				self.output_lost = false;
				true
			}
			Err(e) => {
				let device_gone = output::is_unknown_device(&e);
				if device_gone {
					// The same as losing it while playing: the caller remembers the track, and
					// pressing play looks for the device again.
					self.output_lost = true;
				}
				if self.output_lost {
					// Don't keep a card we can't play on from other programs.
					self.release_card();
				}
				if device_gone {
					log::warn!("opening the output failed: {e}");
					self.emit_error(None, lost_output_message(self.card_name()));
					self.set_paused(true);
				} else {
					self.emit_error(Some(info.path.clone()), e);
				}
				false
			}
		}
	}

	/// Re-decode the current track from `pos`, discarding everything buffered (including any
	/// pre-rolled next track). Works from the file path, so it's correct even if the track has
	/// moved in or been removed from the queue.
	fn restart_current_at(&mut self, pos: Duration) {
		let (Some(id), Some(path)) = (self.current_id(), self.current_path()) else {
			return;
		};
		let index = self.current_index();
		self.flush();
		self.decoding = None;
		self.waiting = None;
		self.held_tail = None;
		let (dec, actual) =
			match open_at(&mut self.preloads, &self.measured_gains, &path, Some(pos)) {
				Ok(v) => v,
				Err(e) => {
					self.emit_file_error(path, e);
					self.audible = None;
					match self.follow.take().or(index.map(|i| i + 1)) {
						Some(next) => self.play_from(next, None),
						None => self.stop(),
					}
					return;
				}
			};
		if !self.ensure_sink(dec.info()) {
			if self.output_lost {
				self.wait_for_output(id, index, dec, actual);
			}
			return;
		}
		self.resume_at = None;
		self.decoding = Some(self.new_decoding(id, index, dec, actual));
		self.continue_after_jump(actual);
	}

	/// A silence skipper for a track starting at `start`. Leading silence is only trimmed when
	/// the track plays from the beginning, not after a seek.
	fn silence_skipper(&self, info: &TrackInfo, start: Duration) -> SilenceSkipper {
		SilenceSkipper::new(
			self.config.skip_silence,
			start.is_zero(),
			self.output_channels(info),
			info.spec.sample_rate,
		)
	}

	/// A crossfade tail hold for a track decoded from `start`.
	fn tail_hold(&self, info: &TrackInfo, start: Duration) -> TailHold {
		TailHold::new(
			self.config.crossfade,
			start,
			info.duration,
			self.output_channels(info),
			info.spec.sample_rate,
		)
	}

	/// Channels after remapping: the open output's, or the file's when no output is open.
	fn output_channels(&self, info: &TrackInfo) -> usize {
		self.sink
			.as_ref()
			.map_or(info.spec.channels, |s| s.output.format.channels) as usize
	}

	/// Send `samples` (already remapped and with gain applied) on towards the output, through
	/// the resampler if there is one.
	fn push_to_pipeline(&mut self, samples: &[f32]) {
		if samples.is_empty() {
			return;
		}
		let Some(sink) = self.sink.as_mut() else {
			return;
		};
		let start = self.pending.len();
		let res = match sink.resampler.as_mut() {
			Some(r) => r.process(samples, &mut self.pending),
			None => {
				self.pending.extend_from_slice(samples);
				Ok(())
			}
		};
		self.apply_output_effects(start);
		if let Err(e) = res {
			self.emit_error(None, e);
		}
	}

	/// Run the output effects (the equalizer, extra stereo or mono, background music, then the
	/// limiter) on the samples added to `pending` from index `start` on. Called wherever audio
	/// enters `pending`, so every sample goes through them exactly once, at the output's sample
	/// rate. Background music and the limiter may hold some of the new samples back, so
	/// `pending` can end up shorter.
	fn apply_output_effects(&mut self, start: usize) {
		if let Some(sink) = self.sink.as_mut() {
			sink.equalizer.process(&mut self.pending[start..]);
			sink.extra_stereo.process(&mut self.pending[start..]);
			let ready = sink.background_music.process(&mut self.pending[start..]);
			self.pending.truncate(start + ready);
			sink.limit(&mut self.pending, start);
		}
	}

	/// Put a held tail (see [`HeldTail`]) to use once what follows it is known: crossfade it into
	/// the track that has just started decoding, or play it on its own if nothing follows. Keeps
	/// holding it while the next track still waits for the output to reopen.
	fn place_held_tail(&mut self) {
		if self.waiting.is_some() {
			return;
		}
		let Some(held) = self.held_tail.take() else {
			return;
		};
		// No output (it couldn't be reopened): there is nowhere to play the tail.
		let Some(sink) = self.sink.as_ref() else {
			return;
		};
		let rate = sink.source.sample_rate;
		let channels = sink.output.format.channels as usize;
		let tail = match held.convert(rate, channels) {
			Ok(tail) => tail,
			Err(e) => {
				self.emit_error(None, e);
				return;
			}
		};
		if self.decoding.is_some() {
			// The track that just started becomes audible where the fade begins.
			self.mark_crossfade(tail.len() / channels);
			self.fade = Some(Fade::new(tail, channels));
		} else {
			self.push_to_pipeline(&tail);
		}
	}

	/// Record on the track just lined up that it starts with a crossfade lasting `frames`
	/// frames of the source (converted here to output frames), so the signal path can say so.
	fn mark_crossfade(&mut self, frames: usize) {
		let Some(sink) = self.sink.as_ref() else {
			return;
		};
		let source_rate = u64::from(sink.source.sample_rate.max(1));
		let output_frames = frames as u64 * u64::from(sink.output.format.sample_rate) / source_rate;
		let next_id = self.decoding.as_ref().map(|d| d.id);
		if let Some(b) = self.boundaries.back_mut().filter(|b| Some(b.id) == next_id) {
			b.crossfade_frames = output_frames;
		}
	}

	/// Leading silence of track `id` was skipped: move its start position on by `frames` (at
	/// the file's `sample_rate`), so the position shown matches the file.
	fn skip_start(&mut self, id: u64, frames: u64, sample_rate: u32) {
		if frames == 0 || sample_rate == 0 {
			return;
		}
		let skipped = Duration::from_secs_f64(frames as f64 / f64::from(sample_rate));
		if let Some(b) = self.boundaries.iter_mut().find(|b| b.id == id) {
			b.base_pos += skipped;
		} else if let Some(a) = self.audible.as_mut().filter(|a| a.id == id) {
			a.base_pos += skipped;
		}
	}

	/// Open the output for `spec`. If the system no longer knows the device we looked up
	/// earlier, look it up again and retry for up to [`DEVICE_SETTLE_WAIT`].
	///
	/// macOS rearranges its devices for a moment when exclusive access to one ends, so a device
	/// looked up right after that may be gone by the time it is opened.
	fn open_sink(&mut self, spec: StreamSpec) -> Result<Sink> {
		let mut opened = self.try_open_sink(spec);
		let deadline = Instant::now() + DEVICE_SETTLE_WAIT;
		// The first retry comes straight away: often only our device was out of date.
		let mut pause = Duration::ZERO;
		while matches!(&opened, Err(e) if output::is_unknown_device(e)) && Instant::now() < deadline
		{
			std::thread::sleep(pause);
			pause = DEVICE_RETRY_PAUSE;
			if let Ok(device) = output::find_device(self.config.device.as_deref()) {
				log::info!("the output device changed; opening it again");
				self.device = device;
				opened = self.try_open_sink(spec);
			}
		}
		opened.map_err(|e| self.explain_busy(e))
	}

	/// If the exclusive card is held by another process, say who instead of a generic error.
	fn explain_busy(&self, err: Error) -> Error {
		#[cfg(target_os = "linux")]
		if let Some(card) = self
			.config
			.exclusive
			.as_deref()
			.and_then(|sel| crate::exclusive::resolve_card(sel).ok())
			&& let Some(h) = crate::exclusive::holder(card.index, card.device)
			&& h.pid != std::process::id()
		{
			return Error::DeviceBusy {
				device: card.to_string(),
				holder: Some(h.to_string()),
			};
		}
		// On macOS: another app holds the device in hog mode.
		#[cfg(target_os = "macos")]
		if self.config.exclusive.is_some()
			&& let Some(id) = self.config.device.as_deref()
			&& let Some(pid) = crate::coreaudio_exclusive::other_hog_owner(id)
		{
			let device =
				cpal::traits::DeviceTrait::description(&self.device).map(|d| d.to_string());
			return Error::DeviceBusy {
				device: device.unwrap_or_else(|_| id.to_string()),
				holder: Some(format!("process {pid}")),
			};
		}
		err
	}

	/// In exclusive mode, ask the system what the sound card was really set to and compare that
	/// with what we asked for. The stream must already be open.
	///
	/// Takes the format to change because on macOS the card's own sample format may hold fewer
	/// bits than the float samples we hand macOS; `format` then shows the card's, so the signal
	/// path judges bit-perfect by what really reaches the DAC.
	fn verify_device(&self, format: &mut OutputFormat) -> DeviceCheck {
		#[cfg(target_os = "linux")]
		if self.config.exclusive.is_some()
			&& let Some((card, device)) = self.config.device.as_deref().and_then(output::raw_output)
			&& let Some(actual) = crate::exclusive::hw_params(card, device)
		{
			if actual.matches(format) {
				log::info!("ALSA confirms the sound card is running at {actual}");
				return DeviceCheck::Confirmed;
			}
			self.emit_error(
				None,
				format!(
					"the sound card is running at {actual}, not the requested {format}; \
					 playback is not bit-perfect"
				),
			);
			return DeviceCheck::Mismatch;
		}
		#[cfg(target_os = "macos")]
		if self.config.exclusive.is_some()
			&& let Some(id) = self.config.device.as_deref()
			&& let Some((rate, actual)) = crate::coreaudio_exclusive::running_format(id)
		{
			use crate::physical_format::{narrower, runs_at};
			let card_format = actual.sample_format();
			if runs_at(rate, &actual, format.sample_rate, format.channels)
				&& let Some(card_format) = card_format
			{
				format.sample_format = narrower(format.sample_format, card_format);
				log::info!(
					"Core Audio confirms the sound card is running at {rate} Hz / {} ch / \
					 {card_format}",
					actual.channels
				);
				return DeviceCheck::Confirmed;
			}
			self.emit_error(
				None,
				format!(
					"the sound card is running at {rate} Hz / {} ch / {} bits, not the requested \
					 {format}; playback is not bit-perfect",
					actual.channels, actual.bits
				),
			);
			return DeviceCheck::Mismatch;
		}
		// Windows opens a card exclusively with exactly the format we ask for, or not at all.
		#[cfg(target_os = "windows")]
		if self.config.exclusive.is_some() {
			log::info!("Windows confirms the sound card is running at {format}");
			return DeviceCheck::Confirmed;
		}
		#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
		let _ = format;
		DeviceCheck::Unverified
	}

	/// Look now and then at the rate the sound server runs the sound card at, and tell the UI if
	/// that changes the signal path. It can change at any time: the server opens the card a
	/// moment after we start, and the user can switch to another output.
	fn watch_server_rate(&mut self) {
		if self.server_rate_checked.elapsed() < SERVER_RATE_INTERVAL {
			return;
		}
		self.server_rate_checked = Instant::now();
		let rate = self.read_server_rate();
		if rate != self.server_rate {
			let before = self.audible_path();
			self.server_rate = rate;
			self.emit_if_path_changed(before);
		}
	}

	/// The rate the sound server runs the sound card at. `None` if we can't tell or play past
	/// it. Always `None` on macOS, where opening a stream sets the device to the track's rate.
	///
	/// Windows accepts any rate and converts it without saying so to the one chosen in its sound
	/// settings, which is what cpal reports as the device's default.
	fn read_server_rate(&self) -> Option<u32> {
		#[cfg(target_os = "linux")]
		{
			let raw_card = self.config.device.as_deref().and_then(output::raw_output);
			(!self.exclusive_access && raw_card.is_none())
				.then(crate::exclusive::server_rate)
				.flatten()
		}
		#[cfg(not(target_os = "linux"))]
		{
			use cpal::traits::DeviceTrait;
			if !cfg!(target_os = "windows") || self.exclusive_access {
				return None;
			}
			let mixer = self.device.default_output_config().ok()?;
			Some(mixer.sample_rate())
		}
	}

	fn try_open_sink(&mut self, spec: StreamSpec) -> Result<Sink> {
		// Fresh counters for the new stream.
		self.shared.frames_played.store(0, Ordering::Relaxed);
		self.shared.underruns.store(0, Ordering::Relaxed);
		// A stop flushes (priming) and then drops the sink; a new stream starts fresh.
		self.shared.priming.store(false, Ordering::Release);
		self.underruns_logged = 0;
		self.frames_pushed = 0;
		// The server may pick another rate for the new stream.
		self.server_rate = None;
		let (mut output, producer) = self.open_output(&spec)?;
		let format = output.format;
		output.format.check = self.verify_device(&mut output.format);
		let resampler = if format.sample_rate != spec.sample_rate {
			log::warn!(
				"device can't run at {} Hz; resampling to {} Hz (not bit-perfect)",
				spec.sample_rate,
				format.sample_rate
			);
			Some(Resampler::new(
				spec.sample_rate,
				format.sample_rate,
				format.channels as usize,
			)?)
		} else {
			None
		};
		let equalizer = Equalizer::new(
			self.config.equalizer,
			format.sample_rate,
			format.channels as usize,
		);
		let extra_stereo = ExtraStereo::new(
			self.config.extra_stereo,
			self.config.mono,
			format.sample_rate,
			format.channels as usize,
		);
		let background_music = BackgroundMusic::new(
			self.config.background_music,
			format.sample_rate,
			format.channels as usize,
		);
		let limiter = Limiter::new(
			self.config.limiter,
			format.sample_rate,
			format.channels as usize,
		);
		Ok(Sink {
			output,
			producer,
			source: spec,
			resampler,
			equalizer,
			extra_stereo,
			background_music,
			limiter,
		})
	}

	/// Open the device and the ring buffer that feeds it. Exclusive mode talks to ALSA directly
	/// on Linux (so packed 24-bit works) and to WASAPI on Windows; everything else goes through cpal.
	fn open_output(&self, spec: &StreamSpec) -> Result<(Output, rtrb::Producer<f32>)> {
		#[cfg(target_os = "linux")]
		if let Some(name) = self.exclusive_pcm_name() {
			let (pcm, format) = crate::alsa_out::configure(name, spec)?;
			let (producer, consumer) = self.ring_buffer(&format);
			let output = Output::from_alsa(pcm, format, consumer, self.shared.clone());
			return Ok((output, producer));
		}
		#[cfg(target_os = "windows")]
		if self.config.exclusive.is_some()
			&& let Some(card) = &self.card
		{
			let stream = crate::wasapi_exclusive::WasapiStream::open(card, spec)?;
			let (producer, consumer) = self.ring_buffer(&stream.format());
			let output = Output::from_wasapi(stream, consumer, self.shared.clone());
			return Ok((output, producer));
		}
		let format = output::choose_format(&self.device, spec)?;
		let (producer, consumer) = self.ring_buffer(&format);
		let output = Output::open(&self.device, format, consumer, self.shared.clone())?;
		// On macOS, cpal has switched the device to the track's rate; now pick the DAC's own
		// sample format with the most bits at that rate.
		#[cfg(target_os = "macos")]
		if self.config.exclusive.is_some()
			&& let Some(id) = self.config.device.as_deref()
		{
			crate::coreaudio_exclusive::use_best_physical_format(
				id,
				format.sample_rate,
				format.channels,
			);
		}
		Ok((output, producer))
	}

	/// The queue between the engine and the output, sized from `buffer_ms`.
	fn ring_buffer(&self, format: &OutputFormat) -> (rtrb::Producer<f32>, rtrb::Consumer<f32>) {
		let capacity = (format.sample_rate as usize * format.channels as usize)
			* self.config.buffer_ms.max(50) as usize
			/ 1000;
		rtrb::RingBuffer::new(capacity)
	}

	/// In exclusive mode, the ALSA name of the raw card (`hw:CARD=<n>,DEV=<n>`): the device id set
	/// by `Player::new`, without its `alsa:` prefix.
	#[cfg(target_os = "linux")]
	fn exclusive_pcm_name(&self) -> Option<&str> {
		self.config.exclusive.as_ref()?;
		let name = self.config.device.as_deref()?.strip_prefix("alsa:")?;
		name.starts_with("hw:").then_some(name)
	}

	fn seek(&mut self, pos: Duration) {
		let Some(current) = self.current_id() else {
			return;
		};
		if self.resume_at.is_some() {
			// No output to play on yet: just move the place to continue from.
			self.resume_at = Some(pos);
			self.emit(Event::Position {
				position: pos,
				duration: self.audible.as_ref().and_then(|a| a.info.duration),
				underruns: 0,
			});
			return;
		}
		let decoding_current = self.decoding.as_ref().is_some_and(|d| d.id == current);
		if !decoding_current {
			// The decoder already moved on to the next track (gapless pre-roll), or finished.
			self.restart_current_at(pos);
			return;
		}
		self.flush();
		// Taken out while it seeks, so `self` stays free to use; it goes back in either way.
		let mut d = self.decoding.take().expect("checked above");
		let actual = match d.dec.seek(pos) {
			Ok(t) => t,
			Err(e) => {
				let path = d.dec.info().path.clone();
				self.decoding = Some(d);
				self.emit_file_error(path, e);
				return;
			}
		};
		// Fresh silence skipper and tail hold: anything held for a crossfade is from before
		// the seek.
		self.decoding = Some(self.new_decoding(d.id, d.index, d.dec, actual));
		self.continue_after_jump(actual);
	}

	/// Swap in an edited queue without interrupting the current track.
	fn update_queue(&mut self, paths: Vec<PathBuf>, playing: PlayingIndex) {
		self.queue = paths;
		self.replan_queue(playing);
	}

	/// Work out again which track follows the current one (after the queue or the repeat mode
	/// changed), and replace the one lined up if it is now wrong. `playing` says where the
	/// current track is in the queue.
	fn replan_queue(&mut self, playing: PlayingIndex) {
		self.follow = None;
		let Some(current) = self.current_id() else {
			// Nothing playing; a waiting decoder (if any) belongs to the old queue.
			self.waiting = None;
			self.held_tail = None;
			return;
		};
		let len = self.queue.len();
		let (new_index, next) = match playing {
			PlayingIndex::At(i) => (Some(i), self.successor(i).unwrap_or(len)),
			PlayingIndex::Removed { next } if next >= len && self.repeat == RepeatMode::All => {
				(None, 0)
			}
			PlayingIndex::Removed { next } => (None, next),
		};

		// Re-label everything that belongs to the current track instance.
		if let Some(a) = self.audible.as_mut().filter(|a| a.id == current) {
			a.index = new_index;
		}
		if let Some(d) = self.decoding.as_mut().filter(|d| d.id == current) {
			d.index = new_index;
		}
		for b in self.boundaries.iter_mut().filter(|b| b.id == current) {
			b.index = new_index;
		}

		if self.resume_at.is_some() {
			// The output is lost, so nothing is lined up; that happens once it is back.
			self.follow = new_index.is_none().then_some(next);
			return;
		}

		let expected_next = self.queue.get(next).cloned();
		let preroll_id = self
			.decoding
			.as_ref()
			.filter(|d| d.id != current)
			.map(|d| d.id);
		if let Some(pre_id) = preroll_id {
			// The next track's audio is already buffered behind the current one.
			let pre_path = self.decoding.as_ref().map(|d| d.dec.info().path.clone());
			if pre_path == expected_next {
				log::debug!("queue update: pre-rolled track still next, relabelled");
				if let Some(d) = self.decoding.as_mut() {
					d.index = Some(next);
				}
				for b in self.boundaries.iter_mut().filter(|b| b.id == pre_id) {
					b.index = Some(next);
				}
			} else {
				// Wrong track buffered: re-decode the current one from where it is now, which
				// drops the pre-roll. Costs a few milliseconds of re-buffering.
				let pos = self.position().unwrap_or_default();
				log::debug!(
					"queue update: wrong track pre-rolled, re-decoding current from {pos:?}"
				);
				if new_index.is_none() {
					self.follow = Some(next);
				}
				self.restart_current_at(pos);
			}
			return;
		}

		if let Some((i, dec)) = self.waiting.as_mut() {
			if Some(&dec.info().path) == expected_next.as_ref() {
				log::debug!("queue update: waiting track still next, relabelled");
				*i = next;
			} else {
				log::debug!("queue update: wrong track waiting, replacing it");
				self.waiting = None;
				self.open_next(next);
				// A tail held for the old waiting track goes to the new one instead.
				self.place_held_tail();
			}
			return;
		}

		if self.decoding.is_some() {
			log::debug!("queue update: current track still decoding, next = {next}");
			// Still decoding the current track; it continues at `next` when it ends.
			if new_index.is_none() {
				self.follow = Some(next);
			}
		} else {
			log::debug!("queue update: current track fully decoded, lining up {next}");
			// The current track is fully decoded and nothing follows yet (e.g. it was the last
			// one and tracks were just added after it).
			self.open_next(next);
		}
	}

	/// If the current track is fully decoded and nothing is lined up after it, line up the next.
	fn prepare_next(&mut self) {
		if self.decoding.is_none()
			&& self.waiting.is_none()
			&& self.resume_at.is_none()
			&& self.audible.is_some()
			&& let Some(next) = self.next_index()
		{
			self.follow = None;
			self.open_next(next);
		}
	}

	/// Line up queue entry `from` (skipping unplayable files) to follow the current track:
	/// gaplessly if its format matches the open output, otherwise after the output drains.
	/// Returns true if the next track continues gaplessly through the open output.
	fn open_next(&mut self, from: usize) -> bool {
		// Try each entry at most once; with "repeat all", wrap past the end.
		let len = self.queue.len();
		let wrap = self.repeat == RepeatMode::All;
		let candidates = (from..len).chain(if wrap { 0..from.min(len) } else { 0..0 });
		for from in candidates {
			match open_at(
				&mut self.preloads,
				&self.measured_gains,
				&self.queue[from],
				None,
			) {
				Ok((dec, _)) => {
					let compatible = self
						.sink
						.as_ref()
						.is_some_and(|s| s.source.is_compatible(&dec.info().spec));
					if compatible {
						self.start_track(Some(from), dec, Duration::ZERO);
					} else {
						self.waiting = Some((from, dec));
					}
					return compatible;
				}
				Err(e) => self.emit_file_error(self.queue[from].clone(), e),
			}
		}
		false
	}

	/// Output frames of earlier audio still inside the resampler (0 without one).
	fn resampler_backlog(&self) -> u64 {
		self.sink
			.as_ref()
			.and_then(|s| s.resampler.as_ref())
			.map_or(0, |r| r.pending_output_frames())
	}

	/// Output frames background music and the limiter are holding back while they look ahead.
	fn effects_backlog(&self) -> u64 {
		self.sink.as_ref().map_or(0, |s| {
			s.background_music.held_frames() + s.limiter.held_frames()
		})
	}

	fn pending_frames(&self) -> u64 {
		let ch = self
			.sink
			.as_ref()
			.map_or(1, |s| s.output.format.channels as usize);
		((self.pending.len() - self.pending_off) / ch) as u64
	}

	/// Move decoded audio into the ring buffer until it's full, then make sure the device runs.
	fn pump(&mut self) {
		self.fill();
		// Start only after the ring is primed (or the decoder is done), to avoid an initial
		// underrun.
		if let Some(sink) = self.sink.as_mut()
			&& let Err(e) = sink.output.start()
		{
			self.emit_error(None, e);
			self.stop();
		}
	}

	/// After a flush the output waits (see [`PRIME`]); let it go once enough audio is queued.
	fn end_priming_if_ready(&self) {
		if !self.shared.priming.load(Ordering::Acquire) {
			return;
		}
		let Some(sink) = self.sink.as_ref() else {
			return;
		};
		// The output plays nothing while priming, so everything pushed since the flush is queued.
		let buffered = self.frames_pushed.saturating_sub(self.frames_played());
		if prime_reached(buffered, sink.output.format.sample_rate) {
			self.shared.priming.store(false, Ordering::Release);
		}
	}

	fn fill(&mut self) {
		self.ring_full = false;
		loop {
			self.end_priming_if_ready();
			let Some(sink) = self.sink.as_mut() else {
				return;
			};
			let ch = sink.output.format.channels as usize;

			if self.pending_off < self.pending.len() {
				let (pushed, rest) = sink
					.producer
					.push_partial_slice(&self.pending[self.pending_off..]);
				self.pending_off += pushed.len();
				self.frames_pushed += (pushed.len() / ch) as u64;
				if !rest.is_empty() {
					self.ring_full = true;
					// A full queue is head start enough, however small the buffer setting.
					self.shared.priming.store(false, Ordering::Release);
					return;
				}
			}
			self.pending.clear();
			self.pending_off = 0;

			let Some(d) = self.decoding.as_mut() else {
				// Nothing more is coming (a very short track, or the end of the queue): don't
				// make the output wait for a head start that can't grow.
				self.shared.priming.store(false, Ordering::Release);
				return;
			};
			let src_ch = d.dec.info().spec.channels as usize;
			// Worked out per track, before resampling, so at a gapless join each track gets
			// its own gain from its first sample.
			d.gain
				.set(d.dec.info().replay_gain.factor(self.config.replay_gain));
			match d.dec.next_chunk() {
				Ok(Some(chunk)) => {
					self.stage.clear();
					remap_channels(chunk.samples, src_ch, ch, &mut self.stage);
					d.silence.apply(&mut self.stage);
					if !self.stage.is_empty() {
						self.ended_since_sound = 0;
					}
					let (id, skipped) = (d.id, d.silence.take_leading_skipped());
					let rate = d.dec.info().spec.sample_rate;
					apply_gain(&mut self.stage, ch, &mut d.gain);
					// Mix in the previous track's tail, then hold back this track's own.
					if let Some(fade) = self.fade.as_mut() {
						fade.mix(&mut self.stage);
						if fade.is_done() {
							self.fade = None;
						}
					}
					d.tail.apply(&mut self.stage);
					let res = match sink.resampler.as_mut() {
						// The whole chunk was skipped or held back: nothing to resample yet.
						Some(_) if self.stage.is_empty() => Ok(()),
						Some(r) => r.process(&self.stage, &mut self.pending),
						None => {
							std::mem::swap(&mut self.stage, &mut self.pending);
							Ok(())
						}
					};
					// `pending` was empty before this chunk, so all of it is new.
					self.apply_output_effects(0);
					self.skip_start(id, skipped, rate);
					if let Err(e) = res {
						self.emit_error(None, e);
						self.finish_decoder();
					}
				}
				Ok(None) => self.finish_decoder(),
				Err(e) => {
					let path = d.dec.info().path.clone();
					self.emit_file_error(path, e);
					self.finish_decoder();
				}
			}
		}
	}

	/// The current decoder hit end of stream: line up the next track.
	fn finish_decoder(&mut self) {
		let Some(mut d) = self.decoding.take() else {
			return;
		};
		let mut tail = d.tail.take();
		// This track ended before the fade into it was over (a very short track): the rest of
		// the previous track's tail plays after it.
		if let Some(fade) = self.fade.take() {
			tail.extend(fade.finish());
		}
		let crossfade = self.config.crossfade.is_some() && !tail.is_empty();
		if !crossfade {
			// Must be queued before the next track starts, which counts what is ahead of it.
			self.push_to_pipeline(&tail);
		}
		let mut next = match self.follow.take() {
			Some(next) => Some(next),
			None => d.index.and_then(|i| self.successor(i)),
		};
		self.ended_since_sound += 1;
		if next.is_some()
			&& queue_is_soundless(self.ended_since_sound, self.queue.len(), self.repeat)
		{
			// Repeating would go round for ever without filling the ring buffer, and `fill` only
			// returns (and lets the engine carry out commands) once that is full. Stop as at the
			// end of the queue.
			next = None;
			self.emit_error(None, soundless_message(self.config.skip_silence));
		}
		let continued = next.is_some_and(|next| self.open_next(next));
		if crossfade {
			if continued {
				// The next track becomes audible where the fade begins.
				let channels = self.output_channels(d.dec.info());
				self.mark_crossfade(tail.len() / channels);
				self.fade = Some(Fade::new(tail, channels));
			} else if self.waiting.is_some() {
				// The next track needs the output reopened (another sample rate or channel
				// count). Play a short fade-out so the old stream doesn't stop dead, and hold
				// the rest to fade into the next track once the new stream is open.
				let channels = self.output_channels(d.dec.info());
				let rate = d.dec.info().spec.sample_rate;
				let (head, held) = HeldTail::split(tail, channels, rate);
				self.push_to_pipeline(&head);
				self.held_tail = held;
			} else {
				// Nothing to fade into (end of the queue): play the tail as it is.
				self.push_to_pipeline(&tail);
			}
		}
		// When the next track carries straight on through the same output, the resampler keeps
		// running: flushing and resetting it at the join breaks the waveform, which is heard as
		// a click. Flush only when the stream really ends here (end of queue, a format change,
		// or the next file couldn't be opened).
		if !continued && let Some(r) = self.sink.as_mut().and_then(|s| s.resampler.as_mut()) {
			let start = self.pending.len();
			let res = r.flush(&mut self.pending);
			r.reset();
			self.apply_output_effects(start);
			if let Err(e) = res {
				self.emit_error(None, e);
			}
		}
		// Background music and the limiter hold back their last few milliseconds the same way;
		// hand them over after everything else (including what the resampler just flushed
		// through them).
		if !continued && let Some(sink) = self.sink.as_mut() {
			let start = self.pending.len();
			sink.background_music.drain(&mut self.pending);
			sink.limit(&mut self.pending, start);
			sink.limiter.drain(&mut self.pending);
		}
	}

	/// Housekeeping: track transitions, drain detection, position updates.
	fn tick(&mut self) {
		let Some(sink) = self.sink.as_ref() else {
			return;
		};
		let played = self.frames_played();

		while self.boundaries.front().is_some_and(|b| played >= b.frame) {
			let b = self.boundaries.pop_front().expect("checked");
			// Tracks removed from the queue before becoming audible aren't announced.
			// The path is worked out per track: tracks sharing one output stream gaplessly can
			// still differ in bit depth.
			if let Some(index) = b.index
				&& let Some(mut path) = self.signal_path(&b.info)
			{
				path.crossfade = b.crossfade_frames > 0;
				self.emit(Event::TrackStarted {
					index,
					info: Box::new(b.info.clone()),
					output: sink.output.format,
					path,
				});
			}
			self.audible = Some(Audible {
				id: b.id,
				index: b.index,
				info: b.info,
				start_frame: b.frame,
				base_pos: b.base_pos,
				crossfade_until: (b.crossfade_frames > 0).then(|| b.frame + b.crossfade_frames),
			});
			self.last_position = Instant::now() - POSITION_INTERVAL;
		}

		// The crossfade into the playing track is over: it now plays on its own.
		if self
			.audible
			.as_mut()
			.is_some_and(|a| a.crossfade_until.take_if(|end| played >= *end).is_some())
			&& let Some(path) = self.audible_path()
		{
			self.emit(Event::PathChanged(path));
		}

		let drained = self.decoding.is_none()
			&& self.pending_off >= self.pending.len()
			&& played >= self.frames_pushed;
		if drained {
			// Every sample has been handed to the output, but the sound card hasn't played the
			// last of them yet. Wait for it: closing or reopening the output now would cut off
			// the end of the track.
			if let Some(sink) = self.sink.as_ref() {
				sink.output.play_out();
			}
			self.audible = None;
			if let Some((index, dec)) = self.waiting.take() {
				self.start_track(Some(index), dec, Duration::ZERO);
				self.place_held_tail();
			} else {
				self.stop();
				self.emit(Event::QueueFinished);
			}
			return;
		}

		self.watch_server_rate();

		if self.last_position.elapsed() >= POSITION_INTERVAL
			&& let Some(position) = self.position()
			&& (!self.shared.paused.load(Ordering::Relaxed)
				|| self.last_sent_position != Some(position))
		{
			self.last_position = Instant::now();
			self.last_sent_position = Some(position);
			let underruns = self.shared.underruns.load(Ordering::Relaxed);
			self.log_new_underruns(underruns, position);
			self.emit(Event::Position {
				position,
				duration: self.audible.as_ref().and_then(|a| a.info.duration),
				underruns,
			});
		}
	}
}

/// How long to keep looking for an output device the system no longer knows (see
/// [`Engine::open_sink`]), and how long to wait between two tries.
const DEVICE_SETTLE_WAIT: Duration = Duration::from_secs(2);
const DEVICE_RETRY_PAUSE: Duration = Duration::from_millis(50);

/// How often the engine checks the sound server's rate (see [`Engine::watch_server_rate`]).
const SERVER_RATE_INTERVAL: Duration = Duration::from_millis(500);

/// How much audio the engine queues after a flush (skip, seek) before the output starts playing
/// again. Without it the new track plays straight out of an empty buffer, and one slow read
/// early in the track (a network share) is heard as a gap and logged as an underrun (AUD-128).
/// The cost: if the first reads are slow, the first note waits for them, up to this much.
const PRIME: Duration = Duration::from_millis(250);

/// True once `buffered_frames` queued at `sample_rate` Hz make up at least [`PRIME`].
fn prime_reached(buffered_frames: u64, sample_rate: u32) -> bool {
	buffered_frames * 1000 >= PRIME.as_millis() as u64 * u64::from(sample_rate)
}

/// How long a flush (track change, seek, stop) waits for the output to confirm it has thrown
/// away the queued audio.
const FLUSH_TIMEOUT: Duration = Duration::from_millis(500);

/// A flush confirmed slower than this is logged. The output normally answers within one
/// period (about 20 ms).
const SLOW_FLUSH: Duration = Duration::from_millis(50);

/// Diagnostic: log a flush that took long enough to be heard as a gap. `confirmed` is false
/// when the output never answered and the engine gave up at [`FLUSH_TIMEOUT`].
fn log_slow_flush(waited: Duration, confirmed: bool) {
	if !confirmed {
		log::warn!(
			"flush: the audio output didn't confirm within {} ms; carrying on anyway",
			FLUSH_TIMEOUT.as_millis()
		);
	} else if waited > SLOW_FLUSH {
		log::warn!(
			"flush: the audio output took {} ms to confirm",
			waited.as_millis()
		);
	}
}

/// What the user is told when the output stops working. `card` is the exclusive card's name.
fn lost_output_message(card: Option<&str>) -> String {
	format!(
		"{} was disconnected or stopped working. Playback is paused; press play to continue.",
		card.unwrap_or("The sound output")
	)
}

/// Whether nothing else can mix into what we play. `asked`: exclusive mode is on. `card_taken`:
/// the card was handed to us (the D-Bus reservation on Linux, hog mode on macOS).
///
/// If macOS refuses hog mode, playback carries on through Core Audio's mixer, so it isn't
/// exclusive. On Linux a refused reservation doesn't matter: we only ever open the raw card,
/// which either fails or bypasses the sound server. Windows is the same: opening the card
/// exclusively works or fails.
fn has_exclusive_access(asked: bool, card_taken: bool, macos: bool) -> bool {
	asked && (card_taken || !macos)
}

/// Multiply every sample of `channels` interleaved channels by `gain`. A gain resting at exactly
/// 1.0 leaves the samples untouched, so bit-perfect playback is kept when ReplayGain is off or a
/// file has no ReplayGain tags.
fn apply_gain(samples: &mut [f32], channels: usize, gain: &mut Glide) {
	for frame in samples.chunks_mut(channels.max(1)) {
		if !gain.is_moving() && gain.target() == 1.0 {
			return;
		}
		let factor = gain.next_frame();
		for s in frame {
			*s *= factor;
		}
	}
}

/// Open `path`, seeking to `start`. Returns the decoder and the position it starts at.
/// The decoder reads from the file straight away, and from memory as soon as the background copy
/// in `preloads` has reached the bytes it needs (starting that copy if there isn't one yet).
/// ReplayGain values the file's tags lack are filled in from `measured_gains`.
///
/// This takes the two engine fields it needs rather than the whole engine, so callers can pass
/// a path borrowed from `self.queue` at the same time.
fn open_at(
	preloads: &mut Vec<Preload>,
	measured_gains: &HashMap<PathBuf, ReplayGainTags>,
	path: &Path,
	start: Option<Duration>,
) -> Result<(Decoder, Duration)> {
	let mut dec = Decoder::open_preloaded(path, preload_for(preloads, path))?;
	if let Some(measured) = measured_gains.get(path) {
		dec.fill_missing_replay_gain(measured);
	}
	let pos = match start {
		Some(pos) => dec.seek(pos)?,
		None => Duration::ZERO,
	};
	Ok((dec, pos))
}

/// Drop every background copy in `preloads` except the one for `path`, which tells their loader
/// threads to stop. Opening a track can take many seconds on a slow network share, and the
/// engine can't clean up while it waits: without this, the copy of the track we just left would
/// keep filling the link and slow the open down further.
/// How far copying a track into memory has got (see [`Preload`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemoryCopy {
	/// No copy of this track exists: it hasn't started yet, or it was dropped.
	NotStarted,
	/// The copy is running; parts not yet copied are still read from the disk or network.
	InProgress,
	/// The copy has stopped: normally complete, but it also stops if the file is too large or a
	/// read failed (both logged separately).
	Finished,
}

/// How far `path` has been copied into memory, going by `preloads`.
fn memory_copy_state(preloads: &[Preload], path: &Path) -> MemoryCopy {
	match preloads.iter().find(|p| p.path() == path) {
		None => MemoryCopy::NotStarted,
		Some(p) if p.is_finished() => MemoryCopy::Finished,
		Some(_) => MemoryCopy::InProgress,
	}
}

/// True once every track that would be played has been tried and none gave any sound, because they
/// are all silent (and skip silence is on), empty or broken. `ended` is how many tracks have ended
/// since the last sound.
///
/// The first of them may have been started part-way in, past its sound, so it gets another try from
/// its beginning: that takes one track more than there are to play.
fn queue_is_soundless(ended: usize, queue_len: usize, repeat: RepeatMode) -> bool {
	let to_play = match repeat {
		RepeatMode::One => 1,
		_ => queue_len,
	};
	ended > to_play
}

/// What the user is told when playback stops because of [`queue_is_soundless`].
fn soundless_message(skip_silence: bool) -> &'static str {
	if skip_silence {
		"Playback stopped: there is only silence to play, and Skip silence is on"
	} else {
		"Playback stopped: there is no sound in any of the tracks to play"
	}
}

/// The warning logged when the output had to play silence. Besides the count, it says what led
/// up to it:
/// - `longest engine pass in the last second`: a pass close to or over the buffer length means
///   the engine itself stalled (a slow read or a slow track open) and stopped refilling the
///   buffer. If every pass was short, look outside the engine (the output side or the system).
/// - `... s into <file>`: an underrun in the first few seconds of a track on a network share may
///   come from the stretch before the memory copy starts (see `preload.rs`).
/// - `memory copy`: if `finished`, the disk or network can no longer be what held things up.
fn underrun_message(
	underruns: u64,
	buffer_ms: u32,
	longest_pass: Duration,
	position: Duration,
	file_name: &str,
	copy: MemoryCopy,
) -> String {
	let copy = match copy {
		MemoryCopy::NotStarted => "not started",
		MemoryCopy::InProgress => "in progress",
		MemoryCopy::Finished => "finished",
	};
	format!(
		"output ran short and played silence (underruns since the output opened: {underruns}; \
		 buffer {buffer_ms} ms; longest engine pass in the last second: {} ms; \
		 {:.1} s into {file_name}; memory copy: {copy})",
		longest_pass.as_millis(),
		position.as_secs_f64(),
	)
}

fn release_other_preloads(preloads: &mut Vec<Preload>, path: &Path) {
	preloads.retain(|p| p.path() == path);
}

/// The background copy of `path` in `preloads`, starting one if there is none.
fn preload_for<'a>(preloads: &'a mut Vec<Preload>, path: &Path) -> &'a Preload {
	let index = match preloads.iter().position(|p| p.path() == path) {
		Some(index) => index,
		None => {
			preloads.push(Preload::start(path));
			preloads.len() - 1
		}
	};
	&preloads[index]
}

/// Where moving `steps` entries forward from `index` lands in a queue of `len` entries. With
/// `wrap` (repeat all) it wraps round to the start; without, it stops on the last entry.
/// `None` if it cannot move at all (already at the end, no wrapping, or an empty queue).
fn advance_index(index: usize, steps: usize, len: usize, wrap: bool) -> Option<usize> {
	if len == 0 {
		return None;
	}
	if wrap {
		return Some((index + steps) % len);
	}
	let last = len - 1;
	if index >= last {
		return None;
	}
	Some((index + steps).min(last))
}

/// How many commands at the start of `commands` are the same Next or Previous press, or 1 for
/// any other command. Those presses can be carried out as one jump.
fn skip_run_length(commands: &[Command]) -> usize {
	let same = |c: &Command| {
		matches!(
			(&commands[0], c),
			(Command::Next, Command::Next) | (Command::Previous, Command::Previous)
		)
	};
	if !same(&commands[0]) {
		return 1;
	}
	commands.iter().take_while(|c| same(c)).count()
}

/// Drops every seek that is immediately followed by another seek: only the last of a run of
/// seeks matters, and each one costs a buffer flush and a decoder jump. Everything else, and
/// the order of what is kept, is unchanged.
fn coalesce_seeks(commands: Vec<Command>) -> Vec<Command> {
	let mut kept: Vec<Command> = Vec::with_capacity(commands.len());
	for cmd in commands {
		if matches!(cmd, Command::Seek(_)) && matches!(kept.last(), Some(Command::Seek(_))) {
			kept.pop();
		}
		kept.push(cmd);
	}
	kept
}

#[cfg(test)]
mod tests {
	use super::*;

	fn seek(secs: u64) -> Command {
		Command::Seek(Duration::from_secs(secs))
	}

	/// A short description of each command, for comparing results.
	fn names(commands: &[Command]) -> Vec<String> {
		commands
			.iter()
			.map(|c| match c {
				Command::Seek(d) => format!("seek {}", d.as_secs()),
				Command::Play => "play".into(),
				Command::Next => "next".into(),
				other => format!("{other:?}"),
			})
			.collect()
	}

	// The helpers below serve only tests that play on a real output or need an ALSA card, and so
	// run on Linux only. Anywhere else they would be unused code.

	/// Run the engine's loop by hand until `done` says so.
	#[cfg(target_os = "linux")]
	fn run_until(engine: &mut Engine, what: &str, done: impl Fn(&Engine) -> bool) {
		let deadline = Instant::now() + Duration::from_secs(5);
		while !done(engine) {
			assert!(Instant::now() < deadline, "timed out: {what}");
			engine.check_output();
			engine.tell_output_if_bit_perfect();
			engine.pump();
			engine.tick();
			std::thread::sleep(Duration::from_millis(5));
		}
	}

	/// An engine on the default output, silent, playing test files, and its events.
	#[cfg(target_os = "linux")]
	fn silent_engine() -> (Engine, Receiver<Event>) {
		let (events, received) = crossbeam_channel::unbounded();
		let config = PlayerConfig {
			volume: 0.0,
			..Default::default()
		};
		let device = output::find_device(None).expect("an output device");
		let engine = Engine::new(device, config, None, None, events, Arc::default());
		(engine, received)
	}

	#[cfg(target_os = "linux")]
	fn test_file(name: &str) -> PathBuf {
		let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
			.join("../../test-audio")
			.join(name);
		assert!(path.exists(), "run scripts/gen-test-audio.sh first");
		path
	}

	#[cfg(target_os = "linux")]
	fn errors(events: &Receiver<Event>) -> Vec<String> {
		events
			.try_iter()
			.filter_map(|e| match e {
				Event::Error { message, .. } => Some(message),
				_ => None,
			})
			.collect()
	}

	/// Background music and the limiter hold audio back. Switching them at any time must not
	/// lose or add a sample, nor move the point where the next track starts.
	#[test]
	#[cfg(target_os = "linux")] // uses the helpers above
	#[ignore = "needs an audio output device"]
	fn effects_that_hold_audio_back_keep_every_sample() {
		// Play the end of one track into another; returns where the second started and ended.
		let play = |switches: Vec<Command>| {
			let (mut engine, _events) = silent_engine();
			engine.handle(Command::SetQueue {
				paths: vec![test_file("wav_16_44k.wav"), test_file("flac_16_44k.flac")],
				start: 0,
				position: Some(Duration::from_secs(4)),
			});
			for command in switches {
				let until = engine.frames_pushed + 20_000;
				run_until(&mut engine, "a switch", |e| e.frames_pushed >= until);
				engine.handle(command);
			}
			run_until(&mut engine, "the second track", |e| {
				e.audible.as_ref().is_some_and(|a| a.index == Some(1))
			});
			let start = engine.audible.as_ref().expect("checked").start_frame;
			for _ in 0..3 {
				// The track is longer than `run_until` waits, so go in steps.
				let until = engine.frames_pushed + 80_000;
				run_until(&mut engine, "the end", |e| {
					e.frames_pushed >= until || (e.decoding.is_none() && e.pending_frames() == 0)
				});
			}
			assert!(engine.decoding.is_none(), "played to the end");
			(start, engine.frames_pushed)
		};
		let plain = play(Vec::new());
		let switched = play(vec![
			Command::SetLimiter(true),
			Command::SetBackgroundMusic(true),
			Command::SetBackgroundMusic(false),
			Command::SetLimiter(false),
			Command::SetBackgroundMusic(true),
			Command::SetLimiter(true),
		]);
		assert_eq!(switched, plain);
	}

	/// A chained Ogg file plays on past its first recording, and a surround file plays at all.
	#[test]
	#[cfg(target_os = "linux")] // uses the helpers above
	#[ignore = "needs an audio output device"]
	fn chained_and_surround_opus_play_through_the_engine() {
		let (mut engine, events) = silent_engine();
		engine.handle(Command::SetQueue {
			paths: vec![
				test_file("chained_48k.opus"),
				test_file("opus_5_1_48k.opus"),
			],
			start: 0,
			position: Some(Duration::from_millis(4_500)),
		});
		run_until(&mut engine, "the second recording", |e| {
			e.position().is_some_and(|p| p.as_secs_f64() > 5.5)
		});
		assert_eq!(engine.current_index(), Some(0), "still the same track");
		engine.handle(Command::Seek(Duration::from_secs(9)));
		run_until(&mut engine, "the surround file", |e| {
			e.audible.as_ref().is_some_and(|a| a.index == Some(1))
		});
		assert_eq!(errors(&events), Vec::<String>::new());
	}

	#[test]
	fn a_queue_is_soundless_once_every_track_was_tried_from_its_start() {
		// Three tracks: the first may have been resumed near its end, so it is tried again.
		assert!(!queue_is_soundless(3, 3, RepeatMode::All));
		assert!(queue_is_soundless(4, 3, RepeatMode::All));
		// Repeating one track of many only tries that one again.
		assert!(!queue_is_soundless(1, 3, RepeatMode::One));
		assert!(queue_is_soundless(2, 3, RepeatMode::One));
	}

	/// With repeat on, tracks that skip silence leaves nothing of used to go round for ever: the
	/// engine never got to the next command, not even the one to quit.
	#[test]
	#[cfg(target_os = "linux")] // uses the helpers above
	#[ignore = "needs an audio output device"]
	fn repeating_only_silence_stops_instead_of_freezing() {
		let silence = std::env::temp_dir().join("audious-test-only-silence.wav");
		write_silence(&silence, 2);
		let sound = test_file("wav_16_44k.wav");
		let play = |paths: Vec<PathBuf>, repeat: RepeatMode, position: Option<Duration>| {
			let (mut engine, events) = silent_engine();
			engine.handle(Command::SetSkipSilence(true));
			engine.handle(Command::SetRepeat(repeat));
			engine.handle(Command::SetQueue {
				paths,
				start: 0,
				position,
			});
			(engine, events)
		};

		for repeat in [RepeatMode::One, RepeatMode::All] {
			let (mut engine, events) = play(vec![silence.clone(); 3], repeat, None);
			run_until(&mut engine, "the stop", Engine::is_idle);
			let events: Vec<Event> = events.try_iter().collect();
			assert!(matches!(events.last(), Some(Event::QueueFinished)));
			let told = events.iter().filter(|e| matches!(e, Event::Error { .. }));
			assert_eq!(told.count(), 1, "says why, once");
		}

		// One track with sound among the silent ones keeps the queue going round.
		let paths = vec![silence.clone(), sound, silence.clone()];
		let (mut engine, events) = play(paths, RepeatMode::All, None);
		for _ in 0..3 {
			// The track is longer than `run_until` waits, so go in steps.
			let until = engine.frames_pushed + 150_000;
			run_until(&mut engine, "more sound", |e| e.frames_pushed >= until);
		}
		assert_eq!(errors(&events), Vec::<String>::new());
		let _ = std::fs::remove_file(silence);
	}

	/// A card that isn't there, for a lost output that can't be found again.
	#[cfg(target_os = "linux")]
	fn missing_card() -> Card {
		Card {
			index: 250,
			id: "Gone".into(),
			name: "Unplugged DAC".into(),
			device: 0,
		}
	}

	#[test]
	#[cfg(target_os = "linux")] // builds an ALSA card by hand
	#[ignore = "needs an audio output device"]
	fn a_lost_output_pauses_and_continues_where_it_was() {
		let (mut engine, events) = silent_engine();
		engine.handle(Command::SetQueue {
			paths: vec![test_file("wav_16_44k.wav"), test_file("flac_24_96k.flac")],
			start: 0,
			position: Some(Duration::from_secs(1)),
		});
		let past =
			|secs: f64| move |e: &Engine| e.position().is_some_and(|p| p.as_secs_f64() > secs);
		run_until(&mut engine, "playing", past(1.3));

		let before = engine.position().expect("playing");
		engine
			.sink
			.as_ref()
			.expect("open")
			.output
			.simulate_failure();
		engine.check_output();
		assert!(engine.sink.is_none() && engine.shared.paused.load(Ordering::Relaxed));
		let at = engine.position().expect("remembered");
		assert!(at >= before && at < before + Duration::from_millis(200));
		assert_eq!(errors(&events), [lost_output_message(None)], "said once");

		// Still unplugged: pressing play explains, and stays paused at the same place.
		engine.card = Some(missing_card());
		engine.handle(Command::TogglePause);
		assert!(engine.sink.is_none() && engine.shared.paused.load(Ordering::Relaxed));
		let told = errors(&events);
		assert!(
			told.len() == 1 && told[0].contains("Unplugged DAC isn't connected"),
			"{told:?}"
		);
		assert_eq!(engine.position(), Some(at));

		// Seeking needs no output.
		engine.handle(Command::Seek(Duration::from_secs(2)));
		assert_eq!(engine.position(), Some(Duration::from_secs(2)));

		// Plugged back in.
		engine.card = None;
		engine.handle(Command::TogglePause);
		assert!(!engine.shared.paused.load(Ordering::Relaxed));
		run_until(&mut engine, "playing again", past(2.3));
		assert_eq!(engine.current_index(), Some(0));
		assert!(engine.position().is_some_and(|p| p.as_secs_f64() < 3.0));
		assert_eq!(errors(&events), Vec::<String>::new());
	}

	/// Plays silence on a real card in exclusive mode, so name the card to use:
	/// `AUDIOUS_TEST_CARD=USB cargo test -p audious-core --lib -- --ignored exclusive_card`
	#[test]
	#[cfg(target_os = "linux")] // uses the ALSA card directly
	#[ignore = "needs a sound card, named in AUDIOUS_TEST_CARD"]
	fn a_lost_exclusive_card_is_released_and_taken_again() {
		let Ok(selector) = std::env::var("AUDIOUS_TEST_CARD") else {
			eprintln!("skipping: set AUDIOUS_TEST_CARD");
			return;
		};
		let (events, received) = crossbeam_channel::unbounded();
		let card = card_api::resolve_card(&selector).expect("the card");
		let config = PlayerConfig {
			device: Some(card.device_id()),
			exclusive: Some(selector),
			..Default::default()
		};
		let hold = hold_card(Some(&card), &events);
		let device = output::find_device(config.device.as_deref()).expect("its device");
		let mut engine = Engine::new(device, config, Some(card), hold, events, Arc::default());
		// Silence, but at full volume, so that playback counts as bit-perfect.
		let silence = std::env::temp_dir().join("audious-test-silence.wav");
		write_silence(&silence, 3);
		engine.handle(Command::SetQueue {
			paths: vec![silence.clone()],
			start: 0,
			position: None,
		});
		let bit_perfect = |e: &Engine| {
			e.position().is_some_and(|p| p > Duration::from_millis(300))
				&& e.audible_path().is_some_and(|p| p.is_bit_perfect())
		};
		run_until(&mut engine, "playing", bit_perfect);

		engine
			.sink
			.as_ref()
			.expect("open")
			.output
			.simulate_failure();
		engine.check_output();
		assert!(engine.card_hold.is_none(), "others may use the card now");

		engine.handle(Command::Play);
		assert!(engine.card_hold.is_some(), "taken again");
		run_until(&mut engine, "playing again", bit_perfect);
		assert_eq!(errors(&received).len(), 1, "only the loss was reported");
		let _ = std::fs::remove_file(silence);
	}

	/// Write a 16-bit 44.1 kHz stereo WAV file of `seconds` of silence.
	#[cfg(target_os = "linux")]
	fn write_silence(path: &Path, seconds: u32) {
		let data = seconds * 44_100 * 4;
		let mut wav = Vec::new();
		wav.extend_from_slice(b"RIFF");
		wav.extend_from_slice(&(36 + data).to_le_bytes());
		wav.extend_from_slice(b"WAVEfmt ");
		wav.extend_from_slice(&16u32.to_le_bytes());
		wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
		wav.extend_from_slice(&2u16.to_le_bytes()); // channels
		wav.extend_from_slice(&44_100u32.to_le_bytes());
		wav.extend_from_slice(&(44_100u32 * 4).to_le_bytes()); // bytes per second
		wav.extend_from_slice(&4u16.to_le_bytes()); // bytes per frame
		wav.extend_from_slice(&16u16.to_le_bytes()); // bits
		wav.extend_from_slice(b"data");
		wav.extend_from_slice(&data.to_le_bytes());
		wav.resize(wav.len() + data as usize, 0);
		std::fs::write(path, wav).expect("write the test file");
	}

	#[test]
	#[cfg(target_os = "linux")] // builds an ALSA card by hand
	#[ignore = "needs an audio output device"]
	fn a_track_picked_while_the_output_is_lost_plays_once_it_is_back() {
		let (mut engine, events) = silent_engine();
		engine.handle(Command::SetQueue {
			paths: vec![test_file("wav_16_44k.wav"), test_file("flac_24_96k.flac")],
			start: 0,
			position: None,
		});
		run_until(&mut engine, "playing", |e| e.audible.is_some());
		engine
			.sink
			.as_ref()
			.expect("open")
			.output
			.simulate_failure();
		engine.check_output();

		engine.card = Some(missing_card());
		engine.handle(Command::Next);
		engine.handle(Command::Play);
		assert!(engine.shared.paused.load(Ordering::Relaxed));

		engine.card = None;
		engine.handle(Command::Play);
		run_until(&mut engine, "second track", |e| {
			e.audible.as_ref().is_some_and(|a| a.index == Some(1))
		});
		assert!(events.try_iter().any(
			|e| matches!(e, Event::TrackStarted { index: 1, output, .. } if output.sample_rate == 96_000)
		));
	}

	#[test]
	fn exclusive_access_on_macos_needs_the_card_to_be_taken() {
		let (linux, macos) = (false, true);
		assert!(has_exclusive_access(true, true, macos));
		assert!(!has_exclusive_access(true, false, macos));
		// The raw ALSA card is exclusive by itself.
		assert!(has_exclusive_access(true, true, linux));
		assert!(has_exclusive_access(true, false, linux));
		// Shared mode never is.
		assert!(!has_exclusive_access(false, false, macos));
		assert!(!has_exclusive_access(false, false, linux));
	}

	#[test]
	fn starting_a_track_releases_the_copies_of_other_tracks() {
		let wait = Duration::from_secs(60);
		let keep = Path::new("/nonexistent/keep.flac");
		let mut preloads = vec![
			Preload::start_after(Path::new("/nonexistent/old.flac"), wait),
			Preload::start_after(keep, wait),
			Preload::start_after(Path::new("/nonexistent/next.flac"), wait),
		];
		release_other_preloads(&mut preloads, keep);
		let left: Vec<&Path> = preloads.iter().map(Preload::path).collect();
		assert_eq!(left, [keep]);
	}

	#[test]
	fn priming_ends_once_a_quarter_second_is_queued() {
		// 250 ms at 48 kHz is 12 000 frames.
		assert!(!prime_reached(0, 48_000));
		assert!(!prime_reached(11_999, 48_000));
		assert!(prime_reached(12_000, 48_000));
		// The same time at a higher rate needs proportionally more frames.
		assert!(!prime_reached(12_000, 96_000));
		assert!(prime_reached(24_000, 96_000));
	}

	#[test]
	fn gain_scales_samples_and_unity_leaves_them_alone() {
		let mut samples = [0.5, -0.25, 1.0];
		apply_gain(&mut samples, 1, &mut Glide::new(1.0, 48_000));
		assert_eq!(samples, [0.5, -0.25, 1.0]);
		apply_gain(&mut samples, 1, &mut Glide::new(0.5, 48_000));
		assert_eq!(samples, [0.25, -0.125, 0.5]);
	}

	#[test]
	fn a_changed_gain_glides_in_and_out_without_a_jump() {
		let mut gain = Glide::new(1.0, 48_000);
		// Steady stereo, so any change between frames comes from the gain.
		let mut samples = vec![0.5; 2 * 4_800];
		// Change it part way, so the step from the old gain to the new one is in view.
		let (before, after) = samples.split_at_mut(2 * 100);
		apply_gain(before, 2, &mut gain);
		gain.set(0.4);
		apply_gain(after, 2, &mut gain);
		assert_eq!(samples.last(), Some(&0.2));
		let biggest_step = |samples: &[f32]| {
			let steps = samples.windows(3).map(|w| (w[2] - w[0]).abs());
			steps.fold(0.0, f32::max)
		};
		assert!(biggest_step(&samples) < 0.001);
		assert!(samples.as_chunks::<2>().0.iter().all(|[l, r]| l == r));

		// Back to 1.0, the samples end up untouched again.
		samples.fill(0.5);
		let (before, after) = samples.split_at_mut(2 * 100);
		apply_gain(before, 2, &mut gain);
		gain.set(1.0);
		apply_gain(after, 2, &mut gain);
		assert!(biggest_step(&samples) < 0.001);
		assert!(samples[2 * 2_100..].iter().all(|&s| s == 0.5));
	}

	#[test]
	fn a_run_of_seeks_becomes_the_last_one() {
		let kept = coalesce_seeks(vec![seek(5), seek(10), seek(15)]);
		assert_eq!(names(&kept), ["seek 15"]);
	}

	#[test]
	fn seeks_around_other_commands_are_kept() {
		let kept = coalesce_seeks(vec![
			seek(5),
			Command::Next,
			seek(10),
			seek(20),
			Command::Play,
		]);
		assert_eq!(names(&kept), ["seek 5", "next", "seek 20", "play"]);
	}

	#[test]
	fn nothing_to_coalesce_leaves_the_batch_alone() {
		let kept = coalesce_seeks(vec![Command::Play, seek(3)]);
		assert_eq!(names(&kept), ["play", "seek 3"]);
	}

	#[test]
	fn advancing_stops_at_the_end_without_repeat() {
		assert_eq!(advance_index(1, 1, 5, false), Some(2));
		assert_eq!(advance_index(1, 10, 5, false), Some(4));
		assert_eq!(advance_index(4, 1, 5, false), None);
		assert_eq!(advance_index(0, 1, 0, false), None);
	}

	#[test]
	fn advancing_wraps_with_repeat_all() {
		assert_eq!(advance_index(4, 1, 5, true), Some(0));
		assert_eq!(advance_index(3, 4, 5, true), Some(2));
		assert_eq!(advance_index(0, 1, 0, true), None);
	}

	#[test]
	fn a_run_of_skips_is_counted_and_stops_at_a_different_command() {
		let batch = [
			Command::Next,
			Command::Next,
			Command::Next,
			Command::Previous,
			Command::Play,
		];
		assert_eq!(skip_run_length(&batch), 3);
		assert_eq!(skip_run_length(&batch[3..]), 1);
		assert_eq!(skip_run_length(&batch[4..]), 1);
	}

	#[test]
	fn underrun_message_names_what_led_up_to_it() {
		let message = underrun_message(
			1,
			500,
			Duration::from_millis(640),
			Duration::from_millis(400),
			"01 Intro.flac",
			MemoryCopy::NotStarted,
		);
		assert_eq!(
			message,
			"output ran short and played silence (underruns since the output opened: 1; \
			 buffer 500 ms; longest engine pass in the last second: 640 ms; \
			 0.4 s into 01 Intro.flac; memory copy: not started)"
		);
	}

	#[test]
	fn underrun_message_shows_each_memory_copy_state() {
		let ending = |copy| {
			let message = underrun_message(3, 500, Duration::ZERO, Duration::ZERO, "a.flac", copy);
			message
				.rsplit("; ")
				.next()
				.expect("the message has fields")
				.to_owned()
		};
		assert_eq!(ending(MemoryCopy::NotStarted), "memory copy: not started)");
		assert_eq!(ending(MemoryCopy::InProgress), "memory copy: in progress)");
		assert_eq!(ending(MemoryCopy::Finished), "memory copy: finished)");
	}

	#[test]
	fn memory_copy_state_follows_the_preload() {
		let dir = std::env::temp_dir();
		let path = dir.join(format!("audious-underrun-test-{}.bin", std::process::id()));
		std::fs::write(&path, [0u8; 64]).expect("write a temporary file");

		assert_eq!(memory_copy_state(&[], &path), MemoryCopy::NotStarted);

		// A long start delay keeps the copy waiting, so it is still in progress.
		let waiting = vec![Preload::start_after(&path, Duration::from_secs(60))];
		assert_eq!(memory_copy_state(&waiting, &path), MemoryCopy::InProgress);
		assert_eq!(
			memory_copy_state(&waiting, Path::new("/some/other/track.flac")),
			MemoryCopy::NotStarted
		);
		drop(waiting);

		let copying = vec![Preload::start_after(&path, Duration::ZERO)];
		let deadline = Instant::now() + Duration::from_secs(10);
		while !copying[0].is_finished() && Instant::now() < deadline {
			std::thread::sleep(Duration::from_millis(5));
		}
		assert_eq!(memory_copy_state(&copying, &path), MemoryCopy::Finished);
		drop(copying);
		std::fs::remove_file(&path).expect("remove the temporary file");
	}
}
