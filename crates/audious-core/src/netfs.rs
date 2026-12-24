//! Telling a network outage apart from other file errors.
//!
//! Music on a network share (SMB/CIFS, NFS, SSHFS...) becomes unreadable when the network or
//! the server goes down, or when the share was never connected (e.g. the computer started
//! without network). The kernel then reports errors such as "Host is down", "Input/output
//! error", "No such device" or "No such file". This module decides whether such an error most
//! likely means "the network location can't be reached", so the player can say so plainly.
//!
//! It reads two tables, never the share itself (which could hang while the network is down):
//! - `/proc/self/mounts`: what is mounted right now.
//! - `/etc/fstab`: what the system is set up to mount, including shares not connected yet.
//!
//! macOS and Windows have neither table. On Windows, a share opened by its network name
//! (`\\server\share`) is recognised by that name, and Windows' own error numbers tell when the
//! server can't be reached. A share connected as a drive letter (`Z:`) looks like a local disk.

use std::io::{self, ErrorKind};
use std::path::Path;

/// Linux error number for "Host is down". Rust's `ErrorKind` has no variant for it, so we
/// compare the raw number the operating system gave us.
const EHOSTDOWN: i32 = 112;

/// Windows' error numbers for a server or share that can't be reached: "unexpected network
/// error", "network name deleted", "bad network path", "bad network name", "semaphore timeout",
/// "network unreachable", "host unreachable" and "host down".
const WINDOWS_NETWORK_ERRORS: &[i32] = &[59, 64, 53, 67, 121, 1231, 1232, 1256];

/// Filesystem types (as listed in `/proc/self/mounts`) that store files on another machine.
const NETWORK_FS_TYPES: &[&str] = &[
	"nfs",
	"nfs4",
	"cifs",
	"smb3",
	"smbfs",
	"9p",
	"afs",
	"ceph",
	"glusterfs",
	"davfs",
	"fuse.sshfs",
	"fuse.kio-fuse",
	"fuse.gvfsd-fuse",
	"fuse.rclone",
];

/// Whether `err`, raised while reading `path`, looks like the network location is unreachable.
pub fn is_network_outage(path: &Path, err: &io::Error) -> bool {
	if is_network_error(err) {
		return true;
	}
	// Only read the tables when the error alone doesn't settle it. A table that can't be read
	// counts as empty.
	let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
	let fstab = std::fs::read_to_string("/etc/fstab").unwrap_or_default();
	is_outage_given_tables(path, err, &mounts, &fstab)
}

/// [`is_network_outage`], with the text of `/proc/self/mounts` and `/etc/fstab` passed in so
/// tests can supply them.
fn is_outage_given_tables(path: &Path, err: &io::Error, mounts: &str, fstab: &str) -> bool {
	if is_network_error(err) {
		return true;
	}
	// The file belongs on a share that isn't connected: its folder is only an empty
	// placeholder, so whatever went wrong ("No such file", "No such device"...) is because the
	// share is missing.
	if is_disconnected_share_given(path, mounts, fstab) {
		return true;
	}
	// A generic error (often "Input/output error") on a file that lives on a connected network
	// share is almost always the connection. Errors that say something specific about the file
	// itself (missing, no permission, bad data) are not outages.
	!is_about_the_file(err)
		&& (is_windows_share(path, cfg!(target_os = "windows"))
			|| deepest_mount(path, mounts).is_some_and(|(_, fs_type)| is_network_fs(fs_type)))
}

/// Whether `path` is on a network filesystem that is mounted right now (SMB/CIFS, NFS,
/// SSHFS...). Reads the mount table only, never the share. False if it can't be read.
pub fn is_on_network_share(path: &Path) -> bool {
	if is_windows_share(path, cfg!(target_os = "windows")) {
		return true;
	}
	let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
	deepest_mount(path, &mounts).is_some_and(|(_, fs_type)| is_network_fs(fs_type))
}

/// Whether `path` is inside a network share listed in `/etc/fstab` that isn't connected
/// right now, e.g. because the computer started without network. Reads the two tables only,
/// never the share. False if the tables can't be read.
pub fn is_disconnected_share(path: &Path) -> bool {
	let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
	let fstab = std::fs::read_to_string("/etc/fstab").unwrap_or_default();
	is_disconnected_share_given(path, &mounts, &fstab)
}

/// [`is_disconnected_share`], with the two tables passed in. A share counts as disconnected
/// when no network filesystem is mounted on its folder. (With `x-systemd.automount` the
/// folder still has an `autofs` placeholder mounted on it; that doesn't count.)
fn is_disconnected_share_given(path: &Path, mounts: &str, fstab: &str) -> bool {
	let Some((share, fs_type)) = deepest_mount(path, fstab) else {
		return false;
	};
	is_network_fs(fs_type)
		&& !mount_entries(mounts)
			.any(|(mount_point, fs_type)| mount_point == share && is_network_fs(fs_type))
}

/// Whether `path` is a Windows network path such as `\\server\share\song.flac`. The longer
/// spelling `\\?\UNC\server\...` counts too, but `\\?\C:\...` is a local disk.
fn is_windows_share(path: &Path, windows: bool) -> bool {
	if !windows {
		return false;
	}
	let text = path.to_string_lossy().replace('/', "\\");
	match text.strip_prefix(r"\\?\") {
		Some(long) => long.starts_with(r"UNC\"),
		None => text.starts_with(r"\\"),
	}
}

/// Whether a filesystem type stores its files on another machine.
fn is_network_fs(fs_type: &str) -> bool {
	NETWORK_FS_TYPES.contains(&fs_type)
}

/// Errors that only a network connection produces.
fn is_network_error(err: &io::Error) -> bool {
	matches!(
		err.kind(),
		ErrorKind::HostUnreachable
			| ErrorKind::NetworkUnreachable
			| ErrorKind::NetworkDown
			| ErrorKind::NotConnected
			| ErrorKind::ConnectionReset
			| ErrorKind::ConnectionAborted
			| ErrorKind::TimedOut
			| ErrorKind::StaleNetworkFileHandle
	) || err
		.raw_os_error()
		.is_some_and(|code| is_network_error_number(code, cfg!(target_os = "windows")))
}

/// Whether the system's error number `code` means the network. The numbers mean different things
/// on each system: 112 is "host is down" on Linux but "the disk is full" on Windows.
fn is_network_error_number(code: i32, windows: bool) -> bool {
	if windows {
		WINDOWS_NETWORK_ERRORS.contains(&code)
	} else {
		code == EHOSTDOWN
	}
}

/// Errors that describe a problem with the file, not with reaching it.
fn is_about_the_file(err: &io::Error) -> bool {
	matches!(
		err.kind(),
		ErrorKind::NotFound
			| ErrorKind::PermissionDenied
			| ErrorKind::InvalidData
			| ErrorKind::InvalidInput
			| ErrorKind::UnexpectedEof
			| ErrorKind::Unsupported
			| ErrorKind::IsADirectory
	)
}

/// The mount point and filesystem type of the mount holding `path`, from the text of
/// `/proc/self/mounts` or `/etc/fstab`. The deepest mount point that contains `path` is the
/// one it lives on. When several are mounted on the same folder, the last one listed is on
/// top (e.g. a `cifs` share mounted over its `autofs` placeholder), so it wins.
fn deepest_mount<'a>(path: &Path, table: &'a str) -> Option<(String, &'a str)> {
	let mut best: Option<(String, &str)> = None;
	for (mount_point, fs_type) in mount_entries(table) {
		let deeper = best
			.as_ref()
			.is_none_or(|(best_point, _)| mount_point.len() >= best_point.len());
		if deeper && path.starts_with(&mount_point) {
			best = Some((mount_point, fs_type));
		}
	}
	best
}

/// The `(mount point, filesystem type)` of each entry in a mount table. Both tables use the
/// same layout, `source mount_point fs_type options ...`; fstab may also have blank lines and
/// `#` comments, which are skipped.
fn mount_entries(table: &str) -> impl Iterator<Item = (String, &str)> {
	table.lines().filter_map(|line| {
		if line.trim_start().starts_with('#') {
			return None;
		}
		let mut fields = line.split_whitespace();
		let _source = fields.next()?;
		let mount_point = fields.next()?;
		let fs_type = fields.next()?;
		Some((unescape_mount_point(mount_point), fs_type))
	})
}

/// The mount table writes spaces, tabs, newlines and backslashes in paths as octal escapes
/// (`\040` is a space). Turn them back into the real characters.
fn unescape_mount_point(raw: &str) -> String {
	raw.replace("\\040", " ")
		.replace("\\011", "\t")
		.replace("\\012", "\n")
		.replace("\\134", "\\")
}

#[cfg(test)]
mod tests {
	use super::*;

	const MOUNTS: &str = "\
/dev/nvme0n1p2 / ext4 rw,relatime 0 0
tmpfs /tmp tmpfs rw 0 0
//192.0.2.10/media/Music /home/me/Music/Artists_SMB cifs rw,soft 0 0
server:/export /mnt/my\\040nfs nfs4 rw 0 0
";

	/// Like the real setup: the share is set up in fstab with systemd automount.
	const FSTAB: &str = "\
# <file system> <dir> <type> <options> <dump> <pass>
UUID=1234 / btrfs rw 0 0

//192.0.2.10/media/Music /home/me/Music/Artists_SMB cifs _netdev,x-systemd.automount 0 0
";

	/// The live table while that share is connected: the real share is mounted on top of
	/// systemd's `autofs` placeholder.
	const MOUNTS_CONNECTED: &str = "\
/dev/nvme0n1p2 / btrfs rw 0 0
systemd-1 /home/me/Music/Artists_SMB autofs rw 0 0
//192.0.2.10/media/Music /home/me/Music/Artists_SMB cifs rw,soft 0 0
";

	/// The live table while it isn't connected: only the placeholder is there.
	const MOUNTS_DISCONNECTED: &str = "\
/dev/nvme0n1p2 / btrfs rw 0 0
systemd-1 /home/me/Music/Artists_SMB autofs rw 0 0
";

	/// Linux error 5, "Input/output error": what a dropped SMB share usually returns.
	const EIO: i32 = 5;
	/// Linux error 19, "No such device": what a failed systemd automount returns.
	const ENODEV: i32 = 19;

	const SHARE_FILE: &str = "/home/me/Music/Artists_SMB/song.flac";
	const LOCAL_FILE: &str = "/home/me/Music/song.flac";

	fn outage(path: &str, err: io::Error, mounts: &str) -> bool {
		is_outage_given_tables(Path::new(path), &err, mounts, FSTAB)
	}

	#[test]
	fn finds_the_deepest_mount() {
		let fs = |p: &str| deepest_mount(Path::new(p), MOUNTS).map(|(_, fs)| fs);
		assert_eq!(fs("/home/me/Music/Artists_SMB/a/b.flac"), Some("cifs"));
		assert_eq!(fs("/home/me/Music/local.flac"), Some("ext4"));
		assert_eq!(fs("/tmp/x.ogg"), Some("tmpfs"));
		assert_eq!(fs("/mnt/my nfs/song.mp3"), Some("nfs4"));
	}

	#[test]
	fn does_not_match_a_partial_folder_name() {
		// "/tmpfiles" is not inside "/tmp".
		let found = deepest_mount(Path::new("/tmpfiles/x.ogg"), MOUNTS);
		assert_eq!(found.map(|(_, fs)| fs), Some("ext4"));
	}

	#[test]
	fn error_numbers_are_read_for_the_right_system() {
		assert!(is_network_error_number(112, false));
		assert!(!is_network_error_number(112, true), "the disk is full");
		assert!(is_network_error_number(53, true), "bad network path");
		assert!(!is_network_error_number(53, false));
	}

	#[test]
	fn windows_shares_are_known_by_their_name() {
		let share = |path: &str| is_windows_share(Path::new(path), true);
		assert!(share(r"\\nas\music\a.flac"));
		assert!(share("//nas/music/a.flac"));
		assert!(share(r"\\?\UNC\nas\music\a.flac"));
		assert!(!share(r"\\?\C:\Music\a.flac"));
		assert!(!share(r"C:\Music\a.flac"));
		assert!(!is_windows_share(Path::new("//nas/music/a.flac"), false));
	}

	#[test]
	fn network_errors_are_outages_anywhere() {
		let local = Path::new("/");
		// "Host is down" on this system.
		let number = if cfg!(target_os = "windows") {
			1256
		} else {
			EHOSTDOWN
		};
		let host_down = io::Error::from_raw_os_error(number);
		assert!(is_network_outage(local, &host_down));
		assert!(is_network_outage(
			local,
			&io::Error::from(ErrorKind::TimedOut)
		));
	}

	#[test]
	fn a_folder_saved_with_a_trailing_slash_still_matches() {
		let found = deepest_mount(Path::new("/home/me/Music/Artists_SMB/"), MOUNTS_CONNECTED);
		assert_eq!(found.map(|(_, fs)| fs), Some("cifs"));
	}

	#[test]
	fn the_share_on_top_of_its_placeholder_wins() {
		let found = deepest_mount(Path::new(SHARE_FILE), MOUNTS_CONNECTED);
		assert_eq!(found.map(|(_, fs)| fs), Some("cifs"));
	}

	#[test]
	fn io_errors_are_outages_only_on_network_shares() {
		// "Input/output error" on this system. Linux's number for it means "access denied" on
		// Windows, which is about the file.
		let number = if cfg!(target_os = "windows") {
			1117
		} else {
			EIO
		};
		let eio = || io::Error::from_raw_os_error(number);
		assert!(outage(SHARE_FILE, eio(), MOUNTS_CONNECTED));
		assert!(!outage(LOCAL_FILE, eio(), MOUNTS_CONNECTED));
	}

	#[test]
	fn missing_file_on_a_connected_share_is_not_an_outage() {
		let missing = io::Error::from(ErrorKind::NotFound);
		assert!(!outage(SHARE_FILE, missing, MOUNTS_CONNECTED));
	}

	#[test]
	fn any_error_on_a_disconnected_share_is_an_outage() {
		let missing = io::Error::from(ErrorKind::NotFound);
		let no_device = io::Error::from_raw_os_error(ENODEV);
		assert!(outage(SHARE_FILE, missing, MOUNTS_DISCONNECTED));
		assert!(outage(SHARE_FILE, no_device, MOUNTS_DISCONNECTED));
	}

	#[test]
	fn missing_local_file_is_not_an_outage_while_a_share_is_disconnected() {
		let missing = io::Error::from(ErrorKind::NotFound);
		assert!(!outage(LOCAL_FILE, missing, MOUNTS_DISCONNECTED));
	}

	#[test]
	fn fstab_comments_are_ignored() {
		let entries: Vec<_> = mount_entries(FSTAB).collect();
		assert_eq!(entries.len(), 2, "{entries:?}");
	}

	#[test]
	fn file_problems_are_not_outages() {
		let any = Path::new("/");
		assert!(!is_network_outage(
			any,
			&io::Error::from(ErrorKind::NotFound)
		));
		assert!(!is_network_outage(
			any,
			&io::Error::from(ErrorKind::PermissionDenied)
		));
	}
}
