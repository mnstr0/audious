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

/// One playback output of an ALSA sound card. Most cards have a single output; a graphics card
/// has one for each HDMI or DisplayPort connector, and a motherboard may have a digital one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
	pub index: u32,
	/// Short id of the card, e.g. `USB`.
	pub id: String,
	/// Long name, e.g. `Schiit Bifrost 2 Unison USB`. Outputs other than the card's main one
	/// (device 0) have the output's own name added: `HDA NVidia: HDMI 1`.
	pub name: String,
	/// ALSA's number for the output on its card. 0 is the main one, but not every card has it.
	pub device: u32,
}

impl Card {
	/// The cpal id of the raw playback device. Must be matched exactly, since a substring would
	/// also hit the converting `plughw:` device.
	pub fn device_id(&self) -> String {
		format!("alsa:hw:CARD={},DEV={}", self.index, self.device)
	}

	/// This same output as it is now, after its card was unplugged and plugged back in: the card's
	/// number may have changed. Never settles for another card, unlike [`resolve_card`], so the
	/// music can't suddenly come out of other speakers.
	pub fn find_again(&self) -> Result<Self> {
		same_output(&cards()?, self)
			.cloned()
			.ok_or_else(|| Error::Device(format!("{} isn't connected", self.name)))
	}

	/// The short text that names this output in the settings and for [`resolve_card`]: `USB` for
	/// a card's main output, `NVidia,3` (as ALSA writes it) for any other.
	pub fn selector(&self) -> String {
		if self.device == 0 {
			self.id.clone()
		} else {
			format!("{},{}", self.id, self.device)
		}
	}

	/// The name of the card's own volume control (e.g. `PCM`) that the volume slider moves in
	/// exclusive mode, or `None` if it has none and the volume is turned down in software.
	/// Opens the card's mixer, so call it off the UI thread.
	pub fn volume_control(&self) -> Option<String> {
		has_card_volume(self.device)
			.then(|| crate::hw_volume::control_name(self.index))
			.flatten()
	}
}

/// Whether the card's own volume control can be trusted to act on output `device`. The controls
/// belong to the card, not to one output, and normally act on the main one: moving them for a
/// digital output could change nothing. So the other outputs use software volume.
pub(crate) fn has_card_volume(device: u32) -> bool {
	device == 0
}

impl fmt::Display for Card {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			f,
			"{} (hw:CARD={},DEV={})",
			self.name, self.index, self.device
		)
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

/// Every playback output of every sound card in the system, by card and then output number.
pub fn cards() -> Result<Vec<Card>> {
	let read = |path: &str| {
		std::fs::read_to_string(path).map_err(|e| Error::Device(format!("cannot read {path}: {e}")))
	};
	Ok(parse_cards(
		&read("/proc/asound/cards")?,
		&read("/proc/asound/pcm")?,
	))
}

/// Combine `/proc/asound/cards` (the cards' names) and `/proc/asound/pcm` (their outputs).
///
/// Each card has a header line
/// ` 2 [USB            ]: USB-Audio - Schiit Bifrost 2 Unison USB` followed by a detail line.
/// Cards that can only record (a webcam's microphone) are left out.
fn parse_cards(cards: &str, pcm: &str) -> Vec<Card> {
	let outputs = parse_outputs(pcm);
	cards
		.lines()
		.filter_map(|line| {
			let (index, rest) = line.trim_start().split_once(' ')?;
			let index: u32 = index.parse().ok()?;
			let rest = rest.trim_start().strip_prefix('[')?;
			let (id, rest) = rest.split_once(']')?;
			let name = rest.split_once(" - ").map_or(rest, |(_, n)| n).trim();
			Some((index, id.trim(), name))
		})
		.flat_map(|(index, id, name)| {
			outputs
				.iter()
				.filter(move |output| output.card == index)
				.map(move |output| Card {
					index,
					id: id.to_string(),
					name: if output.device == 0 {
						name.to_string()
					} else {
						format!("{name}: {}", output.name)
					},
					device: output.device,
				})
		})
		.collect()
}

/// One playback line of `/proc/asound/pcm`.
#[derive(Debug, PartialEq, Eq)]
struct PcmOutput<'a> {
	card: u32,
	device: u32,
	name: &'a str,
}

/// The playback outputs in `/proc/asound/pcm`, whose lines read
/// `00-03: HDMI 0 : HDMI 0 : playback 1` (card, device, id, name, what it can do). Sorted, so a
/// card's main output comes first.
fn parse_outputs(text: &str) -> Vec<PcmOutput<'_>> {
	let mut outputs: Vec<PcmOutput> = text
		.lines()
		.filter_map(|line| {
			let (numbers, rest) = line.split_once(": ")?;
			let (card, device) = numbers.split_once('-')?;
			let mut fields = rest.split(" : ").map(str::trim);
			let id = fields.next()?;
			let name = fields.next().filter(|name| !name.is_empty()).unwrap_or(id);
			fields
				.any(|field| field.starts_with("playback"))
				.then_some(PcmOutput {
					card: card.trim().parse().ok()?,
					device: device.parse().ok()?,
					name,
				})
		})
		.collect();
	outputs.sort_by_key(|output| (output.card, output.device));
	outputs
}

/// Find an output by card index (`2`), card id (`USB`), either of those with an output number
/// (`NVidia,3`), or a case-insensitive substring of its id or name (`bifrost`, `hdmi 1`). When
/// only the card is named, its lowest-numbered output is used.
pub fn resolve_card(selector: &str) -> Result<Card> {
	let cards = cards()?;
	find_card(&cards, selector).cloned().ok_or_else(|| {
		let list: Vec<String> = cards
			.iter()
			.map(|c| format!("  {} [{}] {}", c.index, c.selector(), c.name))
			.collect();
		Error::Device(format!(
			"no sound card matching '{}'. Available cards:\n{}",
			selector.trim(),
			list.join("\n")
		))
	})
}

/// The one in `cards` that is the output `wanted` was. Of two identical cards, the one with the
/// same id is taken; ids can change too, so a lone card with the same name is accepted.
fn same_output<'a>(cards: &'a [Card], wanted: &Card) -> Option<&'a Card> {
	let alike = || {
		cards
			.iter()
			.filter(|c| c.name == wanted.name && c.device == wanted.device)
	};
	alike()
		.find(|c| c.id == wanted.id)
		.or_else(|| only_one(alike()))
}

/// The output `selector` means (see [`resolve_card`]), out of `cards`.
fn find_card<'a>(cards: &'a [Card], selector: &str) -> Option<&'a Card> {
	let sel = selector.trim();
	let lower = sel.to_lowercase();
	let is_card = |c: &Card, text: &str| c.index.to_string() == text || c.id == text;
	cards
		.iter()
		.find(|c| is_card(c, sel))
		.or_else(|| {
			let (card, device) = sel.rsplit_once(',')?;
			let device: u32 = device.trim().parse().ok()?;
			cards
				.iter()
				.find(|c| c.device == device && is_card(c, card.trim()))
		})
		.or_else(|| {
			cards.iter().find(|c| {
				c.id.to_lowercase().contains(&lower) || c.name.to_lowercase().contains(&lower)
			})
		})
}

/// The kernel's report `file` (`status` or `hw_params`) on output `device` of a card.
fn read_report(card_index: u32, device: u32, file: &str) -> Option<String> {
	std::fs::read_to_string(format!(
		"/proc/asound/card{card_index}/pcm{device}p/sub0/{file}"
	))
	.ok()
}

/// The process currently holding output `device` of the card, if any.
pub fn holder(card_index: u32, device: u32) -> Option<Holder> {
	let status = read_report(card_index, device, "status")?;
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

/// Process names of the sound servers that shared output can play through.
const SOUND_SERVERS: [&str; 2] = ["pipewire", "pulseaudio"];

/// The sample rate the sound server runs its sound card at, in Hz. When that isn't the rate we
/// send it, it resamples what we play.
///
/// The kernel tells which cards the server has open, but not which one it plays *us* on. So this
/// only answers when it has exactly one open. `None` also when it plays somewhere that isn't an
/// ALSA card, such as Bluetooth headphones.
pub fn server_rate() -> Option<u32> {
	let pcm = std::fs::read_to_string("/proc/asound/pcm").ok()?;
	let open = parse_outputs(&pcm).into_iter().filter(|output| {
		holder(output.card, output.device)
			.is_some_and(|holder| SOUND_SERVERS.contains(&holder.name.as_str()))
	});
	let output = only_one(open)?;
	hw_params(output.card, output.device).map(|params| params.rate)
}

/// The item in `items` if there is exactly one.
fn only_one<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
	let first = items.next()?;
	items.next().is_none().then_some(first)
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

/// What the kernel says output `device` of the card is set to. `None` if it is closed, not
/// configured yet, or the report can't be read.
pub fn hw_params(card_index: u32, device: u32) -> Option<HwParams> {
	parse_hw_params(&read_report(card_index, device, "hw_params")?)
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
			if !wait_free(card, RELEASE_WAIT_MS) {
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

/// Poll until nobody holds the output. Returns whether it became free.
fn wait_free(card: &Card, timeout_ms: u64) -> bool {
	let deadline = Instant::now() + Duration::from_millis(timeout_ms);
	loop {
		if holder(card.index, card.device).is_none() {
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

	const CARDS: &str = " 0 [NVidia         ]: HDA-Intel - HDA NVidia
                      HDA NVidia at 0xfc080000 irq 70
 2 [USB            ]: USB-Audio - Schiit Bifrost 2 Unison USB
                      Schiit Audio Schiit Bifrost 2 Unison USB at usb-0000:09:00.3-2, high speed
 4 [Webcam         ]: USB-Audio - Webcam
                      Webcam at usb-0000:09:00.3-1, high speed
10 [Generic        ]: HDA-Intel - HD-Audio Generic
                      HD-Audio Generic at 0xfc400000 irq 72
";

	const PCM: &str = "00-07: HDMI 1 : HDMI 1 : playback 1
00-03: HDMI 0 : HDMI 0 : playback 1
02-00: USB Audio : USB Audio : playback 1
04-00: USB Audio : USB Audio : capture 1
10-00: ALC897 Analog : ALC897 Analog : playback 1 : capture 1
10-01: ALC897 Digital : ALC897 Digital : playback 1
10-02: ALC897 Alt Analog : ALC897 Alt Analog : capture 1
";

	#[test]
	fn lists_every_playback_output() {
		let cards = parse_cards(CARDS, PCM);
		let listed: Vec<(String, &str)> = cards
			.iter()
			.map(|c| (c.selector(), c.name.as_str()))
			.collect();
		assert_eq!(
			listed,
			[
				("NVidia,3".to_string(), "HDA NVidia: HDMI 0"),
				("NVidia,7".to_string(), "HDA NVidia: HDMI 1"),
				("USB".to_string(), "Schiit Bifrost 2 Unison USB"),
				("Generic".to_string(), "HD-Audio Generic"),
				("Generic,1".to_string(), "HD-Audio Generic: ALC897 Digital"),
			],
			"outputs that only record are left out"
		);
		assert_eq!(cards[1].device_id(), "alsa:hw:CARD=0,DEV=7");
		assert_eq!(
			cards[2].to_string(),
			"Schiit Bifrost 2 Unison USB (hw:CARD=2,DEV=0)"
		);
	}

	#[test]
	fn finds_an_output_by_card_number_or_name() {
		let cards = parse_cards(CARDS, PCM);
		let find = |selector| find_card(&cards, selector).map(Card::selector);
		// Settings saved before cards had several outputs hold just the card's id.
		assert_eq!(find("USB").as_deref(), Some("USB"));
		assert_eq!(find("Generic").as_deref(), Some("Generic"));
		assert_eq!(find("2").as_deref(), Some("USB"));
		assert_eq!(
			find("NVidia").as_deref(),
			Some("NVidia,3"),
			"no device 0: the first output it has"
		);
		assert_eq!(find("NVidia,7").as_deref(), Some("NVidia,7"));
		assert_eq!(find("0,7").as_deref(), Some("NVidia,7"));
		assert_eq!(find("bifrost").as_deref(), Some("USB"));
		assert_eq!(find("hdmi 1").as_deref(), Some("NVidia,7"));
		assert_eq!(find("NVidia,5"), None);
		// Every listed output is found again by the text saved for it.
		for card in &cards {
			assert_eq!(find_card(&cards, &card.selector()), Some(card));
		}
	}

	#[test]
	fn finds_a_replugged_card_but_never_another_one() {
		let cards = parse_cards(CARDS, PCM);
		let dac = Card {
			index: 7,
			..cards[2].clone()
		};
		let found = same_output(&cards, &dac).expect("same card, new number");
		assert_eq!(found.index, 2);

		let renamed = Card {
			id: "USB_1".into(),
			..dac.clone()
		};
		assert_eq!(same_output(&cards, &renamed), Some(found), "new id");

		let without: Vec<Card> = cards.iter().filter(|c| c.id != "USB").cloned().collect();
		assert_eq!(same_output(&without, &dac), None, "unplugged");
		// The card is there, but this output of it isn't.
		let other_output = Card { device: 5, ..dac };
		assert_eq!(same_output(&cards, &other_output), None);
	}

	#[test]
	fn only_the_main_output_uses_the_cards_volume_control() {
		assert!(has_card_volume(0));
		assert!(!has_card_volume(1));
	}

	#[test]
	fn only_one_refuses_to_guess() {
		assert_eq!(only_one([48_000].into_iter()), Some(48_000));
		assert_eq!(only_one([48_000, 44_100].into_iter()), None);
		assert_eq!(only_one(std::iter::empty::<u32>()), None);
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
			device: 0,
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
