//! Scanning music folders into an [`Index`], incrementally.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

use crate::error::Error;
use crate::index::Index;
use crate::tags::{Track, is_audio_file, read_track, stamp_of};

/// A file's modification time (ns) and size, as [`stamp_of`] gives them.
type Stamp = (u128, u64);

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
	/// Music folders that couldn't be reached (e.g. a network share that is offline). Their
	/// tracks from the previous scan were kept.
	pub unreachable: Vec<PathBuf>,
	/// Tracks kept from the previous scan because their files couldn't be reached.
	pub kept: usize,
}

/// How the scan tells whether a music folder can be reached. Real scans ask the system (see
/// [`Reachability::SYSTEM`]); tests pass their own rules, as they can't unplug a network.
#[derive(Clone, Copy)]
struct Reachability {
	/// Whether an error from reading `path` means its network location can't be reached.
	is_outage: fn(&Path, &io::Error) -> bool,
	/// Whether `path` is on a network share that isn't connected right now.
	is_disconnected_share: fn(&Path) -> bool,
	/// Whether `path` is on a connected network share (the scan then uses fewer threads).
	is_on_network_share: fn(&Path) -> bool,
}

impl Reachability {
	/// Ask the operating system, through `audious_core::netfs`.
	const SYSTEM: Reachability = Reachability {
		is_outage: audious_core::netfs::is_network_outage,
		is_disconnected_share: audious_core::netfs::is_disconnected_share,
		is_on_network_share: audious_core::netfs::is_on_network_share,
	};
}

/// Share of the machine's logical cores the scan uses. Half leaves the rest free for
/// playback and the window.
const SCAN_CORE_RATIO: f64 = 0.5;

/// Logical cores to assume when the system can't say how many it has.
const FALLBACK_CORES: usize = 4;

/// Most scan threads used at once when the music is on a network share. A share's speed
/// limit is the network and the server, not this computer's cores, and the player reads
/// through the same connection: more threads only make its reads wait longer.
const NETWORK_SCAN_CAP: usize = 4;

/// How many threads the scan uses: [`SCAN_CORE_RATIO`] of the logical `cores` (or of
/// [`FALLBACK_CORES`] when unknown), rounded, at least 1, and at most [`NETWORK_SCAN_CAP`]
/// when the music is on a network share.
fn scan_workers(cores: Option<usize>, on_network: bool) -> usize {
	let cores = cores.unwrap_or(FALLBACK_CORES);
	let workers = ((cores as f64 * SCAN_CORE_RATIO).round() as usize).max(1);
	if on_network {
		workers.min(NETWORK_SCAN_CAP)
	} else {
		workers
	}
}

/// How many threads a library scan of `roots` uses on this machine: half its logical cores,
/// at most [`NETWORK_SCAN_CAP`] when any of `roots` is on a network share.
pub fn library_scan_workers(roots: &[PathBuf]) -> usize {
	let on_network = roots
		.iter()
		.any(|root| audious_core::netfs::is_on_network_share(root));
	scan_workers(logical_cores(), on_network)
}

/// The machine's logical core count, or `None` if the system can't say.
fn logical_cores() -> Option<usize> {
	std::thread::available_parallelism()
		.ok()
		.map(std::num::NonZero::get)
}

/// The result of walking one music folder.
enum Walk {
	/// Walked to the end; its audio files were added to the list.
	Done,
	/// The folder's network location couldn't be reached.
	Unreachable,
	/// The scan was cancelled.
	Cancelled,
}

/// Scan `roots` for audio files and build a new index.
///
/// Files whose modification time and size match `previous` reuse its entry, so rescans only
/// read new or changed files. Tags are read in parallel. Returns `None` if `cancel` was set.
///
/// A music folder that can't be reached (its network share is offline or not connected)
/// keeps its tracks from `previous` instead of losing them; see [`ScanStats::unreachable`].
pub fn scan(
	roots: &[PathBuf],
	previous: &Index,
	cancel: &AtomicBool,
	progress: impl FnMut(ScanProgress),
) -> Option<(Index, ScanStats)> {
	scan_with(roots, previous, cancel, progress, Reachability::SYSTEM)
}

/// [`scan`], with the rules for "can this folder be reached?" passed in.
fn scan_with(
	roots: &[PathBuf],
	previous: &Index,
	cancel: &AtomicBool,
	mut progress: impl FnMut(ScanProgress),
	reach: Reachability,
) -> Option<(Index, ScanStats)> {
	// 1. Walk each music folder, noting each file's stamp as it is found. One that can't be
	//    reached contributes no files; its tracks from the previous scan are kept instead.
	let mut files: Vec<(PathBuf, Option<Stamp>)> = Vec::new();
	let mut unreachable = Vec::new();
	for root in roots {
		let before = files.len();
		let mut walk = walk_root(root, cancel, reach, &mut files, &mut progress);
		// An empty folder may just be the placeholder of a share that isn't connected.
		// Walking it first gives systemd's automount the chance to connect it.
		if matches!(walk, Walk::Done)
			&& files.len() == before
			&& (reach.is_disconnected_share)(root)
		{
			walk = Walk::Unreachable;
		}
		match walk {
			Walk::Done => {}
			Walk::Cancelled => return None,
			Walk::Unreachable => {
				log::warn!(
					"scan: {} can't be reached; keeping its tracks from the last scan",
					root.display()
				);
				files.truncate(before);
				unreachable.push(root.clone());
			}
		}
	}
	files.sort_by(|a, b| a.0.cmp(&b.0));
	files.dedup_by(|a, b| a.0 == b.0);
	let (files, stamps): (Vec<PathBuf>, Vec<Option<Stamp>>) = files.into_iter().unzip();

	// 2. Reuse unchanged entries; collect the rest for reading.
	let on_network = roots
		.iter()
		.filter(|root| !unreachable.contains(root))
		.any(|root| (reach.is_on_network_share)(root));
	let workers = scan_workers(logical_cores(), on_network);
	log::info!(
		"scan: {} files, {workers} threads{}",
		files.len(),
		if on_network { " (network share)" } else { "" }
	);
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
	// Tracks under an unreachable folder aren't in `files`, but they are kept, not removed.
	let is_kept = |t: &Track| unreachable.iter().any(|root| t.path.starts_with(root));
	stats.removed = previous
		.tracks
		.iter()
		.filter(|t| !still_present.contains(t.path.as_path()) && !is_kept(t))
		.count();

	// 3. Read tags in parallel.
	let total = to_read.len();
	progress(ScanProgress {
		phase: ScanPhase::Reading,
		done: 0,
		total,
	});
	let mut kept_while_reading = 0;
	let next = AtomicUsize::new(0);
	// No more threads than files to read.
	let readers = workers.min(total.max(1));
	let (tx, rx) = mpsc::channel();
	let cancelled = std::thread::scope(|s| {
		for _ in 0..readers {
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
				Err(e) => match keep_on_failure(old.get(files[i].as_path()).copied(), &e, reach) {
					Some(t) => {
						tracks[i] = Some(t);
						kept_while_reading += 1;
					}
					None => stats.failed.push((files[i].clone(), e.to_string())),
				},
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

	// Failed reads count as neither added nor updated. Kept ones had an old entry, so they
	// were counted as updated.
	for (path, _) in &stats.failed {
		if old.contains_key(path.as_path()) {
			stats.updated -= 1;
		} else {
			stats.added -= 1;
		}
	}
	// A kept track can also have been found through another music folder that contains it;
	// that fresh copy wins.
	let kept_tracks: Vec<Track> = previous
		.tracks
		.iter()
		.filter(|t| is_kept(t) && !still_present.contains(t.path.as_path()))
		.cloned()
		.collect();
	stats.updated -= kept_while_reading;
	stats.kept = kept_tracks.len() + kept_while_reading;
	stats.unreachable = unreachable;

	let mut all: Vec<Track> = tracks.into_iter().flatten().collect();
	all.extend(kept_tracks);
	all.sort_by(|a, b| a.path.cmp(&b.path));
	let index = Index::new(roots.to_vec(), all);
	Some((index, stats))
}

/// List the audio files under `root` into `files`, each with its stamp (`None` if it couldn't
/// be read; the file is then read in full). Stops early with [`Walk::Unreachable`] when an
/// error shows the folder's network location can't be reached; other errors (e.g. one
/// unreadable subfolder) are logged and skipped.
///
/// The stamp is read right after the file's folder is listed, on purpose: a network share
/// sends each file's size and date along with the listing, and the system keeps them only
/// briefly (1 second for Linux SMB shares by default). Asked now, they come from that copy;
/// asked after the whole walk, each one is a separate trip to the server, which took ~15 s
/// for 6400 files on a home NAS.
fn walk_root(
	root: &Path,
	cancel: &AtomicBool,
	reach: Reachability,
	files: &mut Vec<(PathBuf, Option<Stamp>)>,
	progress: &mut impl FnMut(ScanProgress),
) -> Walk {
	for entry in walkdir::WalkDir::new(root).follow_links(true) {
		if cancel.load(Ordering::Relaxed) {
			return Walk::Cancelled;
		}
		let entry = match entry {
			Ok(e) => e,
			Err(e) => {
				log::warn!("scan: {e}");
				let path = e.path().unwrap_or(root);
				if e.io_error().is_some_and(|io| (reach.is_outage)(path, io)) {
					return Walk::Unreachable;
				}
				continue;
			}
		};
		if entry.file_type().is_file() && is_audio_file(entry.path()) {
			let stamp = entry.metadata().ok().map(|meta| stamp_of(&meta));
			files.push((entry.into_path(), stamp));
			if files.len().is_multiple_of(500) {
				progress(ScanProgress {
					phase: ScanPhase::Walking,
					done: files.len(),
					total: 0,
				});
			}
		}
	}
	Walk::Done
}

/// When reading a file's tags failed: its previous entry if the failure was a network outage
/// (the file is probably fine, just out of reach), so the library doesn't lose it.
fn keep_on_failure(previous: Option<&Track>, err: &Error, reach: Reachability) -> Option<Track> {
	match err {
		Error::Io { path, source } if (reach.is_outage)(path, source) => previous.cloned(),
		_ => None,
	}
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
	fn changing_music_folders_reuses_the_previous_index() {
		let Some(flac) = test_audio("flac_16_44k.flac") else {
			eprintln!("skipping: run scripts/gen-test-audio.sh");
			return;
		};
		let dir = tempfile::tempdir().unwrap();
		let first = dir.path().join("first");
		let second = dir.path().join("second");
		tagged_copy(&flac, &first.join("a.flac"), "A", "One", "a", 1);
		tagged_copy(&flac, &first.join("b.flac"), "A", "One", "b", 2);
		tagged_copy(&flac, &second.join("c.flac"), "C", "Two", "c", 1);

		let (index, _) = run(std::slice::from_ref(&first), &Index::default());

		// Adding a folder only reads the new folder's files.
		let both = [first.clone(), second.clone()];
		let (index, stats) = run(&both, &index);
		assert_eq!(
			(stats.added, stats.updated, stats.removed, stats.unchanged),
			(1, 0, 0, 2)
		);

		// Removing a folder drops its tracks without re-reading the others.
		let (index, stats) = run(std::slice::from_ref(&second), &index);
		assert_eq!(
			(stats.added, stats.updated, stats.removed, stats.unchanged),
			(0, 0, 2, 1)
		);
		assert_eq!(index.tracks.len(), 1);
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
		// Compared as paths, so that Windows' `\` counts as a `/`.
		let rel: Vec<&Path> = got.iter().map(|p| p.strip_prefix(root).unwrap()).collect();
		let expected = ["b/2.flac", "a/x.opus", "b/1.mp3", "b/2.flac"].map(Path::new);
		assert_eq!(rel, expected);
	}

	/// A library entry for `path` with no tags, for tests that don't read real files.
	fn fake_track(path: &Path) -> Track {
		Track {
			path: path.to_owned(),
			mtime_ns: 1,
			size: 1,
			..Default::default()
		}
	}

	#[test]
	fn unchanged_file_is_reused_without_reading_it() {
		let dir = tempfile::tempdir().unwrap();
		// An empty file has no readable tags: reading it would fail and land in `failed`.
		let path = dir.path().join("Artist/Album/01.flac");
		std::fs::create_dir_all(path.parent().unwrap()).unwrap();
		std::fs::write(&path, b"").unwrap();
		let (mtime_ns, size) = stamp_of(&std::fs::metadata(&path).unwrap());
		let saved = Track {
			mtime_ns,
			size,
			title: Some("Saved".into()),
			..fake_track(&path)
		};
		let previous = Index::new(vec![dir.path().to_path_buf()], vec![saved]);

		let (index, stats) = run_with(&[dir.path().to_path_buf()], &previous);
		assert_eq!((stats.added, stats.updated, stats.unchanged), (0, 0, 1));
		assert!(stats.failed.is_empty(), "read the file: {:?}", stats.failed);
		assert_eq!(index.tracks[0].title.as_deref(), Some("Saved"));
	}

	/// Test rule: "not found" stands in for a network outage.
	fn not_found_is_outage(_: &Path, err: &io::Error) -> bool {
		err.kind() == io::ErrorKind::NotFound
	}

	/// Test rule: a folder named "disconnected" is a share that isn't connected.
	fn named_disconnected(path: &Path) -> bool {
		path.ends_with("disconnected")
	}

	/// Test rule: nothing is on a network share.
	fn never_network(_: &Path) -> bool {
		false
	}

	const TEST_REACH: Reachability = Reachability {
		is_outage: not_found_is_outage,
		is_disconnected_share: named_disconnected,
		is_on_network_share: never_network,
	};

	fn run_with(roots: &[PathBuf], previous: &Index) -> (Index, ScanStats) {
		scan_with(roots, previous, &AtomicBool::new(false), |_| {}, TEST_REACH).unwrap()
	}

	fn paths(index: &Index) -> Vec<PathBuf> {
		index.tracks.iter().map(|t| t.path.clone()).collect()
	}

	#[test]
	fn unreachable_folder_keeps_its_tracks() {
		let dir = tempfile::tempdir().unwrap();
		// Walking a folder that doesn't exist fails with "not found": an outage here.
		let offline = dir.path().join("offline");
		let previous = Index::new(
			vec![offline.clone()],
			vec![
				fake_track(&offline.join("a.flac")),
				fake_track(&offline.join("b.flac")),
			],
		);
		let (index, stats) = run_with(std::slice::from_ref(&offline), &previous);
		assert_eq!(paths(&index), paths(&previous));
		assert_eq!(stats.unreachable, [offline]);
		assert_eq!((stats.kept, stats.removed), (2, 0));
	}

	#[test]
	fn disconnected_share_keeps_its_tracks() {
		let dir = tempfile::tempdir().unwrap();
		// The empty placeholder folder of a share that isn't connected.
		let share = dir.path().join("disconnected");
		std::fs::create_dir(&share).unwrap();
		let previous = Index::new(vec![share.clone()], vec![fake_track(&share.join("a.flac"))]);
		let (index, stats) = run_with(std::slice::from_ref(&share), &previous);
		assert_eq!(paths(&index), paths(&previous));
		assert_eq!(stats.unreachable, [share]);
		assert_eq!((stats.kept, stats.removed), (1, 0));
	}

	#[test]
	fn emptied_reachable_folder_loses_its_tracks() {
		let dir = tempfile::tempdir().unwrap();
		// Reachable and really empty: the user deleted everything.
		let emptied = dir.path().join("emptied");
		std::fs::create_dir(&emptied).unwrap();
		let previous = Index::new(
			vec![emptied.clone()],
			vec![fake_track(&emptied.join("a.flac"))],
		);
		let (index, stats) = run_with(std::slice::from_ref(&emptied), &previous);
		assert!(index.tracks.is_empty());
		assert!(stats.unreachable.is_empty());
		assert_eq!((stats.kept, stats.removed), (0, 1));
	}

	#[test]
	fn only_the_unreachable_folder_is_kept() {
		let dir = tempfile::tempdir().unwrap();
		let offline = dir.path().join("offline");
		let emptied = dir.path().join("emptied");
		std::fs::create_dir(&emptied).unwrap();
		let previous = Index::new(
			vec![offline.clone(), emptied.clone()],
			vec![
				fake_track(&offline.join("a.flac")),
				fake_track(&emptied.join("b.flac")),
			],
		);
		let (index, stats) = run_with(&[offline.clone(), emptied], &previous);
		assert_eq!(paths(&index), [offline.join("a.flac")]);
		assert_eq!((stats.kept, stats.removed), (1, 1));
	}

	#[test]
	fn missing_local_folder_still_clears_with_system_rules() {
		// With the real rules, a missing folder on a local disk is not an outage: its tracks
		// go, as before this change.
		let dir = tempfile::tempdir().unwrap();
		let gone = dir.path().join("gone");
		let previous = Index::new(vec![gone.clone()], vec![fake_track(&gone.join("a.flac"))]);
		let (index, stats) = run(std::slice::from_ref(&gone), &previous);
		assert!(index.tracks.is_empty());
		assert!(stats.unreachable.is_empty());
		assert_eq!(stats.removed, 1);
	}

	#[test]
	fn outage_while_reading_keeps_the_old_entry() {
		let path = Path::new("/share/a.flac");
		let old = fake_track(path);
		let io_error = |kind| Error::Io {
			path: path.to_owned(),
			source: io::Error::from(kind),
		};
		let outage = io_error(io::ErrorKind::NotFound);
		assert_eq!(
			keep_on_failure(Some(&old), &outage, TEST_REACH),
			Some(old.clone())
		);
		assert_eq!(
			keep_on_failure(None, &outage, TEST_REACH),
			None,
			"a new file has nothing to keep"
		);
		let denied = io_error(io::ErrorKind::PermissionDenied);
		assert_eq!(keep_on_failure(Some(&old), &denied, TEST_REACH), None);
		let bad_tags = Error::Tags {
			path: path.to_owned(),
			message: "corrupt".into(),
		};
		assert_eq!(keep_on_failure(Some(&old), &bad_tags, TEST_REACH), None);
	}

	#[test]
	fn workers_are_a_share_of_the_cores() {
		// Half the cores, rounded.
		assert_eq!(scan_workers(Some(24), false), 12);
		assert_eq!(scan_workers(Some(8), false), 4);
		assert_eq!(scan_workers(Some(3), false), 2, "1.5 rounds up");
		// Always at least one.
		assert_eq!(scan_workers(Some(1), false), 1);
	}

	#[test]
	fn unknown_core_count_uses_the_fallback() {
		assert_eq!(
			scan_workers(None, false),
			scan_workers(Some(FALLBACK_CORES), false)
		);
		assert!(scan_workers(None, false) >= 1);
	}

	#[test]
	fn network_shares_are_capped() {
		assert_eq!(scan_workers(Some(24), true), NETWORK_SCAN_CAP);
		assert_eq!(
			scan_workers(Some(64), true),
			NETWORK_SCAN_CAP,
			"more cores don't help a share"
		);
		// Small machines stay below the cap.
		assert_eq!(scan_workers(Some(2), true), 1);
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
