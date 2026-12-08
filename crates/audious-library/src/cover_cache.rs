//! A copy of each track's cover art on this computer's own disk, in `~/.cache/audious/covers/`.
//!
//! Reading a cover means reading the music file's tags (or the album folder's image). On a
//! network share that competes with everything else the app reads when a track starts. With a
//! copy here, a track whose cover was seen before gets it from the local disk instead.
//!
//! # Layout
//!
//! - `images/<content hash>.<ext>`: one file per distinct picture. Tracks of an album usually
//!   share a cover, so it is stored once, not once per track.
//! - `tracks/<track key>`: a tiny text file holding the name of the track's picture in
//!   `images/`. The key is made from the track's path, size and modification time, and its
//!   folder's modification time. Re-tagging a file, or adding or replacing a cover image in its
//!   folder, changes the key, so the cover is read again. (Editing a folder's cover image in
//!   place, without replacing the file, doesn't change the folder's time; that one is missed.)
//!
//! # Size limit
//!
//! After a new picture is stored, the least recently used pictures are deleted until the
//! pictures fit within the limit. Every lookup refreshes its picture's modification time, so
//! "least recently used" is simply "oldest modification time". The small `tracks/` files are
//! not counted.
//!
//! The hashes come from Rust's `DefaultHasher`, which may change between Rust releases. If it
//! does, old entries are simply never found again and get deleted as the cache fills up.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::error::{Result, io_err};
use crate::paths::{self, write_atomic};
use crate::tags::{self, CoverArt};

/// The size limit a new settings file starts with, in megabytes.
pub const DEFAULT_LIMIT_MB: u32 = 500;

/// Bytes in one megabyte (as the settings count them).
const BYTES_PER_MB: u64 = 1024 * 1024;

/// The cover art cache: where it lives and how big it may grow.
#[derive(Debug, Clone)]
pub struct CoverCache {
	dir: PathBuf,
	limit_bytes: u64,
}

/// One picture in `images/`, as seen when trimming the cache.
struct CachedImage {
	path: PathBuf,
	bytes: u64,
	last_used: SystemTime,
}

impl CoverCache {
	/// The cache in `~/.cache/audious/covers/`, kept within `limit_mb` megabytes.
	pub fn new(limit_mb: u32) -> Self {
		Self::in_dir(
			paths::cache_dir().join("covers"),
			u64::from(limit_mb) * BYTES_PER_MB,
		)
	}

	/// A cache in `dir`, kept within `limit_bytes`. Tests use this to work in a temporary folder.
	pub fn in_dir(dir: PathBuf, limit_bytes: u64) -> Self {
		Self { dir, limit_bytes }
	}

	/// The cover of `track`: from the cache if it is there, otherwise read from the track (or
	/// its folder) and stored in the cache for next time. `None` if the track has no cover.
	pub fn cover_art(&self, track: &Path) -> Option<CoverArt> {
		if let Some(art) = self.lookup(track).and_then(|file| read_image(&file)) {
			return Some(art);
		}
		let art = tags::cover_art(track)?;
		self.store(track, &art);
		Some(art)
	}

	/// A file on the local disk holding the cover of `track`, for things that need a path
	/// rather than the picture itself (the desktop's media controls). Stores the cover first if
	/// it isn't cached yet. `None` if the track has no cover or it couldn't be stored.
	pub fn cover_file(&self, track: &Path) -> Option<PathBuf> {
		if let Some(file) = self.lookup(track) {
			return Some(file);
		}
		let art = tags::cover_art(track)?;
		self.store(track, &art)
	}

	/// Delete the least recently used pictures until the cache fits within its limit. Call it
	/// after lowering the limit; storing a cover calls it by itself.
	pub fn trim(&self) -> Result<()> {
		self.trim_keeping(None)
	}

	fn images_dir(&self) -> PathBuf {
		self.dir.join("images")
	}

	fn tracks_dir(&self) -> PathBuf {
		self.dir.join("tracks")
	}

	/// The cached picture for `track`, if there is one. Marks it as just used.
	fn lookup(&self, track: &Path) -> Option<PathBuf> {
		let key = track_key(track)?;
		let name = fs::read_to_string(self.tracks_dir().join(key)).ok()?;
		let image = self.images_dir().join(safe_file_name(name.trim())?);
		if !image.is_file() {
			return None; // the picture was deleted to make room
		}
		mark_used(&image);
		Some(image)
	}

	/// Store `art` as the cover of `track`. Returns the picture's file, or `None` (after logging
	/// a warning) if it couldn't be written, for example because the disk is full.
	fn store(&self, track: &Path, art: &CoverArt) -> Option<PathBuf> {
		match self.try_store(track, art) {
			Ok(image) => Some(image),
			Err(e) => {
				log::warn!("caching the cover of {}: {e}", track.display());
				None
			}
		}
	}

	fn try_store(&self, track: &Path, art: &CoverArt) -> Result<PathBuf> {
		let name = image_name(art);
		let image = self.images_dir().join(&name);
		if image.is_file() {
			mark_used(&image); // another track of the album stored it already
		} else {
			write_atomic(&image, &art.data)?;
		}
		if let Some(key) = track_key(track) {
			write_atomic(&self.tracks_dir().join(key), name.as_bytes())?;
		}
		self.trim_keeping(Some(&image))?;
		Ok(image)
	}

	/// Like [`CoverCache::trim`], but never deletes `keep` (the picture just stored).
	fn trim_keeping(&self, keep: Option<&Path>) -> Result<()> {
		let mut images = list_images(&self.images_dir())?;
		let mut total: u64 = images.iter().map(|image| image.bytes).sum();
		if total <= self.limit_bytes {
			return Ok(());
		}
		images.sort_by_key(|image| image.last_used);
		for image in images {
			if total <= self.limit_bytes {
				break;
			}
			if Some(image.path.as_path()) == keep {
				continue;
			}
			match fs::remove_file(&image.path) {
				Ok(()) => total -= image.bytes,
				Err(e) => log::warn!(
					"removing {} from the cover cache: {e}",
					image.path.display()
				),
			}
		}
		self.remove_dangling_track_files()
	}

	/// Delete the `tracks/` files whose picture is gone.
	fn remove_dangling_track_files(&self) -> Result<()> {
		let dir = self.tracks_dir();
		let entries = match fs::read_dir(&dir) {
			Ok(entries) => entries,
			Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
			Err(e) => return Err(io_err(&dir)(e)),
		};
		for entry in entries.flatten() {
			let path = entry.path();
			let image = fs::read_to_string(&path)
				.ok()
				.and_then(|name| safe_file_name(name.trim()).map(|n| self.images_dir().join(n)));
			if !image.is_some_and(|image| image.is_file()) {
				// Already gone or not ours to worry about: either way nothing to do.
				let _ = fs::remove_file(&path);
			}
		}
		Ok(())
	}
}

/// The name of `track`'s file in `tracks/`. Changes whenever the track or its folder changes
/// (see the module docs). `None` if the track can't be looked at, e.g. the share is offline.
fn track_key(track: &Path) -> Option<String> {
	let file = fs::metadata(track).ok()?;
	let folder = fs::metadata(track.parent()?).ok()?;
	let mut hasher = DefaultHasher::new();
	track.hash(&mut hasher);
	file.len().hash(&mut hasher);
	file.modified().ok().hash(&mut hasher);
	folder.modified().ok().hash(&mut hasher);
	Some(format!("{:016x}", hasher.finish()))
}

/// The picture's file name in `images/`: a hash of its bytes plus an extension for its type.
/// The same picture always gets the same name, which is what lets tracks share it.
fn image_name(art: &CoverArt) -> String {
	let mut hasher = DefaultHasher::new();
	art.data.hash(&mut hasher);
	format!(
		"{:016x}.{}",
		hasher.finish(),
		extension_for(art.mime.as_deref())
	)
}

fn extension_for(mime: Option<&str>) -> &'static str {
	match mime {
		Some("image/png") => "png",
		Some("image/webp") => "webp",
		Some("image/gif") => "gif",
		Some("image/bmp") => "bmp",
		_ => "jpg",
	}
}

fn mime_for(extension: &str) -> &'static str {
	match extension {
		"png" => "image/png",
		"webp" => "image/webp",
		"gif" => "image/gif",
		"bmp" => "image/bmp",
		_ => "image/jpeg",
	}
}

/// Read a cached picture back.
fn read_image(file: &Path) -> Option<CoverArt> {
	let extension = file.extension()?.to_str()?;
	Some(CoverArt {
		data: fs::read(file).ok()?,
		mime: Some(mime_for(extension).to_string()),
	})
}

/// `name` if it is a plain file name, so a damaged `tracks/` file can't point outside the cache.
fn safe_file_name(name: &str) -> Option<&str> {
	let is_plain = !name.is_empty() && Path::new(name).file_name() == Some(name.as_ref());
	is_plain.then_some(name)
}

/// Set a picture's modification time to now, so trimming sees it as recently used. A failure
/// only means it may be deleted a little sooner, so it is ignored.
fn mark_used(image: &Path) {
	if let Ok(file) = fs::File::options().append(true).open(image) {
		let _ = file.set_modified(SystemTime::now());
	}
}

/// Every file in `dir` with its size and modification time. An empty list if `dir` doesn't exist
/// yet (nothing has been cached).
fn list_images(dir: &Path) -> Result<Vec<CachedImage>> {
	let entries = match fs::read_dir(dir) {
		Ok(entries) => entries,
		Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
		Err(e) => return Err(io_err(dir)(e)),
	};
	let mut images = Vec::new();
	for entry in entries.flatten() {
		let Ok(metadata) = entry.metadata() else {
			continue;
		};
		if metadata.is_file() {
			images.push(CachedImage {
				path: entry.path(),
				bytes: metadata.len(),
				last_used: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
			});
		}
	}
	Ok(images)
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::time::Duration;

	/// An album folder with tracks that aren't real audio, so their folder's `cover.jpg` is
	/// used as the cover, and an empty cache next to it.
	struct Fixture {
		_temp: tempfile::TempDir,
		album: PathBuf,
		cache_dir: PathBuf,
	}

	impl Fixture {
		fn new() -> Self {
			let temp = tempfile::tempdir().expect("temp dir");
			let album = temp.path().join("album");
			fs::create_dir(&album).expect("album folder");
			let cache_dir = temp.path().join("cache");
			Self {
				_temp: temp,
				album,
				cache_dir,
			}
		}

		/// A fake track in a folder of its own with `cover` as the folder's cover image.
		fn album_with_cover(&self, name: &str, cover: &[u8]) -> PathBuf {
			let folder = self.album.join(name);
			fs::create_dir(&folder).expect("folder");
			fs::write(folder.join("cover.jpg"), cover).expect("cover");
			let track = folder.join("01.flac");
			fs::write(&track, b"not audio").expect("track");
			track
		}

		fn cache(&self, limit_bytes: u64) -> CoverCache {
			CoverCache::in_dir(self.cache_dir.clone(), limit_bytes)
		}

		fn image_count(&self) -> usize {
			fs::read_dir(self.cache_dir.join("images"))
				.map(|entries| entries.count())
				.unwrap_or(0)
		}
	}

	/// Change `path`'s modification time to `secs` seconds after 1970.
	fn set_time(path: &Path, secs: u64) {
		let file = fs::File::options().append(true).open(path).expect("open");
		file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
			.expect("set time");
	}

	#[test]
	fn a_cached_cover_is_read_from_the_cache() {
		let fx = Fixture::new();
		let track = fx.album_with_cover("a", b"first cover");
		let cache = fx.cache(BYTES_PER_MB);
		assert_eq!(cache.cover_art(&track).expect("cover").data, b"first cover");

		// Overwriting the image in place leaves the folder's time alone, so the cache can't
		// tell, which proves the second answer came from the cache and not the folder.
		fs::write(track.with_file_name("cover.jpg"), b"second cover").expect("rewrite");
		assert_eq!(cache.cover_art(&track).expect("cover").data, b"first cover");
		let file = cache.cover_file(&track).expect("cached file");
		assert!(file.starts_with(&fx.cache_dir), "a local file: {file:?}");
	}

	#[test]
	fn a_changed_track_is_read_again() {
		let fx = Fixture::new();
		let track = fx.album_with_cover("a", b"first cover");
		let cache = fx.cache(BYTES_PER_MB);
		cache.cover_art(&track).expect("cover");

		fs::write(track.with_file_name("cover.jpg"), b"second cover").expect("rewrite");
		set_time(&track, 1_000_000); // as if the track were re-tagged
		assert_eq!(
			cache.cover_art(&track).expect("cover").data,
			b"second cover"
		);
	}

	#[test]
	fn tracks_sharing_a_cover_store_it_once() {
		let fx = Fixture::new();
		let first = fx.album_with_cover("a", b"album cover");
		let second = first.with_file_name("02.flac");
		fs::write(&second, b"not audio").expect("track");
		let cache = fx.cache(BYTES_PER_MB);
		cache.cover_art(&first).expect("cover");
		cache.cover_art(&second).expect("cover");
		assert_eq!(fx.image_count(), 1);
	}

	#[test]
	fn the_least_recently_used_covers_are_removed_to_fit_the_limit() {
		let fx = Fixture::new();
		// Each cover is 10 bytes; room for two of them.
		let cache = fx.cache(25);
		let a = fx.album_with_cover("a", b"cover AAAA");
		let b = fx.album_with_cover("b", b"cover BBBB");
		let c = fx.album_with_cover("c", b"cover CCCC");

		let a_file = cache.cover_file(&a).expect("a");
		let b_file = cache.cover_file(&b).expect("b");
		// Make the order certain: b is the oldest, then a.
		set_time(&b_file, 100);
		set_time(&a_file, 200);

		let c_file = cache.cover_file(&c).expect("c");
		assert_eq!(fx.image_count(), 2);
		assert!(!b_file.exists(), "the least recently used cover is removed");
		assert!(a_file.exists() && c_file.exists());

		// b's track file pointed at the removed picture, so it was cleaned up too.
		let track_files = fs::read_dir(fx.cache_dir.join("tracks"))
			.expect("tracks")
			.count();
		assert_eq!(track_files, 2);
	}

	#[test]
	fn lowering_the_limit_and_trimming_shrinks_the_cache() {
		let fx = Fixture::new();
		let a = fx.album_with_cover("a", b"cover AAAA");
		let b = fx.album_with_cover("b", b"cover BBBB");
		let roomy = fx.cache(BYTES_PER_MB);
		set_time(&roomy.cover_file(&a).expect("a"), 100);
		roomy.cover_file(&b).expect("b");
		assert_eq!(fx.image_count(), 2);

		fx.cache(15).trim().expect("trim");
		assert_eq!(fx.image_count(), 1);
		assert!(
			roomy.cover_file(&b).is_some_and(|f| f.exists()),
			"the newer one stays"
		);
	}

	#[test]
	fn a_removed_picture_is_read_again() {
		let fx = Fixture::new();
		let track = fx.album_with_cover("a", b"album cover");
		let cache = fx.cache(BYTES_PER_MB);
		let file = cache.cover_file(&track).expect("cached");
		fs::remove_file(&file).expect("remove");
		assert_eq!(cache.cover_art(&track).expect("cover").data, b"album cover");
		assert!(file.exists(), "stored again");
	}

	#[test]
	fn a_track_without_a_cover_has_none() {
		let fx = Fixture::new();
		let folder = fx.album.join("bare");
		fs::create_dir(&folder).expect("folder");
		let track = folder.join("01.flac");
		fs::write(&track, b"not audio").expect("track");
		assert!(fx.cache(BYTES_PER_MB).cover_art(&track).is_none());
		assert_eq!(fx.image_count(), 0);
	}

	#[test]
	fn track_files_cannot_point_outside_the_cache() {
		assert_eq!(safe_file_name("0123.jpg"), Some("0123.jpg"));
		assert_eq!(safe_file_name("../../etc/passwd"), None);
		assert_eq!(safe_file_name("/etc/passwd"), None);
		assert_eq!(safe_file_name(""), None);
	}
}
