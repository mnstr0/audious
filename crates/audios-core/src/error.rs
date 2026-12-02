use std::path::PathBuf;

/// Errors produced by the audio engine.
#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("failed to open {path}: {source}")]
	Open {
		path: PathBuf,
		#[source]
		source: std::io::Error,
	},

	#[error("decoding error: {0}")]
	Decode(#[from] symphonia::core::errors::Error),

	#[error("no playable audio track found")]
	NoAudioTrack,

	#[error("unsupported stream: {0}")]
	Unsupported(String),

	#[error("audio device error: {0}")]
	Device(String),

	#[error("{device} is in use{}.\n  Stop other apps playing to it, or disable it in the sound server \
		(pavucontrol → Configuration → profile Off)", .holder.as_ref().map(|h| format!(" by {h}")).unwrap_or_default())]
	DeviceBusy {
		device: String,
		holder: Option<String>,
	},

	#[error("resampler error: {0}")]
	Resample(String),

	#[error("the audio engine has shut down")]
	EngineGone,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
