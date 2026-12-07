use std::path::{Path, PathBuf};

/// Errors produced by the audio engine.
#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("failed to open {path}: {source}")]
	Open {
		path: PathBuf,
		#[source]
		source: std::io::Error,
	},

	/// The file is on a network location that can't be reached (network or server down, or
	/// the share isn't connected).
	#[error(
		"can't reach {path}: the network location seems to be offline or not connected ({source})"
	)]
	Unreachable {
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

impl Error {
	/// An error from opening `path`: [`Error::Unreachable`] if it looks like a network outage,
	/// otherwise [`Error::Open`].
	pub fn open(path: &Path, source: std::io::Error) -> Self {
		let path = path.to_owned();
		if crate::netfs::is_network_outage(&path, &source) {
			Error::Unreachable { path, source }
		} else {
			Error::Open { path, source }
		}
	}

	/// An error from reading or decoding `path`. Read failures that look like a network
	/// outage become [`Error::Unreachable`]; everything else stays a decoding error.
	pub fn read(path: &Path, err: symphonia::core::errors::Error) -> Self {
		match err {
			symphonia::core::errors::Error::IoError(source)
				if crate::netfs::is_network_outage(path, &source) =>
			{
				Error::Unreachable {
					path: path.to_owned(),
					source,
				}
			}
			other => Error::Decode(other),
		}
	}

	/// Whether this error means a network location couldn't be reached.
	pub fn is_unreachable(&self) -> bool {
		matches!(self, Error::Unreachable { .. })
	}
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
