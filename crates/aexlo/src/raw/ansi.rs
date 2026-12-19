//! The ANSI callbacks in `PF_UtilCallbacks`.

use after_effects_sys::{A_FpLong, A_char, PF_ANSICallbacksBlock};

// The platform's own `vsprintf`. The UCRT defines it inline in its headers;
// `legacy_stdio_definitions` is the library that exports it.
#[cfg_attr(all(windows, target_env = "msvc"), link(name = "legacy_stdio_definitions"))]
unsafe extern "C" {
	fn vsprintf(dst: *mut std::ffi::c_char, fmt: *const std::ffi::c_char, args: std::ffi::VaList) -> std::ffi::c_int;
}

unsafe extern "C" {
	fn atan(x: A_FpLong) -> A_FpLong;
	fn atan2(y: A_FpLong, x: A_FpLong) -> A_FpLong;
	fn ceil(x: A_FpLong) -> A_FpLong;
	fn cos(x: A_FpLong) -> A_FpLong;
	fn exp(x: A_FpLong) -> A_FpLong;
	fn fabs(x: A_FpLong) -> A_FpLong;
	fn floor(x: A_FpLong) -> A_FpLong;
	fn fmod(x: A_FpLong, y: A_FpLong) -> A_FpLong;
	fn hypot(x: A_FpLong, y: A_FpLong) -> A_FpLong;
	fn log(x: A_FpLong) -> A_FpLong;
	fn log10(x: A_FpLong) -> A_FpLong;
	fn pow(x: A_FpLong, y: A_FpLong) -> A_FpLong;
	fn sin(x: A_FpLong) -> A_FpLong;
	fn sqrt(x: A_FpLong) -> A_FpLong;
	fn tan(x: A_FpLong) -> A_FpLong;
	fn asin(x: A_FpLong) -> A_FpLong;
	fn acos(x: A_FpLong) -> A_FpLong;
	fn strcpy(dst: *mut A_char, src: *const A_char) -> *mut A_char;
}

/// `sprintf()`, forwarded to the platform's `vsprintf`.
///
/// The plugin's variadic call arrives here as a `va_list`, and `vsprintf` is
/// the C library function that formats one.
///
/// # Safety
///
/// `dst` points to a writable buffer large enough for the formatted text,
/// `fmt` is a valid, null-terminated C string, and the variadic arguments
/// match its conversions.
pub(crate) unsafe extern "C" fn sprintf_sys(dst: *mut A_char, fmt: *const A_char, args: ...) -> std::ffi::c_int {
	// Crash strategy, docs/crash.md §3: `sprintf` takes no `effect_ref`, so the
	// guard stashes a panic on the thread-local context of the command in
	// progress, and the plugin sees `-1`, sprintf's error value.
	super::guard(-1, std::ptr::null_mut(), || {
		if dst.is_null() || fmt.is_null() {
			return -1;
		}

		unsafe { vsprintf(dst, fmt, args) }
	})
}

/// The ANSI callbacks block.
pub(crate) const CALLBACKS: PF_ANSICallbacksBlock = PF_ANSICallbacksBlock {
	atan: Some(atan),
	atan2: Some(atan2),
	ceil: Some(ceil),
	cos: Some(cos),
	exp: Some(exp),
	fabs: Some(fabs),
	floor: Some(floor),
	fmod: Some(fmod),
	hypot: Some(hypot),
	log: Some(log),
	log10: Some(log10),
	pow: Some(pow),
	sin: Some(sin),
	sqrt: Some(sqrt),
	tan: Some(tan),
	sprintf: Some(sprintf_sys),
	strcpy: Some(strcpy),
	asin: Some(asin),
	acos: Some(acos),
	unused_longA: [0],
};

#[cfg(test)]
mod tests {
	use std::ffi::CStr;
	use std::ptr::{null, null_mut};

	use super::*;

	const EPSILON: f64 = 1e-12;

	fn close(a: f64, b: f64) {
		assert!((a - b).abs() < EPSILON, "{a} is not close to {b}");
	}

	fn unary(f: Option<unsafe extern "C" fn(A_FpLong) -> A_FpLong>, x: A_FpLong) -> A_FpLong {
		unsafe { f.unwrap()(x) }
	}

	fn binary(f: Option<unsafe extern "C" fn(A_FpLong, A_FpLong) -> A_FpLong>, x: A_FpLong, y: A_FpLong) -> A_FpLong {
		unsafe { f.unwrap()(x, y) }
	}

	#[test]
	fn math_callbacks_answer_like_the_c_library() {
		close(unary(CALLBACKS.atan, 1.0), std::f64::consts::FRAC_PI_4);
		close(binary(CALLBACKS.atan2, 1.0, 0.0), std::f64::consts::FRAC_PI_2);
		assert_eq!(unary(CALLBACKS.ceil, 1.2), 2.0);
		assert_eq!(unary(CALLBACKS.cos, 0.0), 1.0);
		assert_eq!(unary(CALLBACKS.exp, 0.0), 1.0);
		assert_eq!(unary(CALLBACKS.fabs, -2.5), 2.5);
		assert_eq!(unary(CALLBACKS.floor, 1.8), 1.0);
		assert_eq!(binary(CALLBACKS.fmod, -5.0, 3.0), -2.0);
		assert_eq!(binary(CALLBACKS.hypot, 3.0, 4.0), 5.0);
		close(unary(CALLBACKS.log, std::f64::consts::E), 1.0);
		assert_eq!(unary(CALLBACKS.log10, 100.0), 2.0);
		assert_eq!(binary(CALLBACKS.pow, 2.0, 10.0), 1024.0);
		assert_eq!(unary(CALLBACKS.sin, std::f64::consts::FRAC_PI_2), 1.0);
		assert_eq!(unary(CALLBACKS.sqrt, 9.0), 3.0);
		assert_eq!(unary(CALLBACKS.tan, 0.0), 0.0);
		close(unary(CALLBACKS.asin, 1.0), std::f64::consts::FRAC_PI_2);
		assert_eq!(unary(CALLBACKS.acos, 1.0), 0.0);
	}

	#[test]
	fn sprintf_callback_formats_like_the_c_library() {
		let mut buffer = [0 as A_char; 16];

		let written = unsafe { sprintf_sys(buffer.as_mut_ptr(), c"%d".as_ptr(), 42_i32) };

		assert_eq!(written, 2);
		assert_eq!(unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_str(), Ok("42"));
	}

	#[test]
	fn sprintf_callback_rejects_null_pointers() {
		let mut buffer = [0 as A_char; 8];

		assert_eq!(unsafe { sprintf_sys(null_mut(), c"%d".as_ptr(), 1) }, -1);
		assert_eq!(unsafe { sprintf_sys(buffer.as_mut_ptr(), null(), 1) }, -1);
	}

	#[test]
	fn strcpy_callback_copies_the_terminator() {
		let mut buffer = [0 as A_char; 8];

		unsafe { CALLBACKS.strcpy.unwrap()(buffer.as_mut_ptr(), c"abc".as_ptr()) };

		assert_eq!(unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_str(), Ok("abc"));
	}

	#[test]
	fn every_callback_is_present() {
		macro_rules! assert_present {
			($($field:ident),* $(,)?) => {
				$(assert!(CALLBACKS.$field.is_some(), "ansi.{} is null", stringify!($field));)*
			};
		}

		assert_present!(
			atan, atan2, ceil, cos, exp, fabs, floor, fmod, hypot, log, log10, pow, sin, sqrt, tan
		);
		assert_present!(sprintf, strcpy, asin, acos);
	}
}
