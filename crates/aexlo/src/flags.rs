//! Typed bit flags declared by a plugin, in place of the SDK's raw integers.

// `after_effects_sys` generates `u32` constants on macOS/Linux and `i32` on Windows.
#![allow(clippy::unnecessary_cast)]

use bitflags::bitflags;

bitflags! {
	/// `PF_OutFlags`: capabilities declared by an effect during `PF_Cmd_GLOBAL_SETUP`.
	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
	pub struct OutFlags: u32 {
		/// `PF_OutFlag_KEEP_RESOURCE_OPEN`
		const KEEP_RESOURCE_OPEN = after_effects_sys::PF_OutFlag_KEEP_RESOURCE_OPEN as u32;
		/// `PF_OutFlag_WIDE_TIME_INPUT`
		const WIDE_TIME_INPUT = after_effects_sys::PF_OutFlag_WIDE_TIME_INPUT as u32;
		/// `PF_OutFlag_NON_PARAM_VARY`
		const NON_PARAM_VARY = after_effects_sys::PF_OutFlag_NON_PARAM_VARY as u32;
		/// `PF_OutFlag_SEQUENCE_DATA_NEEDS_FLATTENING`
		const SEQUENCE_DATA_NEEDS_FLATTENING = after_effects_sys::PF_OutFlag_SEQUENCE_DATA_NEEDS_FLATTENING as u32;
		/// `PF_OutFlag_I_DO_DIALOG`
		const I_DO_DIALOG = after_effects_sys::PF_OutFlag_I_DO_DIALOG as u32;
		/// `PF_OutFlag_USE_OUTPUT_EXTENT`
		const USE_OUTPUT_EXTENT = after_effects_sys::PF_OutFlag_USE_OUTPUT_EXTENT as u32;
		/// `PF_OutFlag_SEND_DO_DIALOG`
		const SEND_DO_DIALOG = after_effects_sys::PF_OutFlag_SEND_DO_DIALOG as u32;
		/// `PF_OutFlag_DISPLAY_ERROR_MESSAGE`
		const DISPLAY_ERROR_MESSAGE = after_effects_sys::PF_OutFlag_DISPLAY_ERROR_MESSAGE as u32;
		/// `PF_OutFlag_I_EXPAND_BUFFER`
		const I_EXPAND_BUFFER = after_effects_sys::PF_OutFlag_I_EXPAND_BUFFER as u32;
		/// `PF_OutFlag_PIX_INDEPENDENT`
		const PIX_INDEPENDENT = after_effects_sys::PF_OutFlag_PIX_INDEPENDENT as u32;
		/// `PF_OutFlag_I_WRITE_INPUT_BUFFER`
		const I_WRITE_INPUT_BUFFER = after_effects_sys::PF_OutFlag_I_WRITE_INPUT_BUFFER as u32;
		/// `PF_OutFlag_I_SHRINK_BUFFER`
		const I_SHRINK_BUFFER = after_effects_sys::PF_OutFlag_I_SHRINK_BUFFER as u32;
		/// `PF_OutFlag_WORKS_IN_PLACE`
		const WORKS_IN_PLACE = after_effects_sys::PF_OutFlag_WORKS_IN_PLACE as u32;
		/// `PF_OutFlag_CUSTOM_UI`
		const CUSTOM_UI = after_effects_sys::PF_OutFlag_CUSTOM_UI as u32;
		/// `PF_OutFlag_REFRESH_UI`
		const REFRESH_UI = after_effects_sys::PF_OutFlag_REFRESH_UI as u32;
		/// `PF_OutFlag_NOP_RENDER`
		const NOP_RENDER = after_effects_sys::PF_OutFlag_NOP_RENDER as u32;
		/// `PF_OutFlag_I_USE_SHUTTER_ANGLE`
		const I_USE_SHUTTER_ANGLE = after_effects_sys::PF_OutFlag_I_USE_SHUTTER_ANGLE as u32;
		/// `PF_OutFlag_I_USE_AUDIO`
		const I_USE_AUDIO = after_effects_sys::PF_OutFlag_I_USE_AUDIO as u32;
		/// `PF_OutFlag_I_AM_OBSOLETE`
		const I_AM_OBSOLETE = after_effects_sys::PF_OutFlag_I_AM_OBSOLETE as u32;
		/// `PF_OutFlag_FORCE_RERENDER`
		const FORCE_RERENDER = after_effects_sys::PF_OutFlag_FORCE_RERENDER as u32;
		/// `PF_OutFlag_PiPL_OVERRIDES_OUTDATA_OUTFLAGS`
		const PIPL_OVERRIDES_OUTDATA_OUTFLAGS = after_effects_sys::PF_OutFlag_PiPL_OVERRIDES_OUTDATA_OUTFLAGS as u32;
		/// `PF_OutFlag_I_HAVE_EXTERNAL_DEPENDENCIES`
		const I_HAVE_EXTERNAL_DEPENDENCIES = after_effects_sys::PF_OutFlag_I_HAVE_EXTERNAL_DEPENDENCIES as u32;
		/// `PF_OutFlag_DEEP_COLOR_AWARE`
		const DEEP_COLOR_AWARE = after_effects_sys::PF_OutFlag_DEEP_COLOR_AWARE as u32;
		/// `PF_OutFlag_SEND_UPDATE_PARAMS_UI`
		const SEND_UPDATE_PARAMS_UI = after_effects_sys::PF_OutFlag_SEND_UPDATE_PARAMS_UI as u32;
		/// `PF_OutFlag_AUDIO_FLOAT_ONLY`
		const AUDIO_FLOAT_ONLY = after_effects_sys::PF_OutFlag_AUDIO_FLOAT_ONLY as u32;
		/// `PF_OutFlag_AUDIO_IIR`
		const AUDIO_IIR = after_effects_sys::PF_OutFlag_AUDIO_IIR as u32;
		/// `PF_OutFlag_I_SYNTHESIZE_AUDIO`
		const I_SYNTHESIZE_AUDIO = after_effects_sys::PF_OutFlag_I_SYNTHESIZE_AUDIO as u32;
		/// `PF_OutFlag_AUDIO_EFFECT_TOO`
		const AUDIO_EFFECT_TOO = after_effects_sys::PF_OutFlag_AUDIO_EFFECT_TOO as u32;
		/// `PF_OutFlag_AUDIO_EFFECT_ONLY`
		const AUDIO_EFFECT_ONLY = after_effects_sys::PF_OutFlag_AUDIO_EFFECT_ONLY as u32;
	}

	/// `PF_OutFlags2`: extended capabilities declared by an effect during `PF_Cmd_GLOBAL_SETUP`.
	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
	pub struct OutFlags2: u32 {
		/// `PF_OutFlag2_SUPPORTS_QUERY_DYNAMIC_FLAGS`
		const SUPPORTS_QUERY_DYNAMIC_FLAGS = after_effects_sys::PF_OutFlag2_SUPPORTS_QUERY_DYNAMIC_FLAGS as u32;
		/// `PF_OutFlag2_I_USE_3D_CAMERA`
		const I_USE_3D_CAMERA = after_effects_sys::PF_OutFlag2_I_USE_3D_CAMERA as u32;
		/// `PF_OutFlag2_I_USE_3D_LIGHTS`
		const I_USE_3D_LIGHTS = after_effects_sys::PF_OutFlag2_I_USE_3D_LIGHTS as u32;
		/// `PF_OutFlag2_PARAM_GROUP_START_COLLAPSED_FLAG`
		const PARAM_GROUP_START_COLLAPSED_FLAG = after_effects_sys::PF_OutFlag2_PARAM_GROUP_START_COLLAPSED_FLAG as u32;
		/// `PF_OutFlag2_I_AM_THREADSAFE`
		const I_AM_THREADSAFE = after_effects_sys::PF_OutFlag2_I_AM_THREADSAFE as u32;
		/// `PF_OutFlag2_CAN_COMBINE_WITH_DESTINATION`
		const CAN_COMBINE_WITH_DESTINATION = after_effects_sys::PF_OutFlag2_CAN_COMBINE_WITH_DESTINATION as u32;
		/// `PF_OutFlag2_DOESNT_NEED_EMPTY_PIXELS`
		const DOESNT_NEED_EMPTY_PIXELS = after_effects_sys::PF_OutFlag2_DOESNT_NEED_EMPTY_PIXELS as u32;
		/// `PF_OutFlag2_REVEALS_ZERO_ALPHA`
		const REVEALS_ZERO_ALPHA = after_effects_sys::PF_OutFlag2_REVEALS_ZERO_ALPHA as u32;
		/// `PF_OutFlag2_PRESERVES_FULLY_OPAQUE_PIXELS`
		const PRESERVES_FULLY_OPAQUE_PIXELS = after_effects_sys::PF_OutFlag2_PRESERVES_FULLY_OPAQUE_PIXELS as u32;
		/// `PF_OutFlag2_SUPPORTS_SMART_RENDER`
		const SUPPORTS_SMART_RENDER = after_effects_sys::PF_OutFlag2_SUPPORTS_SMART_RENDER as u32;
		/// `PF_OutFlag2_FLOAT_COLOR_AWARE`
		const FLOAT_COLOR_AWARE = after_effects_sys::PF_OutFlag2_FLOAT_COLOR_AWARE as u32;
		/// `PF_OutFlag2_I_USE_COLORSPACE_ENUMERATION`
		const I_USE_COLORSPACE_ENUMERATION = after_effects_sys::PF_OutFlag2_I_USE_COLORSPACE_ENUMERATION as u32;
		/// `PF_OutFlag2_I_AM_DEPRECATED`
		const I_AM_DEPRECATED = after_effects_sys::PF_OutFlag2_I_AM_DEPRECATED as u32;
		/// `PF_OutFlag2_PPRO_DO_NOT_CLONE_SEQUENCE_DATA_FOR_RENDER`
		const PPRO_DO_NOT_CLONE_SEQUENCE_DATA_FOR_RENDER = after_effects_sys::PF_OutFlag2_PPRO_DO_NOT_CLONE_SEQUENCE_DATA_FOR_RENDER as u32;
		/// `PF_OutFlag2_AUTOMATIC_WIDE_TIME_INPUT`
		const AUTOMATIC_WIDE_TIME_INPUT = after_effects_sys::PF_OutFlag2_AUTOMATIC_WIDE_TIME_INPUT as u32;
		/// `PF_OutFlag2_I_USE_TIMECODE`
		const I_USE_TIMECODE = after_effects_sys::PF_OutFlag2_I_USE_TIMECODE as u32;
		/// `PF_OutFlag2_DEPENDS_ON_UNREFERENCED_MASKS`
		const DEPENDS_ON_UNREFERENCED_MASKS = after_effects_sys::PF_OutFlag2_DEPENDS_ON_UNREFERENCED_MASKS as u32;
		/// `PF_OutFlag2_OUTPUT_IS_WATERMARKED`
		const OUTPUT_IS_WATERMARKED = after_effects_sys::PF_OutFlag2_OUTPUT_IS_WATERMARKED as u32;
		/// `PF_OutFlag2_I_MIX_GUID_DEPENDENCIES`
		const I_MIX_GUID_DEPENDENCIES = after_effects_sys::PF_OutFlag2_I_MIX_GUID_DEPENDENCIES as u32;
		/// `PF_OutFlag2_AE13_5_THREADSAFE`
		const AE13_5_THREADSAFE = after_effects_sys::PF_OutFlag2_AE13_5_THREADSAFE as u32;
		/// `PF_OutFlag2_SUPPORTS_GET_FLATTENED_SEQUENCE_DATA`
		const SUPPORTS_GET_FLATTENED_SEQUENCE_DATA = after_effects_sys::PF_OutFlag2_SUPPORTS_GET_FLATTENED_SEQUENCE_DATA as u32;
		/// `PF_OutFlag2_CUSTOM_UI_ASYNC_MANAGER`
		const CUSTOM_UI_ASYNC_MANAGER = after_effects_sys::PF_OutFlag2_CUSTOM_UI_ASYNC_MANAGER as u32;
		/// `PF_OutFlag2_SUPPORTS_GPU_RENDER_F32`
		const SUPPORTS_GPU_RENDER_F32 = after_effects_sys::PF_OutFlag2_SUPPORTS_GPU_RENDER_F32 as u32;
		/// `PF_OutFlag2_SUPPORTS_THREADED_RENDERING`
		const SUPPORTS_THREADED_RENDERING = after_effects_sys::PF_OutFlag2_SUPPORTS_THREADED_RENDERING as u32;
		/// `PF_OutFlag2_MUTABLE_RENDER_SEQUENCE_DATA_SLOWER`
		const MUTABLE_RENDER_SEQUENCE_DATA_SLOWER = after_effects_sys::PF_OutFlag2_MUTABLE_RENDER_SEQUENCE_DATA_SLOWER as u32;
		/// `PF_OutFlag2_SUPPORTS_DIRECTX_RENDERING`
		const SUPPORTS_DIRECTX_RENDERING = after_effects_sys::PF_OutFlag2_SUPPORTS_DIRECTX_RENDERING as u32;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn flags_combine_and_keep_unknown_bits() {
		let flags = OutFlags::DEEP_COLOR_AWARE | OutFlags::I_DO_DIALOG;
		assert!(flags.contains(OutFlags::DEEP_COLOR_AWARE));
		assert!(!flags.contains(OutFlags::CUSTOM_UI));
		assert!(flags.intersects(OutFlags::I_DO_DIALOG | OutFlags::CUSTOM_UI));
		assert_eq!(OutFlags::from_bits_retain(flags.bits()), flags);
		assert!(OutFlags::empty().is_empty());

		let unknown = OutFlags2::from_bits_retain(OutFlags2::SUPPORTS_SMART_RENDER.bits() | (1 << 31));
		assert_eq!(unknown.bits() & (1 << 31), 1 << 31);
	}

	#[test]
	fn debug_formats_known_flags_and_unknown_bits() {
		assert_eq!(format!("{:?}", OutFlags::empty()), "OutFlags(0x0)");
		assert_eq!(
			format!("{:?}", OutFlags::DEEP_COLOR_AWARE | OutFlags::I_DO_DIALOG),
			"OutFlags(I_DO_DIALOG | DEEP_COLOR_AWARE)"
		);
		assert_eq!(
			format!(
				"{:?}",
				OutFlags2::from_bits_retain(OutFlags2::SUPPORTS_SMART_RENDER.bits() | (1 << 31))
			),
			"OutFlags2(SUPPORTS_SMART_RENDER | 0x80000000)"
		);
	}
}
