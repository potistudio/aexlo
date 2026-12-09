//! Status codes, the per-thread error message and the guard every exported
//! function runs its body in.

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};

use aexlo::AexloError;

/// The result of an `aexlo_*` call. `AEXLO_OK` is success; any other value
/// is one of the `AEXLO_ERR_*` codes, and `aexlo_last_error` describes it.
pub type AexloStatus = i32;

/// The call succeeded.
pub const AEXLO_OK: AexloStatus = 0;
/// A pointer was NULL, or a value was out of its range.
pub const AEXLO_ERR_INVALID_ARGUMENT: AexloStatus = 1;
/// No plugin binary exists at the path.
pub const AEXLO_ERR_NOT_FOUND: AexloStatus = 2;
/// The plugin binary could not be opened, has no entry point, or has an
/// invalid PiPL.
pub const AEXLO_ERR_LOAD: AexloStatus = 3;
/// The plugin returned an error from a command.
pub const AEXLO_ERR_PLUGIN: AexloStatus = 4;
/// The parameter index is out of range, or the value is for another kind of
/// parameter.
pub const AEXLO_ERR_PARAM: AexloStatus = 5;
/// An image or size does not fit: wrong dimensions, zero, or too large.
pub const AEXLO_ERR_LAYER: AexloStatus = 6;
/// The string buffer is too small. The buffer holds the string cut short,
/// and `out_len` holds the full length.
pub const AEXLO_ERR_BUFFER_TOO_SMALL: AexloStatus = 7;
/// The instance was used from a thread other than the one that loaded it.
pub const AEXLO_ERR_WRONG_THREAD: AexloStatus = 8;
/// aexlo panicked. The instance may be left in an inconsistent state, so free
/// it, unless this came from `aexlo_free`: the instance is freed then.
pub const AEXLO_ERR_PANIC: AexloStatus = 9;
/// The plugin stopped because the render was cancelled.
pub const AEXLO_ERR_CANCELLED: AexloStatus = 10;
/// The GPU render path could not be used.
pub const AEXLO_ERR_GPU: AexloStatus = 11;
/// An error this version of the C API has no code for.
pub const AEXLO_ERR_UNKNOWN: AexloStatus = 255;

thread_local! {
	static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The message of the last failed call on this thread. Empty once the
/// thread has begun to destroy its thread-locals.
pub(crate) fn last_error() -> String {
	LAST_ERROR.try_with(|e| e.borrow().clone()).unwrap_or_default()
}

/// Record the message of a failed call. A call made while the thread
/// destroys its thread-locals, such as from a C++ `thread_local`
/// destructor, has nowhere to keep it, and it is dropped: `guard` runs this
/// outside `catch_unwind`, so it must not panic.
fn set_last_error(message: String) {
	let _ = LAST_ERROR.try_with(|e| *e.borrow_mut() = message);
}

/// A failed call: the status to return and the message for `aexlo_last_error`.
#[derive(Debug)]
pub(crate) struct Failure {
	pub(crate) status: AexloStatus,
	pub(crate) message: String,
}

impl Failure {
	pub(crate) fn new(status: AexloStatus, message: impl Into<String>) -> Self {
		Self {
			status,
			message: message.into(),
		}
	}

	pub(crate) fn invalid(message: impl Into<String>) -> Self {
		Self::new(AEXLO_ERR_INVALID_ARGUMENT, message)
	}
}

impl From<AexloError> for Failure {
	fn from(error: AexloError) -> Self {
		let status = match &error {
			e if e.is_cancelled() => AEXLO_ERR_CANCELLED,
			AexloError::PluginNotFound { .. } => AEXLO_ERR_NOT_FOUND,
			AexloError::PluginLoad { .. }
			| AexloError::InvalidPipl { .. }
			| AexloError::AmbiguousBundle { .. }
			| AexloError::PluginNotLoaded => AEXLO_ERR_LOAD,
			AexloError::PluginExecutionFailed { .. } => AEXLO_ERR_PLUGIN,
			AexloError::ParamIndexOutOfBounds { .. } | AexloError::ParamTypeMismatch { .. } => AEXLO_ERR_PARAM,
			AexloError::InvalidSize { .. } | AexloError::Layer(_) | AexloError::DepthMismatch { .. } => AEXLO_ERR_LAYER,
			AexloError::GpuRenderDeclined | AexloError::GpuUnavailable | AexloError::Gpu(_) => AEXLO_ERR_GPU,
			_ => AEXLO_ERR_UNKNOWN,
		};
		Self::new(status, error.to_string())
	}
}

/// Run `body`, turning its failure or panic into a status and recording the
/// message for `aexlo_last_error`. A successful call leaves the message as
/// it was.
pub(crate) fn guard(body: impl FnOnce() -> Result<(), Failure>) -> AexloStatus {
	match catch_unwind(AssertUnwindSafe(body)) {
		Ok(Ok(())) => AEXLO_OK,
		Ok(Err(failure)) => {
			set_last_error(failure.message);
			failure.status
		}
		Err(payload) => {
			let detail = payload
				.downcast_ref::<&str>()
				.map(|s| (*s).to_string())
				.or_else(|| payload.downcast_ref::<String>().cloned())
				.unwrap_or_else(|| "unknown payload".to_string());
			set_last_error(format!("aexlo panicked: {detail}"));
			AEXLO_ERR_PANIC
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn guard_records_the_message_of_a_failure() {
		let status = guard(|| Err(Failure::invalid("width is 0")));
		assert_eq!(status, AEXLO_ERR_INVALID_ARGUMENT);
		assert_eq!(last_error(), "width is 0");
	}

	#[test]
	fn guard_turns_a_panic_into_a_status() {
		let status = guard(|| panic!("boom"));
		assert_eq!(status, AEXLO_ERR_PANIC);
		assert_eq!(last_error(), "aexlo panicked: boom");
	}

	#[test]
	fn success_keeps_the_last_message() {
		guard(|| Err(Failure::invalid("first")));
		assert_eq!(guard(|| Ok(())), AEXLO_OK);
		assert_eq!(last_error(), "first");
	}
}
