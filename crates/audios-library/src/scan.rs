//! Scanning music folders into an [`Index`], incrementally.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

use crate::index::Index;
use crate::tags::{Track, file_stamp, is_audio_file, read_track};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanPhase {
	/// Listing files under the roots.
	Walking,
	/// Reading tags of new or changed files.
	Reading,
}

#[derive(Debug, Clone)]
pub struct ScanProgress {
	pub phase: ScanPhase,
	/// Audio files found (walking) or files read so far (reading).
	pub done: usize,
	/// Files to read; 0 while walking.
	pub total: usize,
}

/// What a scan changed compared with the previous index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanStats {
	pub added: usize,
	pub updated: usize,
	pub removed: usize,
	pub unchanged: usize,
	/// Files that couldn't be read (left out of the index).
	pub failed: Vec<(PathBuf, String)>,
}

/// Scan `roots` for audio files and build a new index.
///
/// Files whose modification time and size match `previous` reuse its entry, so rescans only
/// read new or changed files. Tags are read in parallel. Returns `None` if `cancel` was set.
pub fn scan(
	roots: &[PathBuf],
	previous: &Index,
	cancel: &AtomicBool,
	mut progress: impl FnMut(ScanProgress),
) -> Option<(Index, ScanStats)> {
	// 1. Walk.
	let mut files = Vec::new();
	for root in roots {
		for entry in walkdir::WalkDir::new(root).follow_links(true) {
			if cancel.load(Ordering::Relaxed) {
				return None;
			}
			let entry = match entry {
				Ok(e) => e,
				Err(e) => {
					log::warn!("scan: {e}");
					continue;
				}
			};
			if entry.file_type().is_file() && is_audio_file(entry.path()) {
				files.push(entry.into_path());
				if files.len() % 500 == 0 {
					progress(ScanProgress {
						phase: ScanPhase::Walking,
						done: files.len(),
						total: 0,
					});
				}
			}
		}
	}
	files.sort();
	files.dedup();

	// 2. Reuse unchanged entries; collect the rest for reading. Stat in parallel: on network
	//    shares each stat is a round trip.
	let stamps = parallel_map(&files, |path| file_stamp(path).ok());
	if cancel.load(Ordering::Relaxed) {
		return None;
	}
	let old: HashMap<&Path, &Track> = previous
		.tracks
		.iter()
		.map(|t| (t.path.as_path(), t))
		.collect();
	let mut stats = ScanStats::default();
	let mut tracks: Vec<Option<Track>> = vec![None; files.len()];
	let mut to_read = Vec::new();
	for (i, (path, stamp)) in files.iter().zip(stamps).enumerate() {
		match old.get(path.as_path()) {
			Some(t) if stamp == Some((t.mtime_ns, t.size)) => {
				tracks[i] = Some((*t).clone());
				stats.unchanged += 1;
			}
			Some(_) => {
				stats.updated += 1;
				to_read.push(i);
			}
			None => {
				stats.added += 1;
				to_read.push(i);
			}
		}
	}
	let still_present: std::collections::HashSet<&Path> =
		files.iter().map(PathBuf::as_path).collect();
	stats.removed = previous
		.tracks
		.iter()
		.filter(|t| !still_present.contains(t.path.as_path()))
		.count();

	// 3. Read tags in parallel.
	let total = to_read.len();
	progress(ScanProgress {
		phase: ScanPhase::Reading,
		done: 0,
		total,
	});
	let next = AtomicUsize::new(0);
	let workers = std::thread::available_parallelism()
		.map_or(4, |n| n.get())
		.min(total.max(1));
	let (tx, rx) = mpsc::channel();
	let cancelled = std::thread::scope(|s| {
		for _ in 0..workers {
			let tx = tx.clone();
			let (next, to_read, files) = (&next, &to_read, &files);
			s.spawn(move || {
				loop {
					if cancel.load(Ordering::Relaxed) {
						break;
					}
					let n = next.fetch_add(1, Ordering::Relaxed);
					let Some(&i) = to_read.get(n) else { break };
					if tx.send((i, read_track(&files[i]))).is_err() {
						break;
					}
				}
			});
		}
		drop(tx);
		for (done, (i, result)) in rx.iter().enumerate() {
			match result {
				Ok(t) => tracks[i] = Some(t),
				Err(e) => stats.failed.push((files[i].clone(), e.to_string())),
			}
			if (done + 1) % 25 == 0 || done + 1 == total {
				progress(ScanProgress {
					phase: ScanPhase::Reading,
					done: done + 1,
					total,
				});
			}
		}
		cancel.load(Ordering::Relaxed)
	});
	if cancelled {
		return None;
	}

	// Failed reads count as neither added nor updated.
	for (path, _) in &stats.failed {
		if old.contains_key(path.as_path()) {
			stats.updated -= 1;
		} else {
			stats.added -= 1;
		}
	}
	let index = Index::new(roots.to_vec(), tracks.into_iter().flatten().collect());
	Some((index, stats))
}

/// Expand files and folders (e.g. dropped from a file manager) into audio files: folders are
/// searched recursively and sorted by path; files are kept in the given order.
pub fn collect_audio_files(paths: &[PathBuf]) -> Vec<PathBuf> {
	let mut out = Vec::new();
	for path in paths {
		if path.is_dir() {
			let mut found: Vec<PathBuf> = walkdir::WalkDir::new(path)
				.follow_links(true)
				.into_iter()
				.filter_map(Result::ok)
				.filter(|e| e.file_type().is_file() && is_audio_file(e.path()))
				.map(walkdir::DirEntry::into_path)
				.collect();
			found.sort();
			out.extend(found);
		} else if is_audio_file(path) {
			out.push(path.clone());
		}
	}
	out
}

/// Map `f` over `items` using all cores, preserving order.
fn parallel_map<T: Sync, R: Send + Default + Clone>(
	items: &[T],
	f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
	let mut out = vec![R::default(); items.len()];
	let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
	let chunk = items.len().div_ceil(workers).max(1);
	std::thread::scope(|s| {
		for (inputs, outputs) in items.chunks(chunk).zip(out.chunks_mut(chunk)) {
			let f = &f;
			s.spawn(move || {
				for (item, slot) in inputs.iter().zip(outputs) {
					*slot = f(item);
				}
			});
		}
	});
	out
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::time::{Duration, SystemTime};

	use lofty::config::WriteOptions;
	use lofty::file::TaggedFileExt;
	use lofty::prelude::*;
	use lofty::tag::Tag;

	fn test_audio(name: &str) -> Option<PathBuf> {
		let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
			.join("../../test-audio")
			.join(name);
		p.exists().then_some(p)
	}

	/// Copy a test file into `dir` and give it tags.
	fn tagged_copy(src: &Path, dest: &Path, artist: &str, album: &str, title: &str, no: u32) {
		std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
		std::fs::copy(src, dest).unwrap();
		let mut file = lofty::read_from_path(dest).unwrap();
		if file.primary_tag().is_none() {
			let tag_type = file.primary_tag_type();
			file.insert_tag(Tag::new(tag_type));
		}
		let tag = file.primary_tag_mut().unwrap();
		tag.set_artist(artist.into());
		tag.set_album(album.into());
		tag.set_title(title.into());
		tag.set_track(no);
		file.save_to_path(dest, WriteOptions::default()).unwrap();
	}

	fn run(roots: &[PathBuf], previous: &Index) -> (Index, ScanStats) {
		scan(roots, previous, &AtomicBool::new(false), |_| {}).unwrap()
	}

	#[test]
	fn incremental_rescan() {
		let (Some(flac), Some(mp3)) = (
			test_audio("flac_16_44k.flac"),
			test_audio("mp3_320_44k.mp3"),
		) else {
			eprintln!("skipping: run scripts/gen-test-audio.sh");
			return;
		};
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().to_path_buf();
		let a1 = root.join("Artist A/Album 1/01.flac");
		let a2 = root.join("Artist A/Album 1/02.mp3");
		let b1 = root.join("Artist B/Album 2/01.flac");
		tagged_copy(&flac, &a1, "Artist A", "Album 1", "First", 1);
		tagged_copy(&mp3, &a2, "Artist A", "Album 1", "Second", 2);
		tagged_copy(&flac, &b1, "Artist B", "Album 2", "Other", 1);
		std::fs::write(root.join("Artist A/Album 1/cover.jpg"), b"not audio").unwrap();

		// First scan: everything is new, and tags were read.
		let (index, stats) = run(std::slice::from_ref(&root), &Index::default());
		assert_eq!((stats.added, stats.unchanged), (3, 0));
		assert_eq!(index.tracks.len(), 3);
		let tree = index.tree();
		assert_eq!(tree[0].name, "Artist A");
		let titles: Vec<String> = tree[0].albums[0]
			.tracks
			.iter()
			.map(|&i| index.tracks[i].display_title())
			.collect();
		assert_eq!(titles, ["First", "Second"]);

		// Unchanged rescan reads nothing.
		let (index, stats) = run(std::slice::from_ref(&root), &index);
		assert_eq!(
			(stats.added, stats.updated, stats.removed, stats.unchanged),
			(0, 0, 0, 3)
		);

		// Modify one file (new mtime), delete another, add a third.
		let later = SystemTime::now() + Duration::from_secs(10);
		std::fs::File::options()
			.write(true)
			.open(&a2)
			.unwrap()
			.set_modified(later)
			.unwrap();
		std::fs::remove_file(&b1).unwrap();
		tagged_copy(
			&flac,
			&root.join("Artist C/Album 3/01.flac"),
			"Artist C",
			"Album 3",
			"New",
			1,
		);
		let (index, stats) = run(std::slice::from_ref(&root), &index);
		assert_eq!(
			(stats.added, stats.updated, stats.removed, stats.unchanged),
			(1, 1, 1, 1)
		);
		let artists: Vec<String> = index.tree().into_iter().map(|a| a.name).collect();
		assert_eq!(artists, ["Artist A", "Artist C"]);
	}

	#[test]
	fn collects_audio_from_folders() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		for f in [
			"b/2.flac",
			"b/1.mp3",
			"a/x.opus",
			"a/cover.jpg",
			"notes.txt",
		] {
			let p = root.join(f);
			std::fs::create_dir_all(p.parent().unwrap()).unwrap();
			std::fs::write(&p, b"").unwrap();
		}
		let single = root.join("b/2.flac");
		let got =
			collect_audio_files(&[single.clone(), root.to_path_buf(), root.join("notes.txt")]);
		let rel: Vec<String> = got
			.iter()
			.map(|p| p.strip_prefix(root).unwrap().to_string_lossy().into_owned())
			.collect();
		assert_eq!(rel, ["b/2.flac", "a/x.opus", "b/1.mp3", "b/2.flac"]);
	}

	#[test]
	fn cancel_stops_scan() {
		let dir = tempfile::tempdir().unwrap();
		let cancel = AtomicBool::new(true);
		assert!(
			scan(
				&[dir.path().to_path_buf()],
				&Index::default(),
				&cancel,
				|_| {}
			)
			.is_none()
		);
	}
}
