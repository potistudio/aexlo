//! The plain C types of the API.
//!
//! Every enumeration is an integer type with constants, not a Rust enum:
//! a value from C that matches no variant would be undefined behavior in a
//! Rust enum, and here it is an `AEXLO_ERR_INVALID_ARGUMENT` instead.

use std::ffi::c_void;

/// Bits per channel of an image.
pub type AexloDepth = i32;
/// 8 bits per channel, `uint8_t` channels in `0..=255`.
pub const AEXLO_DEPTH_U8: AexloDepth = 8;
/// 16 bits per channel, `uint16_t` channels in `0..=32768`, as After Effects
/// uses them.
pub const AEXLO_DEPTH_U16: AexloDepth = 16;
/// 32 bits per channel, `float` channels with `1.0` as full intensity.
pub const AEXLO_DEPTH_F32: AexloDepth = 32;

/// The order of the four channels of a pixel in memory.
pub type AexloOrder = i32;
/// Red, green, blue, alpha: the order image files and most libraries use.
pub const AEXLO_ORDER_RGBA: AexloOrder = 0;
/// Alpha, red, green, blue: the order After Effects uses.
pub const AEXLO_ORDER_ARGB: AexloOrder = 1;

/// Which commands render a frame.
pub type AexloRenderPath = i32;
/// GPU when the plugin supports it, else smart render, else the legacy
/// render, falling through when one fails. This is how After Effects picks.
/// Renders on the CPU when the GPU staging frames do not fit in memory.
pub const AEXLO_RENDER_AUTO: AexloRenderPath = 0;
/// `PF_Cmd_RENDER` only.
pub const AEXLO_RENDER_LEGACY: AexloRenderPath = 1;
/// `PF_Cmd_SMART_PRE_RENDER` and `PF_Cmd_SMART_RENDER` only.
pub const AEXLO_RENDER_SMART: AexloRenderPath = 2;
/// `PF_Cmd_SMART_PRE_RENDER` and `PF_Cmd_SMART_RENDER_GPU` only.
pub const AEXLO_RENDER_GPU: AexloRenderPath = 3;

/// The type of a parameter. The values are the SDK's `PF_ParamType` values,
/// so a type this header does not name still comes through as its number.
pub type AexloParamKind = i32;
/// A type aexlo does not know.
pub const AEXLO_PARAM_UNKNOWN: AexloParamKind = -1;
/// `PF_Param_LAYER`. Index 0 is the effect's own input layer.
pub const AEXLO_PARAM_LAYER: AexloParamKind = 0;
/// `PF_Param_SLIDER`: an integer slider, value in `slider`.
pub const AEXLO_PARAM_SLIDER: AexloParamKind = 1;
/// `PF_Param_FIX_SLIDER`: a 16.16 fixed-point slider, value in `fixed`.
pub const AEXLO_PARAM_FIXED_SLIDER: AexloParamKind = 2;
/// `PF_Param_ANGLE`: an angle in degrees, value in `angle`.
pub const AEXLO_PARAM_ANGLE: AexloParamKind = 3;
/// `PF_Param_CHECKBOX`: value in `checkbox`.
pub const AEXLO_PARAM_CHECKBOX: AexloParamKind = 4;
/// `PF_Param_COLOR`: an 8-bit color, value in `color`.
pub const AEXLO_PARAM_COLOR: AexloParamKind = 5;
/// `PF_Param_POINT`: a 2D point in pixels, value in `point`.
pub const AEXLO_PARAM_POINT: AexloParamKind = 6;
/// `PF_Param_POPUP`: a choice list, the 1-based choice in `popup`.
pub const AEXLO_PARAM_POPUP: AexloParamKind = 7;
/// `PF_Param_CUSTOM`: drawn by the plugin's own UI. Has no value here.
pub const AEXLO_PARAM_CUSTOM: AexloParamKind = 8;
/// `PF_Param_NO_DATA`: a UI with no value.
pub const AEXLO_PARAM_NO_DATA: AexloParamKind = 9;
/// `PF_Param_FLOAT_SLIDER`: value in `f`.
pub const AEXLO_PARAM_FLOAT_SLIDER: AexloParamKind = 10;
/// `PF_Param_ARBITRARY_DATA`: data only the plugin understands. Has no value
/// here.
pub const AEXLO_PARAM_ARBITRARY_DATA: AexloParamKind = 11;
/// `PF_Param_PATH`: a mask selector, the mask id (0 for none) in `path`.
pub const AEXLO_PARAM_PATH: AexloParamKind = 12;
/// `PF_Param_GROUP_START`: opens a twirl-down group.
pub const AEXLO_PARAM_GROUP_START: AexloParamKind = 13;
/// `PF_Param_GROUP_END`: closes the group the matching start opened.
pub const AEXLO_PARAM_GROUP_END: AexloParamKind = 14;
/// `PF_Param_BUTTON`: a push button.
pub const AEXLO_PARAM_BUTTON: AexloParamKind = 15;
/// `PF_Param_POINT_3D`: a 3D point in pixels, value in `point3d`.
pub const AEXLO_PARAM_POINT_3D: AexloParamKind = 18;

/// A time, as After Effects passes it to a plugin: `value / scale` seconds,
/// in a comp whose frames last `step / scale` seconds. `step` and `scale`
/// must be positive. Frame `n` at 30 fps is `{ n, 1, 30 }`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AexloTime {
	/// The time, in units of `1 / scale` seconds.
	pub value: i32,
	/// The length of one frame, in units of `1 / scale` seconds.
	pub step: i32,
	/// Units per second.
	pub scale: u32,
}

/// The share of the full-resolution pixels a frame keeps along one axis,
/// `num / den`, as `PF_InData.downsample_x` and `downsample_y` give it. After
/// Effects' Half resolution is `{ 1, 2 }`, full resolution `{ 1, 1 }`.
/// `num` must be positive and at most `den`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AexloDownsample {
	/// The numerator.
	pub num: u32,
	/// The denominator.
	pub den: u32,
}

/// An image in memory owned by the caller. aexlo reads it, or writes into it,
/// only during the call it is passed to.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AexloImage {
	/// Width in pixels.
	pub width: u32,
	/// Height in pixels.
	pub height: u32,
	/// One of `AEXLO_DEPTH_*`.
	pub depth: AexloDepth,
	/// One of `AEXLO_ORDER_*`.
	pub order: AexloOrder,
	/// Bytes from the start of one row to the start of the next, or 0 for
	/// rows packed with no gap (`width * 4 * bytes per channel`).
	pub row_bytes: usize,
	/// The first pixel of the first row.
	pub data: *mut c_void,
}

/// Flags for `AexloLoadOptions.flags`: any of `AEXLO_LOAD_*`, or-ed
/// together.
pub type AexloLoadFlags = u32;
/// Keep the plugin binary loaded after the instance is freed, until the
/// process ends, as After Effects does. Some plugins whose threads outlive
/// the instance need it.
pub const AEXLO_LOAD_KEEP_LOADED: AexloLoadFlags = 1;
/// Every `AEXLO_LOAD_*` flag this library knows.
pub(crate) const AEXLO_LOAD_KNOWN_FLAGS: AexloLoadFlags = AEXLO_LOAD_KEEP_LOADED;

/// Options for `aexlo_load` and `aexlo_load_entry`. Start from a zeroed
/// struct (`= {0}` or `memset`), then set `struct_size` and the fields you
/// need: a library older than the header accepts the struct only when the
/// bytes it does not know are zero.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AexloLoadOptions {
	/// `sizeof(AexloLoadOptions)`, so a newer header and an older library
	/// can tell which fields the other knows.
	pub struct_size: u32,
	/// The frame size setup commands see: an opaque black 8 bpc input and an
	/// output of this size, up to `AEXLO_MAX_SIZE` on each side. 0 and 0 for
	/// aexlo's default.
	pub width: u32,
	/// See `width`.
	pub height: u32,
	/// The output size setup commands see, overriding `width` and `height`
	/// for the output. 0 and 0 to follow them.
	pub output_width: u32,
	/// See `output_width`.
	pub output_height: u32,
	/// `AEXLO_LOAD_*` flags. A flag this library does not know is refused
	/// with `AEXLO_ERR_INVALID_ARGUMENT`.
	pub flags: AexloLoadFlags,
}

/// What a parameter is, from `aexlo_param_info`. Set `struct_size` to
/// `sizeof(AexloParamInfo)` before the call; aexlo writes the fields that fit
/// and then the size it knows, so a caller can tell whether the library is
/// older or newer than the header it compiled against.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AexloParamInfo {
	/// `sizeof(AexloParamInfo)`, set by the caller. On return, the size this
	/// aexlo knows: smaller than the caller's `sizeof` when the library is
	/// older than the header.
	pub struct_size: u32,
	/// One of `AEXLO_PARAM_*`, or another `PF_ParamType` value.
	pub kind: AexloParamKind,
	/// `PF_ParamFlag_*` bits.
	pub flags: u32,
	/// `PF_PUI_*` bits.
	pub ui_flags: u32,
	/// The number of choices of a popup parameter, 0 for other kinds.
	pub choice_count: u32,
	/// Hidden in the Effect Controls panel.
	pub hidden: bool,
	/// Shown greyed out in the Effect Controls panel.
	pub disabled: bool,
	/// Whether `range_min` and `range_max` hold the slider range.
	pub has_range: bool,
	/// The low end of the slider, for slider parameters.
	pub range_min: f64,
	/// The high end of the slider, for slider parameters.
	pub range_max: f64,
}

/// A 2D point.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AexloPoint {
	/// Horizontal position.
	pub x: f32,
	/// Vertical position.
	pub y: f32,
}

/// A 3D point.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AexloPoint3D {
	/// Horizontal position.
	pub x: f64,
	/// Vertical position.
	pub y: f64,
	/// Position along the comp's depth.
	pub z: f64,
}

/// An 8-bit color.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AexloColor {
	/// Red.
	pub r: u8,
	/// Green.
	pub g: u8,
	/// Blue.
	pub b: u8,
	/// Alpha.
	pub a: u8,
}

/// The value of an `AexloParamValue`. Read the member its `kind` names.
#[repr(C)]
#[derive(Clone, Copy)]
pub union AexloParamData {
	/// `AEXLO_PARAM_FLOAT_SLIDER`.
	pub f: f64,
	/// `AEXLO_PARAM_FIXED_SLIDER`.
	pub fixed: f32,
	/// `AEXLO_PARAM_SLIDER`.
	pub slider: i32,
	/// `AEXLO_PARAM_CHECKBOX`.
	pub checkbox: bool,
	/// `AEXLO_PARAM_POPUP`, 1-based.
	pub popup: i32,
	/// `AEXLO_PARAM_ANGLE`, in degrees.
	pub angle: f32,
	/// `AEXLO_PARAM_POINT`.
	pub point: AexloPoint,
	/// `AEXLO_PARAM_COLOR`.
	pub color: AexloColor,
	/// `AEXLO_PARAM_PATH`.
	pub path: u32,
	/// `AEXLO_PARAM_POINT_3D`.
	pub point3d: AexloPoint3D,
	/// Fixes the size of the union, so members added later do not change it.
	pub reserved: [u8; 64],
}

/// A parameter value: the kind of parameter it is for, and the value.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AexloParamValue {
	/// One of the `AEXLO_PARAM_*` kinds that carry a value.
	pub kind: AexloParamKind,
	/// The value, in the member `kind` names.
	pub v: AexloParamData,
}

/// A plugin entry point (`EffectMain`), for `aexlo_load_entry`. The pointers
/// are `PF_InData *`, `PF_OutData *`, `PF_ParamDef **`, `PF_LayerDef *` and
/// the command's extra data, as in the After Effects SDK.
pub type AexloEntryPoint = Option<
	unsafe extern "C" fn(
		cmd: i32,
		in_data: *mut c_void,
		out_data: *mut c_void,
		params: *mut c_void,
		output: *mut c_void,
		extra: *mut c_void,
	) -> i32,
>;

/// Asked by `PF_ABORT` whether the render should stop, for
/// `aexlo_set_abort_callback`. Return `true` to cancel it. `user_data` is the
/// pointer given with the callback.
pub type AexloAbortFn = Option<unsafe extern "C" fn(user_data: *mut c_void) -> bool>;

/// Told by `PF_PROGRESS` how far the render is, `current` out of `total`, for
/// `aexlo_set_progress_callback`. Return `true` to cancel the render.
/// `user_data` is the pointer given with the callback.
pub type AexloProgressFn = Option<unsafe extern "C" fn(user_data: *mut c_void, current: i32, total: i32) -> bool>;

#[cfg(test)]
mod tests {
	use super::*;
	use aexlo::sys;

	#[test]
	fn param_kinds_are_the_sdk_values() {
		let pairs = [
			(AEXLO_PARAM_LAYER, sys::PF_Param_LAYER),
			(AEXLO_PARAM_SLIDER, sys::PF_Param_SLIDER),
			(AEXLO_PARAM_FIXED_SLIDER, sys::PF_Param_FIX_SLIDER),
			(AEXLO_PARAM_ANGLE, sys::PF_Param_ANGLE),
			(AEXLO_PARAM_CHECKBOX, sys::PF_Param_CHECKBOX),
			(AEXLO_PARAM_COLOR, sys::PF_Param_COLOR),
			(AEXLO_PARAM_POINT, sys::PF_Param_POINT),
			(AEXLO_PARAM_POPUP, sys::PF_Param_POPUP),
			(AEXLO_PARAM_CUSTOM, sys::PF_Param_CUSTOM),
			(AEXLO_PARAM_NO_DATA, sys::PF_Param_NO_DATA),
			(AEXLO_PARAM_FLOAT_SLIDER, sys::PF_Param_FLOAT_SLIDER),
			(AEXLO_PARAM_ARBITRARY_DATA, sys::PF_Param_ARBITRARY_DATA),
			(AEXLO_PARAM_PATH, sys::PF_Param_PATH),
			(AEXLO_PARAM_GROUP_START, sys::PF_Param_GROUP_START),
			(AEXLO_PARAM_GROUP_END, sys::PF_Param_GROUP_END),
			(AEXLO_PARAM_BUTTON, sys::PF_Param_BUTTON),
			(AEXLO_PARAM_POINT_3D, sys::PF_Param_POINT_3D),
		];
		for (ours, sdk) in pairs {
			assert_eq!(ours as i64, sdk as i64);
		}
	}

	/// A field appended to a struct that ends in padding can land inside the
	/// padding and leave `sizeof` unchanged; `struct_size` then cannot tell
	/// the old struct from the new one. Each growable struct must end with
	/// its last field.
	#[test]
	fn growable_structs_end_without_padding() {
		use std::mem::offset_of;
		assert_eq!(
			size_of::<AexloLoadOptions>(),
			offset_of!(AexloLoadOptions, flags) + size_of::<AexloLoadFlags>()
		);
		assert_eq!(
			size_of::<AexloParamInfo>(),
			offset_of!(AexloParamInfo, range_max) + size_of::<f64>()
		);
	}

	#[test]
	fn the_value_union_has_a_fixed_size() {
		assert_eq!(size_of::<AexloParamData>(), 64);
	}
}
