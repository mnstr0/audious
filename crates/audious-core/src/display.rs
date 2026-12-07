//! Short text forms of times and rates, shared by the desktop and terminal players.

use std::time::Duration;

/// `2:52`, or `1:02:03` past an hour.
pub fn time(d: Duration) -> String {
	let s = d.as_secs();
	if s >= 3600 {
		format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
	} else {
		format!("{}:{:02}", s / 60, s % 60)
	}
}

/// `44.1 kHz`, `192 kHz`.
pub fn rate(hz: u32) -> String {
	if hz.is_multiple_of(1000) {
		format!("{} kHz", hz / 1000)
	} else {
		format!("{:.1} kHz", hz as f64 / 1000.0)
	}
}
