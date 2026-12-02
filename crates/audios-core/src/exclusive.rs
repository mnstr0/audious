//! Exclusive access to an ALSA sound card (Linux).
//!
//! Playing to a card's raw `hw:` device bypasses the sound server entirely: no mixing, no
//! resampling, and the DAC switches its clock to each file's rate. A `hw:` device has a single
//! owner, though, and PipeWire normally holds it. [`PipewireRelease`] asks PipeWire to let go of
//! the card for the duration of playback and hands it back afterwards.

use std::fmt;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::output::{OutputFormat, SampleFormat};

/// An ALSA sound card, as listed in `/proc/asound/cards`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
	pub index: u32,
	/// Short id, e.g. `USB`.
	pub id: String,
	/// Long name, e.g. `Schiit Bifrost 2 Unison USB`.
	pub name: String,
}

impl Card {
	/// The cpal id of the card's first raw playback device. Must be matched exactly, since a
	/// substring would also hit the converting `plughw:` device.
	pub fn hw_device_id(&self) -> String {
		format!("alsa:hw:CARD={},DEV=0", self.index)
	}
}

impl fmt::Display for Card {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{} (hw:CARD={},DEV=0)", self.name, self.index)
	}
}

/// A process holding a sound card's playback device open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
	pub pid: u32,
	pub name: String,
}

impl fmt::Display for Holder {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{} (pid {})", self.name, self.pid)
	}
}

/// All sound cards in the system.
pub fn cards() -> Result<Vec<Card>> {
	let text = std::fs::read_to_string("/proc/asound/cards")
		.map_err(|e| Error::Device(format!("cannot read /proc/asound/cards: {e}")))?;
	Ok(parse_cards(&text))
}

/// Parse `/proc/asound/cards`. Each card has a header line
/// ` 2 [USB            ]: USB-Audio - Schiit Bifrost 2 Unison USB` followed by a detail line.
fn parse_cards(text: &str) -> Vec<Card> {
	text.lines()
		.filter_map(|line| {
			let (index, rest) = line.trim_start().split_once(' ')?;
			let index = index.parse().ok()?;
			let rest = rest.trim_start().strip_prefix('[')?;
			let (id, rest) = rest.split_once(']')?;
			let name = rest.split_once(" - ").map_or(rest, |(_, n)| n).trim();
			Some(Card {
				index,
				id: id.trim().to_string(),
				name: name.to_string(),
			})
		})
		.collect()
}

/// Find a card by index (`2`), id (`USB`), or a case-insensitive substring of its id or name
/// (`bifrost`).
pub fn resolve_card(selector: &str) -> Result<Card> {
	let cards = cards()?;
	let sel = selector.trim();
	let lower = sel.to_lowercase();
	let found = cards
		.iter()
		.find(|c| c.index.to_string() == sel || c.id == sel)
		.or_else(|| {
			cards.iter().find(|c| {
				c.id.to_lowercase().contains(&lower) || c.name.to_lowercase().contains(&lower)
			})
		});
	found.cloned().ok_or_else(|| {
		let list: Vec<String> = cards
			.iter()
			.map(|c| format!("  {} [{}] {}", c.index, c.id, c.name))
			.collect();
		Error::Device(format!(
			"no sound card matching '{sel}'. Available cards:\n{}",
			list.join("\n")
		))
	})
}

/// The process currently holding the card's playback device, if any.
pub fn holder(card_index: u32) -> Option<Holder> {
	let status =
		std::fs::read_to_string(format!("/proc/asound/card{card_index}/pcm0p/sub0/status")).ok()?;
	// ALSA records the opening *thread*; report the process it belongs to.
	let tid = parse_owner_pid(&status)?;
	let pid = std::fs::read_to_string(format!("/proc/{tid}/status"))
		.ok()
		.and_then(|s| parse_tgid(&s))
		.unwrap_or(tid);
	let name = std::fs::read_to_string(format!("/proc/{pid}/comm"))
		.map(|s| s.trim().to_string())
		.unwrap_or_else(|_| "unknown".into());
	Some(Holder { pid, name })
}

/// Extract `owner_pid` from an ALSA substream status file (`closed` when nobody holds it).
fn parse_owner_pid(status: &str) -> Option<u32> {
	parse_field(status, "owner_pid")
}

/// Extract the process id (`Tgid`) from a `/proc/<tid>/status` file.
fn parse_tgid(status: &str) -> Option<u32> {
	parse_field(status, "Tgid")
}

fn parse_field(text: &str, key: &str) -> Option<u32> {
	text.lines().find_map(|line| {
		let (k, value) = line.split_once(':')?;
		(k.trim() == key)
			.then(|| value.trim().parse().ok())
			.flatten()
	})
}

/// The settings a card's playback device is running with right now, as reported by the kernel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HwParams {
	/// ALSA's name for the sample format, e.g. `S32_LE`.
	pub format: String,
	pub channels: u16,
	/// Sample rate in Hz.
	pub rate: u32,
}

impl HwParams {
	/// True if the card runs with exactly the rate, channel count and sample format of `format`.
	pub fn matches(&self, format: &OutputFormat) -> bool {
		// The byte order (`_LE` / `_BE`) is the driver's business; the sample layout is ours.
		let layout = self
			.format
			.strip_suffix("_LE")
			.or_else(|| self.format.strip_suffix("_BE"))
			.unwrap_or(&self.format);
		self.rate == format.sample_rate
			&& self.channels == format.channels
			&& alsa_layout(format.sample_format) == Some(layout)
	}
}

impl fmt::Display for HwParams {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			f,
			"{} Hz / {} ch / {}",
			self.rate, self.channels, self.format
		)
	}
}

/// ALSA's name, without the byte order, for each sample format we open devices with.
fn alsa_layout(format: SampleFormat) -> Option<&'static str> {
	match format {
		SampleFormat::I16 => Some("S16"),
		// 24 bits stored in 4 bytes. (Packed 3-byte samples are called `S24_3LE`.)
		SampleFormat::I24 => Some("S24"),
		SampleFormat::I32 => Some("S32"),
		SampleFormat::F32 => Some("FLOAT"),
		_ => None,
	}
}

/// What the kernel says the card's playback device is set to. `None` if the device is closed,
/// not configured yet, or the report can't be read.
pub fn hw_params(card_index: u32) -> Option<HwParams> {
	let text = std::fs::read_to_string(format!(
		"/proc/asound/card{card_index}/pcm0p/sub0/hw_params"
	))
	.ok()?;
	parse_hw_params(&text)
}

/// Parse an ALSA `hw_params` report: `key: value` lines, or just `closed` when nobody has the
/// device open.
fn parse_hw_params(text: &str) -> Option<HwParams> {
	// The rate line reads `rate: 44100 (44100/1)`; the first number is the rate in Hz.
	let rate = text_field(text, "rate")?
		.split_whitespace()
		.next()?
		.parse()
		.ok()?;
	Some(HwParams {
		format: text_field(text, "format")?,
		channels: text_field(text, "channels")?.parse().ok()?,
		rate,
	})
}

/// The text after `key:` on the first line that starts with it.
fn text_field(text: &str, key: &str) -> Option<String> {
	text.lines().find_map(|line| {
		let (k, value) = line.split_once(':')?;
		(k.trim() == key).then(|| value.trim().to_string())
	})
}

/// What was done to get the sound server off the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseMethod {
	/// The card's sink was suspended (nothing else was using it).
	SinkSuspended { sink: String },
	/// Apps kept the sink busy, so the card's profile was switched off. Their audio moves to
	/// another output until the profile is restored.
	ProfileOff { card: String, previous: String },
}

/// While alive, keeps the sound server (PipeWire/PulseAudio) off a card so we can open its raw
/// device. Dropping it restores the previous state.
pub struct PipewireRelease {
	method: ReleaseMethod,
	sink: String,
	default_sink: Option<String>,
}

impl PipewireRelease {
	/// Ask the sound server (via `pactl`) to release `card`.
	///
	/// First suspends the card's sink. Apps with open streams (editors, browsers, games) make
	/// the server resume it straight away, so if the device is still busy the card's profile
	/// is switched to `off` instead. Returns `None` if no sink uses the card.
	pub fn acquire(card: &Card) -> Option<Self> {
		let sink = find_sink(card.index)?;
		let default_sink = pactl_output(&["get-default-sink"]).map(|s| s.trim().to_string());

		log::info!("suspending sound server sink {sink}");
		let mut guard = Self {
			method: ReleaseMethod::SinkSuspended { sink: sink.clone() },
			sink: sink.clone(),
			default_sink,
		};
		if pactl(&["suspend-sink", &sink, "1"]) && wait_free(card.index, 300) {
			return Some(guard);
		}

		// Something keeps the sink awake: take the whole card away from the server.
		let Some((card_name, previous)) = find_card_profile(card.index) else {
			return Some(guard);
		};
		log::info!("switching card {card_name} profile {previous} -> off");
		if pactl(&["set-card-profile", &card_name, "off"]) {
			guard.method = ReleaseMethod::ProfileOff {
				card: card_name,
				previous,
			};
			wait_free(card.index, 2000);
		}
		Some(guard)
	}

	pub fn method(&self) -> &ReleaseMethod {
		&self.method
	}

	/// The sink that now receives other apps' audio, if it changed.
	pub fn current_default_sink(&self) -> Option<String> {
		pactl_output(&["get-default-sink"]).map(|s| s.trim().to_string())
	}
}

impl Drop for PipewireRelease {
	fn drop(&mut self) {
		match &self.method {
			ReleaseMethod::SinkSuspended { sink } => {
				log::info!("resuming sound server sink {sink}");
				pactl(&["suspend-sink", sink, "0"]);
			}
			ReleaseMethod::ProfileOff { card, previous } => {
				log::info!("restoring card {card} profile {previous}");
				pactl(&["set-card-profile", card, previous]);
				// The sink is recreated asynchronously; wait for it before restoring the default.
				let deadline = Instant::now() + Duration::from_millis(2000);
				while find_sink_by_name(&self.sink).is_none() && Instant::now() < deadline {
					std::thread::sleep(Duration::from_millis(50));
				}
				if let Some(default) = &self.default_sink {
					pactl(&["set-default-sink", default]);
				}
			}
		}
	}
}

/// Poll until nobody holds the card's playback device. Returns whether it became free.
fn wait_free(card_index: u32, timeout_ms: u64) -> bool {
	let deadline = Instant::now() + Duration::from_millis(timeout_ms);
	loop {
		if holder(card_index).is_none() {
			return true;
		}
		if Instant::now() >= deadline {
			return false;
		}
		std::thread::sleep(Duration::from_millis(20));
	}
}

fn pactl_json(what: &str) -> Option<Vec<serde_json::Value>> {
	let out = pactl_output(&["-f", "json", "list", what])?;
	serde_json::from_str::<serde_json::Value>(&out)
		.ok()?
		.as_array()
		.cloned()
}

/// Whether `entry` (a pactl sink or card) belongs to ALSA card `index`.
fn is_alsa_card(entry: &serde_json::Value, index: u32) -> bool {
	entry
		.get("properties")
		.and_then(|p| p.get("alsa.card").or_else(|| p.get("api.alsa.card")))
		.and_then(|v| v.as_str())
		.is_some_and(|c| c == index.to_string())
}

/// The name of the sound server sink that plays to ALSA card `index`.
fn find_sink(index: u32) -> Option<String> {
	pactl_json("sinks")?
		.iter()
		.find(|s| is_alsa_card(s, index))
		.and_then(|s| s.get("name")?.as_str().map(String::from))
}

fn find_sink_by_name(name: &str) -> Option<()> {
	pactl_json("sinks")?
		.iter()
		.any(|s| s.get("name").and_then(|n| n.as_str()) == Some(name))
		.then_some(())
}

/// The sound server's name and active profile for ALSA card `index`.
fn find_card_profile(index: u32) -> Option<(String, String)> {
	let cards = pactl_json("cards")?;
	let card = cards.iter().find(|c| is_alsa_card(c, index))?;
	let name = card.get("name")?.as_str()?.to_string();
	let profile = card.get("active_profile")?.as_str()?.to_string();
	(profile != "off").then_some((name, profile))
}

fn pactl_output(args: &[&str]) -> Option<String> {
	let out = Command::new("pactl").args(args).output().ok()?;
	out.status
		.success()
		.then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn pactl(args: &[&str]) -> bool {
	match Command::new("pactl").args(args).status() {
		Ok(s) if s.success() => true,
		Ok(s) => {
			log::warn!("pactl {} failed: {s}", args.join(" "));
			false
		}
		Err(e) => {
			log::warn!("could not run pactl: {e}");
			false
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_proc_asound_cards() {
		let text = " 0 [NVidia         ]: HDA-Intel - HDA NVidia
                      HDA NVidia at 0xfc080000 irq 70
 2 [USB            ]: USB-Audio - Schiit Bifrost 2 Unison USB
                      Schiit Audio Schiit Bifrost 2 Unison USB at usb-0000:09:00.3-2, high speed
10 [Kanto          ]: USB-Audio - ORA4 by Kanto
                      Kanto Audio ORA4 by Kanto at usb-0000:09:00.3-4, full speed
";
		let cards = parse_cards(text);
		assert_eq!(cards.len(), 3);
		assert_eq!(
			cards[1],
			Card {
				index: 2,
				id: "USB".into(),
				name: "Schiit Bifrost 2 Unison USB".into()
			}
		);
		assert_eq!(cards[2].index, 10);
		assert_eq!(cards[1].hw_device_id(), "alsa:hw:CARD=2,DEV=0");
	}

	#[test]
	fn parses_owner_pid() {
		let running = "state: RUNNING\nowner_pid   : 3747\ntrigger_time: 138.69\n";
		assert_eq!(parse_owner_pid(running), Some(3747));
		assert_eq!(parse_owner_pid("closed\n"), None);
		assert_eq!(
			parse_tgid("Name:\taudios-engine\nTgid:\t454120\nPid:\t454138\n"),
			Some(454120)
		);
	}

	fn wanted(sample_rate: u32, channels: u16, sample_format: SampleFormat) -> OutputFormat {
		OutputFormat {
			sample_rate,
			channels,
			sample_format,
			period_frames: None,
			check: crate::output::DeviceCheck::Unverified,
		}
	}

	#[test]
	fn parses_hw_params() {
		let text = "access: RW_INTERLEAVED\nformat: S32_LE\nsubformat: STD\nchannels: 2\n\
			rate: 44100 (44100/1)\nperiod_size: 882\nbuffer_size: 1764\n";
		assert_eq!(
			parse_hw_params(text),
			Some(HwParams {
				format: "S32_LE".into(),
				channels: 2,
				rate: 44_100
			})
		);
		assert_eq!(parse_hw_params("closed\n"), None);
		assert_eq!(parse_hw_params("no setup\n"), None);
	}

	#[test]
	fn hw_params_match_only_the_requested_settings() {
		let card = |format: &str, channels, rate| HwParams {
			format: format.into(),
			channels,
			rate,
		};
		let want = wanted(44_100, 2, SampleFormat::I32);
		assert!(card("S32_LE", 2, 44_100).matches(&want));
		assert!(
			card("S32_BE", 2, 44_100).matches(&want),
			"byte order is the driver's choice"
		);
		assert!(
			!card("S32_LE", 2, 48_000).matches(&want),
			"ALSA picked a nearby rate"
		);
		assert!(!card("S16_LE", 2, 44_100).matches(&want), "fewer bits");
		assert!(!card("S32_LE", 8, 44_100).matches(&want), "other channels");

		assert!(card("S16_LE", 2, 48_000).matches(&wanted(48_000, 2, SampleFormat::I16)));
		assert!(card("FLOAT_LE", 2, 96_000).matches(&wanted(96_000, 2, SampleFormat::F32)));
		let want_24 = wanted(96_000, 2, SampleFormat::I24);
		assert!(card("S24_LE", 2, 96_000).matches(&want_24));
		assert!(
			!card("S24_3LE", 2, 96_000).matches(&want_24),
			"packed 24-bit is a different layout"
		);
		assert_eq!(
			card("S32_LE", 2, 44_100).to_string(),
			"44100 Hz / 2 ch / S32_LE"
		);
	}
}
