//! Export a playlist for other players, in the formats Audacious can save: M3U/M3U8, PLS,
//! XSPF, ASX (version 3, XML) and Audacious's own `.audpl`.
//!
//! The format is chosen by the file's extension (see [`ExportFormat::for_path`]). Tracks the
//! library knows get their title, artist, album and length written too, where the format has a
//! place for them. M3U and PLS write paths relative to the playlist's folder when the track is
//! inside it, so a playlist saved in the music folder keeps working if that folder moves; the
//! other formats use `file://` URLs, as Audacious does. Every export can be read back by
//! [`crate::import`].

use std::path::{Component, Path, PathBuf};

use crate::error::Result;
use crate::paths::write_atomic;
use crate::playlist::Playlist;
use crate::tags::Track;

/// The formats a playlist can be exported to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
	/// Extended M3U in UTF-8 (`.m3u8`, or `.m3u`).
	M3u,
	/// Winamp/Shoutcast `.pls`.
	Pls,
	/// XML Shareable Playlist Format (`.xspf`).
	Xspf,
	/// Windows Media `.asx`, version 3 (XML).
	Asx,
	/// Audacious's own `.audpl`.
	Audpl,
}

impl ExportFormat {
	/// The format for a file name's extension, or `None` if it isn't one we can write.
	pub fn for_path(path: &Path) -> Option<Self> {
		let extension = path.extension()?.to_str()?.to_ascii_lowercase();
		match extension.as_str() {
			"m3u" | "m3u8" => Some(Self::M3u),
			"pls" => Some(Self::Pls),
			"xspf" => Some(Self::Xspf),
			"asx" => Some(Self::Asx),
			"audpl" => Some(Self::Audpl),
			_ => None,
		}
	}

	/// A short name to show the user, e.g. "XSPF".
	pub fn name(self) -> &'static str {
		match self {
			Self::M3u => "M3U",
			Self::Pls => "PLS",
			Self::Xspf => "XSPF",
			Self::Asx => "ASX",
			Self::Audpl => "Audacious playlist",
		}
	}
}

/// Where to save and in which format, for the file name picked in the Save dialog: its
/// extension decides the format. With no extension, or one we can't write, `.m3u8` is added
/// and M3U is used (so `Mix` becomes `Mix.m3u8`).
pub fn export_target(picked: &Path) -> (PathBuf, ExportFormat) {
	match ExportFormat::for_path(picked) {
		Some(format) => (picked.to_path_buf(), format),
		None => {
			let mut name = picked.as_os_str().to_os_string();
			name.push(".m3u8");
			(PathBuf::from(name), ExportFormat::M3u)
		}
	}
}

/// A file name for saving the playlist called `name`: characters that can't be in a file name
/// become `-`.
pub fn suggested_file_name(name: &str) -> String {
	suggested_file_name_in(name, cfg!(target_os = "windows"))
}

/// [`suggested_file_name`] for Windows or another system, so both can be tested. Windows allows
/// fewer characters in a file name.
fn suggested_file_name_in(name: &str, windows: bool) -> String {
	let mut stem = name.trim().replace(['/', '\\', ':'], "-");
	if windows {
		stem = stem.replace(['*', '?', '"', '<', '>', '|'], "-");
	}
	let stem = if stem.is_empty() {
		"Playlist"
	} else {
		stem.as_str()
	};
	format!("{stem}.m3u8")
}

/// File names for exporting several playlists into one folder, from their `.m3u8` names (see
/// [`suggested_file_name`]). A name that is `taken` (a file already there) or used by an
/// earlier playlist gets a number: `Mix.m3u8`, `Mix (2).m3u8`, `Mix (3).m3u8`… so no file is
/// ever replaced.
pub fn unique_file_names(names: &[String], taken: impl Fn(&str) -> bool) -> Vec<String> {
	let mut used: Vec<String> = Vec::new();
	for name in names {
		let stem = name.strip_suffix(".m3u8").unwrap_or(name);
		let mut candidate = name.clone();
		let mut n = 2;
		while taken(&candidate) || used.iter().any(|u| u.eq_ignore_ascii_case(&candidate)) {
			candidate = format!("{stem} ({n}).m3u8");
			n += 1;
		}
		used.push(candidate);
	}
	used
}

/// The text of `playlist` in `format`, to be saved as a file in `dir` (used for relative
/// paths). `info` looks up library details for a track; unknown tracks get only their path.
pub fn render_playlist<'t>(
	playlist: &Playlist,
	format: ExportFormat,
	dir: &Path,
	info: impl Fn(&Path) -> Option<&'t Track>,
) -> String {
	match format {
		ExportFormat::M3u => render_m3u(playlist, dir, info),
		ExportFormat::Pls => render_pls(playlist, dir, info),
		ExportFormat::Xspf => render_xspf(playlist, info),
		ExportFormat::Asx => render_asx(playlist, info),
		ExportFormat::Audpl => render_audpl(playlist, info),
	}
}

/// Write `text` (from [`render_playlist`]) to `path`, replacing any file there.
///
/// Writes to the disk (maybe a slow network share), so call it off the UI thread.
pub fn write_playlist_file(path: &Path, text: &str) -> Result<()> {
	write_atomic(path, text.as_bytes())
}

/// How a track is written in M3U and PLS: relative to `dir` when it's inside it (with `/`
/// separators), otherwise the full path.
fn local_path(track: &Path, dir: &Path) -> String {
	match track.strip_prefix(dir) {
		// A path that only works relative to `dir` must not start with `..` or be empty.
		Ok(relative)
			if !relative.as_os_str().is_empty()
				&& relative
					.components()
					.all(|c| matches!(c, Component::Normal(_))) =>
		{
			// Put together with `/`, which every player reads; Windows itself writes `\`.
			let parts: Vec<_> = relative.iter().map(|part| part.to_string_lossy()).collect();
			parts.join("/")
		}
		_ => track.to_string_lossy().into_owned(),
	}
}

fn render_m3u<'t>(
	playlist: &Playlist,
	dir: &Path,
	info: impl Fn(&Path) -> Option<&'t Track>,
) -> String {
	let mut out = String::from("#EXTM3U\n");
	out.push_str(&format!("#PLAYLIST:{}\n", one_line(&playlist.name)));
	for path in &playlist.tracks {
		if let Some(t) = info(path) {
			out.push_str(&format!(
				"#EXTINF:{},{} - {}\n",
				t.duration().as_secs(),
				one_line(t.display_artist()),
				one_line(&t.display_title())
			));
		}
		out.push_str(&local_path(path, dir));
		out.push('\n');
	}
	out
}

fn render_pls<'t>(
	playlist: &Playlist,
	dir: &Path,
	info: impl Fn(&Path) -> Option<&'t Track>,
) -> String {
	let mut out = String::from("[playlist]\n");
	for (i, path) in playlist.tracks.iter().enumerate() {
		let n = i + 1;
		out.push_str(&format!("File{n}={}\n", local_path(path, dir)));
		if let Some(t) = info(path) {
			out.push_str(&format!(
				"Title{n}={} - {}\n",
				one_line(t.display_artist()),
				one_line(&t.display_title())
			));
			out.push_str(&format!("Length{n}={}\n", t.duration().as_secs()));
		}
	}
	out.push_str(&format!(
		"NumberOfEntries={}\nVersion=2\n",
		playlist.tracks.len()
	));
	out
}

fn render_xspf<'t>(playlist: &Playlist, info: impl Fn(&Path) -> Option<&'t Track>) -> String {
	let mut out = String::from(
		"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<playlist version=\"1\" xmlns=\"http://xspf.org/ns/0/\">\n",
	);
	out.push_str(&format!(
		"\t<title>{}</title>\n",
		xml_escape(&playlist.name)
	));
	out.push_str("\t<trackList>\n");
	for path in &playlist.tracks {
		out.push_str("\t\t<track>\n");
		out.push_str(&format!(
			"\t\t\t<location>{}</location>\n",
			xml_escape(&file_url(path))
		));
		if let Some(t) = info(path) {
			out.push_str(&format!(
				"\t\t\t<title>{}</title>\n",
				xml_escape(&t.display_title())
			));
			if let Some(artist) = &t.artist {
				out.push_str(&format!(
					"\t\t\t<creator>{}</creator>\n",
					xml_escape(artist)
				));
			}
			if let Some(album) = &t.album {
				out.push_str(&format!("\t\t\t<album>{}</album>\n", xml_escape(album)));
			}
			out.push_str(&format!("\t\t\t<duration>{}</duration>\n", t.duration_ms));
		}
		out.push_str("\t\t</track>\n");
	}
	out.push_str("\t</trackList>\n</playlist>\n");
	out
}

fn render_asx<'t>(playlist: &Playlist, info: impl Fn(&Path) -> Option<&'t Track>) -> String {
	let mut out = String::from("<asx version=\"3.0\">\n");
	out.push_str(&format!(
		"\t<title>{}</title>\n",
		xml_escape(&playlist.name)
	));
	for path in &playlist.tracks {
		out.push_str("\t<entry>\n");
		if let Some(t) = info(path) {
			out.push_str(&format!(
				"\t\t<title>{}</title>\n",
				xml_escape(&t.display_title())
			));
			if let Some(artist) = &t.artist {
				out.push_str(&format!("\t\t<author>{}</author>\n", xml_escape(artist)));
			}
		}
		out.push_str(&format!(
			"\t\t<ref href=\"{}\"/>\n",
			xml_escape(&file_url(path))
		));
		out.push_str("\t</entry>\n");
	}
	out.push_str("</asx>\n");
	out
}

/// Audacious's `.audpl`: `key=value` lines, values percent-encoded (see
/// `crate::import::parse_audpl`).
fn render_audpl<'t>(playlist: &Playlist, info: impl Fn(&Path) -> Option<&'t Track>) -> String {
	let mut out = format!("title={}\n", percent_encode(&playlist.name, false));
	for path in &playlist.tracks {
		out.push_str(&format!("uri={}\n", file_url(path)));
		if let Some(t) = info(path) {
			out.push_str(&format!(
				"title={}\n",
				percent_encode(&t.display_title(), false)
			));
			if let Some(artist) = &t.artist {
				out.push_str(&format!("artist={}\n", percent_encode(artist, false)));
			}
			if let Some(album) = &t.album {
				out.push_str(&format!("album={}\n", percent_encode(album, false)));
			}
			out.push_str(&format!("length={}\n", t.duration_ms));
		}
	}
	out
}

/// `file://` URL for a path, e.g. `/m/My Song.flac` → `file:///m/My%20Song.flac`.
pub fn file_url(path: &Path) -> String {
	file_url_in(&path.to_string_lossy(), cfg!(target_os = "windows"))
}

/// [`file_url`] for Windows or another system, so both can be tested. On Windows
/// `C:\Music\a.flac` becomes `file:///C:/Music/a.flac`, and `\\nas\music\a.flac` (a network
/// share) `file://nas/music/a.flac`.
fn file_url_in(path: &str, windows: bool) -> String {
	if !windows {
		return format!("file://{}", percent_encode(path, true));
	}
	let path = path.replace('\\', "/");
	if let Some(share) = path.strip_prefix("//") {
		return format!("file://{}", percent_encode(share, true));
	}
	match path.split_once(':') {
		Some((drive, rest)) => format!("file:///{drive}:{}", percent_encode(rest, true)),
		None => format!("file://{}", percent_encode(&path, true)),
	}
}

/// Percent-encode everything but letters, digits and `-._~` (and `/` if `keep_slashes`).
/// Other characters, including non-English letters, become `%XX` per UTF-8 byte.
fn percent_encode(text: &str, keep_slashes: bool) -> String {
	let mut out = String::with_capacity(text.len());
	for byte in text.bytes() {
		let plain = byte.is_ascii_alphanumeric()
			|| matches!(byte, b'-' | b'.' | b'_' | b'~')
			|| (keep_slashes && byte == b'/');
		if plain {
			out.push(char::from(byte));
		} else {
			out.push_str(&format!("%{byte:02X}"));
		}
	}
	out
}

/// Escape the characters XML gives a meaning to.
fn xml_escape(text: &str) -> String {
	text.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('>', "&gt;")
		.replace('"', "&quot;")
		.replace('\'', "&apos;")
}

/// Line-based formats (M3U, PLS) can't hold a line break inside a value.
fn one_line(text: &str) -> String {
	text.replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::import::{PlaylistFormat, detect_format, parse_playlist};
	use crate::index::tests::track;

	#[test]
	fn windows_paths_become_urls() {
		let url = |path: &str| file_url_in(path, true);
		assert_eq!(url(r"C:\Music\a b.flac"), "file:///C:/Music/a%20b.flac");
		assert_eq!(url(r"\\nas\music\a.flac"), "file://nas/music/a.flac");
		// On other systems `\` is an ordinary character in a name.
		assert_eq!(file_url_in(r"/m/a\b.flac", false), "file:///m/a%5Cb.flac");
	}

	#[test]
	fn suggested_names_leave_out_what_windows_forbids() {
		let name = r#"What? "Live" 1/2"#;
		assert_eq!(suggested_file_name_in(name, true), "What- -Live- 1-2.m3u8");
		assert_eq!(
			suggested_file_name_in(name, false),
			r#"What? "Live" 1-2.m3u8"#
		);
	}

	fn sample() -> (Playlist, Track) {
		let known = track(
			"/music/Pixies/Doolittle/01 Debaser & Co.flac",
			"Pixies",
			"Doolittle",
			"Debaser <live>",
		);
		let playlist = Playlist::new(
			"Rock & Roll ‐ 90s",
			vec![
				known.path.clone(),
				PathBuf::from("/music/Café/02 Señor.mp3"),
				PathBuf::from("/elsewhere/a=b%c.ogg"),
			],
		);
		(playlist, known)
	}

	/// Every format, exported to a file in `/music` and read back, gives the same tracks.
	#[test]
	fn every_format_reads_back_the_same_tracks() {
		let (playlist, known) = sample();
		let info = |p: &Path| (p == known.path).then_some(&known);
		for (extension, export, import) in [
			("m3u8", ExportFormat::M3u, PlaylistFormat::M3u),
			("pls", ExportFormat::Pls, PlaylistFormat::Pls),
			("xspf", ExportFormat::Xspf, PlaylistFormat::Xspf),
			("asx", ExportFormat::Asx, PlaylistFormat::Asx),
			("audpl", ExportFormat::Audpl, PlaylistFormat::Audpl),
		] {
			let file = PathBuf::from(format!("/music/mix.{extension}"));
			assert_eq!(ExportFormat::for_path(&file), Some(export));
			let text = render_playlist(&playlist, export, Path::new("/music"), info);
			assert_eq!(detect_format(&file, &text), import, "{extension}");
			let back = parse_playlist(&text, import, Path::new("/music"), "x");
			assert_eq!(back.playlist.tracks, playlist.tracks, "{extension}");
			if export != ExportFormat::Pls {
				assert_eq!(back.playlist.name, playlist.name, "{extension}");
			}
		}
	}

	#[test]
	fn m3u_has_track_details_and_relative_paths_inside_its_folder() {
		let (playlist, known) = sample();
		let info = |p: &Path| (p == known.path).then_some(&known);
		let text = render_playlist(&playlist, ExportFormat::M3u, Path::new("/music"), info);
		assert_eq!(
			text,
			"#EXTM3U\n#PLAYLIST:Rock & Roll ‐ 90s\n\
			 #EXTINF:1,Pixies - Debaser <live>\nPixies/Doolittle/01 Debaser & Co.flac\n\
			 Café/02 Señor.mp3\n/elsewhere/a=b%c.ogg\n"
		);
	}

	#[test]
	fn pls_numbers_entries_from_one() {
		let playlist = Playlist::new("x", vec!["/m/a.mp3".into(), "/m/b.mp3".into()]);
		let text = render_playlist(&playlist, ExportFormat::Pls, Path::new("/m"), |_| None);
		assert_eq!(
			text,
			"[playlist]\nFile1=a.mp3\nFile2=b.mp3\nNumberOfEntries=2\nVersion=2\n"
		);
	}

	#[test]
	fn xml_formats_escape_text_and_encode_urls() {
		let (playlist, known) = sample();
		let info = |p: &Path| (p == known.path).then_some(&known);
		let xspf = render_playlist(&playlist, ExportFormat::Xspf, Path::new("/"), info);
		assert!(xspf.contains("<title>Rock &amp; Roll ‐ 90s</title>"));
		assert!(xspf.contains(
			"<location>file:///music/Pixies/Doolittle/01%20Debaser%20%26%20Co.flac</location>"
		));
		assert!(xspf.contains("<title>Debaser &lt;live&gt;</title>"));
		assert!(xspf.contains("<creator>Pixies</creator>"));
		let asx = render_playlist(&playlist, ExportFormat::Asx, Path::new("/"), info);
		assert!(asx.contains("<ref href=\"file:///music/Caf%C3%A9/02%20Se%C3%B1or.mp3\"/>"));
	}

	#[test]
	fn audpl_matches_audacious_layout() {
		let (playlist, known) = sample();
		let info = |p: &Path| (p == known.path).then_some(&known);
		let text = render_playlist(&playlist, ExportFormat::Audpl, Path::new("/"), info);
		assert!(text.starts_with(
			"title=Rock%20%26%20Roll%20%E2%80%90%2090s\n\
			 uri=file:///music/Pixies/Doolittle/01%20Debaser%20%26%20Co.flac\n\
			 title=Debaser%20%3Clive%3E\nartist=Pixies\nalbum=Doolittle\nlength=1000\n"
		));
	}

	#[test]
	fn a_path_outside_the_folder_stays_absolute() {
		assert_eq!(
			local_path(Path::new("/m/a/b.mp3"), Path::new("/m")),
			"a/b.mp3"
		);
		assert_eq!(
			local_path(Path::new("/x/b.mp3"), Path::new("/m")),
			"/x/b.mp3"
		);
		assert_eq!(local_path(Path::new("/m"), Path::new("/m")), "/m");
	}

	#[test]
	fn extensions_pick_the_format() {
		assert_eq!(
			ExportFormat::for_path(Path::new("a.M3U")),
			Some(ExportFormat::M3u)
		);
		assert_eq!(ExportFormat::for_path(Path::new("a.wpl")), None);
		assert_eq!(ExportFormat::for_path(Path::new("noext")), None);
	}

	#[test]
	fn the_picked_name_decides_the_format() {
		assert_eq!(
			export_target(Path::new("/m/Mix.XSPF")),
			(PathBuf::from("/m/Mix.XSPF"), ExportFormat::Xspf)
		);
		assert_eq!(
			export_target(Path::new("/m/Mix")),
			(PathBuf::from("/m/Mix.m3u8"), ExportFormat::M3u)
		);
		assert_eq!(
			export_target(Path::new("/m/Mix.wpl")),
			(PathBuf::from("/m/Mix.wpl.m3u8"), ExportFormat::M3u)
		);
	}

	#[test]
	fn suggested_names_are_safe_file_names() {
		assert_eq!(suggested_file_name("AC/DC: Live"), "AC-DC- Live.m3u8");
		assert_eq!(suggested_file_name("  "), "Playlist.m3u8");
	}

	#[test]
	fn exporting_several_never_reuses_a_name() {
		let names: Vec<String> = ["Mix.m3u8", "Rock.m3u8", "Mix.m3u8", "mix.m3u8"]
			.map(String::from)
			.to_vec();
		// `Rock.m3u8` and `Mix (2).m3u8` are already in the folder.
		let taken = |n: &str| n == "Rock.m3u8" || n == "Mix (2).m3u8";
		assert_eq!(
			unique_file_names(&names, taken),
			["Mix.m3u8", "Rock (2).m3u8", "Mix (3).m3u8", "mix (2).m3u8"]
		);
	}

	#[test]
	fn written_file_reads_back() {
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("Mix.m3u8");
		let playlist = Playlist::new("Mix", vec![dir.path().join("a.flac")]);
		let text = render_playlist(&playlist, ExportFormat::M3u, dir.path(), |_| None);
		write_playlist_file(&file, &text).unwrap();
		let back = crate::import::read_playlist_file(&file).unwrap();
		assert_eq!(back.playlist, playlist);
	}
}
