#[cfg_attr(windows, link(name = "legacy_stdio_definitions"))]
unsafe extern "C" {
	fn vsprintf(dst: *mut std::ffi::c_char, fmt: *const std::ffi::c_char, args: std::ffi::VaList) -> std::ffi::c_int;
}

pub(crate) unsafe extern "C" fn sprintf_sys(
	dst: *mut after_effects_sys::A_char,
	fmt: *const after_effects_sys::A_char,
	args: ...
) -> std::ffi::c_int {
	std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
		if dst.is_null() || fmt.is_null() {
			return -1;
		}

		let written = unsafe { vsprintf(dst, fmt, args) };
		written
	}))
	.unwrap_or(-1)
}
