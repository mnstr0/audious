//! `audious-core`: decoding and playback engine for the `audious` player.

#[cfg(target_os = "linux")]
pub mod alsa_out;
mod background_music;
pub mod codecs;
#[cfg(target_os = "macos")]
pub mod coreaudio_exclusive;
mod crossfade;
pub mod decode;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod device_samples;
pub mod display;
pub mod engine;
pub mod equalizer;
pub mod error;
#[cfg(target_os = "linux")]
pub mod exclusive;
pub mod extra_stereo;
pub mod format;
mod formats;
mod glide;
#[cfg(target_os = "linux")]
mod hw_volume;
mod limiter;
mod mpeg_header;
pub mod netfs;
mod ogg_chain;
pub mod output;
mod pass_timer;
pub mod physical_format;
mod preload;
mod priority;
pub mod replay_gain;
pub mod resample;
pub mod scope;
pub mod signal;
mod silence;
#[cfg(target_os = "windows")]
pub mod wasapi_exclusive;

pub use decode::{Decoder, TrackInfo};
pub use engine::{Command, Event, ExclusiveInfo, Player, PlayerConfig, PlayingIndex, RepeatMode};
pub use equalizer::EqualizerSettings;
pub use error::{Error, Result};
pub use extra_stereo::ExtraStereoSettings;
pub use format::StreamSpec;
pub use output::{DeviceCheck, OutputFormat};
pub use replay_gain::{
	AppliedGain, GainSource, MeasuredParts, ReplayGainMode, ReplayGainSettings, ReplayGainTags,
};
pub use scope::Scope;
pub use signal::SignalPath;
