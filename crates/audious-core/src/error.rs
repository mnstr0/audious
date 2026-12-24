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

	#[error("{device} is in use{}.\n  {}", .holder.as_ref().map(|h| format!(" by {h}")).unwrap_or_default(),
		busy_advice(cfg!(any(target_os = "macos", target_os = "windows"))))]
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

/// What to do about a sound card another app holds: on Linux it's the sound server (or an app
/// playing to the card directly); on macOS and Windows an app holding it exclusively (`only_apps`).
fn busy_advice(only_apps: bool) -> &'static str {
	if only_apps {
		"Quit the other app using it exclusively, or choose another device."
	} else {
		"Stop other apps playing to it, or disable it in the sound server \
		 (pavucontrol → Configuration → profile Off)"
	}
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn busy_advice_fits_each_system() {
		assert_eq!(
			busy_advice(false),
			"Stop other apps playing to it, or disable it in the sound server (pavucontrol → \
			 Configuration → profile Off)"
		);
		assert_eq!(
			busy_advice(true),
			"Quit the other app using it exclusively, or choose another device."
		);
		let busy = Error::DeviceBusy {
			device: "USB DAC".into(),
			holder: Some("process 42".into()),
		};
		let advice = busy_advice(cfg!(any(target_os = "macos", target_os = "windows")));
		assert_eq!(
			busy.to_string(),
			format!("USB DAC is in use by process 42.\n  {advice}")
		);
	}
}
