//! The `PF_ABORT` and `PF_PROGRESS` callbacks a C caller sets per instance.
//!
//! aexlo asks one process-wide [`AppHost`] whether a render should stop. The
//! C API installs [`CapiHost`] as that host, and it looks the calling
//! instance up by its `effect_ref` in a table of the callbacks each instance
//! was given.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{OnceLock, RwLock};

use aexlo::{AppHost, Host};

use crate::types::{AexloAbortFn, AexloProgressFn};

/// The callbacks one instance was given, with their `user_data`.
#[derive(Clone, Copy, Default)]
pub(crate) struct Callbacks {
	pub abort: Option<(AexloAbortFn, UserData)>,
	pub progress: Option<(AexloProgressFn, UserData)>,
}

impl Callbacks {
	fn is_empty(&self) -> bool {
		self.abort.is_none() && self.progress.is_none()
	}
}

/// The caller's `user_data`, handed back untouched.
#[derive(Clone, Copy)]
pub(crate) struct UserData(pub *mut c_void);

// SAFETY: aexlo never reads through the pointer; it only passes it back to
// the caller's callback, which the caller made safe to run on any thread.
unsafe impl Send for UserData {}
// SAFETY: as for `Send`.
unsafe impl Sync for UserData {}

/// The callbacks of each instance that has any, keyed by its `effect_ref`.
fn table() -> &'static RwLock<HashMap<usize, Callbacks>> {
	static TABLE: OnceLock<RwLock<HashMap<usize, Callbacks>>> = OnceLock::new();
	TABLE.get_or_init(Default::default)
}

/// The callbacks of the instance at `effect`, copied out so none is called
/// while the table is locked.
fn callbacks(effect: usize) -> Callbacks {
	let table = table().read().unwrap_or_else(|e| e.into_inner());
	table.get(&effect).copied().unwrap_or_default()
}

/// Change the callbacks of the instance at `effect`.
pub(crate) fn update(effect: usize, change: impl FnOnce(&mut Callbacks)) {
	let mut table = table().write().unwrap_or_else(|e| e.into_inner());
	let entry = table.entry(effect).or_default();
	change(entry);
	if entry.is_empty() {
		table.remove(&effect);
	}
}

/// Forgets the callbacks of the instance at its `effect_ref` when dropped,
/// once the instance is freed: a later instance may be made at the same
/// address.
pub(crate) struct Forget(pub usize);

impl Drop for Forget {
	fn drop(&mut self) {
		table().write().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
	}
}

/// The [`AppHost`] of the C API: headless, except that it asks each
/// instance's callbacks whether to stop.
struct CapiHost;

impl AppHost for CapiHost {
	fn abort_requested(&self, effect: usize) -> bool {
		match callbacks(effect).abort {
			// SAFETY: the caller of `aexlo_set_abort_callback` gave a function
			// that may run on any thread with this `user_data`.
			Some((Some(abort), user)) => unsafe { abort(user.0) },
			_ => false,
		}
	}

	fn render_progress(&self, effect: usize, current: i32, total: i32) -> bool {
		match callbacks(effect).progress {
			// SAFETY: as in `abort_requested`. The callback returns whether to
			// cancel; aexlo asks whether to go on.
			Some((Some(progress), user)) => !unsafe { progress(user.0, current, total) },
			_ => true,
		}
	}
}

/// The host token, installing [`CapiHost`] the first time. If another host
/// was installed first (only a Rust program that also links this crate can
/// do that), that one stays, and the callbacks are not asked.
pub(crate) fn host() -> Host {
	static HOST: OnceLock<Host> = OnceLock::new();
	*HOST.get_or_init(|| Host::install(CapiHost).unwrap_or_else(|_| Host::get()))
}

#[cfg(test)]
mod tests {
	use super::*;

	unsafe extern "C" fn stop(_: *mut c_void) -> bool {
		true
	}

	#[test]
	fn callbacks_are_kept_per_instance_until_forgotten() {
		// Addresses no real instance has: odd, and far from the heap.
		let (a, b) = (0x1001, 0x1003);
		update(a, |c| c.abort = Some((Some(stop), UserData(std::ptr::null_mut()))));
		assert!(CapiHost.abort_requested(a));
		assert!(!CapiHost.abort_requested(b), "another instance asks nothing");
		assert!(CapiHost.render_progress(a, 1, 2), "no progress callback, go on");

		update(a, |c| c.abort = None);
		assert!(!table().read().unwrap().contains_key(&a), "an empty entry is dropped");

		update(a, |c| c.abort = Some((Some(stop), UserData(std::ptr::null_mut()))));
		drop(Forget(a));
		assert!(!CapiHost.abort_requested(a));
	}
}
