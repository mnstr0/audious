//! The sound card's own volume control, used for the volume slider in exclusive mode (Linux).
//!
//! Turning the volume down in software multiplies every sample, so playback is no longer
//! bit-perfect. Many sound cards (most USB speakers, some DACs, every motherboard chip) have a
//! volume control of their own. In exclusive mode the slider moves that control instead, and
//! the samples reach the card untouched, as Audacious's ALSA output does.
//!
//! - When exclusive mode starts, the slider takes the card's current level rather than the
//!   other way round, so the card never jumps to a level the slider happened to be at.
//! - The control is put back to how it was found when exclusive mode ends.
//! - Some controls cover only a small range (16 dB on some USB speakers). Below that, the card
//!   stays at its lowest and software turns it down the rest of the way.
//!
//! Many cards report odd decibel ranges (one here says 0 to +16 dB), so the control's highest
//! level counts as 100% and the slider counts down from there in decibels.

use alsa::Round;
use alsa::mixer::{MilliBel, Mixer, Selem, SelemChannelId, SelemId};

/// Control names to try first, most likely first. `PCM` is what USB audio devices call their
/// volume; `Master` is the main control on motherboard sound chips.
const PREFERRED_CONTROLS: [&str; 5] = ["PCM", "Master", "Speaker", "Headphone", "Front"];

/// A control whose range is narrower than this (in dB) is treated as having no usable volume.
const MIN_RANGE_DB: f32 = 1.0;

/// The card's volume control, held for the length of an exclusive-mode session. Dropping it
/// puts the control back to how it was found.
pub struct HardwareVolume {
	mixer: Mixer,
	id: SelemId,
	/// The control's name, e.g. `PCM`.
	name: String,
	/// The control's range, in dB.
	min_db: f32,
	max_db: f32,
	/// Whether the control has a mute switch, used for 0%.
	has_switch: bool,
	/// The level of each channel when we found it, to put back.
	saved_levels: Vec<(SelemChannelId, i64)>,
	/// The mute switch of each channel when we found it, to put back.
	saved_switches: Vec<(SelemChannelId, i32)>,
}

impl HardwareVolume {
	/// Find the playback volume control of card `card_index`. `None` if the card has none we
	/// can use (then the slider stays in software).
	pub fn open(card_index: u32) -> Option<Self> {
		let mixer = Mixer::new(&format!("hw:{card_index}"), false)
			.map_err(|e| log::info!("card {card_index}: no mixer ({e}); volume stays in software"))
			.ok()?;
		let Some(id) = pick_control(&mixer) else {
			log::info!("card {card_index}: no volume control; volume stays in software");
			return None;
		};
		let selem = mixer.find_selem(&id)?;
		let (min, max) = selem.get_playback_db_range();
		let name = id.get_name().unwrap_or("?").to_string();
		let channels = playback_channels(&selem);
		let has_switch = selem.has_playback_switch();
		let saved_levels = channels
			.iter()
			.filter_map(|&ch| Some((ch, selem.get_playback_volume(ch).ok()?)))
			.collect();
		let saved_switches = if has_switch {
			channels
				.iter()
				.filter_map(|&ch| Some((ch, selem.get_playback_switch(ch).ok()?)))
				.collect()
		} else {
			Vec::new()
		};
		log::info!(
			"card {card_index}: volume slider drives the '{name}' control ({:.1} to {:.1} dB)",
			min.to_db(),
			max.to_db()
		);
		Some(Self {
			id,
			name,
			min_db: min.to_db(),
			max_db: max.to_db(),
			has_switch,
			saved_levels,
			saved_switches,
			mixer,
		})
	}

	/// The card's current level as a slider value (0.0 to 1.0): 0.0 if it is muted.
	pub fn level(&self) -> Option<f32> {
		let selem = self.selem()?;
		let ch = SelemChannelId::mono();
		if self.has_switch && selem.get_playback_switch(ch).ok()? == 0 {
			return Some(0.0);
		}
		let db = selem.get_playback_vol_db(ch).ok()?.to_db();
		Some(volume_for_db(db, self.max_db))
	}

	/// Set the card for slider position `volume` (0.0 to 1.0). Returns the gain software still
	/// has to apply: 1.0 while the card covers the level by itself, less below the card's
	/// range. If the card refuses, software does it all (returns `volume`).
	pub fn set(&self, volume: f32) -> f32 {
		let plan = plan_volume(volume, self.min_db, self.max_db, self.has_switch);
		match self.apply(plan.card) {
			Ok(()) => plan.software,
			Err(e) => {
				log::warn!(
					"setting the '{}' control failed ({e}); using software volume",
					self.name
				);
				volume
			}
		}
	}

	fn apply(&self, card: CardLevel) -> alsa::Result<()> {
		let Some(selem) = self.selem() else {
			return Ok(());
		};
		match card {
			CardLevel::Mute => selem.set_playback_switch_all(0),
			CardLevel::Db(db) => {
				selem.set_playback_db_all(MilliBel::from_db(db), Round::Floor)?;
				if self.has_switch {
					selem.set_playback_switch_all(1)?;
				}
				Ok(())
			}
		}
	}

	fn selem(&self) -> Option<Selem<'_>> {
		self.mixer.find_selem(&self.id)
	}
}

impl Drop for HardwareVolume {
	/// Put the control back to how we found it, so the sound server (and anything else) gets
	/// the card back at the level it left it.
	fn drop(&mut self) {
		let Some(selem) = self.selem() else {
			return;
		};
		for &(ch, level) in &self.saved_levels {
			let _ = selem.set_playback_volume(ch, level);
		}
		for &(ch, on) in &self.saved_switches {
			let _ = selem.set_playback_switch(ch, on);
		}
		log::info!("'{}' control put back to its earlier level", self.name);
	}
}

/// The name of the volume control the slider would drive on card `card_index`, if any. For
/// showing in the UI; [`HardwareVolume::open`] does the real work on the engine thread.
pub fn control_name(card_index: u32) -> Option<String> {
	let mixer = Mixer::new(&format!("hw:{card_index}"), false).ok()?;
	let id = pick_control(&mixer)?;
	id.get_name().ok().map(str::to_string)
}

/// The playback volume control to use: a preferred name if there is one, otherwise the first
/// control with a playback volume. Only controls with a usable decibel range count.
fn pick_control(mixer: &Mixer) -> Option<SelemId> {
	let usable: Vec<(String, SelemId)> = mixer
		.iter()
		.filter_map(Selem::new)
		.filter(|s| s.has_playback_volume())
		.filter(|s| {
			let (min, max) = s.get_playback_db_range();
			max.to_db() - min.to_db() >= MIN_RANGE_DB
		})
		.filter_map(|s| {
			let id = s.get_id();
			let name = id.get_name().ok()?.to_string();
			Some((name, id))
		})
		.collect();
	let names: Vec<&str> = usable.iter().map(|(name, _)| name.as_str()).collect();
	let index = choose_control(&names)?;
	usable.into_iter().nth(index).map(|(_, id)| id)
}

/// Which of the controls `names` to use: the first of [`PREFERRED_CONTROLS`] present,
/// otherwise the first one. `None` if there are none.
fn choose_control(names: &[&str]) -> Option<usize> {
	PREFERRED_CONTROLS
		.iter()
		.find_map(|preferred| names.iter().position(|name| name == preferred))
		.or(if names.is_empty() { None } else { Some(0) })
}

/// The channels a control has for playback (one for a mono control).
fn playback_channels(selem: &Selem<'_>) -> Vec<SelemChannelId> {
	if selem.is_playback_mono() {
		return vec![SelemChannelId::mono()];
	}
	SelemChannelId::all()
		.iter()
		.copied()
		.filter(|&ch| selem.has_playback_channel(ch))
		.collect()
}

/// What to set the card's control to.
#[derive(Debug, Clone, Copy, PartialEq)]
enum CardLevel {
	/// Switch the control off (0%).
	Mute,
	/// Set the control to this many dB.
	Db(f32),
}

/// How a slider position is split between the card and software.
#[derive(Debug, Clone, Copy, PartialEq)]
struct VolumePlan {
	card: CardLevel,
	/// Gain software still applies to the samples (1.0 = untouched).
	software: f32,
}

/// Split slider position `volume` between the card (whose control runs from `min_db` to
/// `max_db`) and software.
///
/// The control's top counts as 100%; each halving of `volume` takes about 6 dB off from there.
/// Below the control's range the card stays at its lowest and software makes up the rest.
/// 0% mutes the card if it has a switch (`has_switch`), otherwise software silences it.
fn plan_volume(volume: f32, min_db: f32, max_db: f32, has_switch: bool) -> VolumePlan {
	let volume = volume.clamp(0.0, 1.0);
	if volume == 0.0 {
		return if has_switch {
			VolumePlan {
				card: CardLevel::Mute,
				software: 1.0,
			}
		} else {
			VolumePlan {
				card: CardLevel::Db(min_db),
				software: 0.0,
			}
		};
	}
	let target = max_db + 20.0 * volume.log10();
	if target >= min_db {
		VolumePlan {
			card: CardLevel::Db(target),
			software: 1.0,
		}
	} else {
		VolumePlan {
			card: CardLevel::Db(min_db),
			software: 10f32.powf((target - min_db) / 20.0),
		}
	}
}

/// The slider position for a control at `db`, whose top is `max_db`. The inverse of
/// [`plan_volume`] within the control's range.
fn volume_for_db(db: f32, max_db: f32) -> f32 {
	10f32.powf((db - max_db) / 20.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A control like the Kanto ORA4's: 0 to +16 dB, with a mute switch.
	fn plan(volume: f32) -> VolumePlan {
		plan_volume(volume, 0.0, 16.0, true)
	}

	fn close(a: f32, b: f32) -> bool {
		(a - b).abs() < 1e-3
	}

	#[test]
	fn full_volume_is_the_top_of_the_control_and_untouched_samples() {
		assert_eq!(
			plan(1.0),
			VolumePlan {
				card: CardLevel::Db(16.0),
				software: 1.0
			}
		);
	}

	#[test]
	fn halving_the_volume_takes_6_db_off_the_card() {
		let VolumePlan { card, software } = plan(0.5);
		let CardLevel::Db(db) = card else {
			panic!("expected a level, got {card:?}");
		};
		assert!(close(db, 16.0 - 6.0206), "{db} dB");
		assert_eq!(software, 1.0, "the card covers it, samples untouched");
	}

	#[test]
	fn below_the_controls_range_software_makes_up_the_rest() {
		// 1% is -40 dB: the card can only go 16 dB down, software does the other 24 dB.
		let VolumePlan { card, software } = plan(0.01);
		assert_eq!(card, CardLevel::Db(0.0));
		assert!(close(software, 10f32.powf(-24.0 / 20.0)), "{software}");
		// Together they give the requested level.
		assert!(close(software * 10f32.powf(-16.0 / 20.0), 0.01));
	}

	#[test]
	fn zero_mutes_the_card_or_silences_in_software() {
		assert_eq!(
			plan(0.0),
			VolumePlan {
				card: CardLevel::Mute,
				software: 1.0
			}
		);
		assert_eq!(
			plan_volume(0.0, -60.0, 0.0, false),
			VolumePlan {
				card: CardLevel::Db(-60.0),
				software: 0.0
			}
		);
	}

	#[test]
	fn reading_the_card_back_gives_the_same_slider_position() {
		for volume in [1.0, 0.7, 0.5, 0.2] {
			let CardLevel::Db(db) = plan(volume).card else {
				panic!("expected a level");
			};
			assert!(close(volume_for_db(db, 16.0), volume), "{volume}");
		}
	}

	/// Diagnostic, read-only: prints which volume control the slider would drive on each sound
	/// card. Run with `cargo test -p audious-core hw_volume -- --ignored --nocapture`.
	#[test]
	#[ignore = "needs real sound cards; prints what it finds"]
	fn show_each_cards_volume_control() {
		for card in crate::exclusive::cards().expect("read /proc/asound/cards") {
			let control = control_name(card.index);
			eprintln!(
				"{card}: {}",
				control
					.as_deref()
					.unwrap_or("no volume control (software volume)")
			);
		}
	}

	#[test]
	fn preferred_control_names_win_otherwise_the_first() {
		assert_eq!(choose_control(&["Headphone", "Master", "PCM"]), Some(2));
		assert_eq!(choose_control(&["Headphone", "Master"]), Some(1));
		assert_eq!(choose_control(&["Kanto ORA4", "Line"]), Some(0));
		assert_eq!(choose_control(&[]), None);
	}
}
