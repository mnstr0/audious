//! Running a small helper program without showing anything on screen.

use std::process::Command;

/// A [`Command`] for `program`. On Windows, a program that works in a console would flash up a
/// black window for a moment; this one doesn't.
#[cfg(target_os = "windows")]
pub fn quiet_command(program: &str) -> Command {
	use std::os::windows::process::CommandExt;
	/// Windows' `CREATE_NO_WINDOW`.
	const NO_WINDOW: u32 = 0x0800_0000;
	let mut command = Command::new(program);
	command.creation_flags(NO_WINDOW);
	command
}

/// A [`Command`] for `program`. Only Windows needs more than that to keep it quiet.
#[cfg(not(target_os = "windows"))]
pub fn quiet_command(program: &str) -> Command {
	Command::new(program)
}
