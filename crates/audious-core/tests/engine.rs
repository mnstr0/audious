//! Engine queue behavior, driven through a real output device at volume 0.
//!
//! These need an audio device and the files from `scripts/gen-test-audio.sh`, so they're ignored
//! by default. Run with: `cargo test -p audious-core --test engine -- --ignored`

use std::path::PathBuf;
use std::time::{Duration, Instant};

use audious_core::{
	Command, EqualizerSettings, Event, Player, PlayerConfig, PlayingIndex, RepeatMode,
};

// All test files are 5 s long.
const WAV44: &str = "wav_16_44k.wav";
const FLAC44: &str = "flac_16_44k.flac";
const MP3_44: &str = "mp3_320_44k.mp3";
const WAV96: &str = "wav_24_96k.wav";

fn file(name: &str) -> PathBuf {
	PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("../../test-audio")
		.join(name)
}

fn have_files() -> bool {
	let ok = [WAV44, FLAC44, MP3_44, WAV96]
		.iter()
		.all(|f| file(f).exists());
	if !ok {
		eprintln!("skipping: run scripts/gen-test-audio.sh first");
	}
	ok
}

fn player() -> Player {
	let _ = env_logger::builder().is_test(true).try_init();
	Player::new(PlayerConfig {
		volume: 0.0,
		..Default::default()
	})
	.expect("player")
}

/// Wait for the first event matching `pred`. Panics with the events seen on timeout. Errors
/// from the engine fail the test immediately.
fn wait_for(p: &Player, secs: f64, mut pred: impl FnMut(&Event) -> bool) -> Event {
	let deadline = Instant::now() + Duration::from_secs_f64(secs);
	let mut seen = Vec::new();
	while let Some(left) = deadline.checked_duration_since(Instant::now()) {
		match p.events().recv_timeout(left) {
			Ok(Event::Error { path, message }) => panic!("engine error: {path:?}: {message}"),
			Ok(e) if pred(&e) => return e,
			Ok(e) => seen.push(format!("{e:?}").chars().take(120).collect::<String>()),
			Err(_) => break,
		}
	}
	panic!("timed out; events seen:\n{}", seen.join("\n"));
}

fn started(p: &Player, secs: f64) -> (usize, PathBuf) {
	match wait_for(p, secs, |e| matches!(e, Event::TrackStarted { .. })) {
		Event::TrackStarted { index, info, .. } => (index, info.path),
		_ => unreachable!(),
	}
}

fn wait_position(p: &Player, at_least: f64) {
	wait_for(
		p,
		10.0,
		|e| matches!(e, Event::Position { position, .. } if position.as_secs_f64() >= at_least),
	);
}

/// Collect events for `secs`, failing on errors.
fn collect(p: &Player, secs: f64) -> Vec<Event> {
	let deadline = Instant::now() + Duration::from_secs_f64(secs);
	let mut out = Vec::new();
	while let Some(left) = deadline.checked_duration_since(Instant::now()) {
		match p.events().recv_timeout(left) {
			Ok(Event::Error { path, message }) => panic!("engine error: {path:?}: {message}"),
			Ok(e) => out.push(e),
			Err(_) => break,
		}
	}
	out
}

fn positions(events: &[Event]) -> Vec<f64> {
	events
		.iter()
		.filter_map(|e| match e {
			Event::Position { position, .. } => Some(position.as_secs_f64()),
			_ => None,
		})
		.collect()
}

#[test]
#[ignore = "needs an audio output device"]
fn set_queue_starts_at_index_and_position() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(FLAC44), file(MP3_44)],
		start: 1,
		position: Some(Duration::from_secs(3)),
	})
	.unwrap();
	assert_eq!(started(&p, 5.0), (1, file(FLAC44)));
	let first = positions(&collect(&p, 0.5));
	assert!(
		first.first().is_some_and(|&t| (3.0..3.6).contains(&t)),
		"positions after start: {first:?}"
	);
}

#[test]
#[ignore = "needs an audio output device"]
fn update_queue_mid_track_does_not_interrupt() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(FLAC44)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	wait_position(&p, 1.0);

	// Insert a track before the playing one.
	p.send(Command::UpdateQueue {
		paths: vec![file(MP3_44), file(WAV44), file(FLAC44)],
		playing: PlayingIndex::At(1),
	})
	.unwrap();
	let events = collect(&p, 1.5);
	assert!(
		!events
			.iter()
			.any(|e| matches!(e, Event::TrackStarted { .. })),
		"playback restarted: {events:?}"
	);
	let pos = positions(&events);
	assert!(
		pos.windows(2).all(|w| w[1] >= w[0]) && pos.first().is_some_and(|&t| t >= 1.0),
		"position jumped: {pos:?}"
	);
	// The track after it is still the FLAC, now at index 2.
	assert_eq!(started(&p, 5.0), (2, file(FLAC44)));
}

/// Reordering after the next track was already buffered (gapless pre-roll) must replace it.
#[test]
#[ignore = "needs an audio output device"]
fn reorder_during_gapless_preroll() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(FLAC44), file(MP3_44)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	// With a 500 ms buffer the FLAC is pre-rolled from ~4.5 s.
	wait_position(&p, 4.75);
	p.send(Command::UpdateQueue {
		paths: vec![file(WAV44), file(MP3_44), file(FLAC44)],
		playing: PlayingIndex::At(0),
	})
	.unwrap();
	assert_eq!(started(&p, 5.0), (1, file(MP3_44)));
	assert_eq!(started(&p, 7.0), (2, file(FLAC44)));
}

/// Same, when the next track needs a different output format and is waiting for the drain.
#[test]
#[ignore = "needs an audio output device"]
fn reorder_while_next_track_waits_for_format_change() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(WAV96), file(FLAC44)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	wait_position(&p, 4.75);
	p.send(Command::UpdateQueue {
		paths: vec![file(WAV44), file(FLAC44), file(WAV96)],
		playing: PlayingIndex::At(0),
	})
	.unwrap();
	assert_eq!(started(&p, 5.0), (1, file(FLAC44)));
	assert_eq!(started(&p, 7.0), (2, file(WAV96)));
}

/// Removing the playing track lets it finish, then continues with the track that followed it.
#[test]
#[ignore = "needs an audio output device"]
fn removed_playing_track_finishes_then_continues() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(FLAC44), file(MP3_44)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	wait_position(&p, 1.0);
	let removed_at = Instant::now();
	p.send(Command::UpdateQueue {
		paths: vec![file(FLAC44), file(MP3_44)],
		playing: PlayingIndex::Removed { next: 0 },
	})
	.unwrap();
	assert_eq!(started(&p, 6.0), (0, file(FLAC44)));
	assert!(
		removed_at.elapsed() > Duration::from_secs(3),
		"removed track was cut short after {:?}",
		removed_at.elapsed()
	);
}

/// Removing the playing track after a different track was pre-rolled.
#[test]
#[ignore = "needs an audio output device"]
fn removed_playing_track_during_preroll() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(FLAC44), file(MP3_44)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	wait_position(&p, 4.75);
	// FLAC is pre-rolled, but the new queue continues with the MP3.
	p.send(Command::UpdateQueue {
		paths: vec![file(MP3_44), file(FLAC44)],
		playing: PlayingIndex::Removed { next: 0 },
	})
	.unwrap();
	assert_eq!(started(&p, 5.0), (0, file(MP3_44)));
}

/// Adding tracks while the last one is already fully decoded continues into them.
#[test]
#[ignore = "needs an audio output device"]
fn enqueue_while_last_track_drains() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	wait_position(&p, 4.75);
	p.send(Command::Enqueue(vec![file(FLAC44)])).unwrap();
	assert_eq!(started(&p, 5.0), (1, file(FLAC44)));
}

/// Edits that leave the pre-rolled / waiting next track unchanged must keep it (no re-buffer).
#[test]
#[ignore = "needs an audio output device"]
fn edits_that_keep_the_next_track() {
	if !have_files() {
		return;
	}
	// Gapless pre-roll: append a track at the end.
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(FLAC44)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	wait_position(&p, 4.75);
	p.send(Command::UpdateQueue {
		paths: vec![file(WAV44), file(FLAC44), file(MP3_44)],
		playing: PlayingIndex::At(0),
	})
	.unwrap();
	assert_eq!(started(&p, 5.0), (1, file(FLAC44)));
	assert_eq!(started(&p, 7.0), (2, file(MP3_44)));
	drop(p);

	// Waiting for a format change: insert a track before the playing one.
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(WAV96)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	wait_position(&p, 4.75);
	p.send(Command::UpdateQueue {
		paths: vec![file(MP3_44), file(WAV44), file(WAV96)],
		playing: PlayingIndex::At(1),
	})
	.unwrap();
	assert_eq!(started(&p, 5.0), (2, file(WAV96)));
}

/// An update that adds tracks after the last one, once it's fully decoded, continues into them.
#[test]
#[ignore = "needs an audio output device"]
fn update_adds_tracks_after_fully_decoded_last_track() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	wait_position(&p, 4.75);
	p.send(Command::UpdateQueue {
		paths: vec![file(WAV44), file(MP3_44)],
		playing: PlayingIndex::At(0),
	})
	.unwrap();
	assert_eq!(started(&p, 5.0), (1, file(MP3_44)));
}

/// "Repeat one" plays the same track again when it ends; Next still moves on.
#[test]
#[ignore = "needs an audio output device"]
fn repeat_one_replays_track() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetRepeat(RepeatMode::One)).unwrap();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(FLAC44)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0), (0, file(WAV44)));
	assert_eq!(started(&p, 7.0), (0, file(WAV44)), "replayed");
	p.send(Command::Next).unwrap();
	assert_eq!(started(&p, 5.0), (1, file(FLAC44)));
}

/// "Repeat all" wraps from the last track to the first, including after switching mode while
/// the end of the queue is already lined up.
#[test]
#[ignore = "needs an audio output device"]
fn repeat_all_wraps_around() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(FLAC44)],
		start: 1,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 1);
	// Switch on during the last track, after its end may already be decoded.
	wait_position(&p, 4.75);
	p.send(Command::SetRepeat(RepeatMode::All)).unwrap();
	assert_eq!(started(&p, 5.0), (0, file(WAV44)));
}

/// Starting paused at a position reports that position once (so a resumed session shows it).
#[test]
#[ignore = "needs an audio output device"]
fn paused_start_reports_position() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::Pause).unwrap();
	p.send(Command::SetQueue {
		paths: vec![file(FLAC44)],
		start: 0,
		position: Some(Duration::from_secs(3)),
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	let pos = positions(&collect(&p, 1.0));
	assert_eq!(pos.len(), 1, "one position while paused: {pos:?}");
	assert!((2.9..3.2).contains(&pos[0]), "{pos:?}");
}

/// Seconds from now until the next track starts, and which queue entry it is.
fn seconds_until_next_start(p: &Player) -> (f64, usize) {
	let before = Instant::now();
	let (index, _) = started(p, 8.0);
	(before.elapsed().as_secs_f64(), index)
}

/// With crossfade on, the next track starts while the last seconds of the current one are
/// still fading out: a 5 s track with a 2 s crossfade hands over after about 3 s.
#[test]
#[ignore = "needs an audio output device"]
fn crossfade_starts_the_next_track_early() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetCrossfade(Some(Duration::from_secs(2))))
		.unwrap();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(FLAC44)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	let (secs, index) = seconds_until_next_start(&p);
	assert_eq!(index, 1);
	assert!((2.5..3.7).contains(&secs), "next track after {secs:.2} s");
}

/// A track at a different sample rate needs the output reopened, but it still crossfades: the
/// outgoing tail is held while the device reopens, then converted to the new rate and mixed in.
/// So a 5 s track with a 2 s crossfade hands over after about 3 s plus the time the reopen takes,
/// well before the old track's end, and the new track starts out crossfading.
#[test]
#[ignore = "needs an audio output device"]
fn crossfade_reaches_across_a_sample_rate_change() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetCrossfade(Some(Duration::from_secs(2))))
		.unwrap();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(WAV96)],
		start: 0,
		position: None,
	})
	.unwrap();
	assert_eq!(started(&p, 5.0).0, 0);
	let before = Instant::now();
	match wait_for(&p, 8.0, |e| matches!(e, Event::TrackStarted { .. })) {
		Event::TrackStarted {
			index,
			output,
			path,
			..
		} => {
			let secs = before.elapsed().as_secs_f64();
			assert_eq!(index, 1);
			assert_eq!(output.sample_rate, 96_000, "the output was reopened");
			assert!(path.crossfade, "the new track starts crossfading");
			assert!((2.5..4.0).contains(&secs), "next track after {secs:.2} s");
		}
		_ => unreachable!(),
	}
}

/// While a crossfade is heard the signal path says so; once it is over the engine reports the
/// track's own path again.
#[test]
#[ignore = "needs an audio output device"]
fn crossfade_shows_in_the_signal_path() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetCrossfade(Some(Duration::from_secs(2))))
		.unwrap();
	p.send(Command::SetQueue {
		paths: vec![file(WAV44), file(FLAC44)],
		start: 0,
		position: None,
	})
	.unwrap();
	match wait_for(&p, 5.0, |e| matches!(e, Event::TrackStarted { .. })) {
		Event::TrackStarted { path, .. } => assert!(!path.crossfade, "first track: no fade"),
		_ => unreachable!(),
	}
	match wait_for(&p, 8.0, |e| matches!(e, Event::TrackStarted { .. })) {
		Event::TrackStarted { path, .. } => {
			assert!(path.crossfade, "second track starts crossfading")
		}
		_ => unreachable!(),
	}
	let before = Instant::now();
	match wait_for(&p, 4.0, |e| matches!(e, Event::PathChanged(_))) {
		Event::PathChanged(path) => assert!(!path.crossfade, "the fade has ended"),
		_ => unreachable!(),
	}
	let secs = before.elapsed().as_secs_f64();
	assert!((1.5..2.7).contains(&secs), "fade lasted {secs:.2} s");
}

/// Turning the equalizer on mid-track shows in the signal path; setting it back to flat (still
/// switched on) leaves the samples untouched again, so the flag goes away.
#[test]
#[ignore = "needs an audio output device"]
fn equalizer_shows_in_the_signal_path() {
	if !have_files() {
		return;
	}
	let p = player();
	p.send(Command::SetQueue {
		paths: vec![file(FLAC44)],
		start: 0,
		position: None,
	})
	.unwrap();
	match wait_for(&p, 5.0, |e| matches!(e, Event::TrackStarted { .. })) {
		Event::TrackStarted { path, .. } => assert!(!path.equalizer, "starts off"),
		_ => unreachable!(),
	}

	let mut boosted = EqualizerSettings {
		enabled: true,
		..Default::default()
	};
	boosted.gains_db[0] = 6.0;
	p.send(Command::SetEqualizer(boosted)).unwrap();
	match wait_for(&p, 2.0, |e| matches!(e, Event::PathChanged(_))) {
		Event::PathChanged(path) => assert!(path.equalizer, "a boosted band alters audio"),
		_ => unreachable!(),
	}

	let flat = EqualizerSettings {
		enabled: true,
		..Default::default()
	};
	p.send(Command::SetEqualizer(flat)).unwrap();
	match wait_for(&p, 2.0, |e| matches!(e, Event::PathChanged(_))) {
		Event::PathChanged(path) => assert!(!path.equalizer, "flat changes nothing"),
		_ => unreachable!(),
	}
}
