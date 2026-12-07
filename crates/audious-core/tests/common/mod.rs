//! Helpers shared by the integration tests. (A folder with a `mod.rs` is not built as a test
//! of its own.)

use std::path::PathBuf;

/// The path of a file in `test-audio/`, or `None` (with a note) if it hasn't been generated.
pub fn test_file(name: &str) -> Option<PathBuf> {
	let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("../../test-audio")
		.join(name);
	if path.exists() {
		Some(path)
	} else {
		eprintln!(
			"skipping: {} missing (run scripts/gen-test-audio.sh)",
			path.display()
		);
		None
	}
}
