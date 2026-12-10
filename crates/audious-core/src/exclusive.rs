//! Exclusive access to an ALSA sound card (Linux).
//!
//! Playing to a card's raw `hw:` device bypasses the sound server entirely: no mixing, no
//! resampling, and the DAC switches its clock to each file's rate. A `hw:` device has a single
//! owner, though, and PipeWire normally holds it. A [`Reservation`] asks PipeWire to let go of
//! the card for the duration of playback and hands it back afterwards.

use std::fmt;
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

	/// The name of the card's own volume control (e.g. `PCM`) that the volume slider moves in
	/// exclusive mode, or `None` if it has none and the volume is turned down in software.
	/// Opens the card's mixer, so call it off the UI thread.
	pub fn volume_control(&self) -> Option<String> {
		crate::hw_volume::control_name(self.index)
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
		// The byte order is the driver's business; the sample layout is ours. Most names end in
		// `_LE` / `_BE`, but packed 24-bit is `S24_3LE`, with no underscore before the order.
		let layout = ["_LE", "_BE", "LE", "BE"]
			.iter()
			.find_map(|order| self.format.strip_suffix(order))
			.unwrap_or(&self.format);
		self.rate == format.sample_rate
			&& self.channels == format.channels
			&& alsa_layout(format) == Some(layout)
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
fn alsa_layout(format: &OutputFormat) -> Option<&'static str> {
	match format.sample_format {
		SampleFormat::I16 => Some("S16"),
		// 24 bits packed into 3 bytes (`S24_3LE`).
		SampleFormat::I24 if format.packed => Some("S24_3"),
		// 24 bits stored in 4 bytes (`S24_LE`).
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

/// The device-reservation protocol (`org.freedesktop.ReserveDevice1`). Sound servers and audio
/// apps (PipeWire's WirePlumber, PulseAudio, JACK) use it on the D-Bus session bus to agree on
/// who may open a sound card: whoever owns the name `…ReserveDevice1.Audio<card index>` has it.
const RESERVE_INTERFACE: &str = "org.freedesktop.ReserveDevice1";

/// How strongly we want the card. An owner hands the card to anyone asking with a higher
/// number than its own (WirePlumber's is -20). The maximum means we never hand it over.
const RESERVE_PRIORITY: i32 = i32::MAX;

/// How long to wait for a D-Bus reply before giving up.
const DBUS_TIMEOUT: Duration = Duration::from_secs(3);

/// How long the previous owner gets to close the device after agreeing to release it.
const RELEASE_WAIT_MS: u64 = 2000;

fn reservation_name(card_index: u32) -> String {
	format!("{RESERVE_INTERFACE}.Audio{card_index}")
}

fn reservation_path(card_index: u32) -> String {
	format!("/org/freedesktop/ReserveDevice1/Audio{card_index}")
}

/// What we answer when other programs ask about a card we hold.
struct ReservationOwner {
	/// The card's name, for programs that show who is using a device.
	device_name: String,
}

// `#[zbus::interface]` turns these methods into a D-Bus interface other programs can call:
// `request_release` becomes the method `RequestRelease`, and each `#[zbus(property)]` a readable
// property (`Priority`, `ApplicationName`, `ApplicationDeviceName`).
#[zbus::interface(name = "org.freedesktop.ReserveDevice1")]
impl ReservationOwner {
	/// Another program asks us to give the card up. We keep it for as long as we hold it.
	fn request_release(&self, _priority: i32) -> bool {
		false
	}

	#[zbus(property)]
	fn priority(&self) -> i32 {
		RESERVE_PRIORITY
	}

	#[zbus(property)]
	fn application_name(&self) -> String {
		"audious".to_string()
	}

	#[zbus(property)]
	fn application_device_name(&self) -> String {
		self.device_name.clone()
	}
}

/// While alive, keeps the sound server (PipeWire, through WirePlumber) off a card so we can open
/// its raw device. Dropping it gives the card back.
///
/// It works by owning the card's reservation name on the D-Bus session bus. The bus takes the
/// name back by itself when our process ends, however it ends, so a crash can't leave the card
/// missing from the sound server.
pub struct Reservation {
	connection: zbus::Connection,
	name: String,
}

impl Reservation {
	/// Take `card` from whoever holds its reservation and wait for them to close the device.
	///
	/// This blocks, normally for a few milliseconds and at most a few seconds, so call it off
	/// the UI thread.
	pub fn acquire(card: &Card) -> Result<Self> {
		let name = reservation_name(card.index);
		let path = reservation_path(card.index);
		// zbus is asynchronous; `block_on` runs the request to completion on this thread.
		let (connection, taken_over) =
			zbus::block_on(request_reservation(&name, &path, &card.name))?;
		let reservation = Self { connection, name };
		if taken_over {
			log::info!(
				"{}: the previous owner handed the card over",
				reservation.name
			);
			// It agreed to let go, but closes the device a moment later.
			if !wait_free(card.index, RELEASE_WAIT_MS) {
				log::warn!("{card} is still open elsewhere after its reservation was handed over");
			}
		} else {
			log::info!("{}: reserved (nobody held it)", reservation.name);
		}
		Ok(reservation)
	}
}

impl Drop for Reservation {
	fn drop(&mut self) {
		// Hand the name back now rather than whenever the connection finishes closing: the sound
		// server reopens the card as soon as the name is free.
		match zbus::block_on(self.connection.release_name(self.name.as_str())) {
			Ok(_) => log::info!("{}: reservation released", self.name),
			Err(e) => log::warn!("{}: releasing the reservation failed: {e}", self.name),
		}
	}
}

/// Become the owner of reservation `name`, asking the current owner to step aside if there is
/// one. Returns the bus connection that holds the name, and whether someone else had it before.
async fn request_reservation(
	name: &str,
	path: &str,
	device_name: &str,
) -> Result<(zbus::Connection, bool)> {
	use zbus::fdo::RequestNameFlags;

	let owner = ReservationOwner {
		device_name: device_name.to_string(),
	};
	let connection = zbus::connection::Builder::session()
		.method_timeout(DBUS_TIMEOUT)
		.serve_at(path, owner)
		.build()
		.await
		.map_err(|e| Error::Device(format!("cannot reach the D-Bus session bus: {e}")))?;

	// `DO_NOT_QUEUE`: if someone else has the name, fail now instead of waiting in line.
	match connection
		.request_name_with_flags(name, RequestNameFlags::DO_NOT_QUEUE)
		.await
	{
		Ok(_) => return Ok((connection, false)),
		Err(zbus::Error::NameTaken) => {}
		Err(e) => return Err(reserve_err(name, e)),
	}

	// Someone (normally the sound server) holds the card. Ask them to let go; they agree if our
	// priority is higher than theirs.
	let reply = connection
		.call_method(
			Some(name),
			path,
			Some(RESERVE_INTERFACE),
			"RequestRelease",
			&RESERVE_PRIORITY,
		)
		.await
		.map_err(|e| reserve_err(name, e))?;
	let released: bool = reply
		.body()
		.deserialize()
		.map_err(|e| reserve_err(name, e))?;
	if !released {
		return Err(Error::Device(format!(
			"{name}: the program holding the sound card refused to release it"
		)));
	}
	connection
		.request_name_with_flags(
			name,
			RequestNameFlags::REPLACE_EXISTING | RequestNameFlags::DO_NOT_QUEUE,
		)
		.await
		.map_err(|e| reserve_err(name, e))?;
	Ok((connection, true))
}

fn reserve_err(name: &str, e: zbus::Error) -> Error {
	Error::Device(format!("{name}: reserving the sound card failed: {e}"))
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
			parse_tgid("Name:\taudious-engine\nTgid:\t454120\nPid:\t454138\n"),
			Some(454120)
		);
	}

	#[test]
	fn reservation_names_follow_the_protocol() {
		assert_eq!(reservation_name(2), "org.freedesktop.ReserveDevice1.Audio2");
		assert_eq!(
			reservation_path(2),
			"/org/freedesktop/ReserveDevice1/Audio2"
		);
	}

	/// A card that doesn't exist, so the D-Bus tests can't disturb a real one.
	fn imaginary_card(index: u32) -> Card {
		Card {
			index,
			id: "Test".into(),
			name: "audious test card".into(),
		}
	}

	/// The unique bus name of whoever owns `name` right now.
	async fn name_owner(connection: &zbus::Connection, name: &str) -> Option<String> {
		let reply = connection
			.call_method(
				Some("org.freedesktop.DBus"),
				"/org/freedesktop/DBus",
				Some("org.freedesktop.DBus"),
				"GetNameOwner",
				&name,
			)
			.await
			.ok()?;
		reply.body().deserialize::<String>().ok()
	}

	fn unique_name(connection: &zbus::Connection) -> Option<String> {
		connection.unique_name().map(|n| n.to_string())
	}

	#[test]
	#[ignore = "needs a D-Bus session bus"]
	fn reserves_and_releases_a_free_card() {
		let card = imaginary_card(250);
		let name = reservation_name(card.index);
		let watcher =
			zbus::block_on(zbus::Connection::session()).expect("connect to the session bus");

		let reservation = Reservation::acquire(&card).expect("reserve");
		let owner = zbus::block_on(name_owner(&watcher, &name));
		assert!(owner.is_some(), "the name is owned");
		assert_eq!(owner, unique_name(&reservation.connection), "by us");

		drop(reservation);
		assert_eq!(
			zbus::block_on(name_owner(&watcher, &name)),
			None,
			"released"
		);
	}

	/// Stands in for the sound server: gives the card to anyone with a higher priority than
	/// WirePlumber's own (-20).
	struct PoliteOwner;

	#[zbus::interface(name = "org.freedesktop.ReserveDevice1")]
	impl PoliteOwner {
		fn request_release(&self, priority: i32) -> bool {
			priority > -20
		}
	}

	/// The full hand-over: someone holds the card, gives it up when asked, and gets it back
	/// when we're done.
	#[test]
	#[ignore = "needs a D-Bus session bus"]
	fn takes_a_card_from_its_owner_and_gives_it_back() {
		use zbus::fdo::RequestNameFlags;

		let card = imaginary_card(251);
		let name = reservation_name(card.index);
		let path = reservation_path(card.index);

		// The "sound server" takes the card first and allows being replaced. Without
		// `DO_NOT_QUEUE` it waits in line for the name once replaced.
		let server = zbus::block_on(async {
			let connection = zbus::connection::Builder::session()
				.serve_at(path.as_str(), PoliteOwner)
				.build()
				.await?;
			connection
				.request_name_with_flags(name.as_str(), RequestNameFlags::ALLOW_REPLACEMENT)
				.await?;
			Ok::<_, zbus::Error>(connection)
		})
		.expect("set up the stand-in sound server");
		assert_eq!(
			zbus::block_on(name_owner(&server, &name)),
			unique_name(&server)
		);

		let reservation = Reservation::acquire(&card).expect("take the card over");
		assert_eq!(
			zbus::block_on(name_owner(&server, &name)),
			unique_name(&reservation.connection),
			"we hold the card now"
		);

		// A second player asking for the same card is refused: we don't hand it over.
		let second = Reservation::acquire(&card);
		assert!(second.is_err(), "a held card must not be handed over");

		drop(reservation);
		assert_eq!(
			zbus::block_on(name_owner(&server, &name)),
			unique_name(&server),
			"the sound server has the card back"
		);
	}

	fn wanted(sample_rate: u32, channels: u16, sample_format: SampleFormat) -> OutputFormat {
		OutputFormat {
			sample_rate,
			channels,
			sample_format,
			period_frames: None,
			check: crate::output::DeviceCheck::Unverified,
			packed: false,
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
		let want_packed = OutputFormat {
			packed: true,
			..want_24
		};
		assert!(card("S24_3LE", 2, 96_000).matches(&want_packed));
		assert!(card("S24_3BE", 2, 96_000).matches(&want_packed));
		assert!(
			!card("S24_LE", 2, 96_000).matches(&want_packed),
			"4-byte 24-bit is a different layout"
		);
		assert_eq!(want_packed.to_string(), "96000 Hz / 2 ch / i24 (packed)");
		assert_eq!(
			card("S32_LE", 2, 44_100).to_string(),
			"44100 Hz / 2 ch / S32_LE"
		);
	}
}
