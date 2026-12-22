//! File formats symphonia can't read, read by our own code: WavPack, Monkey's Audio, True Audio,
//! Shorten, Sun/NeXT AU and CRI ADX.
//!
//! Which formats to add came from the list Audacious plays; no code of its plugins (or of the
//! libraries they use) is copied here.
//!
//! Each format is a [`Source`]: it finds its way around the file and hands out blocks of
//! samples. [`SourceReader`] turns any `Source` into a symphonia `FormatReader`, so the rest of
//! the player can't tell these files from the others. Most of these formats are decoded right
//! here in the `Source`; [`samples::ReadySamples`] is the "decoder" that passes the result on.

mod adx;
mod ape;
mod au;
mod bits;
pub(crate) mod samples;
mod shorten;
mod tta;
mod wavpack;

use std::io::Read;
use std::sync::OnceLock;

use symphonia::core::audio::{Channels, Position};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioCodecId, AudioCodecParameters};
use symphonia::core::errors::{Error, Result, SeekErrorKind, seek_error};
use symphonia::core::formats::probe::{Probe, ProbeFormatData, ProbeableFormat, Score, Scoreable};
use symphonia::core::formats::{
	FormatInfo, FormatOptions, FormatReader, MediaInfo, SeekMode, SeekTo, SeekedTo, Track,
};
use symphonia::core::io::{MediaSource, MediaSourceStream, ReadBytes, ScopedStream};
use symphonia::core::meta::{Metadata, MetadataLog};
use symphonia::core::packet::Packet;
use symphonia::core::units::{TimeBase, Timestamp};

/// The most channels a file may have. Keeps a damaged header from asking for absurd amounts of
/// memory.
const MAX_CHANNELS: usize = 32;

/// What works out the format of a file: symphonia's own readers and ours.
pub(crate) fn probe() -> &'static Probe {
	static PROBE: OnceLock<Probe> = OnceLock::new();
	PROBE.get_or_init(|| {
		let mut probe = Probe::default();
		symphonia::default::register_enabled_formats(&mut probe);
		probe.register_format::<SourceReader<'_, wavpack::WavPack>>();
		probe.register_format::<SourceReader<'_, ape::MonkeysAudio>>();
		probe.register_format::<SourceReader<'_, tta::TrueAudio>>();
		probe.register_format::<SourceReader<'_, shorten::Shorten>>();
		probe.register_format::<SourceReader<'_, au::Au>>();
		probe.register_format::<SourceReader<'_, adx::Adx>>();
		probe
	})
}

/// One file format: how to recognise it and how to get the audio out.
///
/// The file itself is passed to each function rather than kept, which spares every format from
/// dealing with its lifetime (how long the borrowed file stays valid).
trait Source: Send + Sync + Sized + 'static {
	/// The name of the format, and the bytes its files start with.
	const PROBE_DATA: &'static [ProbeFormatData];

	/// Whether the file really is in this format, after its first bytes matched.
	fn matches(file: &mut dyn ReadBytes) -> Result<bool>;

	/// Read the header. `file` is at the bytes that identify the format.
	fn open(file: &mut MediaSourceStream<'_>) -> Result<(Self, Layout)>;

	/// The next few samples, or `None` at the end. After a decode error the next call goes on
	/// with what follows the damage.
	fn next_block(&mut self, file: &mut MediaSourceStream<'_>) -> Result<Option<Block>>;

	/// Go to `frame`, or to a block that starts at any point before it. The player skips the
	/// rest.
	fn seek(&mut self, file: &mut MediaSourceStream<'_>, frame: u64) -> Result<()>;
}

/// What a header says about the audio.
struct Layout {
	codec: AudioCodecId,
	sample_rate: u32,
	channels: Channels,
	bits_per_sample: u32,
	/// Samples per channel in the whole file, if known.
	frames: Option<u64>,
	/// The most frames a [`Block`] has.
	max_block_frames: usize,
}

/// A few samples in a row, for every channel.
struct Block {
	/// Where in the track it starts.
	start: u64,
	/// Samples per channel.
	frames: u64,
	/// The samples, one channel after the other for each frame, in the way `Layout::codec` says.
	data: Vec<u8>,
}

impl Block {
	/// A block of samples for [`samples::ReadySamples`].
	fn new(start: u64, channels: usize, samples: &[f32]) -> Self {
		Self {
			start,
			frames: (samples.len() / channels) as u64,
			data: samples.iter().flat_map(|s| s.to_le_bytes()).collect(),
		}
	}
}

/// The number that turns integer samples of `bits` bits into the range -1.0 to 1.0. An `f32`
/// holds every integer of up to 24 bits exactly, so nothing is lost for those.
fn full_scale(bits: u32) -> f64 {
	(1u64 << (bits - 1)) as f64
}

/// `sample` out of `full_scale` as a number from -1.0 to 1.0.
fn to_f32(sample: i32, full_scale: f64) -> f32 {
	(f64::from(sample) / full_scale) as f32
}

/// Speaker positions for `count` channels in the usual order.
fn channels(count: usize) -> Result<Channels> {
	if count == 0 || count > MAX_CHANNELS {
		return Err(Error::Unsupported("too many or no channels"));
	}
	let positions = Position::from_wave_channel_count(count as u32);
	Ok(positions.map_or(Channels::Discrete(count as u16), Channels::Positioned))
}

/// Check a sample rate from a header.
fn sample_rate(rate: u32) -> Result<u32> {
	if (1..=1_536_000).contains(&rate) {
		Ok(rate)
	} else {
		Err(Error::DecodeError("impossible sample rate"))
	}
}

/// How many bytes `file` has left, or `u64::MAX` if it doesn't know.
fn bytes_left(file: &MediaSourceStream<'_>) -> u64 {
	let len = file.byte_len();
	len.map_or(u64::MAX, |len| len.saturating_sub(file.pos()))
}

/// Read `len` bytes, or as many as are left. `len` may come from a damaged header, so no more
/// memory is set aside than the file can fill.
fn read_up_to(file: &mut MediaSourceStream<'_>, len: u64) -> Result<Vec<u8>> {
	let mut data = Vec::new();
	file.take(len).read_to_end(&mut data)?;
	Ok(data)
}

/// Reads a [`Source`] the way symphonia expects.
struct SourceReader<'s, S> {
	file: MediaSourceStream<'s>,
	source: S,
	media_info: MediaInfo,
	tracks: Vec<Track>,
	metadata: MetadataLog,
}

impl<'s, S: Source> SourceReader<'s, S> {
	fn new(mut file: MediaSourceStream<'s>, options: FormatOptions) -> Result<Self> {
		let (source, layout) = S::open(&mut file)?;
		let mut params = AudioCodecParameters::new();
		params
			.for_codec(layout.codec)
			.with_sample_rate(layout.sample_rate)
			.with_channels(layout.channels)
			.with_bits_per_sample(layout.bits_per_sample)
			.with_max_frames_per_packet(layout.max_block_frames as u64);

		let mut track = Track::new(0);
		track.with_codec_params(CodecParameters::Audio(params));
		if let Some(time_base) = TimeBase::try_from_recip(layout.sample_rate) {
			track.with_time_base(time_base);
		}
		if let Some(frames) = layout.frames {
			track.with_num_frames(frames).with_duration(frames.into());
		}
		Ok(Self {
			file,
			source,
			media_info: MediaInfo::from_track(&track),
			tracks: vec![track],
			// Tags in formats of their own (ID3, APE) were read while probing.
			metadata: options.external_data.metadata.unwrap_or_default(),
		})
	}

	/// The frame `to` means.
	fn wanted_frame(&self, to: SeekTo) -> Result<u64> {
		let timestamp = match to {
			SeekTo::Timestamp { ts, .. } => Some(ts),
			SeekTo::Time { time, .. } => self.tracks[0]
				.time_base
				.and_then(|time_base| time_base.calc_timestamp(time)),
		};
		let frame = timestamp.and_then(|ts| u64::try_from(ts.get()).ok());
		match (frame, self.tracks[0].num_frames) {
			(Some(frame), Some(frames)) if frame > frames => seek_error(SeekErrorKind::OutOfRange),
			(Some(frame), _) => Ok(frame),
			(None, _) => seek_error(SeekErrorKind::OutOfRange),
		}
	}
}

impl<S: Source> Scoreable for SourceReader<'_, S> {
	fn score(mut file: ScopedStream<&mut MediaSourceStream<'_>>) -> Result<Score> {
		Ok(if S::matches(&mut file)? {
			Score::Supported(255)
		} else {
			Score::Unsupported
		})
	}
}

impl<S: Source> ProbeableFormat<'_> for SourceReader<'_, S> {
	fn try_probe_new(
		file: MediaSourceStream<'_>,
		options: FormatOptions,
	) -> Result<Box<dyn FormatReader + '_>> {
		Ok(Box::new(SourceReader::<S>::new(file, options)?))
	}

	fn probe_data() -> &'static [ProbeFormatData] {
		S::PROBE_DATA
	}
}

impl<S: Source> FormatReader for SourceReader<'_, S> {
	fn format_info(&self) -> &FormatInfo {
		&S::PROBE_DATA[0].info
	}

	fn media_info(&self) -> &MediaInfo {
		&self.media_info
	}

	fn metadata(&mut self) -> Metadata<'_> {
		self.metadata.metadata()
	}

	fn tracks(&self) -> &[Track] {
		&self.tracks
	}

	fn next_packet(&mut self) -> Result<Option<Packet>> {
		loop {
			match self.source.next_block(&mut self.file) {
				Ok(Some(block)) => {
					let start = Timestamp::new(i64::try_from(block.start).unwrap_or(i64::MAX));
					return Ok(Some(Packet::new(0, start, block.frames.into(), block.data)));
				}
				Ok(None) => return Ok(None),
				// Leave out what is damaged and play on, as with the other formats.
				Err(Error::DecodeError(e)) => log::warn!("skipping damaged audio: {e}"),
				Err(e) => return Err(e),
			}
		}
	}

	fn seek(&mut self, _mode: SeekMode, to: SeekTo) -> Result<SeekedTo> {
		let frame = self.wanted_frame(to)?;
		self.source.seek(&mut self.file, frame)?;
		let timestamp = Timestamp::new(frame as i64);
		Ok(SeekedTo {
			track_id: 0,
			required_ts: timestamp,
			actual_ts: timestamp,
		})
	}

	fn into_inner<'s>(self: Box<Self>) -> MediaSourceStream<'s>
	where
		Self: 's,
	{
		self.file
	}
}
