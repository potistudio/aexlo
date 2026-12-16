use std::{
	ffi::CStr,
	path::{Path, PathBuf},
	ptr::null_mut,
};

use after_effects_sys::{
	_PF_UtilCallbacks, PF_ANSICallbacksBlock, PF_Cmd, PF_Cmd_ABOUT, PF_ColorCallbacks, PF_Err, PF_InData, PF_LayerDef,
	PF_OutData, PF_ParamList,
};

use crate::{
	error::PluginRuntimeError,
	raw::{StaticTable, sprintf_sys},
};

pub(crate) static UTIL_CALLBACKS: StaticTable<after_effects_sys::_PF_UtilCallbacks> =
	StaticTable::new(_PF_UtilCallbacks {
		begin_sampling: None,
		subpixel_sample: None,
		area_sample: None,
		get_batch_func_is_deprecated: null_mut(),
		end_sampling: None,
		composite_rect: None,
		blend: None,
		convolve: None,
		copy: None,
		fill: None,
		gaussian_kernel: None,
		iterate: None,
		premultiply: None,
		premultiply_color: None,
		new_world: None,
		dispose_world: None,
		iterate_origin: None,
		iterate_lut: None,
		transfer_rect: None,
		transform_world: None,
		host_new_handle: None,
		host_lock_handle: None,
		host_unlock_handle: None,
		host_dispose_handle: None,
		get_callback_addr: None,
		app: None,
		ansi: PF_ANSICallbacksBlock {
			atan: None,
			atan2: None,
			ceil: None,
			cos: None,
			exp: None,
			fabs: None,
			floor: None,
			fmod: None,
			hypot: None,
			log: None,
			log10: None,
			pow: None,
			sin: None,
			sqrt: None,
			tan: None,
			sprintf: Some(sprintf_sys),
			strcpy: None,
			asin: None,
			acos: None,
			unused_longA: [0],
		},
		colorCB: PF_ColorCallbacks {
			RGBtoHLS: None,
			HLStoRGB: None,
			RGBtoYIQ: None,
			YIQtoRGB: None,
			Luminance: None,
			Hue: None,
			Lightness: None,
			Saturation: None,
		},
		get_platform_data: None,
		host_get_handle_size: None,
		iterate_origin_non_clip_src: None,
		iterate_generic: None,
		host_resize_handle: None,
		subpixel_sample16: None,
		area_sample16: None,
		fill16: None,
		premultiply_color16: None,
		iterate16: None,
		iterate_origin16: None,
		iterate_origin_non_clip_src16: None,
		get_pixel_data8: None,
		get_pixel_data16: None,
		reserved: [0],
	});

pub(crate) type PluginEntryPoint = unsafe extern "C" fn(
	cmd: PF_Cmd,
	in_data: *mut PF_InData,
	out_data: *mut PF_OutData,
	params: PF_ParamList,
	output: *mut PF_LayerDef,
	extra: *mut std::ffi::c_void,
) -> PF_Err;

/// Represents a loaded plugin instance.
#[derive(Debug)]
pub struct PluginInstance {
	/// The path to the plugin file.
	pub(crate) path: Option<PathBuf>,

	/// The loaded library handle.
	pub(crate) _library: Option<libloading::Library>,

	/// The entry point function of the plugin.
	pub(crate) entry_point: PluginEntryPoint,
}

impl PluginInstance {
	/// Returns the path to the plugin file, if it was loaded from a file.
	pub fn path(&self) -> Option<&Path> {
		self.path.as_deref()
	}

	/// Calls the plugin with `PF_Cmd_ABOUT`.
	///
	/// # Errors
	/// Returns a `PluginRuntimeError` if the plugin fails to respond correctly.
	pub fn about(&self) -> Result<String, PluginRuntimeError> {
		let mut in_data: PF_InData = unsafe { std::mem::zeroed() };
		let mut out_data: PF_OutData = unsafe { std::mem::zeroed() };

		in_data.utils = UTIL_CALLBACKS.as_mut_ptr();

		let result = unsafe {
			(self.entry_point)(
				PF_Cmd_ABOUT as i32,
				&mut in_data,
				&mut out_data,
				std::ptr::null_mut(),
				std::ptr::null_mut(),
				std::ptr::null_mut(),
			)
		};

		match result {
			0 => {
				let bytes = out_data.return_msg.map(|c| c as u8);
				let message = match CStr::from_bytes_until_nul(&bytes) {
					Ok(cstr) => cstr.to_string_lossy().into_owned(),
					Err(_) => return Err(PluginRuntimeError::Failed),
				};

				Ok(message)
			}
			_ => Err(PluginRuntimeError::Failed),
		}
	}
}
