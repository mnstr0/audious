//! The library index: every known track, cached on disk, plus the Artist → Album tree.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::paths::{parse_json, read_if_exists, write_json};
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

/// A release (album) together with its artist, for the release finder (Ctrl+Shift+F).
/// `tracks` are indices into [`Index::tracks`], in play order.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
	pub title: String,
	pub artist: String,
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
		let Some(text) = read_if_exists(path)? else {
			return Ok(Self::default());
		};
		match parse_json::<Self>(path, &text) {
			Ok(index) if index.version == INDEX_VERSION => Ok(index),
			full => {
				// Not today's format, or unreadable. Only the version tells which: an older
				// cache may lack fields today's `Track` requires, so it gets rebuilt rather than
				// reported as an error.
				let header: CacheHeader = parse_json(path, &text)?;
				if header.version != INDEX_VERSION {
					log::info!("library cache format changed; rebuilding");
					return Ok(Self::default());
				}
				full
			}
		}
	}

	pub fn save(&self, path: &Path) -> Result<()> {
		write_json(path, self)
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
				// By year (undated albums after dated ones), then title. Each album's key is
				// worked out once, not on every comparison.
				albums.sort_by_cached_key(|a| (a.year.unwrap_or(u16::MAX), sort_key(&a.title)));
				ArtistNode { name, albums }
			})
			.collect()
	}

	/// Every release in the library, in the same order as the library tree (by artist, then
	/// year). A release belongs to the artist the library files it under, so a compilation
	/// shows up once, under its album artist.
	pub fn releases(&self) -> Vec<Release> {
		self.tree()
			.into_iter()
			.flat_map(|artist| {
				let name = artist.name;
				artist.albums.into_iter().map(move |album| Release {
					title: album.title,
					// Each of the artist's albums needs its own copy of the name.
					artist: name.clone(),
					year: album.year,
					tracks: album.tracks,
				})
			})
			.collect()
	}
}

/// Whether `tracks` all belong to one release: the same artist and title, compared the way
/// [`Index::tree`] groups them. `false` if there are none, or if any has no release title.
pub fn is_one_release<'a>(tracks: impl IntoIterator<Item = &'a Track>) -> bool {
	let release = |t: &Track| {
		let title = t.album.as_ref()?.to_lowercase();
		Some((sort_key(t.library_artist()), title))
	};
	let mut tracks = tracks.into_iter();
	let Some(first) = tracks.next().and_then(release) else {
		return false;
	};
	tracks.all(|t| release(t).as_ref() == Some(&first))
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
			title: Some(title.into()),
			artist: Some(artist.into()),
			album: Some(album.into()),
			duration_ms: 1000,
			sample_rate: Some(44_100),
			bit_depth: Some(16),
			channels: Some(2),
			..Default::default()
		}
	}

	#[test]
	fn one_release_needs_the_same_artist_and_title() {
		let come = track("/m/1.flac", "The Beatles", "Abbey Road", "Come Together");
		let sun = track("/m/2.flac", "Beatles", "abbey road", "Here Comes the Sun");
		let taxman = track("/m/3.flac", "The Beatles", "Revolver", "Taxman");
		let cover = track("/m/4.flac", "Someone Else", "Abbey Road", "Something");
		assert!(is_one_release([&come]));
		assert!(is_one_release([&come, &sun]), "spelled differently");
		assert!(!is_one_release([&come, &sun, &taxman]), "another title");
		assert!(!is_one_release([&come, &cover]), "another artist");
		assert!(!is_one_release([]), "no tracks");

		let mut untitled = come.clone();
		untitled.album = None;
		assert!(!is_one_release([&untitled, &untitled]), "no release title");

		// A compilation: different artists, one album artist.
		let mut a = track("/m/5.flac", "One", "Hits", "Song");
		let mut b = track("/m/6.flac", "Two", "Hits", "Tune");
		a.album_artist = Some("Various Artists".into());
		b.album_artist = Some("Various Artists".into());
		assert!(is_one_release([&a, &b]), "compilation");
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
	fn releases_list_every_album_with_its_artist_in_tree_order() {
		let index = Index::new(
			vec![],
			vec![
				track("/m/b1.flac", "The Beatles", "Abbey Road", "Come Together"),
				track(
					"/m/a1.flac",
					"Alanis Morissette",
					"Jagged Little Pill",
					"You",
				),
				track("/m/b2.flac", "The Beatles", "Revolver", "Taxman"),
				track("/m/b3.flac", "The Beatles", "Abbey Road", "Something"),
			],
		);
		let releases = index.releases();
		let summary: Vec<(&str, &str, usize)> = releases
			.iter()
			.map(|r| (r.title.as_str(), r.artist.as_str(), r.tracks.len()))
			.collect();
		assert_eq!(
			summary,
			[
				("Jagged Little Pill", "Alanis Morissette", 1),
				("Abbey Road", "The Beatles", 2),
				("Revolver", "The Beatles", 1),
			]
		);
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

	#[test]
	fn current_cache_that_cannot_be_read_is_an_error() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("library.json");
		let broken = format!(r#"{{"version":{INDEX_VERSION},"roots":[],"tracks":[{{"path":5}}]}}"#);
		std::fs::write(&path, broken).unwrap();
		assert!(Index::load(&path).is_err());
	}
}
