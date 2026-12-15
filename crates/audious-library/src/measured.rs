//! ReplayGain values measured by the ReplayGain scan, for files whose tags don't have them.
//!
//! The music files are never changed: results live in their own file
//! ([`paths::measured_gains_file`](crate::paths::measured_gains_file)), separate from the
//! library cache, so rebuilding the library never throws hours of measuring away.
//!
//! Each entry remembers the file's modification time and size when it was measured. If the
//! file changes (re-encoded, re-tagged), the entry no longer matches and the file is measured
//! again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::index::{CacheHeader, Index};
use crate::loudness;
use crate::paths::{parse_json, read_if_exists, write_json};
use crate::scan;
use crate::tags::{Track, TrackReplayGain};
use audious_core::ReplayGainTags;

/// Bump when the file format changes; older files are discarded.
const MEASURED_VERSION: u32 = 1;

/// One file's measured values, and the file's stamp when it was measured.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MeasuredEntry {
	pub mtime_ns: u128,
	pub size: u64,
	pub gain: TrackReplayGain,
}

/// Every measured file, by path.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeasuredGains {
	entries: HashMap<PathBuf, MeasuredEntry>,
}

/// How the file is laid out on disk. A list rather than a map, because JSON map keys must be
/// text and not every path is valid text.
#[derive(Serialize, Deserialize)]
struct OnDisk {
	version: u32,
	entries: Vec<(PathBuf, MeasuredEntry)>,
}

impl MeasuredGains {
	/// Load the measured values. A missing file, or one in an older format, gives none.
	pub fn load(path: &Path) -> Result<Self> {
		let Some(text) = read_if_exists(path)? else {
			return Ok(Self::default());
		};
		let disk = match parse_json::<OnDisk>(path, &text) {
			Ok(disk) if disk.version == MEASURED_VERSION => disk,
			full => {
				// As in `Index::load`: an older file may not fit today's layout, so check its
				// version before reporting an error.
				let header: CacheHeader = parse_json(path, &text)?;
				if header.version != MEASURED_VERSION {
					log::info!("measured ReplayGain format changed; starting again");
					return Ok(Self::default());
				}
				full?
			}
		};
		Ok(Self {
			entries: disk.entries.into_iter().collect(),
		})
	}

	pub fn save(&self, path: &Path) -> Result<()> {
		let mut entries: Vec<(PathBuf, MeasuredEntry)> =
			self.entries.iter().map(|(p, e)| (p.clone(), *e)).collect();
		// Sorted so the file doesn't reshuffle on every save.
		entries.sort_by(|a, b| a.0.cmp(&b.0));
		let disk = OnDisk {
			version: MEASURED_VERSION,
			entries,
		};
		write_json(path, &disk)
	}

	/// The measured values for `track`, if it was measured and hasn't changed since.
	pub fn get(&self, track: &Track) -> Option<TrackReplayGain> {
		self.entries
			.get(&track.path)
			.filter(|e| e.mtime_ns == track.mtime_ns && e.size == track.size)
			.map(|e| e.gain)
	}

	/// Remember `gain` for the file at `path` with the given stamp.
	pub fn insert(&mut self, path: PathBuf, mtime_ns: u128, size: u64, gain: TrackReplayGain) {
		self.entries.insert(
			path,
			MeasuredEntry {
				mtime_ns,
				size,
				gain,
			},
		);
	}

	pub fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}
}

/// The measured values to give the audio engine (see `audious_core::Command::SetMeasuredGains`):
/// one per library file that has an up-to-date measurement. Entries for files that changed
/// since they were measured, or that are no longer in the library, are left out.
pub fn engine_gains(index: &Index, measured: &MeasuredGains) -> HashMap<PathBuf, ReplayGainTags> {
	index
		.tracks
		.iter()
		.filter_map(|t| Some((t.path.clone(), measured.get(t)?.into())))
		.collect()
}

/// One file of an album job.
#[derive(Debug, Clone, PartialEq)]
pub struct JobTrack {
	pub path: PathBuf,
	/// The file's stamp from the library scan, saved with its result.
	pub mtime_ns: u128,
	pub size: u64,
	/// Whether this file is missing ReplayGain values and needs a result saved. Other files of
	/// the album are only measured to work out the album's loudness.
	pub needs_values: bool,
}

/// Album gain and peak already tagged on one of the album's files.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TaggedAlbum {
	pub gain_db: f32,
	pub peak: Option<f32>,
}

/// The work for one album: which files to measure and which need results.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumJob {
	/// Album title, for messages.
	pub title: String,
	/// Every file of the album in play order.
	pub tracks: Vec<JobTrack>,
	/// If another file on the album already has an album gain tag, it is reused so the album
	/// stays consistent with what's already tagged. Only the files needing values are then
	/// decoded. Otherwise every file of the album is measured, because album loudness needs
	/// all of its tracks.
	pub tagged_album: Option<TaggedAlbum>,
}

impl AlbumJob {
	/// The files this job will decode.
	pub fn files_to_decode(&self) -> Vec<PathBuf> {
		self.tracks
			.iter()
			.filter(|t| self.tagged_album.is_none() || t.needs_values)
			.map(|t| t.path.clone())
			.collect()
	}
}

/// Whether `track` needs measured values: its tags lack the track gain or the album gain
/// (a file with only one of them still gets the other), and it hasn't already been measured.
pub fn needs_values(track: &Track, measured: &MeasuredGains) -> bool {
	let tags = &track.replay_gain;
	let missing = tags.track_gain_db.is_none() || tags.album_gain_db.is_none();
	missing && measured.get(track).is_none()
}

/// The albums with at least one file needing measured values, grouped the way the library shows
/// them (Artist → Album, see [`Index::tree`]).
pub fn plan_jobs(index: &Index, measured: &MeasuredGains) -> Vec<AlbumJob> {
	let mut jobs = Vec::new();
	for artist in index.tree() {
		for album in artist.albums {
			let tracks: Vec<&Track> = album.tracks.iter().map(|&i| &index.tracks[i]).collect();
			if !tracks.iter().any(|t| needs_values(t, measured)) {
				continue;
			}
			let tagged_album = tracks.iter().find_map(|t| {
				Some(TaggedAlbum {
					gain_db: t.replay_gain.album_gain_db?,
					peak: t.replay_gain.album_peak,
				})
			});
			jobs.push(AlbumJob {
				title: album.title,
				tracks: tracks
					.iter()
					.map(|t| JobTrack {
						path: t.path.clone(),
						mtime_ns: t.mtime_ns,
						size: t.size,
						needs_values: needs_values(t, measured),
					})
					.collect(),
				tagged_album,
			});
		}
	}
	jobs
}

/// What happened to one file of a job.
pub struct JobResult {
	pub track: JobTrack,
	/// All four values for the file, or why it couldn't be measured.
	pub gain: Result<TrackReplayGain>,
}

/// Run one album job: decode its files and work out all four values for each file that needs
/// them. `on_file` is called after each decoded file, for progress. Returns `None` if `cancel`
/// was set part-way (nothing from the album is kept).
pub fn run_job(
	job: &AlbumJob,
	cancel: &AtomicBool,
	on_file: impl FnMut(),
) -> Option<Vec<JobResult>> {
	let measured = loudness::measure_album(&job.files_to_decode(), cancel, on_file)?;
	let mut by_path: HashMap<PathBuf, Result<TrackReplayGain>> = measured.into_iter().collect();

	let results = job
		.tracks
		.iter()
		.filter(|t| t.needs_values)
		.filter_map(|t| {
			let mut gain = by_path.remove(&t.path)?;
			if let (Ok(gain), Some(album)) = (&mut gain, job.tagged_album) {
				// Each file was measured alone, so its "album" values are only its own: use the
				// album's tagged values instead.
				gain.album_gain_db = Some(album.gain_db);
				gain.album_peak = album.peak;
			}
			Some(JobResult {
				track: t.clone(),
				gain,
			})
		})
		.collect();
	Some(results)
}

/// How many threads the ReplayGain scan of `roots` uses: half as many as a library scan
/// (see [`scan::library_scan_workers`]), so playback and the window keep most of the CPU.
pub fn replaygain_workers(roots: &[PathBuf]) -> usize {
	replaygain_workers_from(scan::library_scan_workers(roots))
}

/// Half of `library_workers`, rounded down, and at least 1.
fn replaygain_workers_from(library_workers: usize) -> usize {
	(library_workers / 2).max(1)
}

/// Something that happened while [`run_jobs`] was working.
pub enum JobEvent {
	/// One more file has been decoded, for progress.
	FileDone,
	/// One album has finished, with its results (see [`run_job`]).
	AlbumDone(Vec<JobResult>),
}

/// Run `jobs` on up to `workers` threads at once, one album per thread at a time. Albums can
/// finish in any order. `on_event` is called on the calling thread for each [`JobEvent`].
/// Returns `true` if `cancel` was set (albums still in progress then send no results).
pub fn run_jobs(
	jobs: &[AlbumJob],
	workers: usize,
	cancel: &AtomicBool,
	mut on_event: impl FnMut(JobEvent),
) -> bool {
	// Each thread takes the next unclaimed album from this counter.
	let next = AtomicUsize::new(0);
	let threads = workers.min(jobs.len()).max(1);
	let (tx, rx) = mpsc::channel();
	std::thread::scope(|s| {
		for _ in 0..threads {
			let tx = tx.clone();
			let next = &next;
			s.spawn(move || {
				loop {
					if cancel.load(Ordering::Relaxed) {
						break;
					}
					let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) else {
						break;
					};
					let on_file = || {
						let _ = tx.send(JobEvent::FileDone);
					};
					let Some(results) = run_job(job, cancel, on_file) else {
						break;
					};
					if tx.send(JobEvent::AlbumDone(results)).is_err() {
						break;
					}
				}
			});
		}
		// Only the threads hold senders now, so the loop below ends when they all have.
		drop(tx);
		for event in rx {
			on_event(event);
		}
	});
	cancel.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::index::tests::track;
	use crate::loudness::tests::write_tone;

	fn tagged(mut t: Track, track_gain: Option<f32>, album_gain: Option<f32>) -> Track {
		t.replay_gain.track_gain_db = track_gain;
		t.replay_gain.album_gain_db = album_gain;
		t.replay_gain.album_peak = album_gain.map(|_| 0.9);
		t
	}

	fn some_gain() -> TrackReplayGain {
		TrackReplayGain {
			track_gain_db: Some(-6.5),
			track_peak: Some(0.98),
			album_gain_db: Some(-7.0),
			album_peak: Some(1.0),
		}
	}

	#[test]
	fn save_load_round_trip_and_version_check() {
		let dir = tempfile::tempdir().expect("temp dir");
		let path = dir.path().join("replaygain.json");
		assert!(MeasuredGains::load(&path).expect("missing file").is_empty());

		let mut gains = MeasuredGains::default();
		gains.insert("/m/a.flac".into(), 5, 100, some_gain());
		gains.save(&path).expect("save");
		assert_eq!(MeasuredGains::load(&path).expect("load"), gains);

		std::fs::write(&path, r#"{"version":0,"entries":[["/m/a.flac",{}]]}"#).expect("write");
		assert!(
			MeasuredGains::load(&path).expect("old format").is_empty(),
			"old format discarded"
		);
	}

	#[test]
	fn changed_file_is_no_longer_matched() {
		let mut t = track("/m/a.flac", "A", "B", "C");
		let mut gains = MeasuredGains::default();
		gains.insert(t.path.clone(), t.mtime_ns, t.size, some_gain());
		assert_eq!(gains.get(&t), Some(some_gain()));
		t.mtime_ns += 1;
		assert_eq!(gains.get(&t), None, "modified since it was measured");
		assert!(needs_values(&t, &gains));
	}

	#[test]
	fn engine_gains_only_has_up_to_date_library_files() {
		let current = track("/m/a.flac", "A", "B", "1");
		let mut changed = track("/m/b.flac", "A", "B", "2");
		let mut gains = MeasuredGains::default();
		gains.insert(
			current.path.clone(),
			current.mtime_ns,
			current.size,
			some_gain(),
		);
		gains.insert(
			changed.path.clone(),
			changed.mtime_ns,
			changed.size,
			some_gain(),
		);
		gains.insert("/m/gone.flac".into(), 0, 0, some_gain());
		changed.size += 1;
		let index = Index::new(vec!["/m".into()], vec![current, changed]);

		let map = engine_gains(&index, &gains);
		assert_eq!(map.len(), 1, "changed and removed files left out: {map:?}");
		let tags = map[Path::new("/m/a.flac")];
		assert_eq!(tags.track_gain, Some(-6.5));
		assert_eq!(tags.track_peak, Some(0.98));
		assert_eq!(tags.album_gain, Some(-7.0));
		assert_eq!(tags.album_peak, Some(1.0));
	}

	#[test]
	fn which_files_need_values() {
		let none = MeasuredGains::default();
		let base = || track("/m/a.flac", "A", "B", "C");
		assert!(needs_values(&base(), &none), "untagged");
		assert!(
			needs_values(&tagged(base(), Some(-3.0), None), &none),
			"track gain only still needs the album gain"
		);
		assert!(
			needs_values(&tagged(base(), None, Some(-3.0)), &none),
			"album gain only still needs the track gain"
		);
		assert!(
			!needs_values(&tagged(base(), Some(-3.0), Some(-2.0)), &none),
			"fully tagged"
		);
	}

	#[test]
	fn plan_skips_complete_albums_and_reuses_tagged_album_gain() {
		let index = Index::new(
			vec!["/m".into()],
			vec![
				// Fully tagged album: nothing to do.
				tagged(
					track("/m/x/1.flac", "A", "Done", "1"),
					Some(-1.0),
					Some(-2.0),
				),
				// Untagged album: every track measured.
				track("/m/y/1.flac", "A", "Untagged", "1"),
				track("/m/y/2.flac", "A", "Untagged", "2"),
				// Mixed album: one tagged track supplies the album gain.
				tagged(
					track("/m/z/1.flac", "A", "Mixed", "1"),
					Some(-4.0),
					Some(-5.0),
				),
				track("/m/z/2.flac", "A", "Mixed", "2"),
			],
		);
		let jobs = plan_jobs(&index, &MeasuredGains::default());
		let titles: Vec<&str> = jobs.iter().map(|j| j.title.as_str()).collect();
		assert_eq!(titles, ["Mixed", "Untagged"]);

		let mixed = &jobs[0];
		assert_eq!(
			mixed.tagged_album,
			Some(TaggedAlbum {
				gain_db: -5.0,
				peak: Some(0.9)
			})
		);
		assert_eq!(
			mixed.files_to_decode(),
			[PathBuf::from("/m/z/2.flac")],
			"album gain is known, so only the untagged file is decoded"
		);

		let untagged = &jobs[1];
		assert_eq!(untagged.tagged_album, None);
		assert_eq!(untagged.files_to_decode().len(), 2);
		assert!(untagged.tracks.iter().all(|t| t.needs_values));
	}

	#[test]
	fn plan_skips_already_measured_files() {
		let t = track("/m/y/1.flac", "A", "Album", "1");
		let mut gains = MeasuredGains::default();
		gains.insert(t.path.clone(), t.mtime_ns, t.size, some_gain());
		let index = Index::new(vec!["/m".into()], vec![t]);
		assert!(plan_jobs(&index, &gains).is_empty());
	}

	/// An album where one track already has both tags but no album tag on any track: every
	/// track is decoded for the album loudness, but only the untagged one gets a result.
	#[test]
	fn mixed_album_without_album_tag_measures_all_but_stores_only_missing() {
		let dir = tempfile::tempdir().expect("temp dir");
		let loud = dir.path().join("loud.wav");
		let quiet = dir.path().join("quiet.wav");
		write_tone(&loud, Some(-23.0), 5);
		write_tone(&quiet, Some(-33.0), 5);
		let job = AlbumJob {
			title: "Album".into(),
			tracks: vec![
				JobTrack {
					path: loud.clone(),
					mtime_ns: 0,
					size: 0,
					needs_values: false,
				},
				JobTrack {
					path: quiet.clone(),
					mtime_ns: 0,
					size: 0,
					needs_values: true,
				},
			],
			tagged_album: None,
		};
		assert_eq!(job.files_to_decode().len(), 2, "both decoded for the album");

		let results = run_job(&job, &AtomicBool::new(false), || {}).expect("not cancelled");
		assert_eq!(
			results.len(),
			1,
			"only the file missing values gets a result"
		);
		assert_eq!(results[0].track.path, quiet);
		let gain = results[0].gain.as_ref().expect("measured");
		let close = |v: Option<f32>, want: f32| v.is_some_and(|v| (v - want).abs() < 0.1);
		assert!(close(gain.track_gain_db, 15.0), "{gain:?}");
		assert!(
			close(gain.album_gain_db, 7.6),
			"album gain pools both tracks: {gain:?}"
		);
		assert!(gain.track_peak.is_some() && gain.album_peak.is_some());
	}

	#[test]
	fn tagged_album_gain_is_reused_for_measured_files() {
		let dir = tempfile::tempdir().expect("temp dir");
		let path = dir.path().join("t.wav");
		write_tone(&path, Some(-23.0), 3);
		let job = AlbumJob {
			title: "Album".into(),
			tracks: vec![JobTrack {
				path,
				mtime_ns: 0,
				size: 0,
				needs_values: true,
			}],
			tagged_album: Some(TaggedAlbum {
				gain_db: -4.0,
				peak: Some(0.95),
			}),
		};
		let results = run_job(&job, &AtomicBool::new(false), || {}).expect("not cancelled");
		let gain = results[0].gain.as_ref().expect("measured");
		assert!(gain.track_gain_db.is_some_and(|g| (g - 5.0).abs() < 0.1));
		assert_eq!(gain.album_gain_db, Some(-4.0));
		assert_eq!(gain.album_peak, Some(0.95));
	}

	#[test]
	fn replaygain_uses_half_the_library_scan_threads() {
		assert_eq!(replaygain_workers_from(12), 6, "24 logical cores");
		assert_eq!(replaygain_workers_from(4), 2, "network share cap");
		assert_eq!(replaygain_workers_from(3), 1, "1.5 rounds down");
		assert_eq!(replaygain_workers_from(2), 1);
		assert_eq!(replaygain_workers_from(1), 1, "never below one");
	}

	/// `count` one-file albums with tones of different loudness.
	fn one_file_albums(dir: &Path, count: usize) -> Vec<AlbumJob> {
		(0..count)
			.map(|i| {
				let path = dir.join(format!("{i}.wav"));
				write_tone(&path, Some(-20.0 - i as f64), 1);
				AlbumJob {
					title: format!("Album {i}"),
					tracks: vec![JobTrack {
						path,
						mtime_ns: 0,
						size: 0,
						needs_values: true,
					}],
					tagged_album: None,
				}
			})
			.collect()
	}

	#[test]
	fn run_jobs_on_several_threads_matches_one_at_a_time() {
		let dir = tempfile::tempdir().expect("temp dir");
		let jobs = one_file_albums(dir.path(), 5);
		let cancel = AtomicBool::new(false);

		let mut files_done = 0;
		let mut parallel: HashMap<PathBuf, Option<f32>> = HashMap::new();
		let cancelled = run_jobs(&jobs, 3, &cancel, |event| match event {
			JobEvent::FileDone => files_done += 1,
			JobEvent::AlbumDone(results) => {
				for r in results {
					let gain = r.gain.expect("measured").track_gain_db;
					parallel.insert(r.track.path, gain);
				}
			}
		});
		assert!(!cancelled);
		assert_eq!(files_done, 5, "one progress event per file");
		assert_eq!(parallel.len(), 5, "every album sent its result");

		for job in &jobs {
			let one = run_job(job, &cancel, || {}).expect("not cancelled");
			let gain = one[0].gain.as_ref().expect("measured").track_gain_db;
			assert_eq!(parallel[&job.tracks[0].path], gain, "{}", job.title);
		}
	}

	#[test]
	fn run_jobs_stops_when_cancelled() {
		let dir = tempfile::tempdir().expect("temp dir");
		let jobs = one_file_albums(dir.path(), 3);
		let mut albums_done = 0;
		let cancelled = run_jobs(&jobs, 2, &AtomicBool::new(true), |event| {
			if let JobEvent::AlbumDone(_) = event {
				albums_done += 1;
			}
		});
		assert!(cancelled);
		assert_eq!(albums_done, 0);
	}
}
