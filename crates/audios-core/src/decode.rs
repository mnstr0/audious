//! File probing and decoding to interleaved `f32`, built on symphonia.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTag};
use symphonia::core::units::{Time, TimeBase, Timestamp};

use crate::codecs;
use crate::error::{Error, Result};
use crate::format::StreamSpec;

/// Static description of a track.
#[derive(Debug, Clone)]
pub struct TrackInfo {
	pub path: PathBuf,
	/// Container format, e.g. "FLAC", "Ogg", "RIFF WAVE".
	pub container: String,
	/// Codec, e.g. "Free Lossless Audio Codec".
	pub codec: String,
	pub spec: StreamSpec,
	pub duration: Option<Duration>,
	/// Total samples per channel (audio frames) in the track, if the file says.
	pub total_frames: Option<u64>,
	pub title: Option<String>,
	pub artist: Option<String>,
	pub album: Option<String>,
	/// All tags as raw key/value pairs.
	pub tags: Vec<(String, String)>,
}

impl TrackInfo {
	/// Title tag, or the file name if there is none.
	pub fn display_name(&self) -> String {
		match (&self.artist, &self.title) {
			(Some(a), Some(t)) => format!("{a} - {t}"),
			(None, Some(t)) => t.clone(),
			_ => self
				.path
				.file_name()
				.map(|n| n.to_string_lossy().into_owned())
				.unwrap_or_default(),
		}
	}
}

/// A chunk of decoded audio.
pub struct Chunk<'a> {
	/// Interleaved samples in `[-1.0, 1.0]`.
	pub samples: &'a [f32],
	/// Presentation time of the first frame in the chunk, if known.
	pub position: Option<Duration>,
}

/// Decodes one file into interleaved `f32` chunks.
pub struct Decoder {
	reader: Box<dyn FormatReader>,
	decoder: Box<dyn AudioDecoder>,
	track_id: u32,
	time_base: Option<TimeBase>,
	info: TrackInfo,
	buf: Vec<f32>,
	buf_pos: Option<Duration>,
	/// The first chunk is decoded during `open` to learn the true stream spec; it is handed out
	/// by the first call to `next_chunk`.
	pending: bool,
	/// After a seek, decoded audio before this timestamp is discarded for sample-accurate seeking.
	skip_until: Option<Timestamp>,
}

impl Decoder {
	pub fn open(path: impl AsRef<Path>) -> Result<Self> {
		let path = path.as_ref();
		let file = File::open(path).map_err(|source| Error::Open {
			path: path.to_owned(),
			source,
		})?;
		let mss = MediaSourceStream::new(Box::new(file), Default::default());

		let mut hint = Hint::new();
		if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
			hint.with_extension(ext);
		}

		let mut reader = symphonia::default::get_probe().probe(
			&hint,
			mss,
			FormatOptions::default(),
			MetadataOptions::default(),
		)?;

		let track = reader
			.default_track(TrackType::Audio)
			.or_else(|| reader.first_track_known_codec(TrackType::Audio))
			.ok_or(Error::NoAudioTrack)?;
		let params = track
			.codec_params
			.as_ref()
			.and_then(|p| p.audio())
			.ok_or(Error::NoAudioTrack)?
			.clone();
		let track_id = track.id;
		let time_base = track.time_base;

		let decoder =
			codecs::registry().make_audio_decoder(&params, &AudioDecoderOptions::default())?;

		let duration = match (
			track.duration,
			time_base,
			track.num_frames,
			params.sample_rate,
		) {
			(Some(d), Some(tb), _, _) => tb.calc_duration(d).map(time_to_duration),
			(_, _, Some(n), Some(rate)) => Some(Duration::from_secs_f64(n as f64 / rate as f64)),
			_ => None,
		};

		let total_frames = total_frames(track.num_frames, duration, params.sample_rate);

		let format_info = reader.format_info();
		let container = format_info.long_name.to_string();
		let codec = decoder.codec_info().long_name.to_string();

		let (title, artist, album, tags) = read_tags(reader.as_mut());

		let mut this = Decoder {
			reader,
			decoder,
			track_id,
			time_base,
			info: TrackInfo {
				path: path.to_owned(),
				container,
				codec,
				spec: StreamSpec {
					sample_rate: params.sample_rate.unwrap_or(0),
					channels: params
						.channels
						.as_ref()
						.map(|c| c.count() as u16)
						.unwrap_or(0),
					bits_per_sample: params.bits_per_sample,
				},
				duration,
				total_frames,
				title,
				artist,
				album,
				tags,
			},
			buf: Vec::new(),
			buf_pos: None,
			pending: false,
			skip_until: None,
		};

		// Decode the first packet: the decoded buffer is the authoritative source for the rate and
		// channel count (some containers don't declare them up front).
		if this.decode_next()? {
			this.pending = true;
		}
		// Some containers (e.g. ALAC in MP4) only expose the bit depth via the decoder.
		if this.info.spec.bits_per_sample.is_none() {
			this.info.spec.bits_per_sample = this.decoder.codec_params().bits_per_sample;
		}
		if this.info.spec.sample_rate == 0 || this.info.spec.channels == 0 {
			return Err(Error::Unsupported(
				"could not determine sample rate / channels".into(),
			));
		}
		Ok(this)
	}

	pub fn info(&self) -> &TrackInfo {
		&self.info
	}

	/// Decode the next chunk. Returns `None` at end of stream.
	pub fn next_chunk(&mut self) -> Result<Option<Chunk<'_>>> {
		if self.pending {
			self.pending = false;
		} else if !self.decode_next()? {
			return Ok(None);
		}
		Ok(Some(Chunk {
			samples: &self.buf,
			position: self.buf_pos,
		}))
	}

	/// Seek to `pos`. Returns the position actually reached.
	pub fn seek(&mut self, pos: Duration) -> Result<Duration> {
		let time = Time::try_from_secs_f64(pos.as_secs_f64()).unwrap_or(Time::ZERO);
		let seeked = self.reader.seek(
			SeekMode::Accurate,
			SeekTo::Time {
				time,
				track_id: Some(self.track_id),
			},
		)?;
		self.decoder.reset();
		self.pending = false;
		// The reader lands on the packet containing the target; trim up to it while decoding.
		self.skip_until = Some(seeked.required_ts);
		Ok(self.ts_to_duration(seeked.required_ts).unwrap_or(pos))
	}

	/// Decode packets until one yields audio. Returns `false` at end of stream.
	fn decode_next(&mut self) -> Result<bool> {
		loop {
			let packet = match self.reader.next_packet() {
				Ok(Some(p)) => p,
				Ok(None) => return Ok(false),
				// Chained OGG streams etc. Treat as end of this track.
				Err(SymError::ResetRequired) => return Ok(false),
				Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
					return Ok(false);
				}
				Err(e) => return Err(e.into()),
			};
			if packet.track_id != self.track_id {
				continue;
			}
			let mut pts = packet.pts;
			let decoded = match self.decoder.decode(&packet) {
				Ok(d) => d,
				// Corrupt packet: skip it and keep going.
				Err(SymError::DecodeError(e)) => {
					log::warn!("skipping undecodable packet: {e}");
					continue;
				}
				Err(SymError::IoError(e)) => {
					log::warn!("skipping packet after IO error: {e}");
					continue;
				}
				Err(e) => return Err(e.into()),
			};
			if decoded.frames() == 0 {
				continue;
			}

			let spec = decoded.spec();
			self.info.spec.sample_rate = spec.rate();
			self.info.spec.channels = spec.channels().count() as u16;

			self.buf.clear();
			decoded.copy_to_vec_interleaved(&mut self.buf);

			if let Some(target) = self.skip_until {
				let ch = self.info.spec.channels.max(1) as usize;
				let skip = self.frames_between(pts, target);
				if skip >= self.buf.len() / ch {
					continue; // entirely before the seek target
				}
				self.buf.drain(..skip * ch);
				self.skip_until = None;
				if skip > 0 {
					pts = target;
				}
			}

			self.buf_pos = self.ts_to_duration(pts);
			return Ok(true);
		}
	}

	/// Number of audio frames from `from` to `to` (0 if `to` is not after `from`).
	fn frames_between(&self, from: Timestamp, to: Timestamp) -> usize {
		let delta = to.get().saturating_sub(from.get());
		if delta <= 0 {
			return 0;
		}
		let secs = self
			.time_base
			.and_then(|tb| tb.calc_time(Timestamp::new(delta)))
			.map_or(0.0, |t| t.as_secs_f64());
		(secs * self.info.spec.sample_rate as f64).round() as usize
	}

	fn ts_to_duration(&self, ts: Timestamp) -> Option<Duration> {
		if ts.is_negative() {
			return Some(Duration::ZERO);
		}
		self.time_base
			.and_then(|tb| tb.calc_time(ts))
			.map(time_to_duration)
	}
}

/// Samples per channel in the whole track: the container's exact count when it has one,
/// otherwise worked out from the duration and sample rate.
fn total_frames(
	num_frames: Option<u64>,
	duration: Option<Duration>,
	sample_rate: Option<u32>,
) -> Option<u64> {
	num_frames.or_else(|| {
		let (d, rate) = (duration?, sample_rate?);
		Some((d.as_secs_f64() * rate as f64).round() as u64)
	})
}

fn time_to_duration(t: Time) -> Duration {
	Duration::from_secs_f64(t.as_secs_f64().max(0.0))
}

type Tags = (
	Option<String>,
	Option<String>,
	Option<String>,
	Vec<(String, String)>,
);

fn read_tags(reader: &mut dyn FormatReader) -> Tags {
	let (mut title, mut artist, mut album) = (None, None, None);
	let mut tags = Vec::new();
	let mut metadata = reader.metadata();
	let Some(rev) = metadata.skip_to_latest() else {
		return (title, artist, album, tags);
	};
	let per_track = rev.per_track.iter().flat_map(|t| t.metadata.tags.iter());
	for tag in rev.media.tags.iter().chain(per_track) {
		match &tag.std {
			Some(StandardTag::TrackTitle(v)) => title = Some(v.to_string()),
			Some(StandardTag::Artist(v)) => artist = Some(v.to_string()),
			Some(StandardTag::Album(v)) => album = Some(v.to_string()),
			_ => {}
		}
		tags.push((tag.raw.key.clone(), tag.raw.value.to_string()));
	}
	(title, artist, album, tags)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn total_frames_prefers_exact_count() {
		let d = Some(Duration::from_secs(172));
		assert_eq!(
			total_frames(Some(7_585_123), d, Some(44_100)),
			Some(7_585_123)
		);
		// No exact count: worked out from duration × rate.
		assert_eq!(total_frames(None, d, Some(44_100)), Some(7_585_200));
		assert_eq!(total_frames(None, None, Some(44_100)), None);
		assert_eq!(total_frames(None, d, None), None);
	}
}
