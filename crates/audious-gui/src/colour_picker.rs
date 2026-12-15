//! Asks the desktop's own colour picker for a colour: KDE's `kcolorchooser` on Linux, and on
//! macOS Apple's standard colour panel, opened through AppleScript's `choose color` (so no
//! Objective-C or `unsafe` code is needed).
//!
//! Both are separate programs that print the chosen colour when they close. Running one waits
//! until the user is done, so [`pick_colour`] does it on its own thread and hands the answer
//! back through a channel; the window keeps drawing meanwhile.

use std::io::ErrorKind;
use std::process::Command;

use futures::channel::oneshot;

/// Which colour picker to talk to. A parameter rather than a `cfg!` inside each function, so
/// the tests can check both on Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerStyle {
	/// `kcolorchooser --print`, which prints e.g. `#ff8800`.
	Kde,
	/// `osascript -e 'choose color'`, which prints e.g. `65535, 34952, 0` (16 bits a channel).
	Mac,
}

impl PickerStyle {
	/// The picker for the platform this was built for.
	pub fn current() -> Self {
		if cfg!(target_os = "macos") {
			PickerStyle::Mac
		} else {
			PickerStyle::Kde
		}
	}

	/// The program that is run.
	pub fn program(self) -> &'static str {
		match self {
			PickerStyle::Kde => "kcolorchooser",
			PickerStyle::Mac => "osascript",
		}
	}
}

/// Why no colour came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickError {
	/// The picker program isn't installed (see [`not_installed_message`]).
	NotInstalled,
	/// It ran but something went wrong; the text says what.
	Failed(String),
}

/// The notification shown when `style`'s picker program isn't installed. On Linux it asks the
/// user to install kcolorchooser (the package has that name in every major distribution). On
/// macOS `osascript` is part of the system, so it missing is a plain error.
pub fn not_installed_message(style: PickerStyle) -> String {
	match style {
		PickerStyle::Kde => "To pick any colour, please install kcolorchooser (the \
			 \"kcolorchooser\" package), then click the button again."
			.into(),
		PickerStyle::Mac => "Can't open the colour picker: osascript is missing.".into(),
	}
}

/// The arguments that open `style`'s picker with `start` (`0xRRGGBB`) already chosen.
pub fn picker_args(style: PickerStyle, start: u32) -> Vec<String> {
	let (r, g, b) = channels(start);
	match style {
		PickerStyle::Kde => vec![
			"--print".into(),
			"--color".into(),
			format!("#{r:02x}{g:02x}{b:02x}"),
		],
		// AppleScript colours use 0–65535 a channel; 255 × 257 = 65535.
		PickerStyle::Mac => vec![
			"-e".into(),
			format!(
				"choose color default color {{{}, {}, {}}}",
				u32::from(r) * 257,
				u32::from(g) * 257,
				u32::from(b) * 257
			),
		],
	}
}

/// The colour (`0xRRGGBB`) in what `style`'s picker printed, or `None` if there is none
/// (e.g. the user cancelled).
pub fn parse_picker_output(style: PickerStyle, text: &str) -> Option<u32> {
	match style {
		PickerStyle::Kde => parse_hex_colour(text),
		PickerStyle::Mac => parse_applescript_colour(text),
	}
}

/// Opens the desktop's colour picker with `start` chosen and waits, off the UI thread, for
/// the user to close it. `Ok(None)` means they cancelled.
pub async fn pick_colour(start: u32) -> Result<Option<u32>, PickError> {
	let style = PickerStyle::current();
	// A oneshot channel carries exactly one message: the thread sends the answer, this task
	// waits for it without blocking anything.
	let (send, receive) = oneshot::channel();
	std::thread::spawn(move || {
		// Fails only if nobody is waiting any more (the app is closing); nothing to do then.
		let _ = send.send(run_picker(style, start));
	});
	receive
		.await
		.unwrap_or_else(|_| Err(PickError::Failed("the colour picker stopped".into())))
}

/// Runs the picker and waits for it (blocking: call it on its own thread).
fn run_picker(style: PickerStyle, start: u32) -> Result<Option<u32>, PickError> {
	let program = style.program();
	let output = match Command::new(program)
		.args(picker_args(style, start))
		.output()
	{
		Ok(output) => output,
		Err(error) if error.kind() == ErrorKind::NotFound => {
			return Err(PickError::NotInstalled);
		}
		Err(error) => return Err(PickError::Failed(format!("{program}: {error}"))),
	};
	let stdout = String::from_utf8_lossy(&output.stdout);
	let stderr = String::from_utf8_lossy(&output.stderr);
	let outcome = picker_outcome(style, output.status.code(), &stdout, &stderr);
	if outcome.is_err() {
		log::warn!("{program} failed ({}): {}", output.status, stderr.trim());
	}
	outcome
}

/// What the picker's exit means. `exit_code` is `None` when it didn't exit normally (it
/// crashed or was killed).
///
/// - kcolorchooser exits with a code other than 0 when closed without choosing (Cancel or the
///   window's close button), printing nothing to explain it. That is a cancel, not a failure,
///   and anything it printed is ignored, so a cancel never changes the colour.
/// - AppleScript reports Cancel as error -128; any other error is a failure.
pub fn picker_outcome(
	style: PickerStyle,
	exit_code: Option<i32>,
	stdout: &str,
	stderr: &str,
) -> Result<Option<u32>, PickError> {
	let failed = || Err(PickError::Failed(format!("{} failed", style.program())));
	match (style, exit_code) {
		(_, Some(0)) => Ok(parse_picker_output(style, stdout)),
		(_, None) => failed(),
		(PickerStyle::Kde, Some(_)) => Ok(None),
		(PickerStyle::Mac, Some(_)) if stderr.contains("-128") => Ok(None),
		(PickerStyle::Mac, Some(_)) => failed(),
	}
}

/// Red, green and blue of `0xRRGGBB`.
fn channels(rgb: u32) -> (u8, u8, u8) {
	let [_, r, g, b] = rgb.to_be_bytes();
	(r, g, b)
}

/// The last `#rrggbb` word in `text`.
fn parse_hex_colour(text: &str) -> Option<u32> {
	text.split_whitespace()
		.filter_map(|word| word.strip_prefix('#'))
		.filter(|hex| hex.len() == 6)
		.filter_map(|hex| u32::from_str_radix(hex, 16).ok())
		.next_back()
}

/// `r, g, b` with 0–65535 a channel (AppleScript's colour), as `0xRRGGBB`.
fn parse_applescript_colour(text: &str) -> Option<u32> {
	let text = text.trim().trim_start_matches('{').trim_end_matches('}');
	let values: Vec<u32> = text
		.split(',')
		.map(|part| part.trim().parse::<u32>().ok().filter(|&v| v <= 65535))
		.collect::<Option<_>>()?;
	let [r, g, b] = values[..] else {
		return None;
	};
	// Round to the nearest 8-bit value: 65535 → 255, 32896 → 128.
	let to_byte = |value: u32| (value * 255 + 32767) / 65535;
	Some((to_byte(r) << 16) | (to_byte(g) << 8) | to_byte(b))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn kde_picker_opens_on_the_current_colour_and_prints_it() {
		assert_eq!(
			picker_args(PickerStyle::Kde, 0xff8800),
			["--print", "--color", "#ff8800"]
		);
		assert_eq!(
			parse_picker_output(PickerStyle::Kde, "#30d158\n"),
			Some(0x30d158)
		);
		assert_eq!(
			parse_picker_output(PickerStyle::Kde, "#FF0000\n"),
			Some(0xff0000)
		);
	}

	#[test]
	fn kde_picker_output_without_a_colour_is_none() {
		assert_eq!(parse_picker_output(PickerStyle::Kde, ""), None);
		assert_eq!(parse_picker_output(PickerStyle::Kde, "#12345\n"), None);
		assert_eq!(parse_picker_output(PickerStyle::Kde, "#zzzzzz\n"), None);
	}

	#[test]
	fn mac_picker_opens_on_the_current_colour_in_16_bit_channels() {
		assert_eq!(
			picker_args(PickerStyle::Mac, 0xff8000),
			["-e", "choose color default color {65535, 32896, 0}"]
		);
	}

	#[test]
	fn mac_picker_output_is_read_as_16_bit_channels() {
		assert_eq!(
			parse_picker_output(PickerStyle::Mac, "65535, 32896, 0\n"),
			Some(0xff8000)
		);
		assert_eq!(
			parse_picker_output(PickerStyle::Mac, "{0, 0, 65535}"),
			Some(0x0000ff)
		);
		assert_eq!(parse_picker_output(PickerStyle::Mac, ""), None);
		assert_eq!(parse_picker_output(PickerStyle::Mac, "1, 2"), None);
		assert_eq!(parse_picker_output(PickerStyle::Mac, "70000, 0, 0"), None);
	}

	#[test]
	fn closing_kcolorchooser_without_choosing_is_a_cancel_not_a_failure() {
		// Closed without choosing: a non-zero exit and no explanation.
		assert_eq!(picker_outcome(PickerStyle::Kde, Some(1), "", ""), Ok(None));
		// Even if it printed the colour it opened on, a cancel changes nothing.
		assert_eq!(
			picker_outcome(PickerStyle::Kde, Some(1), "#30d158\n", ""),
			Ok(None)
		);
		// OK pressed.
		assert_eq!(
			picker_outcome(PickerStyle::Kde, Some(0), "#7850ff\n", ""),
			Ok(Some(0x7850ff))
		);
		// Crashed or killed: a real failure.
		assert_eq!(
			picker_outcome(PickerStyle::Kde, None, "", ""),
			Err(PickError::Failed("kcolorchooser failed".into()))
		);
	}

	#[test]
	fn mac_picker_cancel_is_error_128_and_other_errors_fail() {
		let cancel = "execution error: User canceled. (-128)";
		assert_eq!(
			picker_outcome(PickerStyle::Mac, Some(1), "", cancel),
			Ok(None)
		);
		assert_eq!(
			picker_outcome(PickerStyle::Mac, Some(1), "", "syntax error"),
			Err(PickError::Failed("osascript failed".into()))
		);
		assert_eq!(
			picker_outcome(PickerStyle::Mac, Some(0), "65535, 0, 0\n", ""),
			Ok(Some(0xff0000))
		);
	}

	#[test]
	fn a_missing_picker_asks_for_kcolorchooser_on_linux_only() {
		assert_eq!(
			not_installed_message(PickerStyle::Kde),
			"To pick any colour, please install kcolorchooser (the \"kcolorchooser\" package), \
			 then click the button again."
		);
		assert_eq!(
			not_installed_message(PickerStyle::Mac),
			"Can't open the colour picker: osascript is missing."
		);
	}

	#[test]
	fn each_platform_uses_its_own_picker() {
		let expected = if cfg!(target_os = "macos") {
			PickerStyle::Mac
		} else {
			PickerStyle::Kde
		};
		assert_eq!(PickerStyle::current(), expected);
	}
}
