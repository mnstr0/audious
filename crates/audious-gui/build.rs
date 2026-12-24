//! Runs before the player is compiled. Puts the icon into the Windows program; does nothing for
//! the other systems, where the launcher entry or the app bundle has the icon.

fn main() {
	let icon = concat!(
		env!("CARGO_MANIFEST_DIR"),
		"/../../assets/windows/audious.res"
	);
	println!("cargo::rerun-if-changed=build.rs");
	println!("cargo::rerun-if-changed={icon}");
	// The system being built for, which needn't be the one this runs on.
	if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
		println!("cargo::rustc-link-arg-bins={icon}");
	}
}
