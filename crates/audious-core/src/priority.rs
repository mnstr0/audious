//! Asking the system to run the audio threads before ordinary work, so that a busy computer (a
//! heavy visualizer, a big build) can't make playback stutter.
//!
//! On Linux this goes through RealtimeKit (the `rtkit` package), the desktop's standard service
//! for it: an ordinary program isn't allowed to raise its own threads' priority, but
//! RealtimeKit may do it on its behalf, within safe limits. We ask for "high priority" (a lower
//! nice level), not "real-time": a high-priority thread runs before ordinary work, but can't
//! take over the computer even if something goes wrong. Without RealtimeKit nothing changes,
//! and playback works as before.
//!
//! On macOS and Windows nothing is done: Core Audio already runs its output thread at real-time
//! priority, and on Windows cpal raises the thread that feeds the sound card.

/// Ask the system to run the calling thread (called `name` in the log) before ordinary work.
/// Returns at once: the request is made on a helper thread, so playback never waits for it.
pub fn raise_current_thread(name: &'static str) {
	#[cfg(target_os = "linux")]
	linux::raise_current_thread(name);
	if !cfg!(target_os = "linux") {
		log::debug!("{name}: left at the priority the system gives it");
	}
}

#[cfg(target_os = "linux")]
mod linux {
	use std::collections::HashSet;
	use std::path::Path;
	use std::sync::OnceLock;
	use std::sync::mpsc::{self, Receiver, Sender};

	/// The nice level to ask for (lower runs first; ordinary work is 0). The same as
	/// PulseAudio asks for; RealtimeKit allows down to -15 by default.
	const NICE_LEVEL: i32 = -11;

	/// A thread to raise: its thread id (as the kernel numbers it) and its name for the log.
	type Request = (u64, &'static str);

	/// Where requests go: the helper thread, started on first use (`None` if it couldn't be).
	/// (`OnceLock` holds a value that is filled in on first use and shared after that.)
	static REQUESTS: OnceLock<Option<Sender<Request>>> = OnceLock::new();

	pub(super) fn raise_current_thread(name: &'static str) {
		let Some(thread) = current_thread_id() else {
			log::info!("{name}: can't find its thread id, so its priority stays as it is");
			return;
		};
		if let Some(requests) = REQUESTS.get_or_init(start_helper) {
			// If the helper has stopped (no system bus), there is nothing more to do.
			let _ = requests.send((thread, name));
		}
	}

	/// The calling thread's id as the kernel numbers it, from the `/proc/thread-self` link,
	/// which points at `<process id>/task/<thread id>`.
	pub(super) fn current_thread_id() -> Option<u64> {
		thread_id_from_link(&std::fs::read_link("/proc/thread-self").ok()?)
	}

	/// The thread id at the end of a `/proc/thread-self` link (see [`current_thread_id`]).
	pub(super) fn thread_id_from_link(link: &Path) -> Option<u64> {
		link.file_name()?.to_str()?.parse().ok()
	}

	/// Start the helper thread that talks to RealtimeKit, and return where to send it requests.
	fn start_helper() -> Option<Sender<Request>> {
		let (requests, incoming) = mpsc::channel();
		std::thread::Builder::new()
			.name("audious-priority".into())
			.spawn(move || helper(incoming))
			.map_err(|e| log::info!("audio thread priority: no helper thread ({e})"))
			.ok()?;
		Some(requests)
	}

	/// Ask RealtimeKit to raise each thread that comes in, logging the outcome once per thread
	/// name (streams are reopened at track changes, so the same threads come back often).
	fn helper(incoming: Receiver<Request>) {
		let connection = match zbus::block_on(zbus::Connection::system()) {
			Ok(connection) => connection,
			Err(e) => {
				log::info!("audio thread priority: can't reach the system bus ({e})");
				return;
			}
		};
		let mut reported = HashSet::new();
		for (thread, name) in incoming {
			let outcome = zbus::block_on(make_high_priority(&connection, thread));
			if !reported.insert(name) {
				continue;
			}
			match outcome {
				Ok(()) => log::info!("{name}: now runs at high priority (nice {NICE_LEVEL})"),
				Err(e) => log::info!("{name}: priority stays as it is: {}", explain(&e)),
			}
		}
	}

	/// Ask RealtimeKit to give `thread` (of this process) the nice level [`NICE_LEVEL`].
	async fn make_high_priority(connection: &zbus::Connection, thread: u64) -> zbus::Result<()> {
		connection
			.call_method(
				Some("org.freedesktop.RealtimeKit1"),
				"/org/freedesktop/RealtimeKit1",
				Some("org.freedesktop.RealtimeKit1"),
				"MakeThreadHighPriority",
				&(thread, NICE_LEVEL),
			)
			.await?;
		Ok(())
	}

	/// A plain explanation of why RealtimeKit didn't raise a thread.
	pub(super) fn explain(e: &zbus::Error) -> String {
		// zbus reports well-known D-Bus errors such as "no such service" as its own `FDO`
		// errors, and others as a plain `MethodError` with the error's name.
		let not_installed = match e {
			zbus::Error::FDO(fdo) => matches!(**fdo, zbus::fdo::Error::ServiceUnknown(_)),
			zbus::Error::MethodError(name, _, _) => {
				name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown"
			}
			_ => false,
		};
		if not_installed {
			"RealtimeKit isn't installed (the rtkit package)".to_string()
		} else {
			e.to_string()
		}
	}
}

#[cfg(test)]
mod tests {
	// These read Linux's /proc, which macOS doesn't have.
	#[cfg(target_os = "linux")]
	#[test]
	fn thread_ids_come_from_the_thread_self_link() {
		use super::linux::{current_thread_id, thread_id_from_link};
		use std::path::Path;
		assert_eq!(thread_id_from_link(Path::new("4242/task/4243")), Some(4243));
		assert_eq!(thread_id_from_link(Path::new("4242/task/oops")), None);
		// Each thread has its own id.
		let here = current_thread_id().expect("this thread's id");
		let there = std::thread::spawn(current_thread_id)
			.join()
			.expect("thread")
			.expect("that thread's id");
		assert_ne!(here, there);
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn a_missing_realtimekit_is_explained_plainly() {
		let missing = zbus::Error::FDO(Box::new(zbus::fdo::Error::ServiceUnknown(
			"The name is not activatable".into(),
		)));
		assert_eq!(
			super::linux::explain(&missing),
			"RealtimeKit isn't installed (the rtkit package)"
		);
		// Other problems are passed on as they are.
		let other = zbus::Error::FDO(Box::new(zbus::fdo::Error::AccessDenied("no".into())));
		assert_ne!(
			super::linux::explain(&other),
			"RealtimeKit isn't installed (the rtkit package)"
		);
	}

	#[test]
	fn raising_a_thread_returns_at_once() {
		// Even without RealtimeKit (or a system bus), asking never blocks or panics.
		let started = std::time::Instant::now();
		super::raise_current_thread("test thread");
		assert!(started.elapsed() < std::time::Duration::from_millis(50));
	}
}
