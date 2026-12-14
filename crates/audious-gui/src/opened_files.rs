//! Files the system asks Audious to open while it runs.
//!
//! On macOS, double-clicking an audio file in Finder, "Open With → Audious" and dropping files
//! on the Dock icon don't put the files on the command line. macOS sends them to the running
//! app as links instead (`file:///Users/me/Music/My%20Song.flac`, with special characters
//! written as `%` and two hex digits). GPUI hands those links to `Application::on_open_urls`;
//! this module turns them back into paths.

use std::path::PathBuf;

/// The local files among `urls`, in order. Links that aren't `file://` links, or that can't be
/// read, are skipped (and logged).
pub fn paths_from_urls(urls: &[String]) -> Vec<PathBuf> {
	urls.iter()
		.filter_map(|url| {
			let path = file_url_to_path(url);
			if path.is_none() {
				log::warn!("can't open {url}: not a local file link");
			}
			path
		})
		.collect()
}

/// The path in a `file://` link, with `%XX` escapes decoded, or `None` if `url` isn't a local
/// file link (or decodes to text that isn't valid UTF-8).
fn file_url_to_path(url: &str) -> Option<PathBuf> {
	let rest = url.strip_prefix("file://")?;
	// `file:///path` (empty host) and `file://localhost/path` both mean this computer.
	let rest = rest.strip_prefix("localhost").unwrap_or(rest);
	if !rest.starts_with('/') {
		return None;
	}
	let decoded = percent_decode(rest)?;
	Some(PathBuf::from(decoded))
}

/// Replaces each `%XX` (two hex digits) with the byte it stands for. `None` if an escape is
/// broken or the result isn't valid UTF-8.
fn percent_decode(text: &str) -> Option<String> {
	let bytes = text.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'%' {
			let hex = text.get(i + 1..i + 3)?;
			out.push(u8::from_str_radix(hex, 16).ok()?);
			i += 3;
		} else {
			out.push(bytes[i]);
			i += 1;
		}
	}
	String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn path(url: &str) -> Option<PathBuf> {
		file_url_to_path(url)
	}

	#[test]
	fn plain_file_links_become_paths() {
		assert_eq!(
			path("file:///Users/me/Music/song.flac"),
			Some(PathBuf::from("/Users/me/Music/song.flac"))
		);
		assert_eq!(
			path("file://localhost/Users/me/a.mp3"),
			Some(PathBuf::from("/Users/me/a.mp3"))
		);
	}

	#[test]
	fn escapes_are_decoded() {
		assert_eq!(
			path("file:///Users/me/My%20Music/Caf%C3%A9%20%231.flac"),
			Some(PathBuf::from("/Users/me/My Music/Café #1.flac"))
		);
		// A literal percent sign is itself escaped as %25.
		assert_eq!(
			path("file:///tmp/100%25.wav"),
			Some(PathBuf::from("/tmp/100%.wav"))
		);
	}

	#[test]
	fn other_links_and_broken_escapes_are_rejected() {
		assert_eq!(path("https://example.com/song.mp3"), None);
		assert_eq!(path("file://server/share/song.mp3"), None);
		assert_eq!(path("file:///tmp/bad%2"), None);
		assert_eq!(path("file:///tmp/bad%zz.mp3"), None);
		// %FF on its own isn't valid UTF-8.
		assert_eq!(path("file:///tmp/%FF.mp3"), None);
	}

	#[test]
	fn only_local_files_are_kept_in_order() {
		let urls = [
			"file:///a.flac".to_string(),
			"https://example.com/b.mp3".to_string(),
			"file:///c%20d.ogg".to_string(),
		];
		assert_eq!(
			paths_from_urls(&urls),
			vec![PathBuf::from("/a.flac"), PathBuf::from("/c d.ogg")]
		);
	}
}
