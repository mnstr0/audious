//! Copying the playing track into memory in the background.
//!
//! Music on a network share (or a disk that has gone to sleep) can take seconds to answer a
//! read. The engine only buffers about half a second of audio, so such a stall in the middle of
//! a track is heard as silence. To prevent that, a [`Preload`] starts a background thread that
//! copies the whole file into memory, while playback starts straight away from the file.
//! The decoder reads through a [`ProgressiveSource`]: every byte that has already been copied
//! comes from memory, everything else from the file. Once the copy is complete, the disk or
//! network can no longer interrupt the track.
//!
//! The copy starts [`START_DELAY`] after the track does, not at once: copying a large file
//! fills a slow network link, and everything else the app reads from the share right when a
//! track starts (its cover art, for the window and the desktop's media controls) would queue
//! behind it for seconds.
//!
//! # Known risk: gaps early in a track on a network share (NAS, SMB/CIFS, NFS)
//!
//! Because of [`START_DELAY`], the first part of every track plays straight from the share
//! with no protection: about `START_DELAY` plus the time the copy takes. During that stretch a
//! network stall longer than the engine's buffer (about half a second) is heard as a gap,
//! dropout or stutter. Once the copy is complete, the share can no longer cause gaps.
//!
//! After a skip or seek the engine queues a short head start (`PRIME` in `engine.rs`) before the
//! output resumes, so a single slow read at the start of the track no longer causes an underrun
//! (AUD-128). A stall longer than that head start still can.
//!
//! If you are investigating gaps, dropouts or silence on a network share, check whether they
//! happen only in the first few seconds of a track:
//! - Only early in the track: this delay is the likely cause. Shortening `START_DELAY` narrows
//!   the unprotected stretch, but brings back slow cover art (see below).
//! - Later in the track, after the `loaded ... into memory` debug log line: not this delay.
//!   Check whether the file is over [`MAX_PRELOAD_BYTES`] (never copied), or whether the copy
//!   failed (warnings starting `loading ... into memory failed`).
//!
//! Why the delay exists (AUD-91): with the copy starting at once, cover art for a new album
//! took about 2.6 s to appear instead of about 0.2 s. That was measured on a ~28 MB/s SMB share
//! with 60-75 MB 24-bit/96 kHz FLAC files, where small reads queued behind the copy's large
//! ones. A local cover cache would remove the need for the delay entirely.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use symphonia::core::io::MediaSource;

/// Files larger than this are not copied into memory; they are read from the file as before.
pub const MAX_PRELOAD_BYTES: u64 = 1 << 30; // 1 GiB

/// How much the loader thread reads from the file at a time.
const CHUNK_BYTES: usize = 1 << 20; // 1 MiB

/// How long the loader waits before it starts copying, so the small reads the app makes when a
/// track starts (cover art) get the disk or network to themselves. Playback doesn't wait for
/// this: until the copy starts, the decoder reads from the file.
///
/// Trade-off: until the copy has started and caught up, a network stall can be heard as a gap.
/// See "Known risk" in the module docs before changing this value.
pub const START_DELAY: Duration = Duration::from_secs(2);

/// How often the loader checks, while waiting to start, whether the track was skipped.
const START_DELAY_STEP: Duration = Duration::from_millis(50);

/// How long the loader waits before retrying a copy that failed, e.g. because the network
/// dropped for a moment.
const RETRY_DELAY: Duration = Duration::from_secs(1);

/// The part of a file copied into memory so far. Shared between the loader thread (which
/// appends) and the decoder (which reads).
#[derive(Debug, Default)]
struct Loaded {
	/// The first `bytes.len()` bytes of the file.
	bytes: Vec<u8>,
	/// True once the loader thread has stopped: the copy is complete, the file is too large to
	/// copy, or reading failed.
	done: bool,
}

/// Lock the shared buffer. A lock is "poisoned" only if a thread panicked while holding it;
/// the data is still a valid prefix of the file then, so we carry on using it.
fn lock(loaded: &Mutex<Loaded>) -> MutexGuard<'_, Loaded> {
	loaded
		.lock()
		.unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A background copy of one file into memory.
#[derive(Debug)]
pub struct Preload {
	path: PathBuf,
	/// `Arc` lets the loader thread and every decoder share the same buffer, and `Mutex` makes
	/// sure only one of them uses it at a time.
	loaded: Arc<Mutex<Loaded>>,
}

impl Preload {
	/// Start copying `path` into memory on a background thread, after [`START_DELAY`].
	/// Returns at once: all file access, including opening the file, happens on that thread.
	pub fn start(path: &Path) -> Self {
		Self::start_after(path, START_DELAY)
	}

	/// Like [`Preload::start`], but the copy begins after `delay` (tests use no delay).
	pub(crate) fn start_after(path: &Path, delay: Duration) -> Self {
		let loaded = Arc::new(Mutex::new(Loaded::default()));
		let thread_loaded = Arc::clone(&loaded);
		let thread_path = path.to_owned();
		let spawned = std::thread::Builder::new()
			.name("audious-preload".into())
			.spawn(move || load(&thread_path, &thread_loaded, MAX_PRELOAD_BYTES, delay));
		if let Err(e) = spawned {
			log::warn!(
				"could not start loading {} into memory: {e}",
				path.display()
			);
			lock(&loaded).done = true;
		}
		Preload {
			path: path.to_owned(),
			loaded,
		}
	}

	/// The file this preload copies.
	pub fn path(&self) -> &Path {
		&self.path
	}

	/// Whether the loader has stopped (finished, skipped a too-large file, or failed).
	pub fn is_finished(&self) -> bool {
		lock(&self.loaded).done
	}

	/// A reader for `file` (the same file, opened by the caller) that takes bytes from this
	/// preload's memory where it can. `len` is the file size.
	pub fn source(&self, file: File, len: u64) -> ProgressiveSource {
		ProgressiveSource {
			file,
			loaded: Arc::clone(&self.loaded),
			pos: 0,
			len,
		}
	}
}

/// The loader thread: wait `delay`, then copy `path` into `loaded`, chunk by chunk, unless it is
/// over `limit` bytes. If reading fails, it tries once more after [`RETRY_DELAY`], carrying on
/// from where it stopped.
fn load(path: &Path, loaded: &Arc<Mutex<Loaded>>, limit: u64, delay: Duration) {
	if !wait_unless_abandoned(loaded, delay) {
		lock(loaded).done = true;
		log::debug!("not loading {}: no longer needed", path.display());
		return;
	}
	let started = Instant::now();
	let mut result = copy_file(path, loaded, limit);
	if let Err(e) = &result {
		log::warn!(
			"loading {} into memory failed, retrying in {} s: {e}",
			path.display(),
			RETRY_DELAY.as_secs()
		);
		std::thread::sleep(RETRY_DELAY);
		result = copy_file(path, loaded, limit);
	}
	let mut state = lock(loaded);
	state.done = true;
	match result {
		Ok(Copy::Complete) => log::debug!(
			"loaded {} into memory ({} MB) in {} ms",
			path.display(),
			state.bytes.len() / 1_000_000,
			started.elapsed().as_millis()
		),
		Ok(Copy::TooLarge(len)) => log::info!(
			"not loading {} into memory: {} MB is over the limit, reading from the file instead",
			path.display(),
			len / 1_000_000
		),
		Ok(Copy::Abandoned) => log::debug!("stopped loading {}: no longer needed", path.display()),
		Err(e) => log::warn!(
			"loading {} into memory failed again, reading from the file instead: {e}",
			path.display()
		),
	}
}

/// Wait `delay`, checking every [`START_DELAY_STEP`] whether anyone still needs the copy.
/// Returns false as soon as nobody does (the track was skipped), true once `delay` has passed.
fn wait_unless_abandoned(loaded: &Arc<Mutex<Loaded>>, delay: Duration) -> bool {
	let deadline = Instant::now() + delay;
	loop {
		if is_abandoned(loaded) {
			return false;
		}
		let left = deadline.saturating_duration_since(Instant::now());
		if left.is_zero() {
			return true;
		}
		std::thread::sleep(left.min(START_DELAY_STEP));
	}
}

/// True if the loader thread holds the only reference to `loaded`: the track was skipped.
fn is_abandoned(loaded: &Arc<Mutex<Loaded>>) -> bool {
	Arc::strong_count(loaded) == 1
}

/// How a call to [`copy_file`] ended.
enum Copy {
	Complete,
	/// The file is this many bytes, more than the limit.
	TooLarge(u64),
	/// Nobody holds the buffer any more, so the copy was stopped early.
	Abandoned,
}

/// Copy the rest of `path` into `loaded`, starting after the bytes it already holds (so a retry
/// carries on where the last attempt stopped).
fn copy_file(path: &Path, loaded: &Arc<Mutex<Loaded>>, limit: u64) -> io::Result<Copy> {
	let mut file = File::open(path)?;
	let len = file.metadata()?.len();
	if len > limit {
		return Ok(Copy::TooLarge(len));
	}
	let copied = {
		let mut state = lock(loaded);
		// Reserve room for the whole file up front, so appending never has to move the bytes.
		let copied = state.bytes.len();
		state
			.bytes
			.reserve_exact((len as usize).saturating_sub(copied));
		copied as u64
	};
	file.seek(SeekFrom::Start(copied))?;
	let mut chunk = vec![0; CHUNK_BYTES];
	loop {
		// If this thread holds the only reference, the track was skipped: stop reading.
		if is_abandoned(loaded) {
			return Ok(Copy::Abandoned);
		}
		// Read without holding the lock, so the decoder is never kept waiting on the disk.
		let n = match file.read(&mut chunk) {
			Ok(0) => return Ok(Copy::Complete),
			Ok(n) => n,
			Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
			Err(e) => return Err(e),
		};
		lock(loaded).bytes.extend_from_slice(&chunk[..n]);
	}
}

/// What symphonia reads a file through: bytes already copied into memory come from there,
/// the rest from the file.
pub struct ProgressiveSource {
	file: File,
	loaded: Arc<Mutex<Loaded>>,
	/// Where the next read starts, in bytes from the start of the file.
	pos: u64,
	len: u64,
}

impl Read for ProgressiveSource {
	fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
		let n = {
			let state = lock(&self.loaded);
			let start = self.pos as usize;
			if start < state.bytes.len() {
				let n = buf.len().min(state.bytes.len() - start);
				buf[..n].copy_from_slice(&state.bytes[start..start + n]);
				Some(n)
			} else {
				None
			}
		};
		// Not copied yet: read from the file (after the lock is released).
		let n = match n {
			Some(n) => n,
			None => {
				self.file.seek(SeekFrom::Start(self.pos))?;
				self.file.read(buf)?
			}
		};
		self.pos += n as u64;
		Ok(n)
	}
}

impl Seek for ProgressiveSource {
	/// Only moves the read position; the file itself is only touched by the next `read`.
	fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
		let target = match from {
			SeekFrom::Start(n) => Some(n),
			SeekFrom::End(n) => self.len.checked_add_signed(n),
			SeekFrom::Current(n) => self.pos.checked_add_signed(n),
		};
		self.pos = target.ok_or_else(|| {
			io::Error::new(
				io::ErrorKind::InvalidInput,
				"seek to a position before the start of the file",
			)
		})?;
		Ok(self.pos)
	}
}

impl MediaSource for ProgressiveSource {
	fn is_seekable(&self) -> bool {
		true
	}

	fn byte_len(&self) -> Option<u64> {
		Some(self.len)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A temporary file filled with `len` recognisable bytes, deleted when dropped.
	struct TempFile {
		path: PathBuf,
		contents: Vec<u8>,
	}

	impl TempFile {
		fn new(name: &str, len: usize) -> Self {
			let path =
				std::env::temp_dir().join(format!("audious-preload-{}-{name}", std::process::id()));
			let contents: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
			std::fs::write(&path, &contents).expect("write temp file");
			TempFile { path, contents }
		}

		/// A source whose memory holds the first `copied` bytes, as if the loader were that far.
		fn source(&self, copied: usize) -> ProgressiveSource {
			let loaded = Loaded {
				bytes: self.contents[..copied].to_vec(),
				done: copied == self.contents.len(),
			};
			ProgressiveSource {
				file: File::open(&self.path).expect("open temp file"),
				loaded: Arc::new(Mutex::new(loaded)),
				pos: 0,
				len: self.contents.len() as u64,
			}
		}
	}

	impl Drop for TempFile {
		fn drop(&mut self) {
			let _ = std::fs::remove_file(&self.path);
		}
	}

	/// Read everything in small, odd-sized pieces, so reads cross the memory/file boundary.
	fn read_all(source: &mut ProgressiveSource) -> Vec<u8> {
		let mut out = Vec::new();
		let mut buf = [0; 777];
		loop {
			let n = source.read(&mut buf).expect("read");
			if n == 0 {
				return out;
			}
			out.extend_from_slice(&buf[..n]);
		}
	}

	#[test]
	fn reads_the_same_bytes_however_much_is_copied() {
		let file = TempFile::new("same-bytes", 10_000);
		for copied in [0, 1, 776, 777, 5_000, 9_999, 10_000] {
			let mut source = file.source(copied);
			assert_eq!(read_all(&mut source), file.contents, "copied = {copied}");
		}
	}

	#[test]
	fn seeking_then_reading_works_in_memory_and_in_the_file() {
		let file = TempFile::new("seek", 10_000);
		let mut source = file.source(4_000);
		let mut buf = [0; 10];
		for target in [3_000u64, 7_000, 3_995] {
			source.seek(SeekFrom::Start(target)).expect("seek");
			source.read_exact(&mut buf).expect("read");
			let t = target as usize;
			assert_eq!(buf, file.contents[t..t + 10], "at {target}");
		}
		assert_eq!(source.seek(SeekFrom::End(-10)).expect("seek"), 9_990);
		assert_eq!(source.seek(SeekFrom::Current(5)).expect("seek"), 9_995);
		assert!(source.seek(SeekFrom::Current(-20_000)).is_err());
	}

	#[test]
	fn loader_copies_the_whole_file() {
		let file = TempFile::new("loader", 3 * CHUNK_BYTES + 123);
		let loaded = Arc::new(Mutex::new(Loaded::default()));
		// Hold a second reference, as a decoder would, so the loader doesn't stop early.
		let _reader = Arc::clone(&loaded);
		load(&file.path, &loaded, MAX_PRELOAD_BYTES, Duration::ZERO);
		let state = lock(&loaded);
		assert!(state.done);
		assert!(state.bytes == file.contents);
	}

	#[test]
	fn loader_skips_files_over_the_limit() {
		let file = TempFile::new("limit", 1_000);
		let loaded = Arc::new(Mutex::new(Loaded::default()));
		let _reader = Arc::clone(&loaded);
		load(&file.path, &loaded, 999, Duration::ZERO);
		let state = lock(&loaded);
		assert!(state.done);
		assert!(state.bytes.is_empty());
	}

	#[test]
	fn a_retry_carries_on_where_the_copy_stopped() {
		let file = TempFile::new("resume", 2 * CHUNK_BYTES + 55);
		// As if an earlier attempt had copied the first 1000 bytes before failing.
		let partial = Loaded {
			bytes: file.contents[..1_000].to_vec(),
			done: false,
		};
		let loaded = Arc::new(Mutex::new(partial));
		let _reader = Arc::clone(&loaded);
		let result = copy_file(&file.path, &loaded, MAX_PRELOAD_BYTES).expect("copy");
		assert!(matches!(result, Copy::Complete));
		assert!(lock(&loaded).bytes == file.contents);
	}

	#[test]
	fn loader_stops_on_a_missing_file() {
		let loaded = Arc::new(Mutex::new(Loaded::default()));
		let _reader = Arc::clone(&loaded);
		load(
			Path::new("/nonexistent/audious/song.flac"),
			&loaded,
			MAX_PRELOAD_BYTES,
			Duration::ZERO,
		);
		let state = lock(&loaded);
		assert!(state.done);
		assert!(state.bytes.is_empty());
	}

	#[test]
	fn loader_stops_when_nobody_needs_the_copy() {
		let file = TempFile::new("abandoned", 3 * CHUNK_BYTES);
		let loaded = Arc::new(Mutex::new(Loaded::default()));
		load(&file.path, &loaded, MAX_PRELOAD_BYTES, Duration::ZERO);
		let state = lock(&loaded);
		assert!(state.done);
		assert!(state.bytes.is_empty());
	}

	#[test]
	fn the_copy_waits_before_it_starts() {
		let file = TempFile::new("delayed", 1_000);
		let preload = Preload::start_after(&file.path, Duration::from_millis(500));
		std::thread::sleep(Duration::from_millis(100));
		{
			let state = lock(&preload.loaded);
			assert!(
				state.bytes.is_empty() && !state.done,
				"copied before the delay"
			);
		}
		let deadline = Instant::now() + Duration::from_secs(10);
		while !preload.is_finished() {
			assert!(Instant::now() < deadline, "preload did not finish");
			std::thread::sleep(Duration::from_millis(5));
		}
		assert!(lock(&preload.loaded).bytes == file.contents);
	}

	#[test]
	fn skipping_during_the_delay_stops_the_loader() {
		let file = TempFile::new("skipped", 1_000);
		let loaded = Arc::new(Mutex::new(Loaded::default()));
		// Nobody else holds the buffer, as after a skip: the loader gives up without copying,
		// long before the 10 s delay is over.
		let started = Instant::now();
		load(
			&file.path,
			&loaded,
			MAX_PRELOAD_BYTES,
			Duration::from_secs(10),
		);
		assert!(started.elapsed() < Duration::from_secs(1));
		let state = lock(&loaded);
		assert!(state.done);
		assert!(state.bytes.is_empty());
	}
}
