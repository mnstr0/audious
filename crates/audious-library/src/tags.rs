//! Reading track metadata without decoding audio.

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use audious_core::replay_gain;
use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::picture::PictureType;
use lofty::prelude::ItemKey;
use lofty::probe::Probe;
use lofty::tag::{Accessor, Tag};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result, io_err};

/// File extensions the player can decode (listed in the README).
pub const AUDIO_EXTENSIONS: &[&str] = &[
	"flac", "wav", "wave", "aif", "aiff", "aifc", "caf", "m4a", "m4b", "mp4", "alac", "mka", "mkv",
	"webm", "wv", "ape", "tta", "shn", "au", "snd", "mp3", "mp2", "mp1", "ogg", "oga", "opus",
	"aac", "adts", "adx",
];

pub fn is_audio_file(path: &Path) -> bool {
	path.extension()
		.and_then(|e| e.to_str())
		.is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// One audio file in the library.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
	pub path: PathBuf,
	/// Modification time (ns since the epoch) and size, used to detect changed files.
	pub mtime_ns: u128,
	pub size: u64,

	pub title: Option<String>,
	pub artist: Option<String>,
	pub album: Option<String>,
	pub album_artist: Option<String>,
	pub genre: Option<String>,
	pub track_no: Option<u32>,
	pub disc_no: Option<u32>,
	pub year: Option<u16>,

	pub duration_ms: u64,
	pub sample_rate: Option<u32>,
	pub bit_depth: Option<u8>,
	pub channels: Option<u8>,
	pub bitrate_kbps: Option<u32>,

	/// ReplayGain values from the file's tags, read during the scan.
	pub replay_gain: TrackReplayGain,
}

/// The ReplayGain values found in one file's tags, as stored in the library. Each is `None`
/// when the file has no such tag (or its value isn't a number).
///
/// This mirrors [`audious_core::ReplayGainTags`], which the engine uses while playing; it is a
/// separate type here so it can be saved in the library cache with serde.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TrackReplayGain {
	/// Track gain in decibels, e.g. `-6.54`.
	pub track_gain_db: Option<f32>,
	/// Loudest sample of the track, where `1.0` is full scale.
	pub track_peak: Option<f32>,
	/// Album gain in decibels.
	pub album_gain_db: Option<f32>,
	/// Loudest sample of the whole album.
	pub album_peak: Option<f32>,
}

impl From<audious_core::ReplayGainTags> for TrackReplayGain {
	fn from(tags: audious_core::ReplayGainTags) -> Self {
		Self {
			track_gain_db: tags.track_gain,
			track_peak: tags.track_peak,
			album_gain_db: tags.album_gain,
			album_peak: tags.album_peak,
		}
	}
}

impl From<TrackReplayGain> for audious_core::ReplayGainTags {
	fn from(gain: TrackReplayGain) -> Self {
		Self {
			track_gain: gain.track_gain_db,
			track_peak: gain.track_peak,
			album_gain: gain.album_gain_db,
			album_peak: gain.album_peak,
		}
	}
}

impl Track {
	/// Title tag, or the file name without extension.
	pub fn display_title(&self) -> String {
		self.title.clone().unwrap_or_else(|| {
			self.path
				.file_stem()
				.map(|s| s.to_string_lossy().into_owned())
				.unwrap_or_default()
		})
	}

	pub fn display_artist(&self) -> &str {
		self.artist
			.as_deref()
			.or(self.album_artist.as_deref())
			.unwrap_or("Unknown Artist")
	}

	/// The artist an album is filed under: album artist, else track artist.
	pub fn library_artist(&self) -> &str {
		self.album_artist
			.as_deref()
			.or(self.artist.as_deref())
			.unwrap_or("Unknown Artist")
	}

	pub fn display_album(&self) -> &str {
		self.album.as_deref().unwrap_or("Unknown Release")
	}

	pub fn duration(&self) -> Duration {
		Duration::from_millis(self.duration_ms)
	}
}

/// File modification time (ns) and size.
fn file_stamp(path: &Path) -> Result<(u128, u64)> {
	let meta = std::fs::metadata(path).map_err(io_err(path))?;
	Ok(stamp_of(&meta))
}

/// Modification time (ns) and size from a file's already-fetched `meta`. The library scan
/// and [`read_track`] both use this, so an unchanged file always gets the same stamp.
pub(crate) fn stamp_of(meta: &std::fs::Metadata) -> (u128, u64) {
	let mtime = meta
		.modified()
		.ok()
		.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
		.map_or(0, |d| d.as_nanos());
	(mtime, meta.len())
}

/// Read a track's tags and stream properties.
///
/// Uses lofty (tags only, no audio decoding). Files lofty can't parse fall back to the decoder's
/// probe. Missing artist/album tags are inferred from the `Artist/Album/file` folder layout.
pub fn read_track(path: &Path) -> Result<Track> {
	let (mtime_ns, size) = file_stamp(path)?;
	let mut track = Track {
		path: path.to_owned(),
		mtime_ns,
		size,
		title: None,
		artist: None,
		album: None,
		album_artist: None,
		genre: None,
		track_no: None,
		disc_no: None,
		year: None,
		duration_ms: 0,
		sample_rate: None,
		bit_depth: None,
		channels: None,
		bitrate_kbps: None,
		replay_gain: Default::default(),
	};

	let options = ParseOptions::new().read_cover_art(false);
	let parsed = (|| -> std::result::Result<_, String> {
		let probe = Probe::open(path).map_err(|e| e.to_string())?;
		let probe = probe
			.options(options)
			.guess_file_type()
			.map_err(|e| e.to_string())?;
		probe.read().map_err(|e| e.to_string())
	})();
	match parsed {
		Ok(file) => {
			let props = file.properties();
			track.duration_ms = props.duration().as_millis() as u64;
			track.sample_rate = props.sample_rate();
			track.bit_depth = props.bit_depth();
			track.channels = props.channels();
			track.bitrate_kbps = props.audio_bitrate().or(props.overall_bitrate());
			if let Some(tag) = file.primary_tag().or(file.first_tag()) {
				apply_tag(&mut track, tag);
			}
			track.replay_gain = read_replay_gain(file.tags());
			// Several recordings joined into one file: lofty gets the length wrong.
			if matches!(file.file_type(), FileType::Opus | FileType::Vorbis)
				&& let Some(info) = audious_core::decode::chained_ogg_info(path)
			{
				track.duration_ms = info.duration.map_or(0, |d| d.as_millis() as u64);
				track.bitrate_kbps = info.bitrate_kbps;
			}
		}
		Err(lofty_err) => {
			// Fall back to symphonia, which reads some formats lofty doesn't (e.g. MKA, CAF, True
			// Audio).
			let dec = audious_core::Decoder::open(path).map_err(|e| Error::Tags {
				path: path.to_owned(),
				message: format!("{lofty_err}; {e}"),
			})?;
			let info = dec.info();
			track.duration_ms = info.duration.map_or(0, |d| d.as_millis() as u64);
			track.sample_rate = Some(info.spec.sample_rate);
			track.bit_depth = info.spec.bits_per_sample.map(|b| b as u8);
			track.channels = Some(info.spec.channels as u8);
			track.bitrate_kbps = info.bitrate_kbps;
			track.title = info.title.clone();
			track.artist = info.artist.clone();
			track.album = info.album.clone();
			track.replay_gain = info.replay_gain.into();
			apply_raw_tags(&mut track, &info.tags);
		}
	}

	infer_from_folders(&mut track);
	Ok(track)
}

fn apply_tag(track: &mut Track, tag: &Tag) {
	let text = |s: Option<std::borrow::Cow<'_, str>>| {
		s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
	};
	track.title = text(tag.title());
	track.artist = text(tag.artist());
	track.album = text(tag.album());
	track.genre = text(tag.genre());
	track.album_artist = tag
		.get_string(ItemKey::AlbumArtist)
		.map(|s| s.trim().to_string())
		.filter(|s| !s.is_empty());
	track.track_no = tag.track();
	track.disc_no = tag.disk();
	track.year = tag.date().map(|d| d.year).filter(|y| *y > 0);
}

/// Fill in the less common tags from raw names and values, as the decoder's tag reader gives them.
/// The names are those of ID3v2 and of APE tags.
fn apply_raw_tags(track: &mut Track, tags: &[(String, String)]) {
	let text = |names: &[&str]| {
		let is_wanted = |key: &str| names.iter().any(|name| key.eq_ignore_ascii_case(name));
		let (_, value) = tags.iter().find(|(key, _)| is_wanted(key))?;
		let value = value.trim();
		(!value.is_empty()).then(|| value.to_string())
	};
	// "3/12" is number 3 of 12, and "1994-05-31" is in 1994.
	let number = |names: &[&str]| -> Option<u32> {
		let value = text(names)?;
		let digits = value.split(|c: char| !c.is_ascii_digit()).next()?;
		digits.parse().ok().filter(|&number| number > 0)
	};
	track.genre = text(&["TCON", "Genre"]);
	track.album_artist = text(&["TPE2", "Album Artist", "AlbumArtist"]);
	track.track_no = number(&["TRCK", "Track", "TrackNumber"]);
	track.disc_no = number(&["TPOS", "Disc", "DiscNumber"]);
	track.year = number(&["TDRC", "TYER", "Year", "Date"]).and_then(|year| year.try_into().ok());
}

/// Read the ReplayGain tags, looking through every tag block in the file.
///
/// A file can carry more than one tag block (an MP3 often has both ID3v2 and APE), and the
/// scanner that wrote ReplayGain may have used one that isn't the primary block, so each value
/// is taken from the first block that has it. Opus's own R128 gain tags win over ordinary ones,
/// as they do when the file is played.
fn read_replay_gain(tags: &[Tag]) -> TrackReplayGain {
	let value = |key: ItemKey| tags.iter().find_map(|tag| tag.get_string(key));
	let r128 = |key: ItemKey| value(key).and_then(replay_gain::parse_r128_gain);
	let gain = |key: ItemKey| value(key).and_then(replay_gain::parse_gain);
	TrackReplayGain {
		track_gain_db: r128(ItemKey::R128TrackGain).or(gain(ItemKey::ReplayGainTrackGain)),
		track_peak: value(ItemKey::ReplayGainTrackPeak).and_then(replay_gain::parse_peak),
		album_gain_db: r128(ItemKey::R128AlbumGain).or(gain(ItemKey::ReplayGainAlbumGain)),
		album_peak: value(ItemKey::ReplayGainAlbumPeak).and_then(replay_gain::parse_peak),
	}
}

/// Fill missing artist/album from an `.../Artist/Album/file` layout.
fn infer_from_folders(track: &mut Track) {
	let album_dir = track.path.parent();
	let artist_dir = album_dir.and_then(Path::parent);
	let name = |p: Option<&Path>| {
		p.and_then(|p| p.file_name())
			.map(|n| n.to_string_lossy().into_owned())
	};
	if track.album.is_none() {
		track.album = name(album_dir);
	}
	if track.artist.is_none() && track.album_artist.is_none() {
		track.artist = name(artist_dir);
	}
}

/// Album artwork.
#[derive(Debug, Clone)]
pub struct CoverArt {
	pub data: Vec<u8>,
	pub mime: Option<String>,
}

/// Cover art for a track: the embedded front cover (or any embedded picture), else an image file
/// in the track's folder (`cover.jpg`, `folder.png`, … or the only image there).
pub fn cover_art(path: &Path) -> Option<CoverArt> {
	if let Ok(file) = Probe::open(path).and_then(|p| p.read()) {
		let pictures = file.tags().iter().flat_map(|t| t.pictures());
		let best = pictures
			.clone()
			.find(|p| p.pic_type() == PictureType::CoverFront)
			.or_else(|| pictures.clone().next());
		if let Some(pic) = best {
			return Some(CoverArt {
				data: pic.data().to_vec(),
				mime: pic.mime_type().map(|m| m.as_str().to_string()),
			});
		}
	}
	folder_image(path.parent()?)
}

fn folder_image(dir: &Path) -> Option<CoverArt> {
	let chosen = folder_image_path(dir)?;
	let mime = match chosen.extension()?.to_str()?.to_ascii_lowercase().as_str() {
		"png" => "image/png",
		"webp" => "image/webp",
		_ => "image/jpeg",
	};
	Some(CoverArt {
		data: std::fs::read(&chosen).ok()?,
		mime: Some(mime.into()),
	})
}

/// The image file in `dir` to use as album art: `cover`/`folder`/`front`/`album`, else the
/// first image by name.
fn folder_image_path(dir: &Path) -> Option<PathBuf> {
	let is_image = |p: &Path| {
		p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
			matches!(
				e.to_ascii_lowercase().as_str(),
				"jpg" | "jpeg" | "png" | "webp"
			)
		})
	};
	let mut images: Vec<PathBuf> = std::fs::read_dir(dir)
		.ok()?
		.filter_map(|e| e.ok().map(|e| e.path()))
		.filter(|p| is_image(p))
		.collect();
	images.sort();
	const PREFERRED: &[&str] = &["cover", "folder", "front", "album"];
	// Go through the names in priority order, so `cover.jpg` wins over `Folder.jpg` (which is
	// often a small thumbnail) no matter how the files sort.
	let has_stem = |p: &&PathBuf, wanted: &str| {
		p.file_stem()
			.and_then(|s| s.to_str())
			.is_some_and(|s| s.eq_ignore_ascii_case(wanted))
	};
	let chosen = PREFERRED
		.iter()
		.find_map(|wanted| images.iter().find(|p| has_stem(p, wanted)))
		.or(images.first())?;
	Some(chosen.clone())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn test_file(name: &str) -> Option<PathBuf> {
		let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
			.join("../../test-audio")
			.join(name);
		p.exists().then_some(p)
	}

	#[test]
	fn reads_stream_properties() {
		let cases = [
			("flac_24_96k.flac", 96_000, Some(24)),
			("wav_24_192k.wav", 192_000, Some(24)),
			("mp3_320_44k.mp3", 44_100, None),
			("opus_48k.opus", 48_000, None),
			// lofty can't read MKA; exercised via the decoder fallback.
			("mkv_24_96k.mka", 96_000, Some(24)),
		];
		for (name, rate, bits) in cases {
			let Some(path) = test_file(name) else {
				eprintln!("skipping: run scripts/gen-test-audio.sh");
				return;
			};
			let t = read_track(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
			assert_eq!(t.sample_rate, Some(rate), "{name}");
			if bits.is_some() {
				assert_eq!(t.bit_depth, bits, "{name}");
			}
			// Matroska doesn't declare a duration up front; it's left unknown rather than
			// decoding the whole file during a scan.
			if !name.ends_with(".mka") {
				assert!(
					t.duration_ms.abs_diff(5000) < 100,
					"{name}: {} ms",
					t.duration_ms
				);
			}
		}
	}

	#[test]
	fn reads_the_formats_our_own_decoders_play() {
		let cases = [
			("wavpack_24_96k.wv", 96_000, Some(24)),
			("tta_16_44k.tta", 44_100, Some(16)),
			("au_24_96k.au", 96_000, Some(24)),
			("adx_44k.adx", 44_100, Some(16)),
		];
		for (name, rate, bits) in cases {
			let Some(path) = test_file(name) else {
				eprintln!("skipping: run scripts/gen-test-audio.sh");
				return;
			};
			assert!(is_audio_file(&path), "{name}");
			let t = read_track(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
			assert_eq!((t.sample_rate, t.bit_depth), (Some(rate), bits), "{name}");
			assert!(
				t.duration_ms.abs_diff(5000) < 10,
				"{name}: {} ms",
				t.duration_ms
			);
		}
	}

	#[test]
	fn reads_raw_tags() {
		let tags = [
			("TRCK", "3/12"),
			("Disc", "2"),
			("TDRC", "1994-05-31"),
			("genre", " Rock "),
			("ALBUM ARTIST", ""),
		];
		let tags = tags.map(|(key, value)| (key.to_string(), value.to_string()));
		let mut track = Track::default();
		apply_raw_tags(&mut track, &tags);
		assert_eq!((track.track_no, track.disc_no), (Some(3), Some(2)));
		assert_eq!(track.year, Some(1994));
		assert_eq!(track.genre.as_deref(), Some("Rock"));
		assert_eq!(track.album_artist, None);
	}

	#[test]
	fn chained_ogg_files_have_their_full_length() {
		for name in ["chained_48k.opus", "chained_vorbis_48k.ogg"] {
			let Some(path) = test_file(name) else {
				eprintln!("skipping: run scripts/gen-test-audio.sh");
				return;
			};
			let track = read_track(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
			assert_eq!(track.duration_ms, 10_000, "{name}");
		}
	}

	#[test]
	fn infers_artist_and_album_from_folders() {
		let mut t = Track {
			path: "/music/Alanis Morissette/So-Called Chaos/01.flac".into(),
			..Default::default()
		};
		infer_from_folders(&mut t);
		assert_eq!(t.display_artist(), "Alanis Morissette");
		assert_eq!(t.display_album(), "So-Called Chaos");
		assert_eq!(t.display_title(), "01");
	}

	#[test]
	fn reads_replay_gain_tags() {
		use lofty::tag::TagType;
		let mut tag = Tag::new(TagType::VorbisComments);
		tag.insert_text(ItemKey::ReplayGainTrackGain, "-6.54 dB".into());
		tag.insert_text(ItemKey::ReplayGainTrackPeak, "0.988547".into());
		tag.insert_text(ItemKey::ReplayGainAlbumGain, "+1.20 dB".into());
		tag.insert_text(ItemKey::ReplayGainAlbumPeak, "not a number".into());
		let gain = read_replay_gain(&[tag]);
		assert_eq!(gain.track_gain_db, Some(-6.54));
		assert_eq!(gain.track_peak, Some(0.988547));
		assert_eq!(gain.album_gain_db, Some(1.2));
		assert_eq!(gain.album_peak, None, "unreadable values are skipped");
	}

	#[test]
	fn reads_replay_gain_from_any_tag_block() {
		use lofty::tag::TagType;
		// An MP3 whose ID3v2 block has no ReplayGain, but whose APE block does.
		let id3 = Tag::new(TagType::Id3v2);
		let mut ape = Tag::new(TagType::Ape);
		ape.insert_text(ItemKey::ReplayGainTrackGain, "-3 dB".into());
		let gain = read_replay_gain(&[id3, ape]);
		assert_eq!(gain.track_gain_db, Some(-3.0));
		assert_eq!(gain.album_gain_db, None);
	}

	#[test]
	fn scan_picks_up_replay_gain_written_to_a_file() {
		use lofty::config::WriteOptions;
		use lofty::tag::TagExt;
		let Some(source) = test_file("flac_24_96k.flac") else {
			eprintln!("skipping: run scripts/gen-test-audio.sh");
			return;
		};
		let dir = tempfile::tempdir().expect("create temp dir");
		let path = dir.path().join("tagged.flac");
		std::fs::copy(&source, &path).expect("copy test file");

		let mut tag = Tag::new(lofty::tag::TagType::VorbisComments);
		tag.insert_text(ItemKey::ReplayGainTrackGain, "-7.25 dB".into());
		tag.insert_text(ItemKey::ReplayGainAlbumPeak, "0.5".into());
		tag.save_to_path(&path, WriteOptions::default())
			.expect("write tags");

		let track = read_track(&path).expect("read tagged file");
		assert_eq!(track.replay_gain.track_gain_db, Some(-7.25));
		assert_eq!(track.replay_gain.album_peak, Some(0.5));
		assert_eq!(track.replay_gain.track_peak, None);
	}

	/// The library and the player read tags with different crates, so check that both understand
	/// Opus's own gain tags, and let them win over an ordinary gain tag in the same file.
	#[test]
	fn opus_r128_gain_is_read_by_the_library_and_the_player() {
		use lofty::config::WriteOptions;
		use lofty::tag::TagExt;
		let Some(source) = test_file("opus_48k.opus") else {
			eprintln!("skipping: run scripts/gen-test-audio.sh");
			return;
		};
		let dir = tempfile::tempdir().expect("create temp dir");
		let path = dir.path().join("tagged.opus");
		std::fs::copy(&source, &path).expect("copy test file");

		let mut tag = Tag::new(lofty::tag::TagType::VorbisComments);
		tag.insert_text(ItemKey::R128TrackGain, "-2560".into());
		tag.insert_text(ItemKey::R128AlbumGain, "-1280".into());
		tag.insert_text(ItemKey::ReplayGainTrackGain, "-1.00 dB".into());
		tag.save_to_path(&path, WriteOptions::default())
			.expect("write tags");

		let expected = TrackReplayGain {
			track_gain_db: Some(-5.0),
			album_gain_db: Some(0.0),
			..Default::default()
		};
		let track = read_track(&path).expect("read tagged file");
		assert_eq!(track.replay_gain, expected, "library");
		let player = audious_core::Decoder::open(&path).expect("open tagged file");
		let played: TrackReplayGain = player.info().replay_gain.into();
		assert_eq!(played, expected, "player");
	}

	#[test]
	fn folder_image_prefers_cover_over_a_thumbnail() {
		let dir = tempfile::tempdir().expect("create temp dir");
		// `Folder.jpg` sorts before `cover.jpg` (uppercase first) but is only a thumbnail.
		for name in ["AlbumArtSmall.jpg", "Folder.jpg", "cover.jpg"] {
			std::fs::write(dir.path().join(name), b"x").expect("write image");
		}
		let chosen = folder_image_path(dir.path()).expect("an image is found");
		assert_eq!(
			chosen.file_name().and_then(|n| n.to_str()),
			Some("cover.jpg")
		);
	}

	#[test]
	fn folder_image_falls_back_to_the_first_image() {
		let dir = tempfile::tempdir().expect("create temp dir");
		for name in ["b.png", "a.jpg"] {
			std::fs::write(dir.path().join(name), b"x").expect("write image");
		}
		let chosen = folder_image_path(dir.path()).expect("an image is found");
		assert_eq!(chosen.file_name().and_then(|n| n.to_str()), Some("a.jpg"));
	}

	#[test]
	fn audio_extensions() {
		assert!(is_audio_file(Path::new("a/b.FLAC")));
		assert!(is_audio_file(Path::new("x.opus")));
		assert!(!is_audio_file(Path::new("cover.jpg")));
		assert!(!is_audio_file(Path::new("noext")));
	}
}
