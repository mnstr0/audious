//! Application state shared by every view (a GPUI `Entity<AppState>`).
//!
//! Plain data plus the engine handle; no GPUI types, so it can be unit-tested. Views read it and
//! call its methods; engine events arrive through [`AppState::apply_event`] (see `bridge.rs`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use audios_core::{Command, Event, ExclusiveInfo, OutputFormat, Player, PlayingIndex, TrackInfo};
use audios_library::{Index, Playlist, ScanProgress, ScanStats, Session, Settings, Track};

/// The track the engine is playing.
#[derive(Debug, Clone)]
pub struct NowPlaying {
	/// Position in the engine queue (= in the playlist it was started from).
	pub index: usize,
	pub info: TrackInfo,
	pub output: OutputFormat,
	pub resampling: Option<(u32, u32)>,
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
	/// The playlist tab the engine queue came from.
	pub playing_playlist: Option<usize>,

	pub library: Arc<Index>,
	/// Path → index into `library.tracks`.
	track_lookup: HashMap<PathBuf, usize>,
	pub scan: Option<ScanProgress>,
	pub last_scan: Option<ScanStats>,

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
	/// Active theme (shown by the theme picker, step 7).
	#[allow(dead_code)]
	pub theme_name: String,

	player: Option<Player>,
}

const MAX_ERRORS: usize = 20;

impl AppState {
	pub fn new(settings: Settings, session: Session, theme_name: String) -> Self {
		Self {
			settings,
			session,
			playing_playlist: None,
			library: Arc::new(Index::default()),
			track_lookup: HashMap::new(),
			scan: None,
			last_scan: None,
			now: None,
			transport: Transport::Stopped,
			position: Duration::ZERO,
			duration: None,
			underruns: 0,
			seek_generation: 0,
			exclusive: None,
			errors: Vec::new(),
			error_count: 0,
			theme_name,
			player: None,
		}
	}

	/// Install a (new) engine. Dropping the old one stops it and releases its device.
	pub fn set_player(&mut self, player: Option<Player>) {
		self.exclusive = player.as_ref().and_then(|p| p.exclusive().cloned());
		self.player = player;
		self.now = None;
		self.transport = Transport::Stopped;
		self.position = Duration::ZERO;
	}

	pub fn set_library(&mut self, index: Index) {
		self.track_lookup = index
			.tracks
			.iter()
			.enumerate()
			.map(|(i, t)| (t.path.clone(), i))
			.collect();
		self.library = Arc::new(index);
	}

	/// Library metadata for a file, if it's in the library.
	pub fn track(&self, path: &Path) -> Option<&Track> {
		self.track_lookup
			.get(path)
			.map(|&i| &self.library.tracks[i])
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

	fn send(&mut self, cmd: Command) {
		let result = match &self.player {
			Some(p) => p.send(cmd),
			None => Err(audios_core::Error::EngineGone),
		};
		if let Err(e) = result {
			self.push_error(format!("audio engine: {e}"));
		}
	}

	/// Fold an engine event into the state.
	pub fn apply_event(&mut self, event: Event) {
		match event {
			Event::TrackStarted {
				index,
				info,
				output,
				resampling,
			} => {
				self.duration = info.duration;
				self.position = Duration::ZERO;
				self.now = Some(NowPlaying {
					index,
					info: *info,
					output,
					resampling,
				});
				if self.transport == Transport::Stopped {
					self.transport = Transport::Playing;
				}
			}
			Event::Position {
				position,
				duration,
				underruns,
			} => {
				self.position = position;
				self.duration = duration.or(self.duration);
				self.underruns = underruns;
			}
			Event::Paused(paused) => {
				self.transport = if paused {
					Transport::Paused
				} else {
					Transport::Playing
				};
			}
			Event::Stopped | Event::QueueFinished => {
				self.transport = Transport::Stopped;
				self.now = None;
				self.position = Duration::ZERO;
				self.duration = None;
			}
			Event::Error { path, message } => match path {
				Some(p) => self.push_error(format!("{}: {message}", p.display())),
				None => self.push_error(message),
			},
		}
	}

	// ----- Playback -----

	/// Play track `track` of playlist tab `playlist`.
	pub fn play_playlist(&mut self, playlist: usize, track: usize) {
		self.play_playlist_at(playlist, track, None);
	}

	/// Play track `track` of playlist `playlist`, starting at `position`.
	pub fn play_playlist_at(&mut self, playlist: usize, track: usize, position: Option<Duration>) {
		let Some(p) = self.session.playlists.get(playlist) else {
			return;
		};
		let paths = p.tracks.clone();
		self.playing_playlist = Some(playlist);
		self.send(Command::SetQueue {
			paths,
			start: track,
			position,
		});
		self.send(Command::Play);
	}

	/// Append files (folders are expanded) to the current playlist, creating one if needed.
	/// Returns how many tracks were added.
	pub fn add_files(&mut self, paths: &[PathBuf]) -> usize {
		let files = audios_library::collect_audio_files(paths);
		if files.is_empty() {
			return 0;
		}
		if self.session.playlists.is_empty() {
			self.new_playlist("Playlist 1", Vec::new());
		}
		let n = files.len();
		let p = self.session.active;
		self.insert_tracks(p, None, files);
		n
	}

	/// Resume playback (after the engine was replaced): queue `playlist` from `row` at
	/// `position`, staying paused if it was.
	pub fn resume_at(&mut self, playlist: usize, row: usize, position: Duration, paused: bool) {
		let Some(p) = self.session.playlists.get(playlist) else {
			return;
		};
		let paths = p.tracks.clone();
		self.playing_playlist = Some(playlist);
		if paused {
			// Pause first so the restarted stream comes up silent.
			self.send(Command::Pause);
		}
		self.send(Command::SetQueue {
			paths,
			start: row,
			position: Some(position),
		});
		if !paused {
			self.send(Command::Play);
		}
	}

	/// What's playing, to resume after the engine is replaced: playlist, row, position, paused.
	pub fn resume_target(&self) -> Option<(usize, usize, Duration, bool)> {
		let playlist = self.playing_playlist?;
		let row = self.now.as_ref()?.index;
		Some((playlist, row, self.position, self.transport == Transport::Paused))
	}

	/// Play files directly (e.g. from the command line), in a "Now Playing" playlist.
	pub fn play_files(&mut self, files: Vec<PathBuf>) {
		if files.is_empty() {
			return;
		}
		let index = self.ensure_playlist("Now Playing");
		self.session.playlists[index].tracks = files;
		self.session.active = index;
		self.play_playlist(index, 0);
	}

	pub fn toggle_pause(&mut self) {
		match self.transport {
			Transport::Stopped => {
				let playlist = self.session.active;
				if self
					.session
					.playlists
					.get(playlist)
					.is_some_and(|p| !p.tracks.is_empty())
				{
					self.play_playlist(playlist, 0);
				}
			}
			_ => self.send(Command::TogglePause),
		}
	}

	pub fn stop(&mut self) {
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
		let volume = volume.clamp(0.0, 1.0);
		self.settings.volume = volume;
		self.send(Command::SetVolume(volume));
	}

	// ----- Playlists -----

	/// Index of the playlist named `name`, creating it if needed.
	pub fn ensure_playlist(&mut self, name: &str) -> usize {
		if let Some(i) = self.session.playlists.iter().position(|p| p.name == name) {
			return i;
		}
		self.session.playlists.push(Playlist::new(name, Vec::new()));
		self.session.playlists.len() - 1
	}

	/// Replace a playlist's tracks after an edit. If it's the one playing, the engine queue is
	/// updated without interrupting the current track. `playing` says where the current track
	/// went (the views know, since they performed the edit).
	pub fn edit_playlist(
		&mut self,
		playlist: usize,
		tracks: Vec<PathBuf>,
		playing: Option<PlayingIndex>,
	) {
		let Some(p) = self.session.playlists.get_mut(playlist) else {
			return;
		};
		p.tracks = tracks.clone();
		if self.playing_playlist == Some(playlist)
			&& let Some(playing) = playing
		{
			self.send(Command::UpdateQueue {
				paths: tracks,
				playing,
			});
			// Keep the highlighted row in step until the next TrackStarted.
			if let (Some(now), PlayingIndex::At(i)) = (self.now.as_mut(), playing) {
				now.index = i;
			}
		}
	}

	/// Rearrange a playlist: `order[new_row] = old_row`; rows missing from `order` are removed.
	/// Tells the engine where the playing track went, so playback isn't interrupted.
	pub fn rearrange(&mut self, playlist: usize, order: &[usize]) {
		let Some(p) = self.session.playlists.get(playlist) else {
			return;
		};
		let tracks: Vec<PathBuf> = order
			.iter()
			.filter_map(|&i| p.tracks.get(i).cloned())
			.collect();
		let playing = self
			.playing_row(playlist)
			.map(|row| playing_after(order, row));
		self.edit_playlist(playlist, tracks, playing);
	}

	/// Remove rows from a playlist.
	pub fn remove_rows(&mut self, playlist: usize, rows: &[usize]) {
		let Some(p) = self.session.playlists.get(playlist) else {
			return;
		};
		let order: Vec<usize> = (0..p.tracks.len()).filter(|i| !rows.contains(i)).collect();
		self.rearrange(playlist, &order);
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
		let mut tracks = p.tracks.clone();
		let count = paths.len();
		tracks.splice(at..at, paths);
		let playing = self
			.playing_row(playlist)
			.map(|row| PlayingIndex::At(if row >= at { row + count } else { row }));
		self.edit_playlist(playlist, tracks, playing);
		at
	}

	/// Add a new playlist tab and make it active. Returns its index.
	pub fn new_playlist(&mut self, name: impl Into<String>, tracks: Vec<PathBuf>) -> usize {
		self.session.playlists.push(Playlist::new(name, tracks));
		self.session.active = self.session.playlists.len() - 1;
		self.session.active
	}

	/// Close a playlist tab. Playback continues if it was playing (the queue is the engine's).
	pub fn close_playlist(&mut self, playlist: usize) {
		if playlist >= self.session.playlists.len() {
			return;
		}
		self.session.playlists.remove(playlist);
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

	/// Save settings and playlists.
	pub fn save(&mut self) {
		if let Some(resume) = self.resume_point() {
			self.settings.resume = Some(resume);
		}
		if let Err(e) = self.settings.save(&audios_library::paths::settings_file()) {
			log::warn!("saving settings: {e}");
		}
		let info: HashMap<&Path, &Track> = self
			.library
			.tracks
			.iter()
			.map(|t| (t.path.as_path(), t))
			.collect();
		if let Err(e) = audios_library::PlaylistStore::default_location().save(&self.session, &info)
		{
			log::warn!("saving playlists: {e}");
		}
	}

	fn resume_point(&self) -> Option<audios_library::settings::Resume> {
		let playlist = self.playing_playlist?;
		let track = self.now.as_ref()?.index;
		Some(audios_library::settings::Resume {
			playlist,
			track,
			position_ms: self.position.as_millis() as u64,
		})
	}

	/// Which row of `playlist` is playing, if any.
	pub fn playing_row(&self, playlist: usize) -> Option<usize> {
		(self.playing_playlist == Some(playlist))
			.then(|| self.now.as_ref().map(|n| n.index))
			.flatten()
	}
}

/// Where the playing row `row` ends up after `order` (`order[new] = old`): its new position,
/// or, if it was removed, the row now holding the first surviving track that followed it.
fn playing_after(order: &[usize], row: usize) -> PlayingIndex {
	if let Some(new) = order.iter().position(|&old| old == row) {
		return PlayingIndex::At(new);
	}
	let next = order
		.iter()
		.enumerate()
		.filter(|(_, old)| **old > row)
		.min_by_key(|(_, old)| **old)
		.map_or(order.len(), |(new, _)| new);
	PlayingIndex::Removed { next }
}

#[cfg(test)]
mod tests {
	use super::*;
	use audios_core::StreamSpec;

	fn info(path: &str) -> TrackInfo {
		TrackInfo {
			path: path.into(),
			container: "FLAC".into(),
			codec: "FLAC".into(),
			spec: StreamSpec {
				sample_rate: 44_100,
				channels: 2,
				bits_per_sample: Some(16),
			},
			duration: Some(Duration::from_secs(172)),
			title: Some("Eight Easy Steps".into()),
			artist: Some("Alanis Morissette".into()),
			album: None,
			tags: vec![],
		}
	}

	fn output() -> OutputFormat {
		OutputFormat {
			sample_rate: 44_100,
			channels: 2,
			sample_format: cpal_format(),
			bit_perfect: true,
			period_frames: None,
		}
	}

	fn cpal_format() -> audios_core::output::SampleFormat {
		audios_core::output::SampleFormat::I32
	}

	#[test]
	fn events_drive_transport_and_now_playing() {
		let mut s = AppState::new(Settings::default(), Session::default(), "Dracula".into());
		s.playing_playlist = Some(0);
		assert_eq!(s.transport, Transport::Stopped);

		s.apply_event(Event::TrackStarted {
			index: 2,
			info: Box::new(info("/m/a.flac")),
			output: output(),
			resampling: None,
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
	fn commands_without_engine_report_an_error() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.play_files(vec!["/m/a.flac".into()]);
		assert_eq!(s.session.playlists[0].name, "Now Playing");
		assert_eq!(s.playing_playlist, Some(0));
		assert!(s.errors.iter().any(|e| e.contains("audio engine")));
	}

	#[test]
	fn playing_index_after_edits() {
		// Reorder: row 1 moves to the front.
		assert_eq!(playing_after(&[1, 0, 2], 1), PlayingIndex::At(0));
		// Removing the playing row continues with the track that followed it.
		assert_eq!(
			playing_after(&[0, 2, 3], 1),
			PlayingIndex::Removed { next: 1 }
		);
		// ...even when that track was moved.
		assert_eq!(
			playing_after(&[3, 0, 2], 1),
			PlayingIndex::Removed { next: 2 }
		);
		// Removing the last row: nothing follows.
		assert_eq!(playing_after(&[0, 1], 2), PlayingIndex::Removed { next: 2 });
	}

	#[test]
	fn playlist_edits_track_the_playing_row() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let p = s.new_playlist("A", ["/a", "/b", "/c", "/d"].map(PathBuf::from).to_vec());
		s.playing_playlist = Some(p);
		s.apply_event(Event::TrackStarted {
			index: 2,
			info: Box::new(info("/c")),
			output: output(),
			resampling: None,
		});
		s.insert_tracks(p, Some(0), vec!["/x".into(), "/y".into()]);
		assert_eq!(s.playing_row(p), Some(4));
		s.remove_rows(p, &[0, 1]);
		assert_eq!(s.playing_row(p), Some(2));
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
	fn editing_the_playing_playlist_moves_the_highlight() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.session
			.playlists
			.push(Playlist::new("A", vec!["/a".into(), "/b".into()]));
		s.playing_playlist = Some(0);
		s.apply_event(Event::TrackStarted {
			index: 1,
			info: Box::new(info("/b")),
			output: output(),
			resampling: None,
		});
		s.edit_playlist(
			0,
			vec!["/c".into(), "/a".into(), "/b".into()],
			Some(PlayingIndex::At(2)),
		);
		assert_eq!(s.playing_row(0), Some(2));
		assert_eq!(s.session.playlists[0].tracks.len(), 3);
	}
}
