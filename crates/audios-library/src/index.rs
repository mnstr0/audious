//! The library index: every known track, cached on disk, plus the Artist → Album tree.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result, io_err};
use crate::paths::write_atomic;
use crate::tags::Track;

/// Bump when the on-disk format changes; older caches are discarded and rebuilt.
const INDEX_VERSION: u32 = 2;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Index {
	pub version: u32,
	/// Folders the index was built from.
	pub roots: Vec<PathBuf>,
	pub tracks: Vec<Track>,
}

/// Just the version number of a cache file. serde skips every other field, so this reads any
/// cache, whatever format its tracks are in. A file with no version at all counts as 0.
/// Also used for the measured ReplayGain file (`measured.rs`).
#[derive(Deserialize)]
pub(crate) struct CacheHeader {
	#[serde(default)]
	pub(crate) version: u32,
}

/// An artist in the library tree.
#[derive(Debug, Clone, PartialEq)]
pub struct ArtistNode {
	pub name: String,
	pub albums: Vec<AlbumNode>,
}

/// An album in the library tree. `tracks` are indices into [`Index::tracks`], in play order.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumNode {
	pub title: String,
	pub year: Option<u16>,
	pub tracks: Vec<usize>,
}

impl Index {
	pub fn new(roots: Vec<PathBuf>, tracks: Vec<Track>) -> Self {
		Self {
			version: INDEX_VERSION,
			roots,
			tracks,
		}
	}

	/// Load a cached index. A missing file, or one from an older format, gives an empty index.
	pub fn load(path: &Path) -> Result<Self> {
		let text = match std::fs::read_to_string(path) {
			Ok(t) => t,
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
			Err(e) => return Err(io_err(path)(e)),
		};
		let json_err = |source| Error::Json {
			path: path.to_owned(),
			source,
		};
		// Check the version before reading the tracks: an older cache may lack fields today's
		// `Track` requires, and reading it in full would fail instead of being rebuilt.
		let header: CacheHeader = serde_json::from_str(&text).map_err(json_err)?;
		if header.version != INDEX_VERSION {
			log::info!("library cache format changed; rebuilding");
			return Ok(Self::default());
		}
		serde_json::from_str(&text).map_err(json_err)
	}

	pub fn save(&self, path: &Path) -> Result<()> {
		let json = serde_json::to_vec(self).map_err(|source| Error::Json {
			path: path.to_owned(),
			source,
		})?;
		write_atomic(path, &json)
	}

	/// Group tracks into Artist → Album, sorted the way a library browser shows them:
	/// artists alphabetically (ignoring a leading "The"), albums by year then title, tracks by
	/// disc and track number.
	pub fn tree(&self) -> Vec<ArtistNode> {
		// artist sort key -> (display name, album key -> tracks)
		let mut artists: BTreeMap<String, (String, BTreeMap<String, Vec<usize>>)> = BTreeMap::new();
		for (i, t) in self.tracks.iter().enumerate() {
			let artist = t.library_artist();
			let entry = artists
				.entry(sort_key(artist))
				.or_insert_with(|| (artist.to_string(), BTreeMap::new()));
			entry
				.1
				.entry(t.display_album().to_lowercase())
				.or_default()
				.push(i);
		}

		artists
			.into_values()
			.map(|(name, albums)| {
				let mut albums: Vec<AlbumNode> = albums
					.into_values()
					.map(|mut tracks| {
						tracks.sort_by(|&a, &b| track_order(&self.tracks[a], &self.tracks[b]));
						let first = &self.tracks[tracks[0]];
						AlbumNode {
							title: first.display_album().to_string(),
							year: tracks.iter().filter_map(|&i| self.tracks[i].year).min(),
							tracks,
						}
					})
					.collect();
				albums.sort_by(|a, b| {
					// Undated albums after dated ones.
					let year = |y: Option<u16>| y.unwrap_or(u16::MAX);
					year(a.year)
						.cmp(&year(b.year))
						.then_with(|| sort_key(&a.title).cmp(&sort_key(&b.title)))
				});
				ArtistNode { name, albums }
			})
			.collect()
	}
}

/// Case-insensitive sort key that ignores a leading "The ".
fn sort_key(name: &str) -> String {
	let lower = name.trim().to_lowercase();
	lower
		.strip_prefix("the ")
		.map(str::to_string)
		.unwrap_or(lower)
}

fn track_order(a: &Track, b: &Track) -> Ordering {
	let num = |n: Option<u32>| n.unwrap_or(u32::MAX);
	num(a.disc_no)
		.cmp(&num(b.disc_no))
		.then_with(|| num(a.track_no).cmp(&num(b.track_no)))
		.then_with(|| a.path.cmp(&b.path))
}

#[cfg(test)]
pub(crate) mod tests {
	use super::*;

	pub fn track(path: &str, artist: &str, album: &str, title: &str) -> Track {
		Track {
			path: path.into(),
			mtime_ns: 0,
			size: 0,
			title: Some(title.into()),
			artist: Some(artist.into()),
			album: Some(album.into()),
			album_artist: None,
			genre: None,
			track_no: None,
			disc_no: None,
			year: None,
			duration_ms: 1000,
			sample_rate: Some(44_100),
			bit_depth: Some(16),
			channels: Some(2),
			bitrate_kbps: None,
			replay_gain: Default::default(),
		}
	}

	#[test]
	fn tree_groups_and_sorts() {
		let mut tracks = vec![
			track("/m/b2.flac", "The Beatles", "Abbey Road", "Something"),
			track(
				"/m/a1.flac",
				"Alanis Morissette",
				"So-Called Chaos",
				"Out Is Through",
			),
			track(
				"/m/a0.flac",
				"Alanis Morissette",
				"So-Called Chaos",
				"Eight Easy Steps",
			),
			track("/m/b1.flac", "The Beatles", "Abbey Road", "Come Together"),
			track("/m/b3.flac", "The Beatles", "Revolver", "Taxman"),
			track("/m/c1.flac", "Various", "Hits", "Song"),
		];
		tracks[0].track_no = Some(2);
		tracks[3].track_no = Some(1);
		tracks[1].track_no = Some(2);
		tracks[2].track_no = Some(1);
		tracks[0].year = Some(1969);
		tracks[3].year = Some(1969);
		tracks[4].year = Some(1966);
		// Compilation: filed under the album artist, not the track artist.
		tracks[5].album_artist = Some("Various Artists".into());

		let index = Index::new(vec![], tracks);
		let tree = index.tree();
		let names: Vec<&str> = tree.iter().map(|a| a.name.as_str()).collect();
		// "The Beatles" sorts under B.
		assert_eq!(
			names,
			["Alanis Morissette", "The Beatles", "Various Artists"]
		);

		let beatles = &tree[1];
		let albums: Vec<&str> = beatles.albums.iter().map(|a| a.title.as_str()).collect();
		assert_eq!(albums, ["Revolver", "Abbey Road"], "albums by year");
		let abbey: Vec<String> = beatles.albums[1]
			.tracks
			.iter()
			.map(|&i| index.tracks[i].display_title())
			.collect();
		assert_eq!(abbey, ["Come Together", "Something"], "tracks by number");

		let alanis: Vec<String> = tree[0].albums[0]
			.tracks
			.iter()
			.map(|&i| index.tracks[i].display_title())
			.collect();
		assert_eq!(alanis, ["Eight Easy Steps", "Out Is Through"]);
	}

	#[test]
	fn save_load_round_trip_and_version_check() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("library.json");
		assert!(
			Index::load(&path).unwrap().tracks.is_empty(),
			"missing file is empty"
		);

		let index = Index::new(vec!["/m".into()], vec![track("/m/a.flac", "A", "B", "C")]);
		index.save(&path).unwrap();
		let loaded = Index::load(&path).unwrap();
		assert_eq!(loaded.tracks, index.tracks);
		assert_eq!(loaded.roots, index.roots);

		let mut old = index.clone();
		old.version = 0;
		old.save(&path).unwrap();
		assert!(
			Index::load(&path).unwrap().tracks.is_empty(),
			"old format discarded"
		);
	}

	/// A cache from an older version whose tracks lack fields the current `Track` requires
	/// must be discarded, not reported as broken JSON.
	#[test]
	fn old_cache_missing_new_fields_is_discarded() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("library.json");
		let old = r#"{"version":1,"roots":["/m"],"tracks":[{"path":"/m/a.flac"}]}"#;
		std::fs::write(&path, old).unwrap();
		let loaded = Index::load(&path).expect("old cache should load as empty, not fail");
		assert!(loaded.tracks.is_empty());
	}
}
