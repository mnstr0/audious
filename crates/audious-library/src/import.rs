//! Import playlists written by other players.
//!
//! Reads the same formats as Audacious's playlist plugins (Audacious's own `.audpl`, M3U/M3U8,
//! PLS, XSPF, ASX) plus Windows Media Player's WPL, and goes a little further:
//!
//! - The format is recognised from the file's contents, so a `.m3u` that is really a PLS (as
//!   some radio sites serve) still works. The extension is only used when the contents don't
//!   say.
//! - Text that isn't UTF-8 is read as UTF-16 (with a byte-order mark) or Windows-1252, the
//!   encodings older Windows players write, instead of turning accents into `�`.
//! - Windows paths (`C:\Music\a.flac`, `Music\a.flac`) get `/` separators.
//! - Tracks whose path no longer exists are looked for in the music library by the end of their
//!   path (see [`relink_missing`]), so a playlist made on another computer or before the music
//!   moved still finds its tracks.
//! - The result says how many tracks were found, moved, missing or skipped as streams.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::error::{Result, io_err};
use crate::playlist::Playlist;

/// File extensions of the playlist formats [`read_playlist_file`] understands.
pub const PLAYLIST_EXTENSIONS: &[&str] = &[
	"audpl", "m3u", "m3u8", "pls", "xspf", "asx", "wax", "wvx", "wpl",
];

/// Whether `path` has the extension of a playlist file we can import.
pub fn is_playlist_file(path: &Path) -> bool {
	path.extension()
		.and_then(|e| e.to_str())
		.is_some_and(|e| PLAYLIST_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The playlist file formats we can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistFormat {
	/// Audacious's own format (`.audpl`): `key=value` lines, a `uri=` line starting each track.
	Audpl,
	/// Plain or extended M3U (`.m3u`, `.m3u8`): one path or URL per line.
	M3u,
	/// Winamp/Shoutcast `.pls`: an INI file with `File1=`, `File2=`… entries.
	Pls,
	/// XML Shareable Playlist Format: `<location>` elements.
	Xspf,
	/// Windows Media `.asx` (also `.wax`, `.wvx`): `<ref href="…">` elements.
	Asx,
	/// The older, INI-style `.asx`: a `[Reference]` section with `Ref1=`, `Ref2=`… entries
	/// (Audacious reads it with its separate `asx` plugin).
	AsxReference,
	/// Windows Media Player `.wpl`: `<media src="…">` elements.
	Wpl,
}

/// A playlist read from another player's file, plus what happened to its entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPlaylist {
	pub playlist: Playlist,
	pub format: PlaylistFormat,
	/// Entries that were internet streams (`http://…`), which can't be added.
	pub streams_skipped: usize,
	/// Tracks that weren't at their written path but were found in the library (set by
	/// [`relink_missing`]).
	pub relinked: usize,
	/// Tracks that don't exist and weren't found in the library (set by [`relink_missing`]).
	/// They stay in the playlist, so nothing the file listed is silently dropped.
	pub missing: usize,
}

/// Read a playlist file of any supported format. Relative paths inside it are taken from the
/// playlist's own folder. Call [`relink_missing`] afterwards to fix tracks that have moved.
///
/// Reads the disk, so call it off the UI thread.
pub fn read_playlist_file(path: &Path) -> Result<ImportedPlaylist> {
	let bytes = std::fs::read(path).map_err(io_err(path))?;
	let text = decode_text(&bytes);
	let format = detect_format(path, &text);
	let base_dir = path.parent().unwrap_or(Path::new("/"));
	let fallback_name = path
		.file_stem()
		.map(|s| s.to_string_lossy().into_owned())
		.unwrap_or_else(|| "Imported Playlist".to_string());
	Ok(parse_playlist(&text, format, base_dir, &fallback_name))
}

/// Audacious's playlist files in `dir`, in the order of its tabs: first the ones listed in its
/// `order` file (playlist numbers separated by spaces: `1000 1022 1001`), then any other
/// `.audpl` files by number. An empty list if the folder doesn't exist (Audacious isn't
/// installed or never saved a playlist).
///
/// Reads the disk, so call it off the UI thread.
pub fn audacious_playlist_files(dir: &Path) -> Result<Vec<PathBuf>> {
	let entries = match std::fs::read_dir(dir) {
		Ok(entries) => entries,
		Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
		Err(err) => return Err(io_err(dir)(err)),
	};
	let mut names: Vec<String> = entries
		.filter_map(|entry| entry.ok())
		.map(|entry| entry.file_name().to_string_lossy().into_owned())
		.filter(|name| name.to_ascii_lowercase().ends_with(".audpl"))
		.collect();
	// By number: shorter names first, so `999` comes before `1000`.
	names.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));

	let order = std::fs::read_to_string(dir.join("order")).unwrap_or_default();
	let mut files = Vec::new();
	for number in order.split_whitespace() {
		let name = format!("{number}.audpl");
		if let Some(i) = names.iter().position(|n| *n == name) {
			files.push(dir.join(names.remove(i)));
		}
	}
	files.extend(names.into_iter().map(|name| dir.join(name)));
	Ok(files)
}

/// The name of the playlist Audacious's Search Tool plugin keeps as its music library. The
/// plugin finds it by this title and keeps it as a sorted copy of its library folder (see
/// `src/search-tool-qt/library.cc` in `audacious-plugins`), so it duplicates our library
/// panel and isn't imported as a playlist. Audacious translates the title; only the English
/// one is recognised.
pub const AUDACIOUS_LIBRARY_PLAYLIST: &str = "Library";

/// The music folder Audacious's Search Tool uses as its library: `path=` in the
/// `[search-tool]` section of the `config` file next to `playlists_dir`. `None` if it was
/// never set (or isn't a local folder).
///
/// Reads the disk, so call it off the UI thread.
pub fn audacious_library_folder(playlists_dir: &Path) -> Option<PathBuf> {
	let config = playlists_dir.parent()?.join("config");
	let text = std::fs::read_to_string(config).ok()?;
	library_folder_from_config(&text)
}

/// [`audacious_library_folder`] for the text of Audacious's `config` file (an INI file).
fn library_folder_from_config(text: &str) -> Option<PathBuf> {
	let mut in_search_tool = false;
	for line in text.lines().map(str::trim) {
		if line.starts_with('[') {
			in_search_tool = line == "[search-tool]";
		} else if in_search_tool && let Some(value) = line.strip_prefix("path=") {
			// An empty base keeps a relative value relative, so it's rejected below.
			return match resolve_location(value, Path::new(""))? {
				Location::File(path) if path.is_absolute() => Some(path),
				_ => None,
			};
		}
	}
	None
}

/// Parse the text of a playlist file in `format`. Relative paths are resolved against
/// `base_dir`; the playlist is called `fallback_name` unless the file names itself.
pub fn parse_playlist(
	text: &str,
	format: PlaylistFormat,
	base_dir: &Path,
	fallback_name: &str,
) -> ImportedPlaylist {
	let (name, locations) = match format {
		PlaylistFormat::Audpl => parse_audpl(text),
		PlaylistFormat::M3u => parse_m3u(text),
		PlaylistFormat::Pls => (None, parse_pls(text)),
		PlaylistFormat::Xspf => (
			title_before(text, "<tracklist"),
			element_texts(text, "location"),
		),
		PlaylistFormat::AsxReference => (None, parse_asx_reference(text)),
		PlaylistFormat::Asx => (
			title_before(text, "<entry"),
			attribute_values(text, "ref", "href"),
		),
		PlaylistFormat::Wpl => (
			title_before(text, "<body"),
			attribute_values(text, "media", "src"),
		),
	};

	let mut tracks = Vec::new();
	let mut streams_skipped = 0;
	for location in &locations {
		match resolve_location(location, base_dir) {
			Some(Location::File(path)) => tracks.push(path),
			Some(Location::Stream) => streams_skipped += 1,
			None => {}
		}
	}
	let name = name
		.filter(|n| !n.is_empty())
		.unwrap_or_else(|| fallback_name.to_string());
	ImportedPlaylist {
		playlist: Playlist::new(name, tracks),
		format,
		streams_skipped,
		relinked: 0,
		missing: 0,
	}
}

/// Find tracks that aren't where the playlist says in the library instead, and count the ones
/// that can't be found anywhere.
///
/// A missing track is matched to the library track whose path ends the same way: same file
/// name and at least the same parent folder (ignoring upper/lower case), preferring the one
/// that matches the most folders. `C:\Music\Pixies\Doolittle\01 Debaser.flac` is found at
/// `/home/me/Music/Pixies/Doolittle/01 Debaser.flac`. A file name alone isn't enough (every
/// album has a `01 Intro.flac`), and when two library tracks match equally well neither is
/// chosen.
///
/// `exists` checks whether a path is a file; it's a parameter so tests needn't touch the disk.
/// The real one reads the disk (maybe a slow network share), so call this off the UI thread.
pub fn relink_missing<'a>(
	imported: &mut ImportedPlaylist,
	library: impl IntoIterator<Item = &'a Path>,
	exists: impl Fn(&Path) -> bool,
) {
	let missing_rows: Vec<usize> = (0..imported.playlist.tracks.len())
		.filter(|&row| !exists(&imported.playlist.tracks[row]))
		.collect();
	if missing_rows.is_empty() {
		return;
	}

	// Library paths grouped by lower-case file name, so each lookup only compares a few paths.
	let mut by_file_name: HashMap<String, Vec<&Path>> = HashMap::new();
	for path in library {
		if let Some(name) = path.file_name() {
			by_file_name
				.entry(name.to_string_lossy().to_lowercase())
				.or_default()
				.push(path);
		}
	}

	for row in missing_rows {
		let track = &imported.playlist.tracks[row];
		match best_library_match(track, &by_file_name) {
			Some(found) => {
				imported.playlist.tracks[row] = found.to_path_buf();
				imported.relinked += 1;
			}
			None => imported.missing += 1,
		}
	}
}

/// The library path that shares the longest ending with `missing` (at least file name and
/// parent folder), if exactly one does.
fn best_library_match<'a>(
	missing: &Path,
	by_file_name: &HashMap<String, Vec<&'a Path>>,
) -> Option<&'a Path> {
	let file_name = missing.file_name()?.to_string_lossy().to_lowercase();
	let candidates = by_file_name.get(&file_name)?;
	let mut best: Option<&Path> = None;
	let mut best_score = 0;
	let mut tie = false;
	for &candidate in candidates {
		let score = matching_tail(missing, candidate);
		if score > best_score {
			best = Some(candidate);
			best_score = score;
			tie = false;
		} else if score == best_score {
			tie = true;
		}
	}
	(best_score >= 2 && !tie).then_some(best).flatten()
}

/// How many path parts, counted from the end, `a` and `b` have in common (ignoring case).
fn matching_tail(a: &Path, b: &Path) -> usize {
	a.iter()
		.rev()
		.zip(b.iter().rev())
		.take_while(|(x, y)| {
			x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase()
		})
		.count()
}

/// Work out the format from the contents, falling back to the file extension, then M3U.
pub fn detect_format(path: &Path, text: &str) -> PlaylistFormat {
	let head: String = text
		.trim_start()
		.chars()
		.take(1024)
		.collect::<String>()
		.to_lowercase();
	if head.starts_with("title=") || head.starts_with("uri=") {
		return PlaylistFormat::Audpl;
	}
	if head.starts_with("[reference]") {
		return PlaylistFormat::AsxReference;
	}
	if head.starts_with("[playlist]") {
		return PlaylistFormat::Pls;
	}
	if head.contains("<asx") {
		return PlaylistFormat::Asx;
	}
	if head.contains("<smil") {
		return PlaylistFormat::Wpl;
	}
	if head.contains("<playlist") && head.contains("xspf") {
		return PlaylistFormat::Xspf;
	}
	let extension = path
		.extension()
		.map(|e| e.to_string_lossy().to_lowercase())
		.unwrap_or_default();
	match extension.as_str() {
		"audpl" => PlaylistFormat::Audpl,
		"pls" => PlaylistFormat::Pls,
		"xspf" => PlaylistFormat::Xspf,
		"asx" | "wax" | "wvx" => PlaylistFormat::Asx,
		"wpl" => PlaylistFormat::Wpl,
		_ => PlaylistFormat::M3u,
	}
}

/// Turn the bytes of a playlist file into text: UTF-8 (with or without a byte-order mark),
/// UTF-16 with a byte-order mark, or else Windows-1252, which older Windows players write.
fn decode_text(bytes: &[u8]) -> String {
	if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
		return String::from_utf8_lossy(rest).into_owned();
	}
	if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
		return decode_utf16(rest, u16::from_le_bytes);
	}
	if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
		return decode_utf16(rest, u16::from_be_bytes);
	}
	match std::str::from_utf8(bytes) {
		Ok(text) => text.to_string(),
		Err(_) => bytes.iter().map(|&b| windows_1252(b)).collect(),
	}
}

fn decode_utf16(bytes: &[u8], to_unit: fn([u8; 2]) -> u16) -> String {
	// Pairs of bytes; a stray last byte is ignored.
	let (pairs, _) = bytes.as_chunks::<2>();
	let units = pairs.iter().map(|&pair| to_unit(pair));
	char::decode_utf16(units)
		.map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
		.collect()
}

/// The characters Windows-1252 puts at 0x80–0x9F (the rest matches Latin-1). The five unused
/// codes keep their Latin-1 meaning.
const WINDOWS_1252_HIGH: [char; 32] = [
	'€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
	'\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

fn windows_1252(byte: u8) -> char {
	match byte {
		0x80..=0x9F => WINDOWS_1252_HIGH[usize::from(byte - 0x80)],
		_ => char::from(byte),
	}
}

/// M3U: every line that isn't empty or a `#` comment is a track. `#PLAYLIST:` names it.
fn parse_m3u(text: &str) -> (Option<String>, Vec<String>) {
	let mut name = None;
	let mut locations = Vec::new();
	for line in text.lines().map(str::trim) {
		if let Some(n) = line.strip_prefix("#PLAYLIST:") {
			name = Some(n.trim().to_string());
		} else if !line.is_empty() && !line.starts_with('#') {
			locations.push(line.to_string());
		}
	}
	(name, locations)
}

/// Audacious's `.audpl`: a `title=` line names the playlist, then each track is a `uri=` line
/// followed by its details (`title=`, `artist=`, `length=`…), which we don't need: the tags
/// are read from the file itself. The playlist title is percent-encoded (`%20` is a space);
/// the URIs are decoded later like any other `file://` URL.
fn parse_audpl(text: &str) -> (Option<String>, Vec<String>) {
	let mut name = None;
	let mut locations = Vec::new();
	for line in text.lines() {
		let Some((key, value)) = line.split_once('=') else {
			continue;
		};
		match key.trim() {
			"uri" => locations.push(value.trim().to_string()),
			// A `title=` after the first track is that track's title.
			"title" if locations.is_empty() => {
				name = Some(percent_decode(value).trim().to_string())
			}
			_ => {}
		}
	}
	(name, locations)
}

/// INI-style ASX: every `Ref…=` entry in the `[Reference]` section, in file order (as
/// Audacious's `asx` plugin reads them).
fn parse_asx_reference(text: &str) -> Vec<String> {
	let mut in_reference = false;
	let mut locations = Vec::new();
	for line in text.lines().map(str::trim) {
		if line.starts_with('[') {
			in_reference = line.eq_ignore_ascii_case("[reference]");
			continue;
		}
		let Some((key, value)) = line.split_once('=') else {
			continue;
		};
		if in_reference && key.trim().to_ascii_lowercase().starts_with("ref") {
			locations.push(value.trim().to_string());
		}
	}
	locations
}

/// PLS: `FileN=` entries, in order of N (files don't always list them in order).
fn parse_pls(text: &str) -> Vec<String> {
	let mut entries: Vec<(u32, String)> = Vec::new();
	for line in text.lines() {
		let Some((key, value)) = line.split_once('=') else {
			continue;
		};
		let key = key.trim().to_ascii_lowercase();
		if let Some(number) = key.strip_prefix("file").and_then(|n| n.parse().ok()) {
			entries.push((number, value.trim().to_string()));
		}
	}
	entries.sort_by_key(|(number, _)| *number);
	entries.into_iter().map(|(_, value)| value).collect()
}

/// Where a playlist entry points.
#[derive(Debug, PartialEq)]
enum Location {
	File(PathBuf),
	/// An internet stream (or any other URL that isn't `file://`).
	Stream,
}

/// Turn one playlist entry into a file path (or recognise it as a stream). `None` if empty.
fn resolve_location(raw: &str, base_dir: &Path) -> Option<Location> {
	let raw = raw.trim();
	if raw.is_empty() {
		return None;
	}
	let text = if raw.len() >= 7 && raw[..7].eq_ignore_ascii_case("file://") {
		let rest = &raw[7..];
		let rest = rest.strip_prefix("localhost").unwrap_or(rest);
		let decoded = percent_decode(rest);
		// `file:///C:/Music/a.flac` → `C:/Music/a.flac`
		match decoded.strip_prefix('/') {
			Some(windows) if has_drive_letter(windows) => windows.to_string(),
			_ => local_path_in_url(&decoded, cfg!(target_os = "windows")),
		}
	} else if raw.contains("://") {
		return Some(Location::Stream);
	} else {
		raw.to_string()
	};
	let text = windows_separators_to_slashes(&text);
	let path = PathBuf::from(&text);
	// A Windows drive path can't be joined to our folder; keep it so it can be found in the
	// library by its ending.
	if path.is_absolute() || has_drive_letter(&text) {
		Some(Location::File(path))
	} else {
		Some(Location::File(base_dir.join(path)))
	}
}

/// The path in a `file://` URL, given what follows `file://` with its `%XX` already decoded. On
/// Windows, `/C:/Music/a.flac` is `C:/Music/a.flac`, and `nas/music/a.flac` is on the network
/// share `//nas/music`. On other systems it is the path as it stands.
pub(crate) fn local_path_in_url(rest: &str, windows: bool) -> String {
	if !windows {
		return rest.to_string();
	}
	match rest.strip_prefix('/') {
		Some(path) if has_drive_letter(path) => path.to_string(),
		Some(_) => rest.to_string(),
		None => format!("//{rest}"),
	}
}

/// Whether `text` starts like `C:/` or `C:\`.
fn has_drive_letter(text: &str) -> bool {
	let bytes = text.as_bytes();
	bytes.len() >= 3
		&& bytes[0].is_ascii_alphabetic()
		&& bytes[1] == b':'
		&& matches!(bytes[2], b'/' | b'\\')
}

/// Use `/` in paths written on Windows. A path that already has a `/` keeps its `\`, since
/// on Linux and macOS a `\` can be part of a file name.
fn windows_separators_to_slashes(text: &str) -> String {
	if text.contains('\\') && (!text.contains('/') || has_drive_letter(text)) {
		text.replace('\\', "/")
	} else {
		text.to_string()
	}
}

fn percent_decode(s: &str) -> String {
	let bytes = s.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'%'
			&& let Some(b) = s
				.get(i + 1..i + 3)
				.and_then(|h| u8::from_str_radix(h, 16).ok())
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

// --- A small, forgiving reader for the XML formats (XSPF, ASX, WPL) ---
//
// These files are simple, and ASX isn't even always valid XML (tag names in any case, missing
// closing tags), so rather than a full XML parser we look for the few tags we need.

/// The text of the first `<title>` that comes before `stop` (a lower-case tag start such as
/// `"<tracklist"`), i.e. the playlist's own title rather than a track's.
fn title_before(text: &str, stop: &str) -> Option<String> {
	let end = text.to_ascii_lowercase().find(stop).unwrap_or(text.len());
	element_texts(&text[..end], "title").into_iter().next()
}

/// Byte ranges of every `<tag …>` opening tag in `text` (tag name in any case): from the `<`
/// to just past the `>`.
fn opening_tags(text: &str, tag: &str) -> Vec<(usize, usize)> {
	// ASCII lower-casing keeps every byte where it was, so positions match `text`.
	let lower = text.to_ascii_lowercase();
	let needle = format!("<{tag}");
	let mut found = Vec::new();
	let mut from = 0;
	while let Some(offset) = lower[from..].find(&needle) {
		let start = from + offset;
		let after_name = start + needle.len();
		from = after_name;
		// `<ref` must not match `<refresh`.
		let boundary = lower[after_name..].chars().next();
		if !matches!(boundary, Some(c) if c == '>' || c == '/' || c.is_whitespace()) {
			continue;
		}
		let Some(close) = lower[after_name..].find('>') else {
			break;
		};
		found.push((start, after_name + close + 1));
	}
	found
}

/// The decoded, trimmed text inside every `<tag>…</tag>`. Empty ones are left out.
fn element_texts(text: &str, tag: &str) -> Vec<String> {
	let lower = text.to_ascii_lowercase();
	let closing = format!("</{tag}");
	let mut texts = Vec::new();
	for (start, end) in opening_tags(text, tag) {
		if text[start..end].ends_with("/>") {
			continue;
		}
		let Some(length) = lower[end..].find(&closing) else {
			continue;
		};
		let inner = text[end..end + length].trim();
		let inner = inner
			.strip_prefix("<![CDATA[")
			.and_then(|s| s.strip_suffix("]]>"))
			.map(str::to_string)
			.unwrap_or_else(|| decode_entities(inner));
		let inner = inner.trim();
		if !inner.is_empty() {
			texts.push(inner.to_string());
		}
	}
	texts
}

/// The decoded value of `attribute` on every `<tag …>`, e.g. the `href` of each `<ref>`.
fn attribute_values(text: &str, tag: &str, attribute: &str) -> Vec<String> {
	opening_tags(text, tag)
		.into_iter()
		.filter_map(|(start, end)| attribute_value(&text[start..end], attribute))
		.collect()
}

/// The value of `attribute` (any case, `'` or `"` quotes) inside one opening tag.
fn attribute_value(open_tag: &str, attribute: &str) -> Option<String> {
	let lower = open_tag.to_ascii_lowercase();
	let mut from = 0;
	while let Some(offset) = lower[from..].find(attribute) {
		let start = from + offset;
		from = start + attribute.len();
		let preceded_by_space = lower[..start].ends_with(|c: char| c.is_whitespace());
		let rest = lower[from..].trim_start();
		let Some(after_equals) = rest.strip_prefix('=') else {
			continue;
		};
		if !preceded_by_space {
			continue;
		}
		let value_start = open_tag.len() - after_equals.trim_start().len();
		let quote = open_tag[value_start..].chars().next()?;
		if quote != '"' && quote != '\'' {
			continue;
		}
		let value = &open_tag[value_start + 1..];
		let value = &value[..value.find(quote)?];
		return Some(decode_entities(value.trim()));
	}
	None
}

/// Replace XML character references: `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`, `&#38;` and
/// `&#x26;`. Anything else is left as written.
fn decode_entities(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	let mut rest = text;
	while let Some(amp) = rest.find('&') {
		out.push_str(&rest[..amp]);
		rest = &rest[amp..];
		let decoded = rest.find(';').and_then(|semi| {
			let entity = &rest[1..semi];
			let c = match entity {
				"amp" => Some('&'),
				"lt" => Some('<'),
				"gt" => Some('>'),
				"quot" => Some('"'),
				"apos" => Some('\''),
				_ => entity
					.strip_prefix("#x")
					.or_else(|| entity.strip_prefix("#X"))
					.map(|hex| u32::from_str_radix(hex, 16))
					.or_else(|| entity.strip_prefix('#').map(str::parse::<u32>))
					.and_then(|n| n.ok())
					.and_then(char::from_u32),
			};
			c.map(|c| (c, semi + 1))
		});
		match decoded {
			Some((c, length)) => {
				out.push(c);
				rest = &rest[length..];
			}
			None => {
				out.push('&');
				rest = &rest[1..];
			}
		}
	}
	out.push_str(rest);
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The imported tracks as text. On Windows `\` is shown as `/`: both separate folders there,
	/// and joining a path to a folder adds a `\`.
	fn paths(imported: &ImportedPlaylist) -> Vec<String> {
		imported
			.playlist
			.tracks
			.iter()
			.map(|p| {
				let text = p.to_str().unwrap();
				if cfg!(target_os = "windows") {
					text.replace('\\', "/")
				} else {
					text.to_string()
				}
			})
			.collect()
	}

	#[test]
	fn m3u_with_comments_relative_paths_urls_and_a_name() {
		let text = "#EXTM3U\n#PLAYLIST:Road Trip\n#EXTINF:200,A - B\nsub/a.flac\n\n\
			file:///music/My%20Song.mp3\nhttp://radio/stream\n/abs/b.opus\n";
		let imported = parse_playlist(text, PlaylistFormat::M3u, Path::new("/lists"), "x");
		assert_eq!(imported.playlist.name, "Road Trip");
		assert_eq!(
			paths(&imported),
			["/lists/sub/a.flac", "/music/My Song.mp3", "/abs/b.opus"]
		);
		assert_eq!(imported.streams_skipped, 1);
	}

	#[test]
	fn windows_paths_get_forward_slashes() {
		let text = "C:\\Music\\Pixies\\01 Debaser.mp3\nAlbum\\02 Tame.mp3\n\
			file:///D:/Music/03%20Wave.mp3\n/odd\\name.mp3\n";
		let imported = parse_playlist(text, PlaylistFormat::M3u, Path::new("/lists"), "x");
		// Only on Linux and macOS can a `\` be part of a file name.
		let odd = if cfg!(target_os = "windows") {
			"/odd/name.mp3"
		} else {
			"/odd\\name.mp3"
		};
		assert_eq!(
			paths(&imported),
			[
				"C:/Music/Pixies/01 Debaser.mp3",
				"/lists/Album/02 Tame.mp3",
				"D:/Music/03 Wave.mp3",
				odd,
			]
		);
	}

	/// The layout Audacious writes (`~/.config/audacious/playlists/*.audpl`).
	#[test]
	fn audpl_playlist_title_and_track_uris() {
		let text = "title=Road%20Trip%20%E2%80%90%2090s\n\
			uri=file:///m/Alanis%20Morissette/01%20Eight%20Easy%20Steps.flac\n\
			title=Eight%20Easy%20Steps\nartist=Alanis%20Morissette\nlength=172000\n\
			uri=https://radio.example/stream\ntitle=Radio\n\
			uri=file:///m/b%3Dc.opus\ncodec=Opus\n";
		let imported = parse_playlist(text, PlaylistFormat::Audpl, Path::new("/p"), "1000");
		assert_eq!(imported.playlist.name, "Road Trip ‐ 90s");
		assert_eq!(
			paths(&imported),
			[
				"/m/Alanis Morissette/01 Eight Easy Steps.flac",
				"/m/b=c.opus"
			]
		);
		assert_eq!(imported.streams_skipped, 1);
	}

	#[test]
	fn an_audpl_without_a_title_is_named_after_its_file() {
		let text = "uri=file:///m/a.flac\ntitle=Track%20A\n";
		let imported = parse_playlist(text, PlaylistFormat::Audpl, Path::new("/p"), "1003");
		assert_eq!(imported.playlist.name, "1003");
		assert_eq!(paths(&imported), ["/m/a.flac"]);
	}

	#[test]
	fn pls_entries_are_sorted_by_number() {
		let text = "[playlist]\nNumberOfEntries=3\nFile2=b.mp3\nTitle2=B\nfile1=a.mp3\n\
			File3=http://radio:8000/\nVersion=2\n";
		let imported = parse_playlist(text, PlaylistFormat::Pls, Path::new("/p"), "Radio");
		assert_eq!(imported.playlist.name, "Radio");
		assert_eq!(paths(&imported), ["/p/a.mp3", "/p/b.mp3"]);
		assert_eq!(imported.streams_skipped, 1);
	}

	#[test]
	fn xspf_uses_the_playlist_title_not_track_titles() {
		let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<playlist version="1" xmlns="http://xspf.org/ns/0/">
  <title>Rock &amp; Roll</title>
  <trackList>
    <track><title>Song</title><location>file:///m/a%20b.flac</location></track>
    <track><location><![CDATA[file:///m/c&d.flac]]></location></track>
    <track><location>rel/e.ogg</location></track>
  </trackList>
</playlist>"#;
		let imported = parse_playlist(text, PlaylistFormat::Xspf, Path::new("/p"), "x");
		assert_eq!(imported.playlist.name, "Rock & Roll");
		assert_eq!(
			paths(&imported),
			["/m/a b.flac", "/m/c&d.flac", "/p/rel/e.ogg"]
		);
	}

	#[test]
	fn asx_tags_and_attributes_in_any_case() {
		let text = r#"<ASX version="3.0"><TITLE>Old Mix</TITLE>
<Entry><Title>t</Title><REF HREF="C:\Music\a.wma"/></Entry>
<entry><ref href='mms://stream'/></entry>
<entry><refresh href="nope"/><ref  href = "b.mp3" /></entry></ASX>"#;
		let imported = parse_playlist(text, PlaylistFormat::Asx, Path::new("/p"), "x");
		assert_eq!(imported.playlist.name, "Old Mix");
		assert_eq!(paths(&imported), ["C:/Music/a.wma", "/p/b.mp3"]);
		assert_eq!(imported.streams_skipped, 1);
	}

	#[test]
	fn ini_style_asx_reference_entries() {
		let text = "[Reference]\r\nRef1=http://radio.example/live\r\nref2=Music\\a.wma\r\n\
			Ref3=/m/b.mp3\r\n[Other]\r\nRef4=/not/this.mp3\r\n";
		assert_eq!(
			detect_format(Path::new("old.asx"), text),
			PlaylistFormat::AsxReference
		);
		let imported = parse_playlist(text, PlaylistFormat::AsxReference, Path::new("/p"), "Old");
		assert_eq!(imported.playlist.name, "Old");
		assert_eq!(paths(&imported), ["/p/Music/a.wma", "/m/b.mp3"]);
		assert_eq!(imported.streams_skipped, 1);
	}

	#[test]
	fn wpl_media_sources() {
		let text = r#"<?wpl version="1.0"?><smil><head><title>Chill</title></head>
<body><seq><media src="..\Music\a.mp3"/><media src="Music\b&amp;c.mp3" tid="{x}"/></seq></body></smil>"#;
		let imported = parse_playlist(text, PlaylistFormat::Wpl, Path::new("/p/lists"), "x");
		assert_eq!(imported.playlist.name, "Chill");
		assert_eq!(
			paths(&imported),
			["/p/lists/../Music/a.mp3", "/p/lists/Music/b&c.mp3"]
		);
	}

	#[test]
	fn format_comes_from_the_contents_before_the_extension() {
		let pls = "[playlist]\nFile1=a.mp3\n";
		assert_eq!(detect_format(Path::new("x.m3u"), pls), PlaylistFormat::Pls);
		let xspf = "<?xml?><playlist xmlns=\"http://xspf.org/ns/0/\">";
		assert_eq!(
			detect_format(Path::new("x.xml"), xspf),
			PlaylistFormat::Xspf
		);
		assert_eq!(
			detect_format(Path::new("x.wvx"), "garbage"),
			PlaylistFormat::Asx
		);
		assert_eq!(
			detect_format(Path::new("1000.audpl"), ""),
			PlaylistFormat::Audpl
		);
		let audpl = "title=Mix\nuri=file:///m/a.flac\n";
		assert_eq!(
			detect_format(Path::new("x.txt"), audpl),
			PlaylistFormat::Audpl
		);
		assert_eq!(
			detect_format(Path::new("x.M3U8"), "a.mp3"),
			PlaylistFormat::M3u
		);
		assert_eq!(detect_format(Path::new("x"), "a.mp3"), PlaylistFormat::M3u);
	}

	#[test]
	fn decodes_bom_utf16_and_windows_1252() {
		assert_eq!(decode_text(b"\xEF\xBB\xBFcaf\xC3\xA9"), "café");
		assert_eq!(decode_text(b"\xFF\xFEc\0a\0f\0\xE9\0"), "café");
		assert_eq!(decode_text(b"\xFE\xFF\0c\0a\0f\0\xE9"), "café");
		// Not valid UTF-8: Windows-1252, where 0x92 is a curly apostrophe.
		assert_eq!(decode_text(b"Caf\xE9 Rock\x92n"), "Café Rock’n");
	}

	#[test]
	fn missing_tracks_are_found_in_the_library_by_their_path_ending() {
		let library = [
			Path::new("/home/me/Music/Pixies/Doolittle/01 Debaser.flac"),
			Path::new("/home/me/Music/Pixies/Surfer Rosa/01 Bone Machine.flac"),
			// Two albums with the same folder/file ending: ambiguous, so neither is picked.
			Path::new("/home/me/Music/A/Greatest Hits/01 Intro.flac"),
			Path::new("/home/me/Music/B/Greatest Hits/01 Intro.flac"),
			Path::new("/home/me/Music/Solo/02 Song.flac"),
			Path::new("/home/me/Music/here.flac"),
		];
		let text = "C:\\Music\\pixies\\DOOLITTLE\\01 Debaser.flac\n\
			D:\\Greatest Hits\\01 Intro.flac\n\
			/old/02 Song.flac\n\
			/old/Gone/missing.flac\n\
			/home/me/Music/here.flac\n";
		let mut imported = parse_playlist(text, PlaylistFormat::M3u, Path::new("/"), "x");
		let exists = |p: &Path| library.contains(&p);
		relink_missing(&mut imported, library, exists);
		assert_eq!(
			paths(&imported),
			[
				"/home/me/Music/Pixies/Doolittle/01 Debaser.flac",
				"D:/Greatest Hits/01 Intro.flac",
				// Only the file name matches: not enough to be sure.
				"/old/02 Song.flac",
				"/old/Gone/missing.flac",
				"/home/me/Music/here.flac",
			]
		);
		assert_eq!(imported.relinked, 1);
		assert_eq!(imported.missing, 3);
	}

	#[test]
	fn a_longer_matching_ending_beats_a_shorter_one() {
		let library = [
			Path::new("/m/Other/Live/01 Intro.flac"),
			Path::new("/m/Band/Live/01 Intro.flac"),
		];
		let mut imported = parse_playlist(
			"/x/Band/Live/01 Intro.flac\n",
			PlaylistFormat::M3u,
			Path::new("/"),
			"x",
		);
		relink_missing(&mut imported, library, |_| false);
		assert_eq!(paths(&imported), ["/m/Band/Live/01 Intro.flac"]);
	}

	#[test]
	fn audacious_playlists_come_in_tab_order() {
		let dir = tempfile::tempdir().unwrap();
		for name in [
			"999.audpl",
			"1000.audpl",
			"1001.audpl",
			"1002.audpl",
			"notes.txt",
		] {
			std::fs::write(dir.path().join(name), "").unwrap();
		}
		// 1003 is listed but its file is gone; 999 and 1002 aren't listed.
		std::fs::write(dir.path().join("order"), "1001 1003 1000\n").unwrap();
		let files = audacious_playlist_files(dir.path()).unwrap();
		let names: Vec<_> = files
			.iter()
			.map(|f| f.file_name().unwrap().to_str().unwrap())
			.collect();
		assert_eq!(
			names,
			["1001.audpl", "1000.audpl", "999.audpl", "1002.audpl"]
		);
	}

	#[test]
	fn windows_file_urls_become_paths() {
		let path = |rest: &str| local_path_in_url(rest, true);
		assert_eq!(path("/C:/Music/a b.flac"), "C:/Music/a b.flac");
		assert_eq!(path("nas/music/a.flac"), "//nas/music/a.flac");
		assert_eq!(local_path_in_url("/m/a.flac", false), "/m/a.flac");
	}

	/// Start of a full path: Windows only takes one with a drive letter for a full path.
	const ROOT: &str = if cfg!(target_os = "windows") {
		"C:/"
	} else {
		"/"
	};

	#[test]
	fn library_folder_comes_from_the_search_tool_section() {
		let config = format!(
			"[audacious]\npath=/not/this\n\n[search-tool]\nmonitor=FALSE\n\
			path={ROOT}home/me/Music/Artists_SMB\n\n[skins]\npath=/nor/this\n"
		);
		assert_eq!(
			library_folder_from_config(&config),
			Some(PathBuf::from(format!("{ROOT}home/me/Music/Artists_SMB")))
		);
		// Audacious also accepts a URI here.
		let folder = format!("{ROOT}home/me/My%20Music");
		let uri = format!(
			"[search-tool]\npath=file:///{}\n",
			folder.trim_start_matches('/')
		);
		assert_eq!(
			library_folder_from_config(&uri),
			Some(PathBuf::from(format!("{ROOT}home/me/My Music")))
		);
	}

	#[test]
	fn no_local_library_folder_without_a_search_tool_path() {
		assert_eq!(library_folder_from_config("[audacious]\npath=/x\n"), None);
		assert_eq!(library_folder_from_config("[search-tool]\npath=\n"), None);
		let remote = "[search-tool]\npath=sftp://server/music\n";
		assert_eq!(library_folder_from_config(remote), None);
		let relative = "[search-tool]\npath=Music\n";
		assert_eq!(library_folder_from_config(relative), None);
	}

	#[test]
	fn reads_the_library_folder_from_the_config_next_to_the_playlists() {
		let dir = tempfile::tempdir().unwrap();
		let playlists = dir.path().join("playlists");
		assert_eq!(audacious_library_folder(&playlists), None, "no config file");
		let config = format!("[search-tool]\npath={ROOT}m\n");
		std::fs::write(dir.path().join("config"), config).unwrap();
		assert_eq!(
			audacious_library_folder(&playlists),
			Some(PathBuf::from(format!("{ROOT}m")))
		);
	}

	#[test]
	fn no_audacious_folder_means_no_playlists() {
		let dir = tempfile::tempdir().unwrap();
		let files = audacious_playlist_files(&dir.path().join("audacious/playlists")).unwrap();
		assert!(files.is_empty());
	}

	#[test]
	fn recognises_playlist_extensions() {
		assert!(is_playlist_file(Path::new("/a/mix.M3U8")));
		assert!(is_playlist_file(Path::new("radio.pls")));
		assert!(is_playlist_file(Path::new("1000.audpl")));
		assert!(!is_playlist_file(Path::new("song.flac")));
		assert!(!is_playlist_file(Path::new("noext")));
	}

	#[test]
	fn reads_a_file_and_names_it_after_the_file() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("Summer Mix.m3u");
		std::fs::write(&path, "song.mp3\n").unwrap();
		let imported = read_playlist_file(&path).unwrap();
		assert_eq!(imported.playlist.name, "Summer Mix");
		assert_eq!(imported.playlist.tracks, [dir.path().join("song.mp3")]);
		assert!(read_playlist_file(&dir.path().join("nope.m3u")).is_err());
	}
}
