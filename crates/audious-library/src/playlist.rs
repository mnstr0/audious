//! Playlists, stored as M3U8 so other players can read them.
//!
//! ```text
//! ~/.local/share/audious/playlists/
//!   session.json          tab order, names, active tab
//!   001-so-called-chaos.m3u8
//!   002-favourites.m3u8
//! ```

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result, io_err};
use crate::import::local_path_in_url;
use crate::paths::{parse_json, read_if_exists, write_atomic};
use crate::tags::Track;

/// Comment line written before each track that was added from the library. Other players
/// skip lines starting with `#`, so the file stays a plain M3U8 for them.
const LIBRARY_MARK: &str = "#AUDIOUS-FROM-LIBRARY";

/// Comment line holding where the playlist was last playing (see [`LastPlayed`]), written as
/// `#AUDIOUS-LAST-PLAYED:<row>,<milliseconds>,<path>`. The path goes last because it may
/// itself contain commas.
const LAST_PLAYED_MARK: &str = "#AUDIOUS-LAST-PLAYED:";

/// Where a playlist was playing the last time it was the one playing: which track and how far
/// into it. Double-clicking the playlist's tab carries on from here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastPlayed {
	/// The track's row when it was saved. Only a hint: rows shift when tracks above it are
	/// removed or moved, so [`Playlist::last_played_row`] checks it against `path`.
	pub row: usize,
	/// The track's file.
	pub path: PathBuf,
	/// How far into the track, in milliseconds.
	pub position_ms: u64,
}

impl LastPlayed {
	/// The comment line for an M3U8 file (without the line break).
	fn to_line(&self) -> String {
		format!(
			"{LAST_PLAYED_MARK}{},{},{}",
			self.row,
			self.position_ms,
			self.path.to_string_lossy()
		)
	}

	/// Read the part of a comment line after [`LAST_PLAYED_MARK`]. `None` if it's malformed.
	fn parse(rest: &str) -> Option<Self> {
		let mut parts = rest.splitn(3, ',');
		let row = parts.next()?.trim().parse().ok()?;
		let position_ms = parts.next()?.trim().parse().ok()?;
		let path = parts.next()?;
		if path.is_empty() {
			return None;
		}
		Some(Self {
			row,
			path: PathBuf::from(path),
			position_ms,
		})
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Playlist {
	pub name: String,
	pub tracks: Vec<PathBuf>,
	/// Tracks that were added from the library panel (rather than dropped in from a file
	/// manager). These stop being playable when their music folder is removed from the
	/// library (see [`Playlist::is_unavailable`]). It may also hold paths no longer in
	/// `tracks`; those are harmless and are dropped the next time the playlist is saved.
	pub from_library: BTreeSet<PathBuf>,
	/// Where this playlist was last playing, if it has been played (see [`LastPlayed`]).
	pub last_played: Option<LastPlayed>,
}

impl Playlist {
	pub fn new(name: impl Into<String>, tracks: Vec<PathBuf>) -> Self {
		Self {
			name: name.into(),
			tracks,
			from_library: BTreeSet::new(),
			last_played: None,
		}
	}

	/// The row where [`Playlist::last_played`] points, if that track is still in the playlist:
	/// its saved row if the same file is still there, otherwise the first row with that file
	/// (the track moved). `None` if it was never played or the track has been removed.
	pub fn last_played_row(&self) -> Option<usize> {
		let last = self.last_played.as_ref()?;
		if self.tracks.get(last.row) == Some(&last.path) {
			return Some(last.row);
		}
		self.tracks.iter().position(|t| *t == last.path)
	}

	/// Whether the track at `row` can't be played because it was added from the library and
	/// none of the library's `music_roots` contains it any more. Tracks added straight from a
	/// file manager are always available. Out-of-range rows count as available.
	pub fn is_unavailable(&self, row: usize, music_roots: &[PathBuf]) -> bool {
		let Some(path) = self.tracks.get(row) else {
			return false;
		};
		self.from_library.contains(path) && !music_roots.iter().any(|root| path.starts_with(root))
	}

	/// Render as extended M3U (UTF-8). `info` looks up library details for a path; known
	/// tracks get an `#EXTINF` duration and title, others a bare path.
	pub fn to_m3u8<'t>(&self, info: impl Fn(&Path) -> Option<&'t Track>) -> String {
		let mut out = String::from("#EXTM3U\n");
		out.push_str(&format!("#PLAYLIST:{}\n", self.name));
		if let Some(last) = &self.last_played {
			out.push_str(&last.to_line());
			out.push('\n');
		}
		for path in &self.tracks {
			if self.from_library.contains(path) {
				out.push_str(LIBRARY_MARK);
				out.push('\n');
			}
			if let Some(t) = info(path) {
				out.push_str(&format!(
					"#EXTINF:{},{} - {}\n",
					t.duration().as_secs(),
					t.display_artist(),
					t.display_title()
				));
			}
			out.push_str(&path.to_string_lossy());
			out.push('\n');
		}
		out
	}

	/// Parse M3U/M3U8. Relative paths are resolved against `base_dir`; `file://` URLs are
	/// decoded; other URLs (streams) are skipped. The name comes from `#PLAYLIST:` if present.
	pub fn from_m3u8(text: &str, base_dir: &Path, fallback_name: &str) -> Self {
		let mut name = None;
		let mut tracks = Vec::new();
		let mut from_library = BTreeSet::new();
		let mut last_played = None;
		// Set by a `LIBRARY_MARK` line; applies to the next track line.
		let mut marked = false;
		for line in text.lines().map(str::trim) {
			if line.is_empty() {
				continue;
			}
			if let Some(n) = line.strip_prefix("#PLAYLIST:") {
				name = Some(n.trim().to_string());
				continue;
			}
			if let Some(rest) = line.strip_prefix(LAST_PLAYED_MARK) {
				last_played = LastPlayed::parse(rest);
				continue;
			}
			if line == LIBRARY_MARK {
				marked = true;
				continue;
			}
			if line.starts_with('#') {
				continue;
			}
			let path = if let Some(url) = line.strip_prefix("file://") {
				let decoded = percent_decode(url);
				PathBuf::from(local_path_in_url(&decoded, cfg!(target_os = "windows")))
			} else if line.contains("://") {
				marked = false;
				continue;
			} else {
				let p = PathBuf::from(line);
				if p.is_absolute() { p } else { base_dir.join(p) }
			};
			if std::mem::take(&mut marked) {
				from_library.insert(path.clone());
			}
			tracks.push(path);
		}
		Self {
			name: name.unwrap_or_else(|| fallback_name.to_string()),
			tracks,
			from_library,
			last_played,
		}
	}

	/// Load an `.m3u`/`.m3u8` file.
	pub fn load(path: &Path) -> Result<Self> {
		let text = std::fs::read_to_string(path).map_err(io_err(path))?;
		let base = path.parent().unwrap_or(Path::new("/"));
		let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
		Ok(Self::from_m3u8(
			&text,
			base,
			stem.as_deref().unwrap_or("Playlist"),
		))
	}
}

fn percent_decode(s: &str) -> String {
	let bytes = s.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'%'
			&& i + 2 < bytes.len()
			&& let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16)
		{
			out.push(b);
			i += 3;
			continue;
		}
		out.push(bytes[i]);
		i += 1;
	}
	String::from_utf8_lossy(&out).into_owned()
}

/// All open playlists (tabs) and which one is active.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Session {
	pub playlists: Vec<Playlist>,
	pub active: usize,
}

#[derive(Serialize, Deserialize)]
struct SessionFile {
	active: usize,
	playlists: Vec<SessionEntry>,
}

#[derive(Serialize, Deserialize)]
struct SessionEntry {
	name: String,
	file: String,
}

/// Reads and writes the playlist session in a directory.
pub struct PlaylistStore {
	dir: PathBuf,
}

const SESSION_FILE: &str = "session.json";

impl PlaylistStore {
	pub fn new(dir: impl Into<PathBuf>) -> Self {
		Self { dir: dir.into() }
	}

	/// The default location, `~/.local/share/audious/playlists`.
	pub fn default_location() -> Self {
		Self::new(crate::paths::playlists_dir())
	}

	/// Load the session. A missing session gives an empty one; a missing playlist file gives an
	/// empty playlist with its saved name.
	pub fn load(&self) -> Result<Session> {
		let path = self.dir.join(SESSION_FILE);
		let Some(text) = read_if_exists(&path)? else {
			return Ok(Session::default());
		};
		let file: SessionFile = parse_json(&path, &text)?;
		let playlists: Vec<Playlist> = file
			.playlists
			.into_iter()
			.map(|e| {
				let mut p = Playlist::load(&self.dir.join(&e.file)).unwrap_or_else(|err| {
					log::warn!("playlist {}: {err}", e.file);
					Playlist::default()
				});
				p.name = e.name;
				p
			})
			.collect();
		let active = file.active.min(playlists.len().saturating_sub(1));
		Ok(Session { playlists, active })
	}

	/// Save the session, writing one M3U8 per playlist. Playlist files from the previous
	/// session that are no longer used are deleted (only files this store created).
	/// `info` looks up library details for a path (see [`Playlist::to_m3u8`]).
	///
	/// `unchanged_since` is the session as it was last saved, if the library details haven't
	/// changed since then. Playlists identical to their saved version are not written again, so
	/// an autosave after (say) a volume change touches no playlist files. Pass `None` to write
	/// everything.
	pub fn save<'t>(
		&self,
		session: &Session,
		unchanged_since: Option<&Session>,
		info: impl Fn(&Path) -> Option<&'t Track>,
	) -> Result<()> {
		let session_path = self.dir.join(SESSION_FILE);
		let old_text = std::fs::read_to_string(&session_path).ok();
		let previous: Vec<String> = old_text
			.as_deref()
			.and_then(|t| serde_json::from_str::<SessionFile>(t).ok())
			.map(|f| f.playlists.into_iter().map(|e| e.file).collect())
			.unwrap_or_default();

		let mut entries = Vec::new();
		for (i, p) in session.playlists.iter().enumerate() {
			let file = format!("{:03}-{}.m3u8", i + 1, slug(&p.name));
			let path = self.dir.join(&file);
			// Same name and tracks at the same position means the same file name and contents.
			let unchanged =
				unchanged_since.and_then(|s| s.playlists.get(i)) == Some(p) && path.exists();
			if !unchanged {
				write_atomic(&path, p.to_m3u8(&info).as_bytes())?;
			}
			entries.push(SessionEntry {
				name: p.name.clone(),
				file,
			});
		}
		for old in previous {
			if !entries.iter().any(|e| e.file == old) {
				let _ = std::fs::remove_file(self.dir.join(&old));
			}
		}
		let json = serde_json::to_vec_pretty(&SessionFile {
			active: session.active,
			playlists: entries,
		})
		.map_err(|source| Error::Json {
			path: session_path.clone(),
			source,
		})?;
		if old_text.as_deref().map(str::as_bytes) == Some(json.as_slice()) {
			return Ok(()); // the tab list and active tab haven't changed
		}
		write_atomic(&session_path, &json)
	}
}

/// File-name-safe version of a playlist name.
fn slug(name: &str) -> String {
	let s: String = name
		.chars()
		.map(|c| {
			if c.is_alphanumeric() {
				c.to_ascii_lowercase()
			} else {
				'-'
			}
		})
		.collect();
	let s = s
		.split('-')
		.filter(|p| !p.is_empty())
		.collect::<Vec<_>>()
		.join("-");
	if s.is_empty() {
		"playlist".into()
	} else {
		s.chars().take(40).collect()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::index::tests::track;

	#[test]
	fn m3u8_round_trip_with_extinf() {
		let t = track(
			"/m/Alanis/So‐Called Chaos/01 Eight Easy Steps.flac",
			"Alanis",
			"SCC",
			"Eight Easy Steps",
		);
		let info = |p: &Path| (p == t.path).then_some(&t);
		let p = Playlist::new(
			"So‐Called Chaos",
			vec![t.path.clone(), "/m/unknown.mp3".into()],
		);
		let text = p.to_m3u8(info);
		assert!(text.starts_with("#EXTM3U\n#PLAYLIST:So‐Called Chaos\n"));
		assert!(text.contains("#EXTINF:1,Alanis - Eight Easy Steps\n"));
		assert_eq!(Playlist::from_m3u8(&text, Path::new("/"), "x"), p);
	}

	#[test]
	fn parses_relative_paths_urls_and_comments() {
		let text = "#EXTM3U\n# comment\nsub/a.flac\n\nfile:///music/My%20Song%E2%80%90x.mp3\nhttp://radio/stream\n/abs/b.opus\n";
		let p = Playlist::from_m3u8(text, Path::new("/lists"), "Mix");
		assert_eq!(p.name, "Mix");
		assert_eq!(
			p.tracks,
			[
				PathBuf::from("/lists/sub/a.flac"),
				PathBuf::from("/music/My Song‐x.mp3"),
				PathBuf::from("/abs/b.opus"),
			]
		);
	}

	/// `path` as a full path on this system: Windows' start with a drive.
	fn full_path(path: &str) -> PathBuf {
		if cfg!(target_os = "windows") {
			PathBuf::from(format!("C:{path}"))
		} else {
			PathBuf::from(path)
		}
	}

	#[test]
	fn store_round_trip_and_cleanup() {
		let dir = tempfile::tempdir().unwrap();
		let store = PlaylistStore::new(dir.path());
		assert_eq!(store.load().unwrap(), Session::default());

		let info = |_: &Path| None;
		let session = Session {
			playlists: vec![
				Playlist::new(
					"So‐Called Chaos",
					vec![full_path("/m/a.flac"), full_path("/m/b.flac")],
				),
				Playlist::new("Favourites!", vec![full_path("/m/c.mp3")]),
			],
			active: 1,
		};
		store.save(&session, None, info).unwrap();
		assert_eq!(store.load().unwrap(), session);
		assert!(dir.path().join("002-favourites.m3u8").exists());

		// A user's own file in the folder is never touched.
		std::fs::write(dir.path().join("mine.m3u8"), "#EXTM3U\n").unwrap();
		// Closing the first tab removes its file and renumbers the rest.
		let session = Session {
			playlists: vec![session.playlists[1].clone()],
			active: 0,
		};
		store.save(&session, None, info).unwrap();
		assert_eq!(store.load().unwrap(), session);
		let mut files: Vec<String> = std::fs::read_dir(dir.path())
			.unwrap()
			.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
			.collect();
		files.sort();
		assert_eq!(files, ["001-favourites.m3u8", "mine.m3u8", "session.json"]);
	}

	/// Saving with the last-saved session only rewrites the playlists that changed.
	#[test]
	fn save_skips_unchanged_playlists() {
		let dir = tempfile::tempdir().unwrap();
		let store = PlaylistStore::new(dir.path());
		let info = |_: &Path| None;
		let mut session = Session {
			playlists: vec![
				Playlist::new("A", vec![full_path("/m/a.flac")]),
				Playlist::new("B", vec![full_path("/m/b.flac")]),
			],
			active: 0,
		};
		store.save(&session, None, info).unwrap();
		let a = dir.path().join("001-a.m3u8");
		let b = dir.path().join("002-b.m3u8");
		let json = dir.path().join(SESSION_FILE);
		// Mark the files so we can tell whether they get rewritten.
		for f in [&a, &b, &json] {
			let text = std::fs::read_to_string(f).unwrap();
			std::fs::write(f, format!("{text}\n")).unwrap();
		}
		let marked = |f: &Path| std::fs::read_to_string(f).unwrap().ends_with("\n\n");

		// Nothing changed: nothing is written.
		let saved = session.clone();
		store.save(&session, Some(&saved), info).unwrap();
		assert!(marked(&a) && marked(&b));

		// Only playlist B changed: only its file is written.
		session.playlists[1].tracks.push(full_path("/m/c.flac"));
		store.save(&session, Some(&saved), info).unwrap();
		assert!(marked(&a), "A is untouched");
		assert!(!marked(&b), "B is rewritten");
		assert_eq!(store.load().unwrap(), session);

		// Without a saved session, everything is written.
		store.save(&session, None, info).unwrap();
		assert!(!marked(&a));
	}

	#[test]
	fn library_marks_survive_a_round_trip() {
		let mut p = Playlist::new("Mix", vec!["/m/a.flac".into(), "/dropped/b.flac".into()]);
		p.from_library.insert("/m/a.flac".into());
		let text = p.to_m3u8(|_| None);
		assert!(text.contains("#AUDIOUS-FROM-LIBRARY\n/m/a.flac\n"));
		assert!(!text.contains("#AUDIOUS-FROM-LIBRARY\n/dropped/b.flac"));
		assert_eq!(Playlist::from_m3u8(&text, Path::new("/"), "x"), p);
	}

	#[test]
	fn a_library_mark_before_a_skipped_stream_marks_nothing() {
		let text = "#AUDIOUS-FROM-LIBRARY\nhttp://radio/stream\n/m/a.flac\n";
		let p = Playlist::from_m3u8(text, Path::new("/"), "x");
		assert_eq!(p.tracks, [PathBuf::from("/m/a.flac")]);
		assert!(p.from_library.is_empty());
	}

	#[test]
	fn only_library_tracks_outside_every_music_folder_are_unavailable() {
		let mut p = Playlist::new(
			"Mix",
			vec![
				"/music/live/a.flac".into(),
				"/music/b.flac".into(),
				"/elsewhere/c.flac".into(),
			],
		);
		p.from_library.insert("/music/live/a.flac".into());
		p.from_library.insert("/music/b.flac".into());

		// Removing the overlapping /music/live folder keeps a.flac, as /music still covers it.
		let roots = [PathBuf::from("/music")];
		assert!(!p.is_unavailable(0, &roots));
		assert!(!p.is_unavailable(1, &roots));

		// With /music gone, both library tracks are unavailable; the dropped-in one isn't.
		let roots = [PathBuf::from("/other")];
		assert!(p.is_unavailable(0, &roots));
		assert!(p.is_unavailable(1, &roots));
		assert!(!p.is_unavailable(2, &roots));
		assert!(!p.is_unavailable(99, &roots), "out of range");
	}

	#[test]
	fn a_folder_name_prefix_is_not_a_parent_folder() {
		let mut p = Playlist::new("Mix", vec!["/music-old/a.flac".into()]);
		p.from_library.insert("/music-old/a.flac".into());
		assert!(p.is_unavailable(0, &[PathBuf::from("/music")]));
	}

	#[test]
	fn last_played_survives_a_round_trip() {
		let mut p = Playlist::new("Mix", vec!["/m/a.flac".into(), "/m/b, live.flac".into()]);
		p.last_played = Some(LastPlayed {
			row: 1,
			path: "/m/b, live.flac".into(),
			position_ms: 83_500,
		});
		let text = p.to_m3u8(|_| None);
		assert!(text.contains("#AUDIOUS-LAST-PLAYED:1,83500,/m/b, live.flac\n"));
		let back = Playlist::from_m3u8(&text, Path::new("/"), "x");
		assert_eq!(back, p);
		// The comment line is not mistaken for a track.
		assert_eq!(back.tracks.len(), 2);
	}

	#[test]
	fn a_malformed_last_played_line_is_ignored() {
		let text = "#AUDIOUS-LAST-PLAYED:one,two\n/m/a.flac\n";
		let p = Playlist::from_m3u8(text, Path::new("/"), "x");
		assert_eq!(p.last_played, None);
		assert_eq!(p.tracks, [PathBuf::from("/m/a.flac")]);
	}

	#[test]
	fn last_played_row_follows_the_track() {
		let mut p = Playlist::new(
			"Mix",
			vec!["/m/a.flac".into(), "/m/b.flac".into(), "/m/c.flac".into()],
		);
		assert_eq!(p.last_played_row(), None, "never played");
		p.last_played = Some(LastPlayed {
			row: 2,
			path: "/m/c.flac".into(),
			position_ms: 0,
		});
		assert_eq!(p.last_played_row(), Some(2));
		// A row above it was removed: the track is found at its new row.
		p.tracks.remove(0);
		assert_eq!(p.last_played_row(), Some(1));
		// The track itself was removed.
		p.tracks.pop();
		assert_eq!(p.last_played_row(), None);
	}

	#[test]
	fn slugs() {
		assert_eq!(slug("So‐Called Chaos"), "so-called-chaos");
		assert_eq!(slug("!!!"), "playlist");
	}
}
