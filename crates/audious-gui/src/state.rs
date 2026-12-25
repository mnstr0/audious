//! Application state shared by every view (a GPUI `Entity<AppState>`).
//!
//! Plain data plus the engine handle; no GPUI types, so it can be unit-tested. Views read it and
//! call its methods; engine events arrive through [`AppState::apply_event`] (see `bridge.rs`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use audious_core::equalizer::{BAND_COUNT, auto_preamp_db};
use audious_core::{
	Command, EqualizerSettings, Event, ExclusiveInfo, ExtraStereoSettings, OutputFormat, Player,
	PlayingIndex, RepeatMode, ReplayGainMode, ReplayGainSettings, ReplayGainTags, Scope,
	SignalPath, TrackInfo,
};
use audious_library::history::History;
use audious_library::settings::{Repeat, ReplayGain};
use audious_library::{
	Index, LastPlayed, Playlist, ScanPhase, ScanProgress, SearchHit, Searcher, Session, Settings,
	Track, is_one_release,
};

/// A ReplayGain scan in progress (see `bridge::start_replaygain_scan`).
#[derive(Debug, Clone)]
pub struct ReplayGainScan {
	/// Files decoded so far.
	pub done: usize,
	/// Files to decode; 0 until the scan has worked out which files need measuring.
	pub total: usize,
	/// Set to stop the scan. Shared (`Arc`) with the scan's thread, which checks it after every
	/// decoded chunk.
	pub cancel: Arc<AtomicBool>,
}

/// How the last ReplayGain scan ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayGainSummary {
	/// Files that got measured values.
	pub measured: usize,
	/// Files that couldn't be decoded.
	pub failed: usize,
	/// The user pressed Cancel before it finished.
	pub cancelled: bool,
}

/// The track the engine is playing.
#[derive(Debug, Clone)]
pub struct NowPlaying {
	/// Position in the engine queue. The playlist row is `AppState::queue[index]` (they differ
	/// when shuffling); use [`AppState::playing_row`].
	pub index: usize,
	pub info: TrackInfo,
	pub output: OutputFormat,
	/// What the engine does to this track's samples (resampling, volume, bit-perfect or not).
	pub path: SignalPath,
}

/// Names to show for the playing track: the file's own tags (read by the engine) where
/// present, otherwise the library's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowLabels {
	pub title: Option<String>,
	pub artist: Option<String>,
	pub album: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
	Stopped,
	Playing,
	Paused,
}

pub struct AppState {
	pub settings: Settings,
	pub session: Session,
	/// Recently played tracks, newest first (shown by the library's history button).
	pub history: History,
	/// True when `history` has plays that aren't in the history file yet.
	history_dirty: bool,
	/// The playlist tab the engine queue came from.
	pub playing_playlist: Option<usize>,
	/// Play order sent to the engine: `queue[i]` is the playlist row of the engine's entry `i`.
	/// In order when not shuffling.
	queue: Vec<usize>,
	/// The row just sent to the engine to play, until the engine reports it has started. In
	/// that gap `now` still describes the previous track, so its index must not be used.
	starting_row: Option<usize>,
	/// State of the shuffle random number generator.
	rng: u64,

	pub library: Arc<Index>,
	/// Path → index into `library.tracks`.
	track_lookup: HashMap<PathBuf, usize>,
	/// Ctrl+F track search over `library`.
	searcher: Searcher,
	pub scan: Option<ScanProgress>,
	/// Stops the running library scan. Set when a newer scan replaces it.
	pub library_scan_cancel: Option<Arc<AtomicBool>>,
	/// Whether the last library scan finished and reached every music folder. `false` while a
	/// scan runs, and after one where a folder couldn't be reached (its tracks were kept from
	/// an earlier scan, not checked). The ReplayGain scan waits for this.
	pub library_fully_scanned: bool,
	/// The ReplayGain scan, while it runs.
	pub replaygain_scan: Option<ReplayGainScan>,
	/// How the last ReplayGain scan ended, shown under its button.
	pub last_replaygain_scan: Option<ReplayGainSummary>,
	/// ReplayGain values measured by the ReplayGain scan, as last sent to the engine. Kept so a
	/// new engine (after switching output device) gets them too.
	measured_gains: Arc<HashMap<PathBuf, ReplayGainTags>>,
	/// The ReplayGain settings the engine is using (see [`AppState::update_replay_gain`]).
	replay_gain: ReplayGainSettings,

	pub now: Option<NowPlaying>,
	pub transport: Transport,
	pub position: Duration,
	pub duration: Option<Duration>,
	pub underruns: u64,
	/// Incremented on every user seek (MPRIS reports these as `Seeked`).
	pub seek_generation: u64,
	pub exclusive: Option<ExclusiveInfo>,

	/// Recent errors, newest last.
	pub errors: Vec<String>,
	/// Total errors so far (views show a notification when it grows).
	pub error_count: u64,
	/// The latest warning (e.g. a network share went offline).
	pub last_warning: Option<String>,
	/// Total warnings so far (views show a notification when it grows).
	pub warning_count: u64,
	/// Set once the user has been warned that a network location is unreachable. Cleared when
	/// a track starts or the user starts playback (e.g. picks another track). While the
	/// network is down the engine tries every queued track on the share in turn; this keeps
	/// that to one warning per attempt instead of one per track.
	network_warned: bool,
	/// Active theme name.
	pub theme_name: String,

	player: Option<Player>,
	/// What was last written to disk (settings without the resume point, and playlists), so
	/// autosave only writes when something changed.
	last_saved: Option<(Settings, Session)>,
	/// The library at the last save. Playlist files include track titles from the library, so
	/// if it changed since, every playlist file is written again.
	saved_library: Option<Arc<Index>>,
	/// Bumped whenever playlist contents, playlist names or the library change; tells caches
	/// to recompute.
	edits: u64,
	/// Cached [`AppState::playlist_duration`] for every playlist asked about: playlist index →
	/// (the `edits` count it was computed at, the total). Remembering every playlist, not just
	/// the last one, keeps switching tabs from re-adding a big playlist each time. A `RefCell`
	/// lets a `&self` method update it.
	duration_cache: RefCell<HashMap<usize, (u64, Duration)>>,
	/// Recently closed playlist tabs, most recent last, each with the tab position it had.
	/// Ctrl+Shift+T reopens them. Kept only while the app runs.
	closed_playlists: Vec<(usize, Playlist)>,
	/// The track last selected in each playlist, by tab position: its row then, and its file.
	/// Not part of [`Playlist`], so that selecting a track doesn't count as an edit to save.
	last_selected: HashMap<usize, (usize, PathBuf)>,
	/// Removals, pastes and moved playlists that Ctrl+Z can undo, most recent last. Closed
	/// playlists aren't among them: only Ctrl+Shift+T brings those back. Kept only while the app runs.
	undo_edits: Vec<UndoStep>,
	/// Steps that were undone and Ctrl+Shift+Z can repeat. Emptied by any new step.
	redo_edits: Vec<UndoStep>,
	/// Tracks copied with Ctrl+C, in playlist order, waiting for Ctrl+V. Each comes with
	/// whether it was a library track in the playlist it was copied from. Kept only while the
	/// app runs.
	copied_tracks: Vec<(PathBuf, bool)>,
}

/// Tracks taken out of, or pasted into, one playlist by a single edit, remembered so it can be
/// undone and redone.
#[derive(Debug, Clone)]
struct RowEdit {
	/// Whether the tracks were removed or pasted.
	kind: EditKind,
	/// The playlist (tab index) the edit changed.
	playlist: usize,
	/// Each track with its row (the row it had before a removal, or got from a paste), in
	/// ascending row order.
	rows: Vec<(usize, PathBuf)>,
}

/// One change Ctrl+Z can undo. The steps refer to playlists by tab position, which is safe
/// because they are undone newest first: each one sees the tabs as they were right after it.
#[derive(Debug, Clone)]
enum UndoStep {
	/// Tracks taken out of, or pasted into, a playlist.
	Rows(RowEdit),
	/// A playlist tab was moved from position `from` to position `to`.
	PlaylistMoved { from: usize, to: usize },
}

/// What a [`RowEdit`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
	/// X, Delete or a move to another playlist took the tracks out.
	Removed,
	/// Ctrl+V added the tracks.
	Pasted,
}

/// What an undo or redo did to the playlist, so the view can select the right rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowsChanged {
	/// Tracks came (back) into `playlist` at `rows`.
	Added { playlist: usize, rows: Vec<usize> },
	/// Tracks left `playlist`; `first` is the row the first of them had.
	Removed { playlist: usize, first: usize },
	/// A playlist was deleted, brought back or moved; `shown` is the tab to show now.
	Tabs { shown: usize },
}

const MAX_ERRORS: usize = 20;

/// Whether a ReplayGain scan can start: nothing in [`replaygain_scan_blocked`] stops it, and no
/// ReplayGain scan is running already.
pub fn can_start_replaygain_scan(state: &AppState) -> bool {
	state.replaygain_scan.is_none() && replaygain_scan_blocked(state).is_none()
}

/// Whether an earlier ReplayGain scan has already measured everything it can: every library
/// track has ReplayGain values (from its tags, or measured by a scan), and at least one was
/// measured. The scan button then offers "Rescan", which throws the measured values away and
/// measures again, instead of a scan that would find nothing to do.
///
/// A track counts as missing values the same way as in `measured::needs_values`: its tags lack
/// the track gain or the album gain, and it has no up-to-date measurement.
pub fn replaygain_already_measured(state: &AppState) -> bool {
	!state.measured_gains.is_empty()
		&& state.library.tracks.iter().all(|t| {
			let tags = &t.replay_gain;
			let tagged = tags.track_gain_db.is_some() && tags.album_gain_db.is_some();
			tagged || state.measured_gains.contains_key(&t.path)
		})
}

/// Why "Rescan Library" isn't available right now, shown beside its button and in its
/// notification, or `None` if it is. A rescan waits for a running library scan (it would only
/// start the same scan again) and for a running ReplayGain scan (which measures the library
/// as it is).
pub fn rescan_blocked(state: &AppState) -> Option<&'static str> {
	if state.scan.is_some() {
		Some("Library scan in progress")
	} else if state.replaygain_scan.is_some() {
		Some("ReplayGain scan in progress")
	} else {
		None
	}
}

/// The progress shown in a busy notification while the library or ReplayGain scan runs, or
/// `None` when neither is running. The library scan comes first: it runs before ReplayGain's.
pub fn background_work_text(state: &AppState) -> Option<String> {
	library_scan_text(state.scan.as_ref())
		.or_else(|| replaygain_scan_text(state.replaygain_scan.as_ref(), None))
}

/// The library scan's progress, or `None` when it isn't running.
fn library_scan_text(progress: Option<&ScanProgress>) -> Option<String> {
	progress.map(|p| match p.phase {
		ScanPhase::Walking => format!("Scanning library… {} files", p.done),
		ScanPhase::Reading => format!("Reading tags {}/{}", p.done, p.total),
	})
}

/// The line shown beside the ReplayGain scan button: its progress while it runs, why it can't
/// start yet (see [`replaygain_scan_blocked`]), or else how the last scan ended.
pub fn replaygain_status_line(state: &AppState) -> Option<String> {
	if state.replaygain_scan.is_none()
		&& let Some(reason) = replaygain_scan_blocked(state)
	{
		return Some(reason.to_string());
	}
	replaygain_scan_text(
		state.replaygain_scan.as_ref(),
		state.last_replaygain_scan.as_ref(),
	)
}

/// Why the ReplayGain scan can't start yet, shown beside its button, or `None` if it can.
/// It measures what the library scan found, so it waits until a library scan has finished
/// and reached every music folder.
pub fn replaygain_scan_blocked(state: &AppState) -> Option<&'static str> {
	if state.settings.music_roots.is_empty() {
		Some("Add a music folder first")
	} else if state.scan.is_some() {
		Some("Available once the library scan has finished")
	} else if !state.library_fully_scanned {
		Some(
			"Available once every music folder has been scanned; rescan when they can all be reached",
		)
	} else if state.library.tracks.is_empty() {
		Some("No tracks in the library")
	} else {
		None
	}
}

/// The line shown beside the ReplayGain scan button: progress while it runs, otherwise how
/// the last scan ended. `None` before the first scan.
pub fn replaygain_scan_text(
	running: Option<&ReplayGainScan>,
	last: Option<&ReplayGainSummary>,
) -> Option<String> {
	use crate::format::thousands;
	if let Some(scan) = running {
		return Some(if scan.total == 0 {
			"Finding tracks to measure…".into()
		} else {
			format!(
				"Measuring loudness… {} / {} files",
				thousands(scan.done as u64),
				thousands(scan.total as u64)
			)
		});
	}
	let last = last?;
	let failed = if last.failed > 0 {
		format!(" ({} couldn't be read)", thousands(last.failed as u64))
	} else {
		String::new()
	};
	Some(if last.cancelled {
		format!(
			"Stopped after measuring {} files{failed}",
			thousands(last.measured as u64)
		)
	} else if last.measured == 0 && last.failed == 0 {
		"Every track already has ReplayGain values".into()
	} else {
		format!("Measured {} files{failed}", thousands(last.measured as u64))
	})
}

/// Whether `cmd` is the user asking to play something, which may open a file. Queue edits,
/// volume, repeat, pause and stop don't open files.
fn starts_playback(cmd: &Command) -> bool {
	matches!(
		cmd,
		Command::Enqueue(_)
			| Command::SetQueue { .. }
			| Command::Play
			| Command::TogglePause
			| Command::Next
			| Command::Previous
			| Command::Seek(_)
	)
}

/// The warning shown when `path` is on a network location that can't be reached.
fn unreachable_message(path: &Path) -> String {
	let name = path
		.file_name()
		.map(|n| n.to_string_lossy())
		.unwrap_or_else(|| path.to_string_lossy());
	format!(
		"Can't reach \"{name}\": its network share is offline or not connected. \
		Check the connection, then press play again."
	)
}
/// How many closed tabs [`AppState::reopen_closed_playlist`] can bring back.
const MAX_CLOSED_PLAYLISTS: usize = 20;
/// How many removals and pastes [`AppState::undo_edit`] can step back through.
const MAX_EDIT_HISTORY: usize = 50;
/// Shown when the user tries to play a track whose music folder was removed from the library.
const UNAVAILABLE_MESSAGE: &str =
	"This track's music folder was removed from the library, so it can't be played";

/// Seek slider resolution: the slider works on `0..SEEK_STEPS` of the track.
pub const SEEK_STEPS: f32 = 1000.0;

/// Which of the `SEEK_STEPS` slider steps `position` falls on (0 if the length is unknown).
pub fn seek_step(position: Duration, duration: Option<Duration>) -> u32 {
	match duration {
		Some(d) if !d.is_zero() => {
			let fraction = (position.as_secs_f32() / d.as_secs_f32()).min(1.0);
			(fraction * SEEK_STEPS) as u32
		}
		_ => 0,
	}
}

/// How far one notch of the mouse wheel moves the seek slider.
const SEEK_WHEEL_SECONDS: f32 = 5.0;

/// How many seek slider steps one wheel notch moves, so a notch is [`SEEK_WHEEL_SECONDS`] of
/// the track (0, meaning the wheel does nothing, if the length is unknown).
pub fn seek_wheel_step(duration: Option<Duration>) -> f32 {
	match duration {
		Some(d) if !d.is_zero() => SEEK_WHEEL_SECONDS / d.as_secs_f32() * SEEK_STEPS,
		_ => 0.0,
	}
}

/// A library index plus the tables the app builds from it: a path lookup and the Ctrl+F search
/// index. Both take a while for a big library, so `bridge.rs` builds this on its scan thread
/// and the UI thread only installs it (see [`AppState::set_library`]).
pub struct LoadedLibrary {
	/// Shared (`Arc`), so the library panel and the scan can use the same index without copying.
	pub index: Arc<Index>,
	lookup: HashMap<PathBuf, usize>,
	searcher: Searcher,
}

impl LoadedLibrary {
	/// Build the lookup tables for `index`.
	pub fn new(index: Arc<Index>) -> Self {
		let lookup = index
			.tracks
			.iter()
			.enumerate()
			.map(|(i, t)| (t.path.clone(), i))
			.collect();
		let searcher = Searcher::new(&index);
		Self {
			index,
			lookup,
			searcher,
		}
	}
}

impl AppState {
	/// Create the app state from saved settings and session, with an empty library and no
	/// audio engine yet (call [`AppState::set_player`] to install one).
	pub fn new(settings: Settings, session: Session, theme_name: String) -> Self {
		// Nothing is queued yet, so there is no single release.
		let replay_gain = engine_replay_gain(&settings, false);
		Self {
			settings,
			session,
			history: History::default(),
			history_dirty: false,
			playing_playlist: None,
			queue: Vec::new(),
			starting_row: None,
			rng: seed(),
			library: Arc::new(Index::default()),
			track_lookup: HashMap::new(),
			searcher: Searcher::new(&Index::default()),
			scan: None,
			library_scan_cancel: None,
			library_fully_scanned: false,
			replaygain_scan: None,
			last_replaygain_scan: None,
			measured_gains: Arc::default(),
			replay_gain,
			now: None,
			transport: Transport::Stopped,
			position: Duration::ZERO,
			duration: None,
			underruns: 0,
			seek_generation: 0,
			exclusive: None,
			errors: Vec::new(),
			error_count: 0,
			last_warning: None,
			warning_count: 0,
			network_warned: false,
			theme_name,
			player: None,
			last_saved: None,
			saved_library: None,
			edits: 0,
			duration_cache: RefCell::new(HashMap::new()),
			closed_playlists: Vec::new(),
			last_selected: HashMap::new(),
			undo_edits: Vec::new(),
			redo_edits: Vec::new(),
			copied_tracks: Vec::new(),
		}
	}

	/// The audio the engine is playing, for the visualizer. `None` when there is no engine
	/// (e.g. the audio device failed to open).
	pub fn scope(&self) -> Option<Arc<Scope>> {
		self.player.as_ref().map(Player::scope)
	}

	/// Whether there is an engine to play with (there is none if its output couldn't be opened).
	pub fn has_player(&self) -> bool {
		self.player.is_some()
	}

	/// Install a (new) engine. Dropping the old one stops it and releases its device.
	pub fn set_player(&mut self, player: Option<Player>) {
		self.exclusive = player.as_ref().and_then(|p| p.exclusive().cloned());
		let has_player = player.is_some();
		self.player = player;
		self.apply_volume_lock();
		self.now = None;
		self.starting_row = None;
		self.transport = Transport::Stopped;
		self.position = Duration::ZERO;
		if has_player && self.settings.repeat != Repeat::Off {
			self.send(Command::SetRepeat(engine_repeat(self.settings.repeat)));
		}
		if has_player && !self.measured_gains.is_empty() {
			self.send(Command::SetMeasuredGains(self.measured_gains.clone()));
		}
	}

	/// Use these measured ReplayGain values from now on (see `Command::SetMeasuredGains`).
	pub fn set_measured_gains(&mut self, gains: Arc<HashMap<PathBuf, ReplayGainTags>>) {
		// Cloning an `Arc` copies a pointer, not the map: the engine and the state share it.
		self.measured_gains = gains.clone();
		// Without an engine there is nobody to tell; `set_player` sends them to the next one.
		if self.player.is_some() {
			self.send(Command::SetMeasuredGains(gains));
		}
	}

	/// Install a new library, with the lookup tables already built from it.
	pub fn set_library(&mut self, library: LoadedLibrary) {
		self.library = library.index;
		self.track_lookup = library.lookup;
		self.searcher = library.searcher;
		self.edits += 1;
		// The new tags may change whether the queue is a single release. A library scan ends by
		// itself, so without an engine this isn't an error to show: the next engine starts with
		// these settings.
		if let Some(command) = self.replay_gain_change()
			&& self.player.is_some()
		{
			self.send(command);
		}
	}

	/// Ctrl+F track search: the best `limit` matches for `query`, each with the text it was
	/// matched against ("title — artist — album").
	pub fn search_tracks(&mut self, query: &str, limit: usize) -> Vec<(SearchHit, String)> {
		let hits = self.searcher.search(query, limit);
		hits.into_iter()
			.map(|hit| {
				let text = self.searcher.haystack(hit.track).to_string();
				(hit, text)
			})
			.collect()
	}

	/// Total length of a playlist's known tracks. Cached, because the status bar asks on every
	/// redraw (about ten times a second while playing) and big playlists take a while to add up.
	pub fn playlist_duration(&self, playlist: usize) -> Duration {
		if let Some(&(edits, total)) = self.duration_cache.borrow().get(&playlist)
			&& edits == self.edits
		{
			return total;
		}
		let total = self
			.session
			.playlists
			.get(playlist)
			.map(|p| {
				p.tracks
					.iter()
					.filter_map(|t| self.track(t))
					.map(|t| t.duration())
					.sum()
			})
			.unwrap_or_default();
		self.duration_cache
			.borrow_mut()
			.insert(playlist, (self.edits, total));
		total
	}

	/// Library metadata for a file, if it's in the library.
	pub fn track(&self, path: &Path) -> Option<&Track> {
		self.track_lookup
			.get(path)
			.map(|&i| &self.library.tracks[i])
	}

	/// Title, artist and album of the playing track, if something is playing.
	pub fn now_labels(&self) -> Option<NowLabels> {
		let info = &self.now.as_ref()?.info;
		let lib = self.track(&info.path);
		Some(NowLabels {
			title: info
				.title
				.clone()
				.or_else(|| lib.map(|t| t.display_title())),
			artist: info
				.artist
				.clone()
				.or_else(|| lib.map(|t| t.display_artist().to_string())),
			album: info
				.album
				.clone()
				.or_else(|| lib.map(|t| t.display_album().to_string())),
		})
	}

	/// Show `message` as a warning notification.
	pub fn push_warning(&mut self, message: String) {
		log::warn!("{message}");
		self.last_warning = Some(message);
		self.warning_count += 1;
	}

	pub fn push_error(&mut self, message: impl Into<String>) {
		let message = message.into();
		log::warn!("{message}");
		self.errors.push(message);
		self.error_count += 1;
		if self.errors.len() > MAX_ERRORS {
			self.errors.remove(0);
		}
	}

	/// Tell the user `path` couldn't be reached because the network seems to be down, unless
	/// they've already been told since the last track started or they last started playback. `detail` (the system's own
	/// error text) goes to the log only.
	fn warn_unreachable(&mut self, path: &Path, detail: &str) {
		log::warn!("{detail}");
		if self.network_warned {
			return;
		}
		self.network_warned = true;
		self.last_warning = Some(unreachable_message(path));
		self.warning_count += 1;
	}

	fn send(&mut self, cmd: Command) {
		// The user is trying to play something new, so if it can't be reached they should be
		// told again, even if an earlier attempt already warned about the same outage.
		if starts_playback(&cmd) {
			self.network_warned = false;
		}
		let result = match &self.player {
			Some(p) => p.send(cmd),
			None => Err(audious_core::Error::EngineGone),
		};
		if let Err(e) = result {
			self.push_error(format!("audio engine: {e}"));
		}
	}

	/// Fold an engine event into the state. Returns whether anything visible changed, so the
	/// caller only redraws the window when needed.
	///
	/// Position updates arrive ten times a second, but the time display only changes once a
	/// second and the seek slider only when it reaches its next step. Skipping the other updates
	/// saves the GPU drawing frames that look identical.
	pub fn apply_event(&mut self, event: Event) -> bool {
		match event {
			Event::TrackStarted {
				index,
				info,
				output,
				path,
			} => {
				self.record_play(&info.path);
				self.duration = info.duration;
				self.position = Duration::ZERO;
				self.starting_row = None;
				self.now = Some(NowPlaying {
					index,
					info: *info,
					output,
					path,
				});
				if self.transport == Transport::Stopped {
					self.transport = Transport::Playing;
				}
				self.network_warned = false;
				self.reroll_true_shuffle();
			}
			Event::PathChanged(path) => {
				if let Some(now) = self.now.as_mut() {
					now.path = path;
				}
			}
			Event::Position {
				position,
				duration,
				underruns,
			} => {
				let before = self.position_display();
				self.position = position;
				self.duration = duration.or(self.duration);
				self.underruns = underruns;
				return self.position_display() != before;
			}
			Event::Paused(paused) => {
				self.transport = if paused {
					Transport::Paused
				} else {
					Transport::Playing
				};
			}
			Event::Stopped | Event::QueueFinished => {
				// The playlist played to its end, so next time it starts from the top again.
				if matches!(event, Event::QueueFinished)
					&& let Some(p) = self
						.playing_playlist
						.and_then(|i| self.session.playlists.get_mut(i))
				{
					p.last_played = None;
				}
				self.transport = Transport::Stopped;
				self.now = None;
				self.starting_row = None;
				self.position = Duration::ZERO;
				self.duration = None;
			}
			Event::Error { path, message } => match path {
				Some(p) => self.push_error(format!("{}: {message}", p.display())),
				None => self.push_error(message),
			},
			Event::Unreachable { path, message } => self.warn_unreachable(&path, &message),
			// The engine took the sound card's own level (exclusive mode): move the slider to
			// match, without sending it back to the engine.
			Event::VolumeChanged(volume) => self.settings.volume = snap_volume(volume),
		}
		true
	}

	/// What the window shows about the playback position: the elapsed whole seconds, the seek
	/// slider step, the track length and the underrun count.
	fn position_display(&self) -> (u64, u32, Option<Duration>, u64) {
		(
			self.position.as_secs(),
			seek_step(self.position, self.duration),
			self.duration,
			self.underruns,
		)
	}

	// ----- Playback -----

	/// Play track `track` of playlist tab `playlist`.
	pub fn play_playlist(&mut self, playlist: usize, track: usize) {
		self.play_playlist_at(playlist, track, None);
	}

	/// Play track `track` of playlist `playlist`, starting at `position`.
	pub fn play_playlist_at(&mut self, playlist: usize, track: usize, position: Option<Duration>) {
		self.start_queue(playlist, track, position, false);
	}

	/// Send playlist `playlist` to the engine starting at `row` (in shuffled order if shuffle
	/// is on, with `row` first), optionally at `position` and paused.
	fn start_queue(
		&mut self,
		playlist: usize,
		row: usize,
		position: Option<Duration>,
		paused: bool,
	) {
		let Some(len) = self.session.playlists.get(playlist).map(|p| p.tracks.len()) else {
			return;
		};
		if row >= len {
			return;
		}
		if self.row_unavailable(playlist, row) {
			self.push_warning(UNAVAILABLE_MESSAGE.to_string());
			return;
		}
		// Note where the playlist that was playing got to, before its queue is replaced.
		self.remember_last_played();
		self.queue = self.play_order(playlist, row);
		let start = self.queue.iter().position(|&r| r == row).unwrap_or(0);
		let paths = self.queue_paths(playlist);
		self.playing_playlist = Some(playlist);
		self.starting_row = Some(row);
		// Before the queue, so its first track starts at the right gain.
		self.update_replay_gain();
		if paused {
			// Pause first so the stream comes up silent.
			self.send(Command::Pause);
		}
		self.send(Command::SetQueue {
			paths,
			start,
			position,
		});
		if !paused {
			self.send(Command::Play);
		}
	}

	/// The engine queue order for playlist `playlist`: in order, or shuffled with `first` at
	/// the front. Unavailable rows (see [`Self::row_unavailable`]) are left out, so playback
	/// skips them; `first` is always kept, as it is the track being started or already playing.
	fn play_order(&mut self, playlist: usize, first: usize) -> Vec<usize> {
		let len = self.session.playlists[playlist].tracks.len();
		let playable = |r: usize| r == first || !self.row_unavailable(playlist, r);
		if !self.settings.shuffle {
			return (0..len).filter(|&r| playable(r)).collect();
		}
		let mut rest: Vec<usize> = (0..len).filter(|&r| r != first && playable(r)).collect();
		self.shuffle(&mut rest);
		std::iter::once(first).chain(rest).collect()
	}

	/// Whether row `row` of playlist `playlist` can't be played: it was added from the library
	/// and its music folder has since been removed. Such rows are shown greyed out and skipped.
	pub fn row_unavailable(&self, playlist: usize, row: usize) -> bool {
		self.session
			.playlists
			.get(playlist)
			.is_some_and(|p| p.is_unavailable(row, &self.settings.music_roots))
	}

	/// Bring the engine queue up to date after the music folders changed: tracks whose folder
	/// was removed are skipped from now on, and tracks whose folder came back are played again.
	/// Any other playing track carries on uninterrupted, but if the playing track's own folder
	/// was removed, playback stops at once.
	pub fn refresh_unavailable(&mut self) {
		let (Some(playlist), Some(row), true) = (
			self.playing_playlist,
			self.current_row(),
			self.now.is_some(),
		) else {
			// Nothing is playing; the next queue is built from scratch when playback starts.
			return;
		};
		if self.row_unavailable(playlist, row) {
			// The engine answers with `Event::Stopped`, which clears the now-playing display.
			// The next play builds a fresh queue without the unavailable tracks.
			self.stop();
			return;
		}
		let len = self.session.playlists[playlist].tracks.len();
		// Every row, in the current play order, before leaving out the unavailable ones.
		let full: Vec<usize> = if self.settings.shuffle {
			let mut queued = vec![false; len];
			for &r in &self.queue {
				if let Some(flag) = queued.get_mut(r) {
					*flag = true;
				}
			}
			// Rows that were left out (their folder was missing) are shuffled in at the end.
			let mut missing: Vec<usize> = (0..len).filter(|&r| !queued[r]).collect();
			self.shuffle(&mut missing);
			self.queue.iter().copied().chain(missing).collect()
		} else {
			(0..len).collect()
		};
		let playing = full.iter().position(|&r| r == row).map(PlayingIndex::At);
		// The playing row is available (checked above), so it is kept.
		let (queue, playing) = filter_queue(&full, playing, |r| !self.row_unavailable(playlist, r));
		let Some(playing) = playing else {
			return;
		};
		self.queue = queue;
		self.update_replay_gain();
		let paths = self.queue_paths(playlist);
		self.send(Command::UpdateQueue { paths, playing });
		// Keep the highlighted row in step until the next TrackStarted.
		if let (Some(now), PlayingIndex::At(i)) = (self.now.as_mut(), playing) {
			now.index = i;
		}
	}

	/// Remove every unavailable track (see [`Self::row_unavailable`]) from every playlist.
	/// Each playlist's removal can be undone like any other. Returns how many were removed.
	pub fn remove_unavailable_tracks(&mut self) -> usize {
		let mut removed = 0;
		for playlist in 0..self.session.playlists.len() {
			let len = self.session.playlists[playlist].tracks.len();
			let rows: Vec<usize> = (0..len)
				.filter(|&r| self.row_unavailable(playlist, r))
				.collect();
			removed += rows.len();
			self.remove_rows(playlist, &rows);
		}
		removed
	}

	/// The ReplayGain settings the engine is using, with Automatic already decided.
	pub fn replay_gain(&self) -> ReplayGainSettings {
		self.replay_gain
	}

	/// Work out the engine's ReplayGain settings again, and tell it if they changed. Call this
	/// after changing anything they depend on: the settings, shuffle or the queue.
	fn update_replay_gain(&mut self) {
		if let Some(command) = self.replay_gain_change() {
			self.send(command);
		}
	}

	/// Work out the engine's ReplayGain settings again and remember them. Returns the command
	/// that tells the engine, or `None` if nothing changed.
	fn replay_gain_change(&mut self) -> Option<Command> {
		let now = engine_replay_gain(&self.settings, self.queue_is_one_release());
		if now == self.replay_gain {
			return None;
		}
		self.replay_gain = now;
		Some(Command::SetReplayGain(now))
	}

	/// Whether every track in the play queue belongs to the same release. Tracks that aren't in
	/// the library have unknown tags, so a queue with any of those doesn't count.
	fn queue_is_one_release(&self) -> bool {
		let Some(playlist) = self
			.playing_playlist
			.and_then(|p| self.session.playlists.get(p))
		else {
			return false;
		};
		// Collecting `Option`s into an `Option<Vec>` gives `None` as soon as one is missing.
		let tracks: Option<Vec<&Track>> = self
			.queue
			.iter()
			.map(|&row| self.track(playlist.tracks.get(row)?))
			.collect();
		tracks.is_some_and(is_one_release)
	}

	/// The playlist's files in engine queue order.
	fn queue_paths(&self, playlist: usize) -> Vec<PathBuf> {
		let tracks = &self.session.playlists[playlist].tracks;
		self.queue.iter().map(|&r| tracks[r].clone()).collect()
	}

	/// Fisher–Yates shuffle with a small xorshift generator (no extra dependency needed for
	/// music shuffling).
	fn shuffle(&mut self, items: &mut [usize]) {
		for i in (1..items.len()).rev() {
			let j = self.random_below(i + 1);
			items.swap(i, j);
		}
	}

	/// A random number from 0 up to (not including) `n`, from the xorshift generator.
	/// `n` must not be 0.
	fn random_below(&mut self, n: usize) -> usize {
		self.rng ^= self.rng << 13;
		self.rng ^= self.rng >> 7;
		self.rng ^= self.rng << 17;
		(self.rng % n as u64) as usize
	}

	pub fn set_shuffle(&mut self, on: bool) {
		self.settings.shuffle = on;
		// Automatic ReplayGain follows shuffle: do this before the early return below, so it is
		// up to date even when nothing is playing.
		self.update_replay_gain();
		// Re-order the rest of the queue around the playing track, without interrupting it.
		let (Some(playlist), Some(row)) = (self.playing_playlist, self.current_row()) else {
			return;
		};
		self.queue = self.play_order(playlist, row);
		let index = self.queue.iter().position(|&r| r == row).unwrap_or(0);
		let paths = self.queue_paths(playlist);
		self.send(Command::UpdateQueue {
			paths,
			playing: PlayingIndex::At(index),
		});
		if let Some(now) = self.now.as_mut() {
			now.index = index;
		}
	}

	/// Turn True Shuffle (see [`Settings::true_shuffle`]) on or off. With shuffle on, the
	/// queue after the playing track is rebuilt at once, so the change applies to the very next
	/// track; turning it off also drops the earlier tracks kept for Previous.
	pub fn set_true_shuffle(&mut self, on: bool) {
		self.settings.true_shuffle = on;
		if self.settings.shuffle {
			self.set_shuffle(true);
		}
	}

	/// With True Shuffle on, re-roll the play order after the track that just started, so the
	/// next track is any track of the playlist but this one, picked at random, however
	/// recently it played. The tracks played before it stay in front of it in the queue (up to
	/// [`TRUE_SHUFFLE_BACK_LIMIT`]), so Previous still goes back through them.
	fn reroll_true_shuffle(&mut self) {
		if !(self.settings.shuffle && self.settings.true_shuffle) {
			return;
		}
		let (Some(playlist), Some(index)) =
			(self.playing_playlist, self.now.as_ref().map(|n| n.index))
		else {
			return;
		};
		let Some(&row) = self.queue.get(index) else {
			return;
		};
		if self.session.playlists.get(playlist).is_none() {
			return;
		}
		let back = recent_rows(&self.queue[..index], row, TRUE_SHUFFLE_BACK_LIMIT);
		let index = back.len();
		// `play_order` gives the playing row first, then every other playable row shuffled.
		let ahead = self.play_order(playlist, row);
		self.queue = back.into_iter().chain(ahead).collect();
		let paths = self.queue_paths(playlist);
		self.send(Command::UpdateQueue {
			paths,
			playing: PlayingIndex::At(index),
		});
		if let Some(now) = self.now.as_mut() {
			now.index = index;
		}
	}

	/// Set how many recent plays the history keeps, dropping the oldest ones beyond it now
	/// rather than on the next play.
	pub fn set_history_limit(&mut self, limit: usize) {
		self.settings.history_limit = limit;
		let before = self.history.entries().len();
		self.history.trim(limit);
		if self.history.entries().len() != before {
			self.history_dirty = true;
		}
	}

	/// Change the settings with `f`, then tell the engine about whatever that changed (repeat,
	/// ReplayGain, skip silence, crossfade, the effects). For example
	/// `s.update_settings(|settings| settings.crossfade = true)`.
	pub fn update_settings(&mut self, f: impl FnOnce(&mut Settings)) {
		// A copy of the settings as they were, to compare with afterwards. Cheap enough for
		// something that happens when the user clicks.
		let before = self.settings.clone();
		f(&mut self.settings);
		// Turning an effect on by hand ends bit-perfect mode: playback is no longer
		// bit-perfect, so the menu's check mark would be wrong. The effects it remembered are
		// dropped, and what the user just chose is kept.
		if self.settings.bit_perfect_mode() && self.settings.has_sample_changing_effects() {
			self.settings.bit_perfect_restore = None;
		}
		self.send_setting_changes(&before);
	}

	/// Switch bit-perfect mode on (every effect and ReplayGain off, remembering which were on)
	/// or off (those effects back on), and tell the engine. Returns `true` if the mode is now
	/// on.
	pub fn toggle_bit_perfect(&mut self) -> bool {
		if self.settings.bit_perfect_mode() {
			self.update_settings(|settings| settings.leave_bit_perfect());
		} else {
			self.update_settings(|settings| settings.enter_bit_perfect());
		}
		self.settings.bit_perfect_mode()
	}

	/// Send the engine a command for each engine setting that differs from `before`.
	fn send_setting_changes(&mut self, before: &Settings) {
		let mut commands = Vec::new();
		let now = &self.settings;
		if before.repeat != now.repeat {
			commands.push(Command::SetRepeat(engine_repeat(now.repeat)));
		}
		if before.skip_silence != now.skip_silence {
			commands.push(Command::SetSkipSilence(now.skip_silence));
		}
		if engine_crossfade(before) != engine_crossfade(now) {
			commands.push(Command::SetCrossfade(engine_crossfade(now)));
		}
		if before.background_music != now.background_music {
			commands.push(Command::SetBackgroundMusic(now.background_music));
		}
		if before.limiter != now.limiter {
			commands.push(Command::SetLimiter(now.limiter));
		}
		if engine_extra_stereo(before) != engine_extra_stereo(now) {
			commands.push(Command::SetExtraStereo(engine_extra_stereo(now)));
		}
		if before.mono != now.mono {
			commands.push(Command::SetMono(now.mono));
		}
		if engine_equalizer(before) != engine_equalizer(now) {
			commands.push(Command::SetEqualizer(engine_equalizer(now)));
		}
		for command in commands {
			self.send(command);
		}
		self.update_replay_gain();
	}

	/// Set the equalizer preamp (dB) by hand, so it is no longer automatic, and tell the engine.
	/// Moving a slider turns the equalizer on, so the change is heard.
	pub fn set_equalizer_preamp(&mut self, db: f32) {
		self.update_settings(|settings| {
			settings.equalizer_preamp_db = db;
			settings.equalizer_preamp_auto = Some(false);
			settings.equalizer = true;
		});
	}

	/// Make the equalizer preamp follow the bands by itself (`on`), or leave it to the user. It
	/// then starts from where it was, so the sound doesn't change.
	pub fn set_equalizer_auto_preamp(&mut self, on: bool) {
		let preamp_db = engine_equalizer(&self.settings).preamp_db;
		self.update_settings(|settings| {
			if !on {
				settings.equalizer_preamp_db = preamp_db;
			}
			settings.equalizer_preamp_auto = Some(on);
		});
	}

	/// Set one equalizer band's gain (dB) and tell the engine. Turns the equalizer on, like
	/// [`Self::set_equalizer_preamp`].
	pub fn set_equalizer_band(&mut self, band: usize, db: f32) {
		let mut gains = engine_equalizer(&self.settings).gains_db;
		let Some(gain) = gains.get_mut(band) else {
			return;
		};
		*gain = db;
		self.update_settings(|settings| {
			settings.equalizer_gains_db = gains.to_vec();
			settings.equalizer = true;
		});
	}

	/// Set every band at once (a preset was picked) and tell the engine. Turns the equalizer
	/// on unless the gains are all 0 dB, so "Flat" doesn't switch it on for nothing.
	pub fn set_equalizer_gains(&mut self, gains: [f32; BAND_COUNT]) {
		self.update_settings(|settings| {
			settings.equalizer_gains_db = gains.to_vec();
			if gains.iter().any(|&g| g != 0.0) {
				settings.equalizer = true;
			}
		});
	}

	/// Put every equalizer band back to 0 dB, make the preamp automatic again (which is 0 dB
	/// too, with nothing boosted) and tell the engine. Leaves it on or off as it was.
	pub fn reset_equalizer(&mut self) {
		self.update_settings(|settings| {
			settings.equalizer_preamp_db = 0.0;
			settings.equalizer_preamp_auto = Some(true);
			settings.equalizer_gains_db = vec![0.0; BAND_COUNT];
		});
	}

	/// Add a play of `path`, starting now, to the history.
	fn record_play(&mut self, path: &Path) {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map_or(0, |d| d.as_secs());
		self.history
			.record(path.to_path_buf(), now, self.settings.history_limit);
		self.history_dirty = true;
	}

	/// The playlist row of the playing track (in the playing playlist).
	fn current_row(&self) -> Option<usize> {
		if self.starting_row.is_some() {
			return self.starting_row;
		}
		self.queue.get(self.now.as_ref()?.index).copied()
	}

	/// Append audio files to the current playlist, creating one if needed. Returns how many
	/// tracks were added. Folders must already be expanded into files (see
	/// `audious_library::collect_audio_files`), which the caller does off the UI thread.
	pub fn add_collected(&mut self, files: Vec<PathBuf>) -> usize {
		if files.is_empty() {
			return 0;
		}
		let n = files.len();
		let p = self.active_or_new_playlist("Playlist 1");
		self.insert_tracks(p, None, files);
		n
	}

	/// Resume playback (after the engine was replaced, or on launch): queue `playlist` from
	/// `row` at `position`, staying paused if requested.
	pub fn resume_at(&mut self, playlist: usize, row: usize, position: Duration, paused: bool) {
		self.start_queue(playlist, row, Some(position), paused);
		if paused {
			// Show where playback will continue before the engine reports in.
			self.position = position;
		}
	}

	/// What's playing, to resume after the engine is replaced: playlist, row, position, paused.
	pub fn resume_target(&self) -> Option<(usize, usize, Duration, bool)> {
		let playlist = self.playing_playlist?;
		let row = self.current_row()?;
		Some((
			playlist,
			row,
			self.position,
			self.transport == Transport::Paused,
		))
	}

	/// Play files directly (e.g. from the command line), in a "Now Playing" playlist.
	pub fn play_files(&mut self, files: Vec<PathBuf>) {
		if files.is_empty() {
			return;
		}
		let index = self.ensure_playlist("Now Playing");
		self.session.playlists[index].tracks = files;
		self.edits += 1;
		self.session.active = index;
		self.play_playlist(index, 0);
	}

	pub fn toggle_pause(&mut self) {
		match self.transport {
			Transport::Stopped => self.play_playlist_from_start(self.session.active),
			_ => self.send(Command::TogglePause),
		}
	}

	/// Play playlist `playlist` from the start: its first track that can be played, or with
	/// shuffle on a random one (see [`Self::start_row`]). Does nothing for an
	/// empty playlist.
	pub fn play_playlist_from_start(&mut self, playlist: usize) {
		if let Some(row) = self.start_row(playlist) {
			self.play_playlist(playlist, row);
		}
	}

	/// The row to start playlist `playlist` on when playing it from the start. With shuffle
	/// off, that's the first track that can be played. With shuffle on, it's any track that can
	/// be played, picked at random (which may be the first one). If none can be played, row 0 is given
	/// anyway so the user gets the "can't be played" warning instead of silence. `None` for an
	/// empty (or missing) playlist.
	fn start_row(&mut self, playlist: usize) -> Option<usize> {
		let len = self.session.playlists.get(playlist)?.tracks.len();
		if len == 0 {
			return None;
		}
		let playable: Vec<usize> = (0..len)
			.filter(|&r| !self.row_unavailable(playlist, r))
			.collect();
		let Some(&first) = playable.first() else {
			return Some(0);
		};
		if !self.settings.shuffle {
			return Some(first);
		}
		Some(playable[self.random_below(playable.len())])
	}

	/// Play playlist `playlist` from where it was last playing (see [`LastPlayed`]), or from
	/// its first playable track if it was never played or that track has gone. If it is the
	/// playlist already playing, it just carries on (unpausing if it was paused).
	pub fn play_playlist_from_last_played(&mut self, playlist: usize) {
		if self.playing_playlist == Some(playlist) && self.transport != Transport::Stopped {
			if self.transport == Transport::Paused {
				self.send(Command::TogglePause);
			}
			return;
		}
		match self.last_played_start(playlist) {
			Some((row, position)) => self.play_playlist_at(playlist, row, Some(position)),
			None => self.play_playlist_from_start(playlist),
		}
	}

	/// Play the shown playlist (Shift+F) from the track it was left paused on, or from the top
	/// if it has none. Does nothing if it is the playlist already playing or paused: that one
	/// is controlled with Space and Shift+Space only.
	pub fn play_shown_playlist(&mut self) {
		let shown = self.session.active;
		if self.playing_playlist == Some(shown) && self.transport != Transport::Stopped {
			return;
		}
		self.play_playlist_from_last_played(shown);
	}

	/// The row and position playlist `playlist` was last playing at, if that track is still in
	/// it and can be played.
	fn last_played_start(&self, playlist: usize) -> Option<(usize, Duration)> {
		let p = self.session.playlists.get(playlist)?;
		let row = p.last_played_row()?;
		if self.row_unavailable(playlist, row) {
			return None;
		}
		let position_ms = p.last_played.as_ref()?.position_ms;
		Some((row, Duration::from_millis(position_ms)))
	}

	/// Store the playing track and position in the playing playlist's `last_played`, so it can
	/// carry on from there later. Does nothing if no track is playing or paused.
	fn remember_last_played(&mut self) {
		let Some(playlist) = self.playing_playlist else {
			return;
		};
		let Some(row) = self.current_row() else {
			return;
		};
		let position_ms = self.position.as_millis() as u64;
		let Some(p) = self.session.playlists.get_mut(playlist) else {
			return;
		};
		let Some(path) = p.tracks.get(row) else {
			return;
		};
		p.last_played = Some(LastPlayed {
			row,
			path: path.clone(),
			position_ms,
		});
	}

	/// Stop playback. The playlist that was playing forgets where it was, so it starts from
	/// the top next time.
	pub fn stop(&mut self) {
		if let Some(p) = self
			.playing_playlist
			.and_then(|i| self.session.playlists.get_mut(i))
		{
			p.last_played = None;
		}
		self.send(Command::Stop);
	}

	pub fn next(&mut self) {
		self.send(Command::Next);
	}

	pub fn previous(&mut self) {
		self.send(Command::Previous);
	}

	pub fn seek(&mut self, to: Duration) {
		self.position = to;
		self.seek_generation += 1;
		self.send(Command::Seek(to));
	}

	pub fn set_volume(&mut self, volume: f32) {
		let mut volume = snap_volume(volume);
		// Fixed volume: only full level or silence (mute still works).
		if self.volume_locked() {
			volume = if volume > 0.0 { 1.0 } else { 0.0 };
		}
		self.settings.volume = volume;
		self.send(Command::SetVolume(volume));
	}

	/// True if the volume is fixed at 100% right now: exclusive mode on a sound card with no
	/// volume control of its own, which the user has set to fixed volume (see
	/// [`Settings::fixed_volume_cards`]). The slider is then greyed out, so the samples reach
	/// the DAC untouched and the amplifier sets the volume. Mute still works.
	pub fn volume_locked(&self) -> bool {
		self.exclusive
			.as_ref()
			.is_some_and(|x| x.hardware_volume.is_none() && self.settings.is_volume_fixed(&x.name))
	}

	/// Fix the volume at 100% for the sound card called `card`, or stop doing so. Takes effect
	/// straight away if that card is in use.
	pub fn set_volume_fixed(&mut self, card: &str, on: bool) {
		self.settings.set_volume_fixed(card, on);
		self.apply_volume_lock();
	}

	/// If the volume is fixed, set it to 100% (unless muted), with a warning if that turned it
	/// up, so a sudden change in level is never a surprise.
	fn apply_volume_lock(&mut self) {
		let before = self.settings.volume;
		if !self.volume_locked() || before == 0.0 || before == 1.0 {
			return;
		}
		self.set_volume(1.0);
		let card = self.exclusive.as_ref().map_or("", |x| x.name.as_str());
		self.push_warning(format!(
			"Volume fixed at 100% on {card} (was {:.0}%): your amplifier sets the volume",
			before * 100.0
		));
	}

	// ----- Playlists -----

	/// Index of the playlist named `name`, creating it if needed.
	pub fn ensure_playlist(&mut self, name: &str) -> usize {
		if let Some(i) = self.session.playlists.iter().position(|p| p.name == name) {
			return i;
		}
		self.session.playlists.push(Playlist::new(name, Vec::new()));
		self.edits += 1;
		self.session.playlists.len() - 1
	}

	/// Apply an edit to a playlist. `origin[new_row]` is the row each track came from (`None`
	/// for newly added tracks). If this is the playing playlist, the engine queue is updated
	/// so the current track keeps playing and the right track follows it.
	fn apply_edit(&mut self, playlist: usize, tracks: Vec<PathBuf>, origin: Vec<Option<usize>>) {
		let Some(p) = self.session.playlists.get_mut(playlist) else {
			return;
		};
		let old_len = p.tracks.len();
		p.tracks = tracks;
		self.edits += 1;
		if self.playing_playlist != Some(playlist) {
			return;
		}
		let (new_queue, playing) = remap_queue(
			&self.queue,
			self.now.as_ref().map(|n| n.index),
			old_len,
			&origin,
			self.settings.shuffle,
		);
		// Unavailable rows stay out of the queue (the playing one excepted, so it isn't cut off).
		let playing_row = match playing {
			Some(PlayingIndex::At(i)) => new_queue.get(i).copied(),
			_ => None,
		};
		let (new_queue, playing) = filter_queue(&new_queue, playing, |r| {
			Some(r) == playing_row || !self.row_unavailable(playlist, r)
		});
		self.queue = new_queue;
		self.update_replay_gain();
		let paths = self.queue_paths(playlist);
		if let Some(playing) = playing {
			self.send(Command::UpdateQueue { paths, playing });
			// Keep the highlighted row in step until the next TrackStarted.
			if let (Some(now), PlayingIndex::At(i)) = (self.now.as_mut(), playing) {
				now.index = i;
			}
		}
	}

	/// Rearrange a playlist: `order[new_row] = old_row`; rows missing from `order` are removed.
	pub fn rearrange(&mut self, playlist: usize, order: &[usize]) {
		let Some(p) = self.session.playlists.get(playlist) else {
			return;
		};
		let order: Vec<usize> = order
			.iter()
			.copied()
			.filter(|&i| i < p.tracks.len())
			.collect();
		let tracks = order.iter().map(|&i| p.tracks[i].clone()).collect();
		let origin = order.into_iter().map(Some).collect();
		self.apply_edit(playlist, tracks, origin);
	}

	/// Remove rows from a playlist. The removal is remembered so [`Self::undo_edit`] can bring
	/// the tracks back.
	pub fn remove_rows(&mut self, playlist: usize, rows: &[usize]) {
		let Some(removed) = self.removed_rows(playlist, rows) else {
			return;
		};
		let rows: Vec<usize> = removed.rows.iter().map(|(row, _)| *row).collect();
		self.remove_rows_untracked(playlist, &rows);
		self.remember_edit(removed);
	}

	/// Playlist ▸ Remove Duplicates: take out every extra copy of a file in a playlist, keeping
	/// one copy of each (see [`duplicate_rows`]). Undo brings them back like any removal.
	/// Returns how many tracks were removed.
	pub fn remove_duplicates(&mut self, playlist: usize) -> usize {
		let Some(p) = self.session.playlists.get(playlist) else {
			return 0;
		};
		let rows = duplicate_rows(&p.tracks, self.playing_row(playlist));
		self.remove_rows(playlist, &rows);
		rows.len()
	}

	/// Add a removal or paste to the undo history.
	fn remember_edit(&mut self, edit: RowEdit) {
		self.remember_step(UndoStep::Rows(edit));
	}

	/// Add a step to the undo history.
	fn remember_step(&mut self, step: UndoStep) {
		self.undo_edits.push(step);
		if self.undo_edits.len() > MAX_EDIT_HISTORY {
			self.undo_edits.remove(0);
		}
		// A new edit starts a new history, so the old "redo" no longer makes sense.
		self.redo_edits.clear();
	}

	/// The tracks at `rows` in a playlist, sorted by row with duplicates and out-of-range rows
	/// dropped. `None` if there is nothing to remove.
	fn removed_rows(&self, playlist: usize, rows: &[usize]) -> Option<RowEdit> {
		let p = self.session.playlists.get(playlist)?;
		let mut rows: Vec<usize> = rows
			.iter()
			.copied()
			.filter(|&r| r < p.tracks.len())
			.collect();
		rows.sort_unstable();
		rows.dedup();
		if rows.is_empty() {
			return None;
		}
		let rows = rows.into_iter().map(|r| (r, p.tracks[r].clone())).collect();
		Some(RowEdit {
			kind: EditKind::Removed,
			playlist,
			rows,
		})
	}

	/// The removal itself, without touching the undo history.
	fn remove_rows_untracked(&mut self, playlist: usize, rows: &[usize]) {
		let Some(p) = self.session.playlists.get(playlist) else {
			return;
		};
		// One true/false flag per row, so checking a row is instant (instead of searching `rows`
		// for every row, which is very slow when removing thousands of rows).
		let mut keep = vec![true; p.tracks.len()];
		for &row in rows {
			if let Some(flag) = keep.get_mut(row) {
				*flag = false;
			}
		}
		let order: Vec<usize> = (0..keep.len()).filter(|&i| keep[i]).collect();
		// Worked out before the edit, while the playing row still means the old row.
		let removes_playing = self
			.playing_row(playlist)
			.is_some_and(|row| keep.get(row) == Some(&false));
		self.rearrange(playlist, &order);
		// The track is gone from the list, so it shouldn't keep playing.
		if removes_playing {
			self.stop();
		}
	}

	/// Ctrl+Z: undo the latest removal, paste or moved playlist. Removed tracks return to the
	/// rows they had (or the end of the list if it has shrunk since); pasted tracks are taken
	/// out again; a moved playlist goes back where it was. Closed playlists are left to
	/// Ctrl+Shift+T. Playback is not resumed. Returns what
	/// changed, or `None` if there is nothing to undo.
	pub fn undo_edit(&mut self) -> Option<RowsChanged> {
		let step = self.undo_edits.pop()?;
		let changed = match &step {
			UndoStep::Rows(edit) => match edit.kind {
				EditKind::Removed => self.put_rows_back(edit),
				EditKind::Pasted => self.take_rows_out(edit),
			},
			UndoStep::PlaylistMoved { from, to } => self.move_playlist_untracked(*to, *from),
		}?;
		self.redo_edits.push(step);
		Some(changed)
	}

	/// Ctrl+Shift+Z: repeat the step that [`Self::undo_edit`] undid. Returns what changed, or
	/// `None` if there is nothing to redo.
	pub fn redo_edit(&mut self) -> Option<RowsChanged> {
		let step = self.redo_edits.pop()?;
		let changed = match &step {
			UndoStep::Rows(edit) => match edit.kind {
				EditKind::Removed => self.take_rows_out(edit),
				EditKind::Pasted => self.put_rows_back(edit),
			},
			UndoStep::PlaylistMoved { from, to } => self.move_playlist_untracked(*from, *to),
		}?;
		self.undo_edits.push(step);
		Some(changed)
	}

	/// Insert the tracks of `edit` at their rows (or the end, if the list is shorter now).
	fn put_rows_back(&mut self, edit: &RowEdit) -> Option<RowsChanged> {
		let playlist = edit.playlist;
		let p = self.session.playlists.get(playlist)?;
		let old_len = p.tracks.len();
		let mut tracks = p.tracks.clone();
		// `origin[new_row]` = the row the track had before, `None` for the added ones.
		let mut origin: Vec<Option<usize>> = (0..old_len).map(Some).collect();
		let mut rows = Vec::with_capacity(edit.rows.len());
		// Ascending order, so each insert lands after the ones before it and rows stay right.
		for (row, path) in &edit.rows {
			let at = (*row).min(tracks.len());
			tracks.insert(at, path.clone());
			origin.insert(at, None);
			rows.push(at);
		}
		self.apply_edit(playlist, tracks, origin);
		Some(RowsChanged::Added { playlist, rows })
	}

	/// Remove the tracks of `edit` from their rows. Rows that now hold a different track (the
	/// list was rearranged since) are left alone, so undo never removes the wrong track.
	fn take_rows_out(&mut self, edit: &RowEdit) -> Option<RowsChanged> {
		let playlist = edit.playlist;
		let p = self.session.playlists.get(playlist)?;
		let rows: Vec<usize> = edit
			.rows
			.iter()
			.filter(|(row, path)| p.tracks.get(*row) == Some(path))
			.map(|(row, _)| *row)
			.collect();
		let first = rows.first().copied()?;
		self.remove_rows_untracked(playlist, &rows);
		Some(RowsChanged::Removed { playlist, first })
	}

	/// Forget the undo history. Called when tab positions change without an undo step of their
	/// own (closing or reopening a tab), because the history refers to playlists by position.
	fn clear_edit_history(&mut self) {
		self.undo_edits.clear();
		self.redo_edits.clear();
	}

	/// Insert tracks at `at` (or the end). Returns the row of the first inserted track.
	pub fn insert_tracks(
		&mut self,
		playlist: usize,
		at: Option<usize>,
		paths: Vec<PathBuf>,
	) -> usize {
		let Some(p) = self.session.playlists.get(playlist) else {
			return 0;
		};
		let len = p.tracks.len();
		let at = at.unwrap_or(len).min(len);
		let count = paths.len();
		let mut tracks = p.tracks.clone();
		tracks.splice(at..at, paths);
		let origin = (0..at)
			.map(Some)
			.chain(std::iter::repeat_n(None, count))
			.chain((at..len).map(Some))
			.collect();
		self.apply_edit(playlist, tracks, origin);
		at
	}

	/// Like [`Self::insert_tracks`], for tracks added from the library panel (library, history,
	/// search or a drag from there). Those inside a music folder are remembered as library
	/// tracks, so they become unavailable if that folder is removed. Others (a history entry
	/// for a file dropped in from a file manager, say) are added as ordinary tracks.
	pub fn insert_library_tracks(
		&mut self,
		playlist: usize,
		at: Option<usize>,
		paths: Vec<PathBuf>,
	) -> usize {
		self.mark_from_library(playlist, &paths);
		self.insert_tracks(playlist, at, paths)
	}

	/// Remember which of `paths` are library tracks in playlist `playlist`: those inside one
	/// of the music folders.
	fn mark_from_library(&mut self, playlist: usize, paths: &[PathBuf]) {
		let roots = &self.settings.music_roots;
		let Some(p) = self.session.playlists.get_mut(playlist) else {
			return;
		};
		// Cloned because the playlist keeps each path twice: in its rows and in this set.
		let in_library = paths
			.iter()
			.filter(|path| roots.iter().any(|root| path.starts_with(root)))
			.cloned();
		p.from_library.extend(in_library);
	}

	/// Put rows `rows` of playlist `from` into playlist `to` at row `at` (or the end), e.g.
	/// after the user drags tracks onto another playlist. With `copy` they stay in `from` as
	/// well; otherwise they are taken out of it. Returns the row of the first track in `to`,
	/// or `None` if nothing was done (same playlist, a playlist that doesn't exist, or no
	/// valid rows).
	pub fn transfer_rows(
		&mut self,
		from: usize,
		rows: &[usize],
		to: usize,
		at: Option<usize>,
		copy: bool,
	) -> Option<usize> {
		if from == to || to >= self.session.playlists.len() {
			return None;
		}
		let source = self.session.playlists.get(from)?;
		let paths: Vec<PathBuf> = rows
			.iter()
			.filter_map(|&row| source.tracks.get(row).cloned())
			.collect();
		if paths.is_empty() {
			return None;
		}
		// Tracks that came from the library still count as library tracks in their new home.
		let from_library: Vec<PathBuf> = paths
			.iter()
			.filter(|path| source.from_library.contains(*path))
			.cloned()
			.collect();
		self.session.playlists[to].from_library.extend(from_library);
		// The two playlists are separate lists, so adding to one doesn't shift the rows of
		// the other; the order of these two steps doesn't matter.
		let first = self.insert_tracks(to, at, paths);
		if !copy {
			self.remove_rows(from, rows);
		}
		Some(first)
	}

	/// Ctrl+C: remember the tracks at `rows` of `playlist` (in playlist order, out-of-range
	/// rows skipped) so [`Self::paste_tracks`] can add them to any playlist. Returns how many
	/// were copied. If none of the rows exist, the earlier copy is kept.
	pub fn copy_rows(&mut self, playlist: usize, rows: &[usize]) -> usize {
		let Some(p) = self.session.playlists.get(playlist) else {
			return 0;
		};
		let mut rows = rows.to_vec();
		rows.sort_unstable();
		rows.dedup();
		let copied: Vec<(PathBuf, bool)> = rows
			.iter()
			.filter_map(|&row| p.tracks.get(row))
			.map(|path| (path.clone(), p.from_library.contains(path)))
			.collect();
		if copied.is_empty() {
			return 0;
		}
		self.copied_tracks = copied;
		self.copied_tracks.len()
	}

	/// Ctrl+V: insert the tracks copied with [`Self::copy_rows`] into `playlist` at row `at`
	/// (or the end). They can be pasted any number of times, into any playlist, including the
	/// one they came from. Each paste can be undone with [`Self::undo_edit`]. Returns the row of the first pasted track and how many were pasted,
	/// or `None` if nothing has been copied or the playlist doesn't exist.
	pub fn paste_tracks(&mut self, playlist: usize, at: Option<usize>) -> Option<(usize, usize)> {
		if self.copied_tracks.is_empty() || playlist >= self.session.playlists.len() {
			return None;
		}
		// Library tracks stay library tracks in their new playlist, as with a drag.
		let from_library = self
			.copied_tracks
			.iter()
			.filter(|(_, library)| *library)
			.map(|(path, _)| path.clone());
		self.session.playlists[playlist]
			.from_library
			.extend(from_library);
		// Cloned because the copy stays available for the next paste.
		let paths: Vec<PathBuf> = self
			.copied_tracks
			.iter()
			.map(|(path, _)| path.clone())
			.collect();
		let count = paths.len();
		let first = self.insert_tracks(playlist, at, paths.clone());
		// Remembered so Ctrl+Z can take the pasted tracks out again.
		self.remember_edit(RowEdit {
			kind: EditKind::Pasted,
			playlist,
			rows: (first..).zip(paths).collect(),
		});
		Some((first, count))
	}

	/// Add a new playlist tab and make it active. Returns its index.
	pub fn new_playlist(&mut self, name: impl Into<String>, tracks: Vec<PathBuf>) -> usize {
		self.session.playlists.push(Playlist::new(name, tracks));
		self.edits += 1;
		self.session.active = self.session.playlists.len() - 1;
		self.session.active
	}

	/// Open the playlist for an artist, album or release (library panel and release finder).
	/// A tab is reused only if it is called `name` **and** holds exactly `tracks` (in any
	/// order, so a sorted tab still counts): it becomes the active tab, left as it was.
	/// Otherwise a new tab holding `tracks` is added, so two albums that share a title (two
	/// artists' "Greatest Hits"), or a tab whose tracks were edited, don't get mixed up.
	/// Returns the tab's index. The tracks come from the library, so they are remembered as
	/// library tracks (see [`Self::insert_library_tracks`]).
	pub fn open_or_create_playlist(&mut self, name: &str, tracks: Vec<PathBuf>) -> usize {
		let existing = self
			.session
			.playlists
			.iter()
			.position(|p| p.name == name && same_tracks(&p.tracks, &tracks));
		match existing {
			Some(existing) => {
				self.session.active = existing;
				existing
			}
			None => {
				let p = self.new_playlist(name, Vec::new());
				self.insert_library_tracks(p, None, tracks);
				p
			}
		}
	}

	/// Add an empty tab named "Playlist N" (N = the new tab count) and make it active.
	pub fn new_numbered_playlist(&mut self) -> usize {
		let n = self.session.playlists.len() + 1;
		self.new_playlist(format!("Playlist {n}"), Vec::new())
	}

	/// The active playlist, or a new empty one named `name` if there are no playlists yet.
	pub fn active_or_new_playlist(&mut self, name: &str) -> usize {
		if self.session.playlists.is_empty() {
			self.new_playlist(name, Vec::new());
		}
		self.session.active
	}

	/// Close (delete) a playlist tab. Closing the playing tab stops playback; closing any
	/// other tab leaves it alone. Ctrl+Shift+T brings it back; Ctrl+Z doesn't.
	pub fn close_playlist(&mut self, playlist: usize) {
		if playlist >= self.session.playlists.len() {
			return;
		}
		if self.playing_playlist == Some(playlist) {
			// The engine answers with `Event::Stopped`, which clears the now-playing display.
			self.stop();
			self.queue.clear();
		}
		let closed = self.session.playlists.remove(playlist);
		self.remember_closed(playlist, closed);
		self.last_selected.remove(&playlist);
		self.renumber_last_selected(|p| if p > playlist { p - 1 } else { p });
		// The undo history refers to tabs by position, and closing shifts the tabs after this
		// one, so the history no longer fits.
		self.clear_edit_history();
		self.edits += 1;
		self.playing_playlist = match self.playing_playlist {
			Some(p) if p == playlist => None,
			Some(p) if p > playlist => Some(p - 1),
			other => other,
		};
		if self.session.active >= playlist && self.session.active > 0 {
			self.session.active -= 1;
		}
		self.session.active = self
			.session
			.active
			.min(self.session.playlists.len().saturating_sub(1));
	}

	/// Move the playlist tab at `from` so it ends up at position `to` (both 0 = first), e.g.
	/// after the user drags a tab. The active and playing tabs keep pointing at the same
	/// playlists, wherever those end up. Ctrl+Z moves it back.
	pub fn move_playlist(&mut self, from: usize, to: usize) {
		if self.move_playlist_untracked(from, to).is_some() {
			self.remember_step(UndoStep::PlaylistMoved { from, to });
		}
	}

	/// The move itself, without adding an undo step. `None` if nothing moved.
	fn move_playlist_untracked(&mut self, from: usize, to: usize) -> Option<RowsChanged> {
		let count = self.session.playlists.len();
		if from >= count || to >= count || from == to {
			return None;
		}
		let playlist = self.session.playlists.remove(from);
		self.session.playlists.insert(to, playlist);
		self.renumber_last_selected(|p| index_after_move(p, from, to));
		// Tab positions changed, so caches keyed by position must recompute.
		self.edits += 1;
		self.session.active = index_after_move(self.session.active, from, to);
		self.playing_playlist = self.playing_playlist.map(|p| index_after_move(p, from, to));
		Some(RowsChanged::Tabs {
			shown: self.session.active,
		})
	}

	/// Remember `row` as the track last selected in `playlist` (see [`Self::last_selected_row`]).
	pub fn remember_selected(&mut self, playlist: usize, row: usize) {
		let track = self
			.session
			.playlists
			.get(playlist)
			.and_then(|p| p.tracks.get(row));
		if let Some(path) = track {
			// The clone is needed: the note must outlive the track being removed or moved.
			self.last_selected.insert(playlist, (row, path.clone()));
		}
	}

	/// The row of the track last selected in `playlist`, found again by its file if it has
	/// moved. `None` if nothing was selected there since the app started, or it was removed.
	pub fn last_selected_row(&self, playlist: usize) -> Option<usize> {
		let (row, path) = self.last_selected.get(&playlist)?;
		let tracks = &self.session.playlists.get(playlist)?.tracks;
		if tracks.get(*row) == Some(path) {
			return Some(*row);
		}
		tracks.iter().position(|t| t == path)
	}

	/// Tab positions changed: file each last selected track under its playlist's new position.
	fn renumber_last_selected(&mut self, new_position: impl Fn(usize) -> usize) {
		self.last_selected = std::mem::take(&mut self.last_selected)
			.into_iter()
			.map(|(playlist, track)| (new_position(playlist), track))
			.collect();
	}

	/// Keep a closed tab so it can be reopened, dropping the oldest if there are too many.
	fn remember_closed(&mut self, position: usize, playlist: Playlist) {
		self.closed_playlists.push((position, playlist));
		if self.closed_playlists.len() > MAX_CLOSED_PLAYLISTS {
			self.closed_playlists.remove(0);
		}
	}

	/// Bring back the most recently closed tab at the position it had, and make it active.
	/// Returns its index, or `None` if no tab has been closed.
	pub fn reopen_closed_playlist(&mut self) -> Option<usize> {
		let (position, playlist) = self.closed_playlists.pop()?;
		let index = self.insert_playlist(position, playlist);
		// The undo history refers to tabs by position, and this shifts them without a step of
		// its own, so the history no longer fits.
		self.clear_edit_history();
		Some(index)
	}

	/// Put `playlist` back at tab `position` (or last, if other tabs have closed since) and
	/// make it the active tab. Returns where it went.
	fn insert_playlist(&mut self, position: usize, playlist: Playlist) -> usize {
		let index = position.min(self.session.playlists.len());
		self.session.playlists.insert(index, playlist);
		self.renumber_last_selected(|p| if p >= index { p + 1 } else { p });
		self.edits += 1;
		// The playing tab moves right if the playlist lands before it.
		if let Some(p) = self.playing_playlist
			&& p >= index
		{
			self.playing_playlist = Some(p + 1);
		}
		self.session.active = index;
		index
	}

	/// Save settings and playlists if they changed since the last save. Called periodically,
	/// so a crash loses at most a few seconds of edits. (The playback position alone doesn't
	/// count as a change; it's saved on quit.)
	pub fn autosave(&mut self) {
		if self.history_dirty || !self.unchanged_since_save() {
			self.save();
		}
	}

	/// True if settings (ignoring the resume point) and playlists match the last save.
	/// Compares in place rather than building a copy to compare against.
	fn unchanged_since_save(&mut self) -> bool {
		let Some((saved_settings, saved_session)) = &self.last_saved else {
			return false;
		};
		// The saved copy has no resume point; set ours aside briefly so it isn't compared.
		let resume = self.settings.resume.take();
		let same = *saved_settings == self.settings && *saved_session == self.session;
		self.settings.resume = resume;
		same
	}

	fn snapshot(&self) -> (Settings, Session) {
		let settings = Settings {
			resume: None,
			..self.settings.clone()
		};
		(settings, self.session.clone())
	}

	/// Restore the playback saved by the last session (paused). Returns whether it did.
	pub fn restore_last_session(&mut self) -> bool {
		let Some(r) = self.settings.resume.clone() else {
			return false;
		};
		let fits = self
			.session
			.playlists
			.get(r.playlist)
			.is_some_and(|p| r.track < p.tracks.len());
		if !fits {
			return false;
		}
		self.resume_at(
			r.playlist,
			r.track,
			Duration::from_millis(r.position_ms),
			true,
		);
		true
	}

	/// Save settings and playlists.
	pub fn save(&mut self) {
		self.remember_last_played();
		if let Some(resume) = self.resume_point() {
			self.settings.resume = Some(resume);
		}
		if let Err(e) = self.settings.save(&audious_library::paths::settings_file()) {
			log::warn!("saving settings: {e}");
		}
		if self.history_dirty {
			match self.history.save(&audious_library::paths::history_file()) {
				Ok(()) => self.history_dirty = false,
				Err(e) => log::warn!("saving history: {e}"),
			}
		}
		// Only playlists that changed since the last save are written, unless the library (and
		// so the titles in the files) changed too.
		let library_same = self
			.saved_library
			.as_ref()
			.is_some_and(|l| Arc::ptr_eq(l, &self.library));
		let unchanged_since = self
			.last_saved
			.as_ref()
			.filter(|_| library_same)
			.map(|(_, session)| session);
		let info = |path: &Path| self.track(path);
		let store = audious_library::PlaylistStore::default_location();
		if let Err(e) = store.save(&self.session, unchanged_since, info) {
			log::warn!("saving playlists: {e}");
		}
		self.last_saved = Some(self.snapshot());
		self.saved_library = Some(self.library.clone());
	}

	fn resume_point(&self) -> Option<audious_library::settings::Resume> {
		let playlist = self.playing_playlist?;
		let track = self.current_row()?;
		Some(audious_library::settings::Resume {
			playlist,
			track,
			position_ms: self.position.as_millis() as u64,
		})
	}

	/// Which row of `playlist` is playing, if any.
	/// A counter that goes up whenever playlist contents, playlist names or the library change.
	/// Views compare it with the value they last drew to skip needless redraws.
	pub fn edits(&self) -> u64 {
		self.edits
	}

	/// Rename a playlist.
	pub fn rename_playlist(&mut self, playlist: usize, name: String) {
		if let Some(p) = self.session.playlists.get_mut(playlist) {
			p.name = name;
			self.edits += 1;
		}
	}

	pub fn playing_row(&self, playlist: usize) -> Option<usize> {
		(self.playing_playlist == Some(playlist))
			.then(|| self.current_row())
			.flatten()
	}

	/// The row `playlist` was left on when another playlist started playing, where it will
	/// carry on from (shown with a pause icon). `None` for the playing playlist, and for one
	/// that is new, was stopped or played to its end.
	pub fn left_row(&self, playlist: usize) -> Option<usize> {
		if self.playing_playlist == Some(playlist) {
			return None;
		}
		self.session.playlists.get(playlist)?.last_played_row()
	}
}

/// Whether two track lists hold the same files, ignoring their order (each file must appear
/// the same number of times in both).
fn same_tracks(a: &[PathBuf], b: &[PathBuf]) -> bool {
	if a.len() != b.len() {
		return false;
	}
	// Sorting borrowed paths (`&PathBuf`) compares them without copying any.
	let mut a: Vec<&PathBuf> = a.iter().collect();
	let mut b: Vec<&PathBuf> = b.iter().collect();
	a.sort_unstable();
	b.sort_unstable();
	a == b
}

/// The rows of `tracks` that repeat a file already in the list, in ascending order. The first
/// copy of each file is kept, except that the row `keep` (the playing track) always stays, so
/// removing duplicates never stops playback; then the other copies of that file go instead.
pub fn duplicate_rows(tracks: &[PathBuf], keep: Option<usize>) -> Vec<usize> {
	// Each file seen so far, with the row whose copy stays.
	let mut kept: HashMap<&Path, usize> = HashMap::new();
	if let Some(row) = keep
		&& let Some(path) = tracks.get(row)
	{
		kept.insert(path, row);
	}
	let mut duplicates = Vec::new();
	for (row, path) in tracks.iter().enumerate() {
		let kept_row = *kept.entry(path).or_insert(row);
		if kept_row != row {
			duplicates.push(row);
		}
	}
	duplicates
}

/// Where the item at `index` ends up after the item at `from` is moved to `to` in the same
/// list. The moved item itself goes to `to`; the items it jumped over shift one place to fill
/// the gap; the rest stay put.
pub fn index_after_move(index: usize, from: usize, to: usize) -> usize {
	if index == from {
		to
	} else if from < index && index <= to {
		index - 1
	} else if to <= index && index < from {
		index + 1
	} else {
		index
	}
}

/// The tab next to `index` among `count` tabs: the one on the right if `forward`, otherwise the
/// one on the left. `None` at either end (it doesn't wrap round).
pub fn neighbour_tab(index: usize, count: usize, forward: bool) -> Option<usize> {
	if forward {
		let next = index + 1;
		(next < count).then_some(next)
	} else {
		index.checked_sub(1).filter(|&left| left < count)
	}
}

/// How many earlier tracks Previous can go back through with True Shuffle on (see
/// [`AppState::reroll_true_shuffle`]). Keeps the queue from growing without end.
const TRUE_SHUFFLE_BACK_LIMIT: usize = 100;

/// The rows of `played` (oldest first) to keep in front of the playing row `current`, for
/// Previous: at most `limit` of the latest ones, oldest first, each row once (its latest play)
/// and without `current`, so the playing row is in the queue only once.
fn recent_rows(played: &[usize], current: usize, limit: usize) -> Vec<usize> {
	let mut recent: Vec<usize> = Vec::new();
	for &row in played.iter().rev() {
		if recent.len() == limit {
			break;
		}
		if row != current && !recent.contains(&row) {
			recent.push(row);
		}
	}
	recent.reverse();
	recent
}

/// Translate the engine queue through a playlist edit.
///
/// `queue[i]` is the playlist row of engine entry `i`; `origin[new_row]` is the old row each
/// track came from (`None` = newly added). Returns the new queue and, if something is playing
/// (engine entry `playing`), where it went: its new position, or, if it was removed, the
/// position of the first surviving track that would have followed it.
///
/// In order (not shuffled), the new queue is simply the new playlist order. Shuffled, the
/// existing play order is kept and new tracks are appended to it.
fn remap_queue(
	queue: &[usize],
	playing: Option<usize>,
	old_len: usize,
	origin: &[Option<usize>],
	shuffle: bool,
) -> (Vec<usize>, Option<PlayingIndex>) {
	let mut old_to_new = vec![None; old_len];
	for (new, old) in origin.iter().enumerate() {
		if let Some(old) = *old
			&& old < old_len
		{
			old_to_new[old] = Some(new);
		}
	}
	let moved = |old: usize| old_to_new.get(old).copied().flatten();
	let new_queue: Vec<usize> = if shuffle {
		let kept = queue.iter().filter_map(|&r| moved(r));
		let added = origin
			.iter()
			.enumerate()
			.filter(|(_, o)| o.is_none())
			.map(|(new, _)| new);
		kept.chain(added).collect()
	} else {
		(0..origin.len()).collect()
	};
	let position_of = |row: usize| new_queue.iter().position(|&r| r == row);

	let playing =
		playing
			.filter(|&q| q < queue.len())
			.map(|q| match moved(queue[q]).and_then(position_of) {
				Some(i) => PlayingIndex::At(i),
				None => {
					let next = queue[q + 1..]
						.iter()
						.find_map(|&r| moved(r))
						.and_then(position_of)
						.unwrap_or(new_queue.len());
					PlayingIndex::Removed { next }
				}
			});
	(new_queue, playing)
}

/// Leave the rows `keep` rejects out of an engine queue, and move `playing` (where the
/// playing track is in `queue`) to match. With `PlayingIndex::At`, the playing row must be one
/// that `keep` accepts.
fn filter_queue(
	queue: &[usize],
	playing: Option<PlayingIndex>,
	keep: impl Fn(usize) -> bool,
) -> (Vec<usize>, Option<PlayingIndex>) {
	// How many kept rows come before position `i` of the old queue, which is where position
	// `i` (or the first kept row after it) lands in the new one.
	let kept_before = |i: usize| {
		queue[..i.min(queue.len())]
			.iter()
			.filter(|&&r| keep(r))
			.count()
	};
	let playing = playing.map(|p| match p {
		PlayingIndex::At(i) => PlayingIndex::At(kept_before(i)),
		PlayingIndex::Removed { next } => PlayingIndex::Removed {
			next: kept_before(next),
		},
	});
	let new_queue = queue.iter().copied().filter(|&r| keep(r)).collect();
	(new_queue, playing)
}

/// A non-zero seed for random choices, from the clock.
pub fn seed() -> u64 {
	let nanos = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |d| d.as_nanos() as u64);
	nanos | 1
}

fn engine_repeat(repeat: Repeat) -> RepeatMode {
	match repeat {
		Repeat::Off => RepeatMode::Off,
		Repeat::All => RepeatMode::All,
		Repeat::One => RepeatMode::One,
	}
}

/// The engine's form of the saved ReplayGain settings.
///
/// The engine only knows Track and Album, so Automatic is decided here, where shuffle is
/// known: album gain for in-order listening, track gain while shuffling. If the queue is all
/// `one_release`, shuffling keeps the album gain, as nothing from elsewhere plays in between.
pub fn engine_replay_gain(settings: &Settings, one_release: bool) -> ReplayGainSettings {
	ReplayGainSettings {
		mode: match settings.replay_gain {
			ReplayGain::Off => ReplayGainMode::Off,
			ReplayGain::Track => ReplayGainMode::Track,
			ReplayGain::Album => ReplayGainMode::Album,
			ReplayGain::Automatic if settings.shuffle && !one_release => ReplayGainMode::Track,
			ReplayGain::Automatic => ReplayGainMode::Album,
		},
		prevent_clipping: settings.replay_gain_prevent_clipping,
		preamp_db: settings.replay_gain_preamp_db,
		untagged_db: settings.replay_gain_untagged_db,
	}
}

/// The engine's form of the saved crossfade settings: the fade length, or `None` when off.
pub fn engine_crossfade(settings: &Settings) -> Option<Duration> {
	settings
		.crossfade
		.then(|| Duration::from_secs(u64::from(settings.crossfade_seconds)))
}

/// The engine's form of the saved equalizer settings. Bands missing from the saved list are
/// 0 dB; extra ones are ignored. An automatic preamp is worked out from the bands here, so
/// everything that shows or plays the settings agrees on it.
pub fn engine_equalizer(settings: &Settings) -> EqualizerSettings {
	let mut gains_db = [0.0; BAND_COUNT];
	for (gain, &saved) in gains_db.iter_mut().zip(&settings.equalizer_gains_db) {
		*gain = saved;
	}
	EqualizerSettings {
		enabled: settings.equalizer,
		preamp_db: if settings.equalizer_auto_preamp() {
			auto_preamp_db(&gains_db)
		} else {
			settings.equalizer_preamp_db
		},
		gains_db,
	}
}

/// The engine's form of the saved extra stereo settings.
pub fn engine_extra_stereo(settings: &Settings) -> ExtraStereoSettings {
	ExtraStereoSettings {
		enabled: settings.extra_stereo,
		intensity: settings.extra_stereo_intensity,
	}
}

/// Clamp `volume` to `0.0..=1.0` and round it to the nearest 1%.
///
/// Adding and subtracting 0.05 steps in floating point can land on `0.99999994` instead of
/// `1.0`. The engine only plays bit-perfect at exactly `1.0`, so rounding keeps full volume exact.
///
/// A value that isn't a real number (NaN, which another program can send over MPRIS) becomes
/// silence: `clamp` lets NaN straight through, and a NaN volume would reach the engine and the
/// saved settings.
fn snap_volume(volume: f32) -> f32 {
	if volume.is_nan() {
		return 0.0;
	}
	(volume.clamp(0.0, 1.0) * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn neighbour_tabs_stop_at_the_ends() {
		assert_eq!(neighbour_tab(1, 3, true), Some(2));
		assert_eq!(neighbour_tab(1, 3, false), Some(0));
		assert_eq!(neighbour_tab(2, 3, true), None, "last tab");
		assert_eq!(neighbour_tab(0, 3, false), None, "first tab");
		assert_eq!(neighbour_tab(0, 1, true), None, "only tab");
	}

	fn one_track_library() -> Arc<Index> {
		let track = Track {
			path: "/m/a.flac".into(),
			..Default::default()
		};
		Arc::new(Index::new(vec!["/m".into()], vec![track]))
	}

	fn running(done: usize, total: usize) -> ReplayGainScan {
		ReplayGainScan {
			done,
			total,
			cancel: Arc::new(AtomicBool::new(false)),
		}
	}

	#[test]
	fn track_search_uses_the_installed_library() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		assert!(s.search_tracks("a", 10).is_empty(), "empty library");
		s.set_library(LoadedLibrary::new(one_track_library()));
		let hits = s.search_tracks("a", 10);
		assert_eq!(hits.len(), 1);
		assert_eq!(hits[0].0.track, 0);
		assert!(s.track(Path::new("/m/a.flac")).is_some());
	}

	#[test]
	fn replaygain_scan_waits_for_the_library_scan() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		// The default settings may already hold the system's Music folder.
		s.settings.music_roots.clear();
		assert!(!can_start_replaygain_scan(&s), "no music folder");
		assert_eq!(
			replaygain_scan_blocked(&s),
			Some("Add a music folder first")
		);

		s.settings.music_roots = vec!["/m".into()];
		s.set_library(LoadedLibrary::new(one_track_library()));
		s.scan = Some(ScanProgress {
			phase: ScanPhase::Reading,
			done: 1,
			total: 10,
		});
		assert!(!can_start_replaygain_scan(&s), "library scan still running");

		s.scan = None;
		assert!(
			!can_start_replaygain_scan(&s),
			"scan ended but a folder couldn't be reached"
		);

		s.library_fully_scanned = true;
		assert!(can_start_replaygain_scan(&s), "library scanned");
		assert_eq!(replaygain_scan_blocked(&s), None);

		s.set_library(LoadedLibrary::new(Arc::new(Index::default())));
		assert_eq!(
			replaygain_scan_blocked(&s),
			Some("No tracks in the library"),
			"folders scanned but no music in them"
		);
		s.set_library(LoadedLibrary::new(one_track_library()));

		s.replaygain_scan = Some(running(0, 0));
		assert!(!can_start_replaygain_scan(&s), "already running");
	}

	#[test]
	fn rescan_waits_for_both_scans() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		assert_eq!(rescan_blocked(&s), None);

		s.scan = Some(ScanProgress {
			phase: ScanPhase::Walking,
			done: 0,
			total: 0,
		});
		assert_eq!(rescan_blocked(&s), Some("Library scan in progress"));

		s.scan = None;
		s.replaygain_scan = Some(running(2, 10));
		assert_eq!(rescan_blocked(&s), Some("ReplayGain scan in progress"));

		s.replaygain_scan = None;
		assert_eq!(rescan_blocked(&s), None);
	}

	#[test]
	fn replaygain_status_line_says_why_the_scan_is_off() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.settings.music_roots = vec!["/m".into()];
		s.set_library(LoadedLibrary::new(one_track_library()));
		let summary = ReplayGainSummary {
			measured: 3,
			failed: 0,
			cancelled: false,
		};
		s.last_replaygain_scan = Some(summary);

		// A folder was just added: its library scan is running.
		s.scan = Some(ScanProgress {
			phase: ScanPhase::Walking,
			done: 0,
			total: 0,
		});
		assert_eq!(
			replaygain_status_line(&s).as_deref(),
			Some("Available once the library scan has finished")
		);

		// Scanned everything: back to how the last ReplayGain scan ended.
		s.scan = None;
		s.library_fully_scanned = true;
		assert_eq!(
			replaygain_status_line(&s),
			replaygain_scan_text(None, Some(&summary))
		);

		// While it runs, the line shows its progress.
		let scan = running(2, 10);
		let progress = replaygain_scan_text(Some(&scan), Some(&summary));
		s.replaygain_scan = Some(scan);
		assert_eq!(replaygain_status_line(&s), progress);
	}

	/// "Rescan" is offered only once a scan has measured something and nothing is left to do.
	#[test]
	fn replaygain_already_measured_needs_every_track_covered() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let mut tagged = Track {
			path: "/m/tagged.flac".into(),
			..Default::default()
		};
		tagged.replay_gain.track_gain_db = Some(-6.0);
		tagged.replay_gain.album_gain_db = Some(-7.0);
		let untagged = Track {
			path: "/m/untagged.flac".into(),
			..Default::default()
		};
		let library = Index::new(vec!["/m".into()], vec![tagged, untagged]);
		s.set_library(LoadedLibrary::new(Arc::new(library)));
		assert!(!replaygain_already_measured(&s), "nothing measured yet");

		let measured = |path: &str| {
			Arc::new(HashMap::from([(
				PathBuf::from(path),
				ReplayGainTags::default(),
			)]))
		};
		s.set_measured_gains(measured("/m/other.flac"));
		assert!(
			!replaygain_already_measured(&s),
			"the untagged track still needs measuring"
		);

		s.set_measured_gains(measured("/m/untagged.flac"));
		assert!(replaygain_already_measured(&s), "every track covered");
	}

	#[test]
	fn library_scan_text_follows_phase() {
		assert_eq!(library_scan_text(None), None);
		let walking = ScanProgress {
			phase: ScanPhase::Walking,
			done: 500,
			total: 0,
		};
		assert_eq!(
			library_scan_text(Some(&walking)).as_deref(),
			Some("Scanning library… 500 files")
		);
		let reading = ScanProgress {
			phase: ScanPhase::Reading,
			done: 3,
			total: 10,
		};
		assert_eq!(
			library_scan_text(Some(&reading)).as_deref(),
			Some("Reading tags 3/10")
		);
	}

	#[test]
	fn replaygain_scan_text_follows_the_scan() {
		assert_eq!(replaygain_scan_text(None, None), None, "never run");
		assert_eq!(
			replaygain_scan_text(Some(&running(0, 0)), None).as_deref(),
			Some("Finding tracks to measure…")
		);
		assert_eq!(
			replaygain_scan_text(Some(&running(120, 3400)), None).as_deref(),
			Some("Measuring loudness… 120 / 3,400 files")
		);

		let ended = |measured, failed, cancelled| ReplayGainSummary {
			measured,
			failed,
			cancelled,
		};
		let text = |summary| replaygain_scan_text(None, Some(&summary));
		assert_eq!(
			text(ended(3380, 20, false)).as_deref(),
			Some("Measured 3,380 files (20 couldn't be read)")
		);
		assert_eq!(
			text(ended(12, 0, false)).as_deref(),
			Some("Measured 12 files")
		);
		assert_eq!(
			text(ended(0, 0, false)).as_deref(),
			Some("Every track already has ReplayGain values")
		);
		assert_eq!(
			text(ended(40, 0, true)).as_deref(),
			Some("Stopped after measuring 40 files")
		);
	}

	#[test]
	fn saved_equalizer_gains_of_any_length_reach_the_engine() {
		let mut settings = Settings::default();
		assert_eq!(engine_equalizer(&settings).gains_db, [0.0; BAND_COUNT]);

		settings.equalizer_gains_db = vec![3.0, -2.0];
		let eq = engine_equalizer(&settings);
		assert_eq!(eq.gains_db[..3], [3.0, -2.0, 0.0], "missing bands are flat");

		settings.equalizer_gains_db = vec![1.0; BAND_COUNT + 4];
		assert_eq!(
			engine_equalizer(&settings).gains_db,
			[1.0; BAND_COUNT],
			"extra values are ignored"
		);
	}

	#[test]
	fn equalizer_sliders_and_presets_turn_it_on_but_flat_does_not() {
		let mut state = AppState::new(Settings::default(), Session::default(), "x".into());
		state.set_equalizer_gains([0.0; BAND_COUNT]);
		assert!(
			!state.settings.equalizer,
			"Flat changes nothing, so stays off"
		);

		state.set_equalizer_band(2, 4.0);
		assert!(state.settings.equalizer);
		assert_eq!(engine_equalizer(&state.settings).gains_db[2], 4.0);

		state.update_settings(|settings| settings.equalizer = false);
		state.set_equalizer_preamp(-3.0);
		assert!(state.settings.equalizer);
		assert_eq!(state.settings.equalizer_preamp_db, -3.0);

		// A band number past the end is ignored rather than crashing.
		state.set_equalizer_band(BAND_COUNT, 5.0);
		assert_eq!(state.settings.equalizer_gains_db.len(), BAND_COUNT);

		state.reset_equalizer();
		let eq = engine_equalizer(&state.settings);
		assert!(eq.enabled, "reset leaves the switch alone");
		assert!(!eq.alters_audio(), "but the sound is flat again");
	}

	#[test]
	fn the_automatic_preamp_follows_the_bands_until_set_by_hand() {
		let mut state = AppState::new(Settings::default(), Session::default(), "x".into());
		let preamp = |state: &AppState| engine_equalizer(&state.settings).preamp_db;
		state.set_equalizer_band(5, 6.0);
		assert_eq!(preamp(&state), -6.0);
		state.set_equalizer_band(5, -6.0);
		assert_eq!(preamp(&state), 0.0, "a cut needs no room");

		// Moving the preamp takes over from the automatic one.
		state.set_equalizer_band(5, 6.0);
		state.set_equalizer_preamp(-2.0);
		assert_eq!(preamp(&state), -2.0);
		state.set_equalizer_band(5, 9.0);
		assert_eq!(preamp(&state), -2.0);

		state.set_equalizer_auto_preamp(true);
		assert_eq!(preamp(&state), -9.0);
		state.set_equalizer_auto_preamp(false);
		assert_eq!(
			preamp(&state),
			-9.0,
			"switching it off changes nothing by itself"
		);

		state.reset_equalizer();
		assert!(state.settings.equalizer_auto_preamp());
		assert_eq!(preamp(&state), 0.0);
	}

	#[test]
	fn update_settings_sends_only_what_changed() {
		let mut state = AppState::new(Settings::default(), Session::default(), "x".into());
		// With no engine installed, every command sent is reported as one "audio engine"
		// error, so the error count shows how many commands went out.
		let sent = |state: &AppState| state.error_count;

		state.update_settings(|settings| settings.crossfade_seconds = 9);
		assert_eq!(
			sent(&state),
			0,
			"length alone changes nothing while crossfade is off"
		);

		state.update_settings(|settings| settings.crossfade = true);
		assert_eq!(sent(&state), 1);

		state.update_settings(|settings| {
			settings.limiter = true;
			settings.extra_stereo = true;
		});
		assert_eq!(sent(&state), 3, "one command per changed effect");

		state.update_settings(|settings| settings.limiter = true);
		assert_eq!(
			sent(&state),
			3,
			"setting the same value again sends nothing"
		);
	}

	#[test]
	fn bit_perfect_toggle_turns_effects_off_and_back_on() {
		let settings = Settings {
			replay_gain: ReplayGain::Track,
			equalizer: true,
			..Default::default()
		};
		let mut state = AppState::new(settings.clone(), Session::default(), "x".into());

		assert!(state.toggle_bit_perfect(), "first press turns it on");
		assert!(!state.settings.has_sample_changing_effects());
		assert_eq!(
			state.error_count, 2,
			"one engine command per effect turned off"
		);

		assert!(!state.toggle_bit_perfect(), "second press turns it off");
		assert_eq!(state.settings, settings);
	}

	#[test]
	fn turning_an_effect_on_ends_bit_perfect_mode() {
		let settings = Settings {
			equalizer: true,
			..Default::default()
		};
		let mut state = AppState::new(settings, Session::default(), "x".into());
		state.toggle_bit_perfect();

		state.update_settings(|settings| settings.mono = true);
		assert!(!state.settings.bit_perfect_mode());
		assert!(state.settings.mono, "the user's choice is kept");
		assert!(!state.settings.equalizer, "the forgotten effect stays off");

		// Changing something that isn't an effect leaves the mode on.
		state.update_settings(|settings| settings.mono = false);
		state.toggle_bit_perfect();
		state.update_settings(|settings| settings.crossfade_seconds = 3);
		assert!(state.settings.bit_perfect_mode());
	}

	#[test]
	fn crossfade_length_reaches_the_engine_only_when_on() {
		let mut settings = Settings {
			crossfade_seconds: 7,
			..Default::default()
		};
		assert_eq!(engine_crossfade(&settings), None);
		settings.crossfade = true;
		assert_eq!(engine_crossfade(&settings), Some(Duration::from_secs(7)));
	}

	#[test]
	fn automatic_replay_gain_follows_shuffle() {
		let mut settings = Settings {
			replay_gain: ReplayGain::Automatic,
			shuffle: false,
			..Default::default()
		};
		let mode =
			|settings: &Settings, one_release| engine_replay_gain(settings, one_release).mode;
		assert_eq!(mode(&settings, false), ReplayGainMode::Album);
		assert_eq!(mode(&settings, true), ReplayGainMode::Album);
		settings.shuffle = true;
		assert_eq!(mode(&settings, false), ReplayGainMode::Track);
		assert_eq!(mode(&settings, true), ReplayGainMode::Album);
	}

	/// Shuffling one release keeps its album gain, and the choice follows playlist edits,
	/// playlist switches, shuffle and the library.
	#[test]
	fn automatic_replay_gain_keeps_album_gain_when_shuffling_one_release() {
		let track = |path: &str, album: &str| Track {
			path: path.into(),
			artist: Some("Artist".into()),
			album: Some(album.into()),
			..Default::default()
		};
		let library = Index::new(
			vec!["/m".into()],
			vec![
				track("/m/a1.flac", "A"),
				track("/m/a2.flac", "A"),
				track("/m/b1.flac", "B"),
			],
		);
		let settings = Settings {
			replay_gain: ReplayGain::Automatic,
			shuffle: true,
			..Default::default()
		};
		let mut s = AppState::new(settings, Session::default(), "x".into());
		let one = s.new_playlist("One", vec!["/m/a1.flac".into(), "/m/a2.flac".into()]);
		let mixed = s.new_playlist("Mixed", vec!["/m/a1.flac".into(), "/m/b1.flac".into()]);

		s.play_playlist(one, 0);
		assert_eq!(s.replay_gain().mode, ReplayGainMode::Track, "tags unknown");
		s.set_library(LoadedLibrary::new(Arc::new(library)));
		assert_eq!(s.replay_gain().mode, ReplayGainMode::Album, "library read");

		s.play_playlist(mixed, 0);
		assert_eq!(s.replay_gain().mode, ReplayGainMode::Track, "two releases");
		s.set_shuffle(false);
		assert_eq!(s.replay_gain().mode, ReplayGainMode::Album, "in order");
		s.set_shuffle(true);
		assert_eq!(s.replay_gain().mode, ReplayGainMode::Track, "shuffling");
		s.remove_rows(mixed, &[1]);
		assert_eq!(s.replay_gain().mode, ReplayGainMode::Album, "one left");

		s.play_playlist(one, 0);
		assert_eq!(s.replay_gain().mode, ReplayGainMode::Album);
		s.update_settings(|settings| settings.replay_gain = ReplayGain::Track);
		assert_eq!(
			s.replay_gain().mode,
			ReplayGainMode::Track,
			"Track is Track"
		);
	}

	#[test]
	fn fixed_replay_gain_modes_ignore_shuffle() {
		for shuffle in [false, true] {
			let mode = |replay_gain| {
				let settings = Settings {
					replay_gain,
					shuffle,
					..Default::default()
				};
				let mode = engine_replay_gain(&settings, false).mode;
				assert_eq!(engine_replay_gain(&settings, true).mode, mode);
				mode
			};
			assert_eq!(mode(ReplayGain::Off), ReplayGainMode::Off);
			assert_eq!(mode(ReplayGain::Track), ReplayGainMode::Track);
			assert_eq!(mode(ReplayGain::Album), ReplayGainMode::Album);
		}
	}

	#[test]
	fn volume_steps_return_to_exactly_full() {
		let mut v = 1.0f32;
		for _ in 0..7 {
			v = snap_volume(v - 0.05);
		}
		for _ in 0..7 {
			v = snap_volume(v + 0.05);
		}
		assert_eq!(v, 1.0);
		assert_eq!(snap_volume(0.999_999_94), 1.0);
		assert_eq!(snap_volume(1.7), 1.0);
		assert_eq!(snap_volume(-0.2), 0.0);
	}

	#[test]
	fn volume_that_is_not_a_number_becomes_silence() {
		assert_eq!(snap_volume(f32::NAN), 0.0);
		assert_eq!(snap_volume(f32::INFINITY), 1.0);
		assert_eq!(snap_volume(f32::NEG_INFINITY), 0.0);
	}
	use audious_core::StreamSpec;

	fn info(path: &str) -> TrackInfo {
		TrackInfo {
			path: path.into(),
			container: "FLAC".into(),
			codec: "FLAC".into(),
			lossless: true,
			spec: StreamSpec {
				sample_rate: 44_100,
				channels: 2,
				bits_per_sample: Some(16),
			},
			duration: Some(Duration::from_secs(172)),
			total_frames: Some(7_585_200),
			bitrate_kbps: None,
			title: Some("Eight Easy Steps".into()),
			artist: Some("Alanis Morissette".into()),
			album: None,
			tags: vec![],
			replay_gain: Default::default(),
			replay_gain_measured: Default::default(),
		}
	}

	fn output() -> OutputFormat {
		OutputFormat {
			sample_rate: 44_100,
			channels: 2,
			sample_format: cpal_format(),
			period_frames: None,
			check: audious_core::DeviceCheck::Unverified,
			packed: false,
		}
	}

	/// The signal path of the test track at `volume`, in shared mode.
	fn path_at(volume: f32) -> SignalPath {
		SignalPath::new(&info("/m/a.flac").spec, true, &output(), volume, false)
	}

	fn path() -> SignalPath {
		path_at(1.0)
	}

	#[test]
	fn path_changed_updates_now_playing() {
		let mut s = AppState::new(Settings::default(), Session::default(), "Dracula".into());
		// Nothing playing: the event is ignored.
		s.apply_event(Event::PathChanged(path_at(0.5)));
		assert!(s.now.is_none());

		s.apply_event(Event::TrackStarted {
			index: 0,
			info: Box::new(info("/m/a.flac")),
			output: output(),
			path: path(),
		});
		let now = s.now.as_ref().expect("playing");
		assert!(now.path.is_unaltered());

		s.apply_event(Event::PathChanged(path_at(0.5)));
		let now = s.now.as_ref().expect("still playing");
		assert!(now.path.volume_scaled);
		assert_eq!(now.path.to_string(), "volume scaled");
	}

	#[test]
	fn starting_a_track_adds_it_to_the_history() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		assert!(s.history.entries().is_empty());
		for file in ["/m/a.flac", "/m/b.flac"] {
			s.apply_event(Event::TrackStarted {
				index: 0,
				info: Box::new(info(file)),
				output: output(),
				path: path(),
			});
		}
		let played: Vec<&Path> = s
			.history
			.entries()
			.iter()
			.map(|e| e.path.as_path())
			.collect();
		assert_eq!(played, [Path::new("/m/b.flac"), Path::new("/m/a.flac")]);
		assert!(s.history.entries()[0].played_at > 0);
	}

	#[test]
	fn history_keeps_only_the_configured_number_of_plays() {
		let settings = Settings {
			history_limit: 2,
			..Settings::default()
		};
		let mut s = AppState::new(settings, Session::default(), "x".into());
		for file in ["/m/a.flac", "/m/b.flac", "/m/c.flac"] {
			s.apply_event(Event::TrackStarted {
				index: 0,
				info: Box::new(info(file)),
				output: output(),
				path: path(),
			});
		}
		assert_eq!(s.history.entries().len(), 2);
	}

	#[test]
	fn lowering_the_history_limit_drops_old_plays_at_once() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		for file in ["/m/a.flac", "/m/b.flac", "/m/c.flac"] {
			s.apply_event(Event::TrackStarted {
				index: 0,
				info: Box::new(info(file)),
				output: output(),
				path: path(),
			});
		}
		s.set_history_limit(1);
		assert_eq!(s.settings.history_limit, 1);
		assert_eq!(s.history.entries().len(), 1);
		assert_eq!(s.history.entries()[0].path, Path::new("/m/c.flac"));
	}

	/// In exclusive mode the engine takes the sound card's own level; the slider follows.
	#[test]
	fn volume_changed_moves_the_slider() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.settings.volume = 1.0;
		assert!(s.apply_event(Event::VolumeChanged(0.4237)), "redraws");
		assert_eq!(
			s.settings.volume, 0.42,
			"snapped to whole percent like the slider"
		);
	}

	/// Exclusive mode on a card called `name`, with or without its own volume control.
	fn exclusive_on(name: &str, hardware_volume: Option<&str>) -> ExclusiveInfo {
		ExclusiveInfo {
			card: format!("{name} (hw:CARD=0,DEV=0)"),
			name: name.into(),
			hardware_volume: hardware_volume.map(Into::into),
		}
	}

	const BIFROST: &str = "Schiit Bifrost 2 Unison USB";

	#[test]
	fn volume_locks_only_for_a_fixed_card_without_its_own_control() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		assert!(!s.volume_locked(), "shared mode");

		s.exclusive = Some(exclusive_on(BIFROST, None));
		assert!(!s.volume_locked(), "fixed volume is off until chosen");

		s.settings.set_volume_fixed(BIFROST, true);
		assert!(s.volume_locked());

		// A card with its own control: the slider moves that, so no lock.
		s.exclusive = Some(exclusive_on(BIFROST, Some("PCM")));
		assert!(!s.volume_locked());

		// Another card isn't affected by the Bifrost's choice.
		s.exclusive = Some(exclusive_on("Some Other DAC", None));
		assert!(!s.volume_locked());
	}

	#[test]
	fn a_locked_volume_is_only_full_or_muted() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.exclusive = Some(exclusive_on(BIFROST, None));
		s.settings.set_volume_fixed(BIFROST, true);
		s.set_volume(0.4);
		assert_eq!(s.settings.volume, 1.0, "the slider can't turn it down");
		s.set_volume(0.0);
		assert_eq!(s.settings.volume, 0.0, "mute still works");
		s.set_volume(0.05);
		assert_eq!(s.settings.volume, 1.0, "unmuting goes back to full");
	}

	#[test]
	fn fixing_the_volume_turns_it_up_with_a_warning() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.exclusive = Some(exclusive_on(BIFROST, None));
		s.settings.volume = 0.3;
		let warnings = s.warning_count;
		s.set_volume_fixed(BIFROST, true);
		assert_eq!(s.settings.volume, 1.0);
		assert_eq!(s.warning_count, warnings + 1, "the jump is announced");
		assert!(
			s.last_warning
				.as_deref()
				.is_some_and(|w| w.contains("was 30%")),
			"{:?}",
			s.last_warning
		);

		// Muted stays muted, and nothing to announce.
		let mut muted = AppState::new(Settings::default(), Session::default(), "x".into());
		muted.exclusive = Some(exclusive_on(BIFROST, None));
		muted.settings.volume = 0.0;
		let warnings = muted.warning_count;
		muted.set_volume_fixed(BIFROST, true);
		assert_eq!(muted.settings.volume, 0.0);
		assert_eq!(muted.warning_count, warnings);

		// Turning it off leaves the volume where it is: no jump either way.
		s.set_volume_fixed(BIFROST, false);
		assert!(!s.volume_locked());
		assert_eq!(s.settings.volume, 1.0);
	}

	fn cpal_format() -> audious_core::output::SampleFormat {
		audious_core::output::SampleFormat::I32
	}

	/// Position ticks only count as visible when the time display, the seek slider step, the
	/// length or the underrun count changes.
	#[test]
	fn position_ticks_redraw_only_when_something_visible_changes() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let tick = |ms: u64, underruns: u64| Event::Position {
			position: Duration::from_millis(ms),
			duration: Some(Duration::from_secs(1000)),
			underruns,
		};
		// First tick: the length becomes known.
		assert!(s.apply_event(tick(0, 0)));
		// 1000 s track: one slider step is one second, so ticks within a second change nothing.
		assert!(!s.apply_event(tick(100, 0)));
		assert!(!s.apply_event(tick(900, 0)));
		// The displayed second (and the slider step) moves.
		assert!(s.apply_event(tick(1_000, 0)));
		// An underrun shows in the status bar.
		assert!(s.apply_event(tick(1_100, 1)));
		assert!(!s.apply_event(tick(1_200, 1)));
		// The state still keeps the exact position (for resuming and MPRIS).
		assert_eq!(s.position, Duration::from_millis(1_200));
		// Non-position events always count.
		assert!(s.apply_event(Event::Paused(true)));
	}

	#[test]
	fn seek_step_follows_position() {
		let d = Some(Duration::from_secs(200));
		assert_eq!(seek_step(Duration::ZERO, d), 0);
		assert_eq!(seek_step(Duration::from_secs(100), d), 500);
		assert_eq!(
			seek_step(Duration::from_secs(300), d),
			1000,
			"clamped at the end"
		);
		assert_eq!(seek_step(Duration::from_secs(5), None), 0, "unknown length");
	}

	#[test]
	fn a_wheel_notch_seeks_five_seconds() {
		// 200 s track: 1000 steps, so 5 s is 25 steps.
		assert_eq!(seek_wheel_step(Some(Duration::from_secs(200))), 25.0);
		assert_eq!(seek_wheel_step(None), 0.0, "unknown length");
		assert_eq!(seek_wheel_step(Some(Duration::ZERO)), 0.0, "empty track");
	}

	#[test]
	fn opening_an_existing_playlist_creates_nothing() {
		let mut s = AppState::new(Settings::default(), Session::default(), "Dracula".into());
		let album = vec![PathBuf::from("/jazz/1"), PathBuf::from("/jazz/2")];
		// The tab was sorted since, so its tracks are in another order: it still counts.
		let jazz = s.new_playlist("Jazz", album.iter().rev().cloned().collect());
		s.new_playlist("Other", Vec::new());

		let opened = s.open_or_create_playlist("Jazz", album);

		assert_eq!(opened, jazz);
		assert_eq!(s.session.active, jazz);
		assert_eq!(s.session.playlists.len(), 2);
		assert_eq!(
			s.session.playlists[jazz].tracks,
			vec![PathBuf::from("/jazz/2"), PathBuf::from("/jazz/1")],
			"the existing tab is left as it was"
		);
	}

	#[test]
	fn same_name_with_other_tracks_creates_a_playlist() {
		let mut s = AppState::new(Settings::default(), Session::default(), "Dracula".into());
		let queen = s.new_playlist("Greatest Hits", vec![PathBuf::from("/queen/1")]);

		let abba = vec![PathBuf::from("/abba/1"), PathBuf::from("/abba/2")];
		let opened = s.open_or_create_playlist("Greatest Hits", abba.clone());

		assert_ne!(opened, queen);
		assert_eq!(s.session.active, opened);
		assert_eq!(s.session.playlists.len(), 2);
		assert_eq!(s.session.playlists[opened].tracks, abba);
		// Opening it again goes back to that tab rather than making a third.
		assert_eq!(s.open_or_create_playlist("Greatest Hits", abba), opened);
		assert_eq!(s.session.playlists.len(), 2);
	}

	#[test]
	fn same_tracks_ignores_order_but_not_copies() {
		let paths = |list: &[&str]| list.iter().map(PathBuf::from).collect::<Vec<_>>();
		assert!(same_tracks(&paths(&["/a", "/b"]), &paths(&["/b", "/a"])));
		assert!(!same_tracks(&paths(&["/a", "/b"]), &paths(&["/a"])));
		assert!(!same_tracks(&paths(&["/a", "/a"]), &paths(&["/a", "/b"])));
	}

	#[test]
	fn same_tracks_under_a_different_name_still_creates_a_playlist() {
		let mut s = AppState::new(Settings::default(), Session::default(), "Dracula".into());
		let tracks = vec![PathBuf::from("/a"), PathBuf::from("/b")];
		s.new_playlist("My mix", tracks.clone());

		let opened = s.open_or_create_playlist("Some Album", tracks);

		assert_eq!(s.session.playlists.len(), 2);
		assert_eq!(s.session.playlists[opened].name, "Some Album");
		assert_eq!(s.session.active, opened);
	}

	#[test]
	fn events_drive_transport_and_now_playing() {
		let mut s = AppState::new(Settings::default(), Session::default(), "Dracula".into());
		let p = s.new_playlist("A", ["/a", "/b", "/m/a.flac"].map(PathBuf::from).to_vec());
		s.start_queue(p, 2, None, false);
		assert_eq!(s.transport, Transport::Stopped);

		s.apply_event(Event::TrackStarted {
			index: 2,
			info: Box::new(info("/m/a.flac")),
			output: output(),
			path: path(),
		});
		assert_eq!(s.transport, Transport::Playing);
		assert_eq!(s.playing_row(0), Some(2));
		assert_eq!(s.playing_row(1), None);
		assert_eq!(s.duration, Some(Duration::from_secs(172)));

		s.apply_event(Event::Position {
			position: Duration::from_secs(47),
			duration: None,
			underruns: 0,
		});
		assert_eq!(s.position, Duration::from_secs(47));
		assert_eq!(
			s.duration,
			Some(Duration::from_secs(172)),
			"kept when the event has none"
		);

		s.apply_event(Event::Paused(true));
		assert_eq!(s.transport, Transport::Paused);
		s.apply_event(Event::Paused(false));
		assert_eq!(s.transport, Transport::Playing);

		s.apply_event(Event::Error {
			path: Some("/m/bad.flac".into()),
			message: "corrupt".into(),
		});
		assert_eq!(
			s.errors.last().map(String::as_str),
			Some("/m/bad.flac: corrupt")
		);

		s.apply_event(Event::QueueFinished);
		assert_eq!(s.transport, Transport::Stopped);
		assert!(s.now.is_none());
	}

	#[test]
	fn network_outage_warns_once_until_a_track_plays() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let unreachable = |file: &str| Event::Unreachable {
			path: PathBuf::from(format!("/smb/{file}")),
			message: "Host is down (os error 112)".into(),
		};

		// The whole queue fails while the share is down: one warning, not one per track.
		s.apply_event(unreachable("one.flac"));
		s.apply_event(unreachable("two.flac"));
		assert_eq!(s.warning_count, 1);
		let warning = s.last_warning.clone().expect("a warning was set");
		assert!(warning.contains("\"one.flac\""), "{warning}");
		assert!(warning.contains("offline"), "{warning}");
		assert!(s.errors.is_empty(), "an outage is a warning, not an error");

		// Once something plays again, the next outage is reported afresh.
		s.apply_event(Event::TrackStarted {
			index: 0,
			info: Box::new(info("/m/a.flac")),
			output: output(),
			path: path(),
		});
		s.apply_event(unreachable("three.flac"));
		assert_eq!(s.warning_count, 2);
	}

	#[test]
	fn picking_another_track_during_an_outage_warns_again() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let unreachable = |file: &str| Event::Unreachable {
			path: PathBuf::from(format!("/smb/{file}")),
			message: "No such device (os error 19)".into(),
		};
		s.apply_event(unreachable("playing.flac"));
		assert_eq!(s.warning_count, 1);

		// The user double-clicks a track in another playlist, which is on the share too.
		let other = s.new_playlist("B", vec![PathBuf::from("/smb/other.flac")]);
		s.start_queue(other, 0, None, false);
		s.apply_event(unreachable("other.flac"));
		assert_eq!(s.warning_count, 2, "a new attempt gets its own warning");
		let warning = s.last_warning.clone().expect("a warning was set");
		assert!(warning.contains("\"other.flac\""), "{warning}");
	}

	/// Two playlists, A (three tracks) and B (one), with track `row` of A playing at 42 s.
	fn playing_a_at_42s(row: usize) -> AppState {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let a = s.new_playlist(
			"A",
			vec!["/m/a.flac".into(), "/m/b.flac".into(), "/m/c.flac".into()],
		);
		s.new_playlist("B", vec!["/m/d.flac".into()]);
		s.play_playlist(a, row);
		s.apply_event(Event::TrackStarted {
			index: row,
			info: Box::new(info("/m/b.flac")),
			output: output(),
			path: path(),
		});
		s.apply_event(Event::Position {
			position: Duration::from_secs(42),
			duration: None,
			underruns: 0,
		});
		s
	}

	#[test]
	fn switching_playlists_remembers_where_the_old_one_was() {
		let mut s = playing_a_at_42s(1);
		assert_eq!(s.session.playlists[0].last_played, None, "not yet");
		s.play_playlist(1, 0);
		let expected = LastPlayed {
			row: 1,
			path: "/m/b.flac".into(),
			position_ms: 42_000,
		};
		assert_eq!(s.session.playlists[0].last_played, Some(expected));
		assert_eq!(
			s.last_played_start(0),
			Some((1, Duration::from_secs(42))),
			"double-clicking A's tab carries on from there"
		);
		assert_eq!(s.last_played_start(1), None, "B was never left");
	}

	#[test]
	fn the_left_playlist_shows_where_it_will_carry_on() {
		let mut s = playing_a_at_42s(2);
		assert_eq!(s.left_row(0), None, "A is the one playing");
		s.play_playlist(1, 0);
		assert_eq!(s.left_row(0), Some(2), "A was left on its third track");
		assert_eq!(s.left_row(1), None, "B is the one playing now");
		assert_eq!(s.playing_row(0), None, "A's row is not the playing one");
	}

	#[test]
	fn stopping_starts_the_playlist_from_the_top_next_time() {
		let mut s = playing_a_at_42s(2);
		// A was left once, so it has a stored spot, then played again.
		s.play_playlist(1, 0);
		s.play_playlist_from_last_played(0);
		assert!(s.session.playlists[0].last_played.is_some());
		s.stop();
		s.apply_event(Event::Stopped);
		assert_eq!(s.last_played_start(0), None);
		// Starting B afterwards doesn't bring A's spot back: nothing was playing.
		s.play_playlist(1, 0);
		assert_eq!(s.left_row(0), None);
	}

	#[test]
	fn playing_to_the_end_starts_from_the_top_next_time() {
		let mut s = playing_a_at_42s(1);
		s.play_playlist(1, 0);
		s.play_playlist_from_last_played(0);
		assert!(s.session.playlists[0].last_played.is_some());
		s.apply_event(Event::QueueFinished);
		assert_eq!(s.session.playlists[0].last_played, None);
		assert_eq!(s.last_played_start(0), None);
	}

	#[test]
	fn shift_f_plays_the_shown_playlist_from_where_it_was_left() {
		let mut s = playing_a_at_42s(2);
		s.play_playlist(1, 0);
		s.session.active = 0;
		s.play_shown_playlist();
		assert_eq!(s.playing_playlist, Some(0));
		assert_eq!(s.starting_row, Some(2), "carries on at A's third track");
	}

	#[test]
	fn shift_f_plays_a_never_played_playlist_from_the_top() {
		let mut s = playing_a_at_42s(2);
		s.session.active = 1;
		s.play_shown_playlist();
		assert_eq!(s.playing_playlist, Some(1));
		assert_eq!(s.starting_row, Some(0));
	}

	#[test]
	fn shift_f_leaves_the_playing_playlist_alone() {
		let mut s = playing_a_at_42s(2);
		s.apply_event(Event::Paused(true));
		s.session.active = 0;
		s.play_shown_playlist();
		assert_eq!(s.transport, Transport::Paused, "still paused");
		assert_eq!(s.starting_row, None, "nothing restarted");
		assert_eq!(s.session.playlists[0].last_played, None);
	}

	#[test]
	fn a_removed_last_track_falls_back_to_the_start() {
		let mut s = playing_a_at_42s(1);
		s.play_playlist(1, 0);
		s.session.playlists[0].tracks.remove(1);
		assert_eq!(s.last_played_start(0), None);
	}

	#[test]
	fn filter_queue_moves_the_playing_index() {
		let queue = [0, 1, 2, 3, 4];
		let keep = |r: usize| r != 1 && r != 3;
		let (q, p) = filter_queue(&queue, Some(PlayingIndex::At(2)), keep);
		assert_eq!((q, p), (vec![0, 2, 4], Some(PlayingIndex::At(1))));
		let (_, p) = filter_queue(&queue, Some(PlayingIndex::Removed { next: 3 }), keep);
		assert_eq!(p, Some(PlayingIndex::Removed { next: 2 }));
		let (_, p) = filter_queue(&queue, None, keep);
		assert_eq!(p, None);
	}

	/// A state whose library has one music folder, `/music`, and playlist `p` holding three
	/// library tracks (two in `/music/gone`, one in `/music/kept`) and one dropped-in file.
	fn library_playlist_state() -> (AppState, usize) {
		let settings = Settings {
			music_roots: vec!["/music/gone".into(), "/music/kept".into()],
			..Settings::default()
		};
		let mut s = AppState::new(settings, Session::default(), "x".into());
		let p = s.new_playlist("A", vec!["/dropped/x.flac".into()]);
		s.insert_library_tracks(
			p,
			Some(0),
			[
				"/music/gone/a.flac",
				"/music/kept/b.flac",
				"/music/gone/c.flac",
			]
			.map(PathBuf::from)
			.to_vec(),
		);
		(s, p)
	}

	/// Remove the `/music/gone` music folder, as the settings page does.
	fn remove_gone_folder(s: &mut AppState) {
		assert!(s.settings.remove_music_folder(0));
		s.refresh_unavailable();
	}

	#[test]
	fn only_library_tracks_inside_a_music_folder_are_marked() {
		let (mut s, p) = library_playlist_state();
		// A history entry for a file outside the library is an ordinary track.
		s.insert_library_tracks(p, None, vec!["/elsewhere/d.flac".into()]);
		let marked: Vec<&Path> = s.session.playlists[p]
			.from_library
			.iter()
			.map(PathBuf::as_path)
			.collect();
		assert_eq!(
			marked,
			[
				Path::new("/music/gone/a.flac"),
				Path::new("/music/gone/c.flac"),
				Path::new("/music/kept/b.flac"),
			]
		);
	}

	#[test]
	fn removing_a_music_folder_greys_out_only_its_library_tracks() {
		let (mut s, p) = library_playlist_state();
		remove_gone_folder(&mut s);
		let unavailable: Vec<bool> = (0..4).map(|r| s.row_unavailable(p, r)).collect();
		assert_eq!(unavailable, [true, false, true, false]);

		// Playback skips them...
		s.start_queue(p, 1, None, false);
		assert_eq!(s.queue, [1, 3]);
		// ...and they can't be started.
		let warnings = s.warning_count;
		s.start_queue(p, 0, None, false);
		assert_eq!(s.warning_count, warnings + 1);
		assert_eq!(s.last_warning.as_deref(), Some(UNAVAILABLE_MESSAGE));
		assert_eq!(s.queue, [1, 3], "the queue is untouched");
	}

	#[test]
	fn removing_the_playing_tracks_folder_stops_it_at_once() {
		// There's no engine in tests, so every command sent records an "audio engine" error.
		// Counting errors tells us whether a command (here, Stop) was sent.
		let (mut s, p) = library_playlist_state();
		s.start_queue(p, 0, None, false);
		s.apply_event(Event::TrackStarted {
			index: 0,
			info: Box::new(info("/music/gone/a.flac")),
			output: output(),
			path: path(),
		});
		let errors = s.error_count;
		remove_gone_folder(&mut s);
		assert_eq!(s.error_count, errors + 1, "only Stop was sent");
	}

	#[test]
	fn removing_another_folder_skips_its_tracks_without_interrupting() {
		let (mut s, p) = library_playlist_state();
		s.start_queue(p, 1, None, false);
		s.apply_event(Event::TrackStarted {
			index: 1,
			info: Box::new(info("/music/kept/b.flac")),
			output: output(),
			path: path(),
		});
		let errors = s.error_count;
		remove_gone_folder(&mut s);
		// Row 1 keeps playing (an UpdateQueue, not a Stop); rows 0 and 2 are skipped.
		assert_eq!(s.error_count, errors + 1, "one UpdateQueue");
		assert_eq!(s.queue, [1, 3]);
		assert_eq!(s.playing_row(p), Some(1));

		// Editing the playlist keeps unavailable rows out of the queue.
		s.insert_tracks(p, None, vec!["/dropped/y.flac".into()]);
		assert_eq!(s.queue, [1, 3, 4]);
		assert_eq!(s.playing_row(p), Some(1));

		// Adding the folder back brings its tracks back into the queue.
		assert!(s.settings.add_music_folder("/music/gone".into()));
		s.refresh_unavailable();
		assert_eq!(s.queue, [0, 1, 2, 3, 4]);
		assert_eq!(s.playing_row(p), Some(1));
	}

	#[test]
	fn play_from_stopped_starts_at_the_first_playable_track() {
		let (mut s, p) = library_playlist_state();
		remove_gone_folder(&mut s);
		// Row 0 is greyed out, so playback starts at row 1.
		s.toggle_pause();
		assert_eq!(s.playing_row(p), Some(1));
		assert_eq!(s.queue, [1, 3]);
	}

	#[test]
	fn play_playlist_from_start_switches_away_from_the_playing_playlist() {
		let (mut s, p) = library_playlist_state();
		remove_gone_folder(&mut s);
		let other = s.new_playlist("B", vec!["/b/1.flac".into(), "/b/2.flac".into()]);
		s.play_playlist(other, 1);
		assert_eq!(s.playing_playlist, Some(other));
		// Row 0 of `p` is greyed out, so it starts at row 1.
		s.play_playlist_from_start(p);
		assert_eq!(s.playing_playlist, Some(p));
		assert_eq!(s.playing_row(p), Some(1));
	}

	#[test]
	fn shuffle_starts_a_playlist_on_any_track() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let tracks = (1..=5)
			.map(|n| PathBuf::from(format!("/m/{n}.flac")))
			.collect();
		let p = s.new_playlist("Mix", tracks);
		s.set_shuffle(true);
		let mut started_on = std::collections::BTreeSet::new();
		for _ in 0..200 {
			s.play_playlist_from_start(p);
			started_on.insert(s.playing_row(p).expect("a row was started"));
		}
		// A true shuffle: every track, the first one included, gets a turn.
		assert_eq!(
			started_on,
			(0..5).collect(),
			"every track gets a turn: {started_on:?}"
		);
		// The started track still plays first, then the rest of the shuffled queue.
		assert_eq!(s.queue.len(), 5);
		assert_eq!(Some(s.queue[0]), s.playing_row(p));
	}

	#[test]
	fn without_shuffle_a_playlist_starts_on_its_first_track() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let p = s.new_playlist("Mix", vec!["/m/1.flac".into(), "/m/2.flac".into()]);
		s.play_playlist_from_start(p);
		assert_eq!(s.playing_row(p), Some(0));
	}

	#[test]
	fn shuffle_with_one_track_plays_that_track() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let p = s.new_playlist("Single", vec!["/m/1.flac".into()]);
		s.set_shuffle(true);
		s.play_playlist_from_start(p);
		assert_eq!(s.playing_row(p), Some(0));
	}

	#[test]
	fn shuffle_skips_greyed_out_rows() {
		let (mut s, p) = library_playlist_state();
		remove_gone_folder(&mut s);
		s.set_shuffle(true);
		// Rows 0 and 2 are greyed out, so only rows 1 and 3 can open.
		let mut started_on = std::collections::BTreeSet::new();
		for _ in 0..100 {
			s.play_playlist_from_start(p);
			started_on.insert(s.playing_row(p).expect("a row was started"));
		}
		assert_eq!(started_on, [1, 3].into(), "{started_on:?}");
	}

	#[test]
	fn a_paused_track_wins_over_shuffle() {
		let mut s = playing_a_at_42s(2);
		s.play_playlist(1, 0);
		s.set_shuffle(true);
		s.play_playlist_from_last_played(0);
		assert_eq!(s.starting_row, Some(2));
	}

	#[test]
	fn play_from_stopped_warns_when_nothing_can_be_played() {
		let settings = Settings {
			music_roots: vec!["/music".into()],
			..Settings::default()
		};
		let mut s = AppState::new(settings, Session::default(), "x".into());
		let p = s.new_playlist("A", vec![]);
		s.insert_library_tracks(p, None, vec!["/music/a.flac".into()]);
		assert!(s.settings.remove_music_folder(0));
		s.toggle_pause();
		assert_eq!(s.last_warning.as_deref(), Some(UNAVAILABLE_MESSAGE));
		assert_eq!(s.playing_playlist, None, "nothing started");
	}

	#[test]
	fn copied_library_tracks_stay_library_tracks() {
		let (mut s, p) = library_playlist_state();
		let q = s.new_playlist("B", vec![]);
		s.transfer_rows(p, &[0, 3], q, None, true);
		remove_gone_folder(&mut s);
		assert!(s.row_unavailable(q, 0), "library track from /music/gone");
		assert!(!s.row_unavailable(q, 1), "dropped-in file");
	}

	#[test]
	fn remove_unavailable_tracks_clears_every_playlist_and_can_be_undone() {
		let (mut s, p) = library_playlist_state();
		let q = s.new_playlist("B", vec![]);
		s.transfer_rows(p, &[2], q, None, true);
		remove_gone_folder(&mut s);
		assert_eq!(s.remove_unavailable_tracks(), 3);
		assert_eq!(
			track_names(&s, p),
			["/music/kept/b.flac", "/dropped/x.flac"]
		);
		assert!(s.session.playlists[q].tracks.is_empty());
		assert_eq!(s.remove_unavailable_tracks(), 0, "nothing left to remove");

		s.undo_edit();
		assert_eq!(track_names(&s, q), ["/music/gone/c.flac"]);
	}

	/// Measured gains arriving before the engine exists are kept for it, without an error.
	#[test]
	fn measured_gains_without_engine_are_kept_quietly() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let gains = HashMap::from([(PathBuf::from("/m/a.flac"), ReplayGainTags::default())]);
		s.set_measured_gains(Arc::new(gains));
		assert_eq!(s.measured_gains.len(), 1);
		assert!(s.errors.is_empty(), "{:?}", s.errors);
	}

	#[test]
	fn commands_without_engine_report_an_error() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.play_files(vec!["/m/a.flac".into()]);
		assert_eq!(s.session.playlists[0].name, "Now Playing");
		assert_eq!(s.playing_playlist, Some(0));
		assert!(s.errors.iter().any(|e| e.contains("audio engine")));
	}

	#[test]
	fn removing_the_playing_track_stops_playback() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let p = s.new_playlist("A", ["/a", "/b", "/c"].map(PathBuf::from).to_vec());
		s.start_queue(p, 1, None, false);
		s.apply_event(Event::TrackStarted {
			index: 1,
			info: Box::new(info("/b")),
			output: output(),
			path: path(),
		});
		// With no engine attached, every command sent shows up as one error. Removing another
		// track sends one command (the queue update); removing the playing one also sends Stop.
		let start = s.errors.len();
		s.remove_rows(p, &[0]);
		let other = s.errors.len() - start;
		s.remove_rows(p, &[0]);
		let playing = s.errors.len() - start - other;
		assert_eq!(playing, other + 1, "removing the playing track sends Stop");
	}

	#[test]
	fn remap_in_order() {
		let identity = [0, 1, 2, 3];
		let order = |o: &[usize]| o.iter().map(|&r| Some(r)).collect::<Vec<_>>();
		// Reorder: row 1 moves to the front.
		let (q, p) = remap_queue(&identity, Some(1), 4, &order(&[1, 0, 2, 3]), false);
		assert_eq!((q, p), (vec![0, 1, 2, 3], Some(PlayingIndex::At(0))));
		// Removing the playing row continues with the track that followed it...
		let (_, p) = remap_queue(&identity, Some(1), 4, &order(&[0, 2, 3]), false);
		assert_eq!(p, Some(PlayingIndex::Removed { next: 1 }));
		// ...even when that track was moved.
		let (_, p) = remap_queue(&identity, Some(1), 4, &order(&[3, 0, 2]), false);
		assert_eq!(p, Some(PlayingIndex::Removed { next: 2 }));
		// Removing the last row: nothing follows.
		let (_, p) = remap_queue(&identity, Some(3), 4, &order(&[0, 1, 2]), false);
		assert_eq!(p, Some(PlayingIndex::Removed { next: 3 }));
		// Nothing playing.
		assert_eq!(
			remap_queue(&identity, None, 4, &order(&[0, 1]), false).1,
			None
		);
	}

	#[test]
	fn remap_shuffled_keeps_play_order() {
		// Engine plays rows 2, 0, 3, 1; row 0 (entry 1) is playing.
		let queue = [2, 0, 3, 1];
		// Remove row 3.
		let origin = [Some(0), Some(1), Some(2)];
		let (q, p) = remap_queue(&queue, Some(1), 4, &origin, true);
		assert_eq!((q, p), (vec![2, 0, 1], Some(PlayingIndex::At(1))));
		// Insert a new track at row 0: rows shift, the new one plays last.
		let origin = [None, Some(0), Some(1), Some(2), Some(3)];
		let (q, p) = remap_queue(&queue, Some(1), 4, &origin, true);
		assert_eq!((q, p), (vec![3, 1, 4, 2, 0], Some(PlayingIndex::At(1))));
		// Remove the playing row: continue with the next in play order (row 3 → now row 2).
		let origin = [Some(1), Some(2), Some(3)];
		let (q, p) = remap_queue(&queue, Some(1), 4, &origin, true);
		assert_eq!(
			(q, p),
			(vec![1, 2, 0], Some(PlayingIndex::Removed { next: 1 }))
		);
	}

	#[test]
	fn shuffle_puts_chosen_track_first() {
		let mut s = AppState::new(
			Settings {
				shuffle: true,
				..Settings::default()
			},
			Session::default(),
			"x".into(),
		);
		let paths: Vec<PathBuf> = (0..20).map(|i| PathBuf::from(format!("/{i}"))).collect();
		let p = s.new_playlist("A", paths);
		s.start_queue(p, 7, None, false);
		assert_eq!(s.queue[0], 7);
		let mut sorted = s.queue.clone();
		sorted.sort();
		assert_eq!(sorted, (0..20).collect::<Vec<_>>(), "a permutation");
		assert_ne!(s.queue, (0..20).collect::<Vec<_>>(), "actually shuffled");

		// Turning shuffle off while row 7 plays keeps it playing, now in order.
		s.apply_event(Event::TrackStarted {
			index: 0,
			info: Box::new(info("/7")),
			output: output(),
			path: path(),
		});
		s.set_shuffle(false);
		assert_eq!(s.queue, (0..20).collect::<Vec<_>>());
		assert_eq!(s.playing_row(p), Some(7));
		assert_eq!(s.now.as_ref().map(|n| n.index), Some(7));
	}

	#[test]
	fn recent_rows_keeps_the_latest_plays_once_without_the_playing_row() {
		assert_eq!(recent_rows(&[], 3, 100), Vec::<usize>::new());
		assert_eq!(recent_rows(&[1, 2, 3, 4], 3, 100), [1, 2, 4]);
		// Row 1 played twice: only its latest play is kept.
		assert_eq!(recent_rows(&[1, 2, 1, 4], 3, 100), [2, 1, 4]);
		assert_eq!(recent_rows(&[1, 2, 5, 4], 3, 2), [5, 4]);
	}

	/// Plays the queue entry after the playing one (what the engine does when a track ends)
	/// and returns the row that started.
	fn play_next_entry(s: &mut AppState, p: usize) -> usize {
		let index = s.now.as_ref().map_or(0, |n| n.index + 1);
		let row = s.queue[index];
		let track = s.session.playlists[p].tracks[row].clone();
		s.apply_event(Event::TrackStarted {
			index,
			info: Box::new(info(&track.to_string_lossy())),
			output: output(),
			path: path(),
		});
		row
	}

	#[test]
	fn true_shuffle_picks_any_other_track_next() {
		let mut s = AppState::new(
			Settings {
				shuffle: true,
				true_shuffle: true,
				..Settings::default()
			},
			Session::default(),
			"x".into(),
		);
		let paths: Vec<PathBuf> = (0..4).map(|i| PathBuf::from(format!("/{i}"))).collect();
		let p = s.new_playlist("A", paths);
		s.start_queue(p, 0, None, false);
		let mut previous = play_next_entry(&mut s, p);
		let mut followed = std::collections::BTreeSet::new();
		let mut repeats_before_all_played = false;
		let mut played_since_reset = std::collections::BTreeSet::from([previous]);
		for _ in 0..300 {
			let row = play_next_entry(&mut s, p);
			assert_ne!(row, previous, "never the track that was playing");
			if previous == 0 {
				followed.insert(row);
			}
			if !played_since_reset.insert(row) {
				repeats_before_all_played = true;
			}
			if played_since_reset.len() == 4 {
				played_since_reset.clear();
			}
			previous = row;
			assert_eq!(s.playing_row(p), Some(row));
			// The playing row is in the queue once, so it can be found again by row.
			assert_eq!(s.queue.iter().filter(|&&r| r == row).count(), 1);
		}
		assert_eq!(
			followed,
			[1, 2, 3].into(),
			"every other track can follow: {followed:?}"
		);
		assert!(
			repeats_before_all_played,
			"a track can come back before every track has played"
		);
		assert!(s.queue.len() <= TRUE_SHUFFLE_BACK_LIMIT + 4);
	}

	#[test]
	fn true_shuffle_keeps_earlier_tracks_for_previous() {
		let mut s = AppState::new(
			Settings {
				shuffle: true,
				true_shuffle: true,
				..Settings::default()
			},
			Session::default(),
			"x".into(),
		);
		let paths: Vec<PathBuf> = (0..10).map(|i| PathBuf::from(format!("/{i}"))).collect();
		let p = s.new_playlist("A", paths);
		s.start_queue(p, 7, None, false);
		let first = play_next_entry(&mut s, p);
		let second = play_next_entry(&mut s, p);
		let index = s.now.as_ref().map(|n| n.index).expect("playing");
		assert_eq!(index, 1);
		assert_eq!(s.queue[0], first, "Previous goes back to the first track");
		assert_eq!(s.queue[1], second);

		// Turning True Shuffle off leaves a plain shuffle: every track once.
		s.set_true_shuffle(false);
		let mut sorted = s.queue.clone();
		sorted.sort();
		assert_eq!(sorted, (0..10).collect::<Vec<_>>());
		assert_eq!(s.playing_row(p), Some(second));
	}

	#[test]
	fn switching_playlist_does_not_mark_a_stale_row_while_loading() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let a = s.new_playlist("A", ["/a", "/b", "/c"].map(PathBuf::from).to_vec());
		let b = s.new_playlist("B", ["/d", "/e", "/f", "/g"].map(PathBuf::from).to_vec());
		s.start_queue(a, 2, None, false);
		s.apply_event(Event::TrackStarted {
			index: 2,
			info: Box::new(info("/c")),
			output: output(),
			path: path(),
		});
		// Start B at row 0: until the engine reports, the old index (2) must not show up.
		s.start_queue(b, 0, None, false);
		assert_eq!(s.playing_row(b), Some(0));
		s.apply_event(Event::TrackStarted {
			index: 0,
			info: Box::new(info("/d")),
			output: output(),
			path: path(),
		});
		assert_eq!(s.playing_row(b), Some(0));
	}

	#[test]
	fn playlist_edits_track_the_playing_row() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let p = s.new_playlist("A", ["/a", "/b", "/c", "/d"].map(PathBuf::from).to_vec());
		s.start_queue(p, 2, None, false);
		s.apply_event(Event::TrackStarted {
			index: 2,
			info: Box::new(info("/c")),
			output: output(),
			path: path(),
		});
		s.insert_tracks(p, Some(0), vec!["/x".into(), "/y".into()]);
		assert_eq!(s.playing_row(p), Some(4));
		// Rows out of order, duplicated, or past the end are handled.
		s.remove_rows(p, &[1, 0, 1, 99]);
		assert_eq!(s.playing_row(p), Some(2));
		assert_eq!(s.session.playlists[p].tracks.len(), 4);
		s.rearrange(p, &[3, 2, 1, 0]);
		assert_eq!(s.playing_row(p), Some(1));
		assert_eq!(s.session.playlists[p].tracks[1], PathBuf::from("/c"));

		let q = s.new_playlist("B", vec![]);
		assert_eq!(s.session.active, q);
		s.close_playlist(p);
		assert_eq!(
			s.playing_playlist, None,
			"closed tab no longer marked playing"
		);
		assert_eq!(s.session.active, 0);
		assert_eq!(s.session.playlists[0].name, "B");
	}

	#[test]
	fn duplicate_rows_keep_the_first_copy() {
		let tracks = ["/a", "/b", "/a", "/c", "/b", "/a"].map(PathBuf::from);
		assert_eq!(duplicate_rows(&tracks, None), vec![2, 4, 5]);
		assert_eq!(duplicate_rows(&tracks[..2], None), Vec::<usize>::new());
		assert_eq!(duplicate_rows(&[], None), Vec::<usize>::new());
	}

	#[test]
	fn duplicate_rows_keep_the_playing_copy() {
		let tracks = ["/a", "/b", "/a", "/c", "/b", "/a"].map(PathBuf::from);
		// Row 5 plays: the earlier copies of "/a" go instead.
		assert_eq!(duplicate_rows(&tracks, Some(5)), vec![0, 2, 4]);
		// A playing row that isn't a duplicate changes nothing; one past the end is ignored.
		assert_eq!(duplicate_rows(&tracks, Some(3)), vec![2, 4, 5]);
		assert_eq!(duplicate_rows(&tracks, Some(99)), vec![2, 4, 5]);
	}

	#[test]
	fn remove_duplicates_can_be_undone() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let tracks = ["/a", "/b", "/a", "/b"].map(PathBuf::from).to_vec();
		let p = s.new_playlist("A", tracks.clone());
		assert_eq!(s.remove_duplicates(p), 2);
		assert_eq!(
			s.session.playlists[p].tracks,
			["/a", "/b"].map(PathBuf::from).to_vec()
		);
		assert_eq!(s.remove_duplicates(p), 0, "nothing left to remove");
		s.undo_edit();
		assert_eq!(s.session.playlists[p].tracks, tracks);
	}

	#[test]
	fn closing_the_playing_tab_stops_playback() {
		// There's no engine in tests, so every command sent records an "audio engine" error.
		// Counting errors tells us whether a command (here, Stop) was sent.
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let a = s.new_playlist("A", ["/a", "/b"].map(PathBuf::from).to_vec());
		let b = s.new_playlist("B", vec!["/c".into()]);
		let c = s.new_playlist("C", vec!["/d".into()]);

		// Closing a tab that isn't playing sends nothing and keeps the playing tab marked.
		s.start_queue(b, 0, None, false);
		let errors = s.error_count;
		s.close_playlist(a);
		assert_eq!(s.error_count, errors, "no Stop for an unrelated tab");
		assert_eq!(s.playing_playlist, Some(b - 1), "playing tab index shifted");
		s.close_playlist(c - 1);
		assert_eq!(s.error_count, errors, "no Stop for an unrelated tab");
		assert_eq!(s.playing_playlist, Some(b - 1));

		// Closing the playing tab sends Stop and forgets the queue.
		s.close_playlist(b - 1);
		assert_eq!(s.error_count, errors + 1, "Stop was sent");
		assert_eq!(s.playing_playlist, None);
		assert!(s.queue.is_empty());
	}

	#[test]
	fn index_after_move_shifts_the_items_jumped_over() {
		// Moving item 1 to 3 in [A B C D E] gives [A C D B E].
		let after: Vec<usize> = (0..5).map(|i| index_after_move(i, 1, 3)).collect();
		assert_eq!(after, [0, 3, 1, 2, 4]);
		// Moving item 3 to 1 in [A B C D E] gives [A D B C E].
		let after: Vec<usize> = (0..5).map(|i| index_after_move(i, 3, 1)).collect();
		assert_eq!(after, [0, 2, 3, 1, 4]);
	}

	/// The tracks of playlist `p`, as strings.
	fn track_names(s: &AppState, p: usize) -> Vec<&str> {
		s.session.playlists[p]
			.tracks
			.iter()
			.map(|t| t.to_str().expect("test paths are UTF-8"))
			.collect()
	}

	fn five_track_state() -> (AppState, usize) {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let p = s.new_playlist(
			"A",
			["/a", "/b", "/c", "/d", "/e"].map(PathBuf::from).to_vec(),
		);
		(s, p)
	}

	#[test]
	fn pasting_puts_copied_tracks_in_order_at_the_given_row() {
		let (mut s, p) = five_track_state();
		assert_eq!(s.copy_rows(p, &[3, 1, 3, 99]), 2);
		assert_eq!(s.paste_tracks(p, Some(1)), Some((1, 2)));
		assert_eq!(
			track_names(&s, p),
			["/a", "/b", "/d", "/b", "/c", "/d", "/e"]
		);
		// The copy stays, so it can be pasted again (here at the end).
		assert_eq!(s.paste_tracks(p, None), Some((7, 2)));
		assert_eq!(track_names(&s, p).len(), 9);
	}

	#[test]
	fn pasting_into_another_playlist_keeps_library_tracks_and_the_source() {
		let (mut s, p) = five_track_state();
		s.session.playlists[p]
			.from_library
			.insert(PathBuf::from("/c"));
		let other = s.new_playlist("B", vec![PathBuf::from("/x")]);
		s.copy_rows(p, &[1, 2]);
		assert_eq!(s.paste_tracks(other, Some(0)), Some((0, 2)));
		assert_eq!(track_names(&s, other), ["/b", "/c", "/x"]);
		assert_eq!(track_names(&s, p).len(), 5);
		let library = &s.session.playlists[other].from_library;
		assert!(library.contains(Path::new("/c")));
		assert!(!library.contains(Path::new("/b")));
	}

	#[test]
	fn nothing_to_paste_until_something_is_copied() {
		let (mut s, p) = five_track_state();
		assert_eq!(s.paste_tracks(p, None), None);
		// Copying only missing rows doesn't count (and keeps an earlier copy).
		assert_eq!(s.copy_rows(p, &[42]), 0);
		assert_eq!(s.paste_tracks(p, None), None);
		s.copy_rows(p, &[0]);
		assert_eq!(s.copy_rows(p, &[42]), 0);
		assert_eq!(s.paste_tracks(p, None), Some((5, 1)));
		assert_eq!(s.paste_tracks(99, None), None);
	}

	#[test]
	fn undo_takes_pasted_tracks_out_and_redo_puts_them_back() {
		let (mut s, p) = five_track_state();
		s.copy_rows(p, &[0, 1]);
		s.paste_tracks(p, Some(3));
		assert_eq!(
			track_names(&s, p),
			["/a", "/b", "/c", "/a", "/b", "/d", "/e"]
		);

		assert_eq!(
			s.undo_edit(),
			Some(RowsChanged::Removed {
				playlist: p,
				first: 3
			})
		);
		assert_eq!(track_names(&s, p), ["/a", "/b", "/c", "/d", "/e"]);

		assert_eq!(
			s.redo_edit(),
			Some(RowsChanged::Added {
				playlist: p,
				rows: vec![3, 4]
			})
		);
		assert_eq!(
			track_names(&s, p),
			["/a", "/b", "/c", "/a", "/b", "/d", "/e"]
		);
	}

	#[test]
	fn undo_steps_back_through_pastes_and_removals_in_order() {
		let (mut s, p) = five_track_state();
		let other = s.new_playlist("B", Vec::new());
		s.copy_rows(p, &[4]);
		s.remove_rows(p, &[0]);
		s.paste_tracks(other, None);
		assert_eq!(track_names(&s, other), ["/e"]);

		// The paste into the other playlist is undone first, then the removal.
		s.undo_edit();
		assert!(track_names(&s, other).is_empty());
		s.undo_edit();
		assert_eq!(track_names(&s, p), ["/a", "/b", "/c", "/d", "/e"]);
		assert_eq!(s.undo_edit(), None);
	}

	#[test]
	fn a_paste_clears_the_redo_history() {
		let (mut s, p) = five_track_state();
		s.remove_rows(p, &[0]);
		s.undo_edit();
		s.copy_rows(p, &[0]);
		s.paste_tracks(p, None);
		assert_eq!(s.redo_edit(), None);
	}

	#[test]
	fn undoing_a_paste_leaves_rows_that_now_hold_other_tracks() {
		let (mut s, p) = five_track_state();
		s.copy_rows(p, &[0]);
		s.paste_tracks(p, None);
		// Move the pasted "/a" (row 5) to the top by some other edit; row 5 is now "/e".
		s.rearrange(p, &[5, 0, 1, 2, 3, 4]);
		assert_eq!(s.undo_edit(), None);
		assert_eq!(track_names(&s, p).len(), 6);
	}

	#[test]
	fn undo_puts_removed_rows_back_where_they_were() {
		let (mut s, p) = five_track_state();
		s.remove_rows(p, &[4, 0, 2, 2]);
		assert_eq!(track_names(&s, p), ["/b", "/d"]);

		assert_eq!(
			s.undo_edit(),
			Some(RowsChanged::Added {
				playlist: p,
				rows: vec![0, 2, 4]
			})
		);
		assert_eq!(track_names(&s, p), ["/a", "/b", "/c", "/d", "/e"]);
		assert_eq!(s.undo_edit(), None);
	}

	#[test]
	fn redo_removes_the_rows_again_and_a_new_removal_clears_it() {
		let (mut s, p) = five_track_state();
		s.remove_rows(p, &[1, 3]);
		s.undo_edit();

		assert_eq!(
			s.redo_edit(),
			Some(RowsChanged::Removed {
				playlist: p,
				first: 1
			})
		);
		assert_eq!(track_names(&s, p), ["/a", "/c", "/e"]);
		// Undo and redo can go back and forth.
		s.undo_edit();
		assert_eq!(track_names(&s, p).len(), 5);

		s.remove_rows(p, &[0]);
		assert_eq!(s.redo_edit(), None);
	}

	#[test]
	fn undo_steps_back_through_several_removals() {
		let (mut s, p) = five_track_state();
		s.remove_rows(p, &[0]);
		s.remove_rows(p, &[0]);
		assert_eq!(track_names(&s, p), ["/c", "/d", "/e"]);
		s.undo_edit();
		assert_eq!(track_names(&s, p), ["/b", "/c", "/d", "/e"]);
		s.undo_edit();
		assert_eq!(track_names(&s, p), ["/a", "/b", "/c", "/d", "/e"]);
	}

	#[test]
	fn undo_after_the_list_shrank_appends_instead_of_panicking() {
		let (mut s, p) = five_track_state();
		s.remove_rows(p, &[3, 4]);
		// Cut the list down to one track by some other edit, so rows 3 and 4 no longer exist.
		s.rearrange(p, &[0]);
		assert!(s.undo_edit().is_some());
		assert_eq!(track_names(&s, p), ["/a", "/d", "/e"]);
	}

	#[test]
	fn undoing_removal_of_the_playing_track_keeps_playback_stopped() {
		let (mut s, p) = five_track_state();
		s.start_queue(p, 1, None, false);
		s.apply_event(Event::TrackStarted {
			index: 1,
			info: Box::new(info("/b")),
			output: output(),
			path: path(),
		});
		s.remove_rows(p, &[1]);
		// With no engine attached, play the engine's answer to the Stop command by hand.
		s.apply_event(Event::Stopped);
		assert_eq!(s.playing_row(p), None);
		s.undo_edit();
		assert_eq!(track_names(&s, p), ["/a", "/b", "/c", "/d", "/e"]);
		assert_eq!(s.playing_row(p), None, "undo does not resume playback");
	}

	#[test]
	fn removing_nothing_leaves_no_undo_step() {
		let (mut s, p) = five_track_state();
		s.remove_rows(p, &[]);
		s.remove_rows(p, &[99]);
		assert_eq!(s.undo_edit(), None);
	}

	/// The playlist names, in tab order.
	fn tab_names(s: &AppState) -> Vec<&str> {
		s.session
			.playlists
			.iter()
			.map(|p| p.name.as_str())
			.collect()
	}

	#[test]
	fn reopening_a_closed_tab_clears_the_undo_history() {
		let (mut s, p) = five_track_state();
		let q = s.new_playlist("B", vec![PathBuf::from("/z")]);
		s.close_playlist(q);
		s.remove_rows(p, &[0]);
		s.reopen_closed_playlist();
		assert_eq!(s.undo_edit(), None);
	}

	#[test]
	fn last_selected_track_is_found_after_it_moves() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		// The same file twice: the remembered row tells the two apart.
		let p = s.new_playlist("P", vec!["/a".into(), "/b".into(), "/a".into()]);
		assert_eq!(s.last_selected_row(p), None, "nothing selected yet");
		s.remember_selected(p, 2);
		assert_eq!(s.last_selected_row(p), Some(2));
		s.remember_selected(p, 1);
		s.rearrange(p, &[1, 0, 2]);
		assert_eq!(s.last_selected_row(p), Some(0));
		s.remove_rows(p, &[0]);
		assert_eq!(s.last_selected_row(p), None, "the track was removed");
	}

	#[test]
	fn last_selected_track_stays_with_its_playlist() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		for name in ["A", "B", "C"] {
			let p = s.new_playlist(name, vec!["/1".into(), "/2".into(), "/3".into()]);
			s.remember_selected(p, p);
		}
		s.move_playlist(0, 2); // B C A
		let rows = |s: &AppState| -> Vec<Option<usize>> {
			(0..s.session.playlists.len())
				.map(|p| s.last_selected_row(p))
				.collect()
		};
		assert_eq!(rows(&s), [Some(1), Some(2), Some(0)]);
		s.close_playlist(0); // C A
		assert_eq!(rows(&s), [Some(2), Some(0)]);
		// A reopened playlist starts afresh, and the others keep theirs.
		s.reopen_closed_playlist(); // B C A
		assert_eq!(rows(&s), [None, Some(2), Some(0)]);
	}

	#[test]
	fn undo_does_not_bring_a_closed_playlist_back() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.new_playlist("A", vec![]);
		let b = s.new_playlist("B", vec![PathBuf::from("/b")]);
		s.new_playlist("C", vec![]);
		s.close_playlist(b);
		assert_eq!(tab_names(&s), ["A", "C"]);

		// Only Ctrl+Shift+T reopens a closed playlist; Ctrl+Z leaves it closed.
		assert_eq!(s.undo_edit(), None);
		assert_eq!(tab_names(&s), ["A", "C"]);
		assert_eq!(s.reopen_closed_playlist(), Some(1));
		assert_eq!(tab_names(&s), ["A", "B", "C"]);
	}

	#[test]
	fn closing_a_tab_clears_the_undo_history() {
		let (mut s, p) = five_track_state();
		let q = s.new_playlist("B", vec![PathBuf::from("/z")]);
		s.remove_rows(p, &[0]);
		s.close_playlist(q);
		assert_eq!(s.undo_edit(), None);
	}

	#[test]
	fn undo_moves_a_playlist_back() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.new_playlist("A", vec![]);
		s.new_playlist("B", vec![]);
		s.new_playlist("C", vec![]);
		s.move_playlist(0, 2);
		assert_eq!(tab_names(&s), ["B", "C", "A"]);
		assert!(s.undo_edit().is_some());
		assert_eq!(tab_names(&s), ["A", "B", "C"]);
		assert!(s.redo_edit().is_some());
		assert_eq!(tab_names(&s), ["B", "C", "A"]);
	}

	#[test]
	fn undo_steps_back_through_track_and_playlist_changes_in_order() {
		let (mut s, p) = five_track_state();
		let q = s.new_playlist("B", vec![PathBuf::from("/z")]);
		s.remove_rows(q, &[0]);
		// Moving B in front of the first playlist changes both their positions.
		s.move_playlist(q, 0);
		s.remove_rows(1, &[0]);

		s.undo_edit(); // the first playlist's track comes back
		assert_eq!(s.session.playlists[1].tracks.len(), 5);
		s.undo_edit(); // B moves back behind it
		assert_eq!(s.session.playlists[p].tracks.len(), 5);
		assert_eq!(s.session.playlists[q].name, "B");
		s.undo_edit(); // B's track comes back
		assert_eq!(s.session.playlists[q].tracks, [PathBuf::from("/z")]);
		assert_eq!(s.undo_edit(), None);
	}

	#[test]
	fn transferring_rows_moves_or_copies_them() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let a = s.new_playlist("A", ["/a", "/b", "/c"].map(PathBuf::from).to_vec());
		let b = s.new_playlist("B", ["/x", "/y"].map(PathBuf::from).to_vec());

		// Move "/a" and "/c" between "/x" and "/y".
		assert_eq!(s.transfer_rows(a, &[0, 2], b, Some(1), false), Some(1));
		assert_eq!(track_names(&s, a), ["/b"]);
		assert_eq!(track_names(&s, b), ["/x", "/a", "/c", "/y"]);

		// Copy "/b" to the end of B: it stays in A too.
		assert_eq!(s.transfer_rows(a, &[0], b, None, true), Some(4));
		assert_eq!(track_names(&s, a), ["/b"]);
		assert_eq!(track_names(&s, b), ["/x", "/a", "/c", "/y", "/b"]);

		// The same playlist, missing playlists and missing rows do nothing.
		assert_eq!(s.transfer_rows(a, &[0], a, None, false), None);
		assert_eq!(s.transfer_rows(a, &[0], 9, None, false), None);
		assert_eq!(s.transfer_rows(9, &[0], b, None, false), None);
		assert_eq!(s.transfer_rows(a, &[5], b, None, false), None);
		assert_eq!(track_names(&s, a), ["/b"]);
	}

	#[test]
	fn moving_a_tab_keeps_active_and_playing_tabs() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let a = s.new_playlist("A", vec!["/a".into()]);
		s.new_playlist("B", vec![]);
		s.new_playlist("C", vec![]);
		s.start_queue(a, 0, None, false);
		s.session.active = 2; // C
		let edits = s.edits();

		s.move_playlist(0, 2); // A to the end: [B C A]
		let names: Vec<&str> = s
			.session
			.playlists
			.iter()
			.map(|p| p.name.as_str())
			.collect();
		assert_eq!(names, ["B", "C", "A"]);
		assert_eq!(s.playing_playlist, Some(2), "A is still the playing tab");
		assert_eq!(s.session.active, 1, "C is still the active tab");
		assert!(s.edits() > edits, "caches are told the tabs changed");

		// Out-of-range moves are ignored.
		s.move_playlist(0, 9);
		s.move_playlist(9, 0);
		let names: Vec<&str> = s
			.session
			.playlists
			.iter()
			.map(|p| p.name.as_str())
			.collect();
		assert_eq!(names, ["B", "C", "A"]);
	}

	#[test]
	fn reopening_a_closed_tab_restores_it_in_place() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.new_playlist("A", vec![]);
		let b = s.new_playlist("B", vec!["/b".into()]);
		let c = s.new_playlist("C", vec!["/c".into()]);
		s.start_queue(c, 0, None, false);

		// Nothing closed yet: nothing to reopen.
		assert_eq!(s.reopen_closed_playlist(), None);

		s.close_playlist(b);
		assert_eq!(s.playing_playlist, Some(1), "C shifted left");

		// B comes back where it was, with its tracks, and becomes the active tab.
		assert_eq!(s.reopen_closed_playlist(), Some(1));
		assert_eq!(s.session.playlists[1].name, "B");
		assert_eq!(s.session.playlists[1].tracks, [PathBuf::from("/b")]);
		assert_eq!(s.session.active, 1);
		assert_eq!(s.playing_playlist, Some(2), "C shifted back right");

		// Tabs reopen newest first; a position past the end puts the tab last.
		s.close_playlist(0); // A
		s.close_playlist(1); // C (stops playback)
		s.close_playlist(0); // B
		assert!(s.session.playlists.is_empty());
		assert_eq!(s.reopen_closed_playlist(), Some(0));
		assert_eq!(s.session.playlists[0].name, "B");
		assert_eq!(s.reopen_closed_playlist(), Some(1));
		assert_eq!(s.session.playlists[1].name, "C");
		assert_eq!(s.reopen_closed_playlist(), Some(0));
		let names: Vec<_> = s
			.session
			.playlists
			.iter()
			.map(|p| p.name.as_str())
			.collect();
		assert_eq!(names, ["A", "B", "C"]);
		assert_eq!(s.reopen_closed_playlist(), None);
	}

	#[test]
	fn playlist_duration_updates_after_edits() {
		let track = |path: &str, secs: u64| Track {
			path: path.into(),
			duration_ms: secs * 1000,
			..Default::default()
		};
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.set_library(LoadedLibrary::new(Arc::new(Index::new(
			vec![],
			vec![track("/a", 10), track("/b", 20)],
		))));
		let p = s.new_playlist("A", vec!["/a".into(), "/unknown".into()]);
		assert_eq!(s.playlist_duration(p), Duration::from_secs(10));
		// Asking again uses the cache and gives the same answer.
		assert_eq!(s.playlist_duration(p), Duration::from_secs(10));
		s.insert_tracks(p, None, vec!["/b".into()]);
		assert_eq!(s.playlist_duration(p), Duration::from_secs(30));
		s.remove_rows(p, &[0]);
		assert_eq!(s.playlist_duration(p), Duration::from_secs(20));
		// Switching between playlists keeps both totals right.
		let q = s.new_playlist("B", vec!["/a".into(), "/b".into()]);
		assert_eq!(s.playlist_duration(q), Duration::from_secs(30));
		assert_eq!(s.playlist_duration(p), Duration::from_secs(20));
		assert_eq!(s.playlist_duration(q), Duration::from_secs(30));
	}

	#[test]
	fn autosave_ignores_resume_point_only() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		assert!(!s.unchanged_since_save(), "never saved");
		s.last_saved = Some(s.snapshot());
		assert!(s.unchanged_since_save());
		// A new resume point alone isn't worth a save...
		s.settings.resume = Some(audious_library::settings::Resume {
			playlist: 0,
			track: 0,
			position_ms: 1000,
		});
		assert!(s.unchanged_since_save());
		assert!(s.settings.resume.is_some(), "resume point kept");
		// ...but a playlist edit is.
		s.new_playlist("A", vec![]);
		assert!(!s.unchanged_since_save());
	}

	#[test]
	fn restores_last_session_paused() {
		let settings = Settings {
			resume: Some(audious_library::settings::Resume {
				playlist: 0,
				track: 1,
				position_ms: 47_000,
			}),
			..Settings::default()
		};
		let session = Session {
			playlists: vec![Playlist::new("A", vec!["/a".into(), "/b".into()])],
			active: 0,
		};
		let mut s = AppState::new(settings.clone(), session, "x".into());
		assert!(s.restore_last_session());
		assert_eq!(s.playing_playlist, Some(0));
		assert_eq!(s.position, Duration::from_secs(47));

		// A saved position in a playlist that no longer exists is ignored.
		let mut s = AppState::new(settings, Session::default(), "x".into());
		assert!(!s.restore_last_session());
	}
}
