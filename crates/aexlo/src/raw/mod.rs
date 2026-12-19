use std::{any::Any, cell::Cell, ptr::null_mut};

use after_effects_sys::PF_ProgPtr;

use crate::instance::CommandContext;

pub(crate) mod ansi;
pub(crate) mod interact;

thread_local! {
	/// The [`CommandContext`] of the command in progress on this thread, for
	/// callbacks that take no `effect_ref` (crash strategy, docs/crash.md §3).
	static CURRENT_CONTEXT: Cell<*mut CommandContext> = const { Cell::new(null_mut()) };
}

/// Registers the [`CommandContext`] of the command starting on this thread,
/// restoring the previous registration when dropped — on the normal way out
/// and on unwind alike (crash strategy, docs/crash.md §3). One guard lives on
/// `call_command_at`'s stack for exactly as long as the plugin can call back.
pub(crate) struct CommandScope {
	previous: *mut CommandContext,
}

impl CommandScope {
	pub(crate) fn new(context: &mut CommandContext) -> Self {
		let context = std::ptr::from_mut(context);
		let previous = CURRENT_CONTEXT.with(|current| current.replace(context));
		Self { previous }
	}
}

impl Drop for CommandScope {
	fn drop(&mut self) {
		CURRENT_CONTEXT.with(|current| current.set(self.previous));
	}
}

/// The crash-strategy guard for every `extern "C"` callback aexlo hands to a
/// plugin (docs/crash.md §3): run `f`, and if it panics, stash the panic on
/// the command's context and return `fallback` so the plugin exits its C
/// frames normally. `call_command_at` resumes the stashed panic once the
/// plugin returns, so no panic is ever swallowed.
///
/// `effect_ref` is the callback's `effect_ref`, or null when the callback
/// takes none — the panic is stashed on the thread-local command context then,
/// and when no command is in progress the fallback value alone is what the
/// plugin sees.
pub(crate) fn guard<R>(fallback: R, effect_ref: PF_ProgPtr, f: impl FnOnce() -> R) -> R {
	match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
		Ok(value) => value,
		Err(payload) => {
			stash_panic(effect_ref, payload);
			fallback
		}
	}
}

/// Stashes the first panic of the command in progress (docs/crash.md §3).
fn stash_panic(effect_ref: PF_ProgPtr, payload: Box<dyn Any + Send>) {
	if !effect_ref.is_null() {
		// SAFETY: `effect_ref` is the live `CommandContext` of the command in
		// progress, per the module contract of `interact`.
		unsafe { &*effect_ref.cast::<CommandContext>() }.stash_panic(payload);
		return;
	}
	let current = CURRENT_CONTEXT.with(Cell::get);
	if !current.is_null() {
		// SAFETY: registered by [`CommandScope`] for the command in progress
		// on this thread.
		unsafe { &*current }.stash_panic(payload);
	}
	// No command is in progress: the callback's fallback value alone is the
	// contract (docs/crash.md §3).
}

#[repr(transparent)]
pub(crate) struct StaticTable<T>(T);

// SAFETY: 格納する T は不変の C 関数ポインタテーブル（および NULL 予約枠）のみであり、
// 初期化後に一切書き換えられないため、スレッド間共有は健全。
unsafe impl<T> Sync for StaticTable<T> {}

impl<T> StaticTable<T> {
	pub const fn new(inner: T) -> Self {
		Self(inner)
	}

	pub const fn get(&'static self) -> &'static T {
		&self.0
	}

	pub fn as_mut_ptr(&'static self) -> *mut T {
		(&raw const self.0).cast_mut()
	}
}

#[cfg(test)]
mod tests {
	use after_effects_sys::{PF_Err, PF_Err_INTERNAL_STRUCT_DAMAGED, PF_Err_NONE};

	use super::*;

	fn context() -> CommandContext {
		CommandContext {
			cmd: 0,
			instance: null_mut(),
			added_params: Vec::new(),
			stashed_panic: std::sync::Mutex::new(None),
		}
	}

	/// Runs `f` with the default panic hook silenced, so a deliberate panic
	/// does not spam the test output.
	fn silently<T>(f: impl FnOnce() -> T) -> T {
		let previous = std::panic::take_hook();
		std::panic::set_hook(Box::new(|_| {}));
		let value = f();
		std::panic::set_hook(previous);
		value
	}

	#[test]
	fn guard_passes_the_value_of_a_calm_body_through() {
		let mut context = context();
		let code = guard(
			PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err,
			std::ptr::from_mut(&mut context).cast(),
			|| PF_Err_NONE as PF_Err,
		);
		assert_eq!(code, PF_Err_NONE as PF_Err);
		assert!(context.stashed_panic.lock().unwrap().is_none());
	}

	#[test]
	fn guard_returns_the_fallback_and_stashes_the_panic() {
		let mut context = context();
		let code = silently(|| {
			guard(
				PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err,
				std::ptr::from_mut(&mut context).cast(),
				|| panic!("callback bug"),
			)
		});
		assert_eq!(code, PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err);
		assert!(context.stashed_panic.lock().unwrap().is_some());
	}

	#[test]
	fn a_callback_without_effect_ref_stashes_on_the_threads_context() {
		let mut context = context();
		let scope = CommandScope::new(&mut context);
		let code = silently(|| guard(-1, null_mut(), || panic!("sprintf bug")));
		assert_eq!(code, -1);
		assert!(context.stashed_panic.lock().unwrap().is_some());
		drop(scope);
	}

	#[test]
	fn without_any_context_the_fallback_value_is_all_the_plugin_sees() {
		let code = silently(|| guard(-1, null_mut(), || panic!("off command")));
		assert_eq!(code, -1);
	}

	#[test]
	fn only_the_first_panic_of_a_command_is_stashed() {
		let mut context = context();
		context.stash_panic(Box::new("first"));
		context.stash_panic(Box::new("second"));
		let stashed = context.take_stashed_panic().unwrap();
		assert_eq!(stashed.downcast_ref::<&str>(), Some(&"first"));
	}
}
