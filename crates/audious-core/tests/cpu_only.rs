//! Guard for AUD-111: the audio side (decoding, ReplayGain, equalizer, effects, resampling)
//! must run on the CPU. The GPU belongs to the window only, so neither `audious-core` (the
//! playback engine and its effects) nor `audious-library` (which measures ReplayGain loudness)
//! may depend on a GPU or UI crate.

/// Crates that would pull the GPU (or the window toolkit) into the audio side.
const FORBIDDEN: &[&str] = &[
	"gpui", "wgpu", "blade", "ash", "vulkano", "opencl3", "ocl", "cudarc", "rust-gpu",
];

/// `audious-core`'s manifest: playback, ReplayGain, equalizer and the other effects.
const CORE_MANIFEST: &str = include_str!("../Cargo.toml");

/// `audious-library`'s manifest: the ReplayGain scan measures loudness there.
const LIBRARY_MANIFEST: &str = include_str!("../../audious-library/Cargo.toml");

/// The names listed in a `Cargo.toml`'s dependency tables.
fn declared_dependencies(manifest: &str) -> Vec<String> {
	let mut in_dependencies = false;
	let mut names = Vec::new();
	for line in manifest.lines() {
		let line = line.trim();
		if line.starts_with('[') {
			// Any table with "dependencies" in its name (also the Linux-only one).
			in_dependencies = line.contains("dependencies");
		} else if in_dependencies
			&& !line.starts_with('#')
			&& let Some((name, _)) = line.split_once('=')
		{
			names.push(name.trim().trim_end_matches(".workspace").to_string());
		}
	}
	names
}

/// Fails if `manifest` names a forbidden crate. `known` is a dependency the crate is sure to
/// have, so a broken parser that finds nothing can't pass by accident.
fn assert_cpu_only(crate_name: &str, manifest: &str, known: &str) {
	let names = declared_dependencies(manifest);
	assert!(
		names.iter().any(|name| name == known),
		"the manifest parser didn't find `{known}` in {crate_name}: {names:?}"
	);
	for name in &names {
		assert!(
			!FORBIDDEN.contains(&name.as_str()),
			"{crate_name} must stay on the CPU, but it depends on `{name}`"
		);
	}
}

#[test]
fn audio_core_has_no_gpu_dependencies() {
	assert_cpu_only("audious-core", CORE_MANIFEST, "symphonia");
}

#[test]
fn library_has_no_gpu_dependencies() {
	assert_cpu_only("audious-library", LIBRARY_MANIFEST, "ebur128");
}

#[test]
fn parser_catches_a_gpu_dependency() {
	let manifest = "[dependencies]\nsymphonia.workspace = true\nwgpu = \"25\"\n";
	let names = declared_dependencies(manifest);
	assert!(names.iter().any(|name| FORBIDDEN.contains(&name.as_str())));
}
