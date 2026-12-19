//! The interaction callbacks in `PF_InteractCallbacks`.
//!
//! A plugin reaches these through `in_data.inter` while aexlo is running one
//! of its commands. `effect_ref` is the [`CommandContext`] for that command,
//! which lives on the stack for exactly as long as the plugin can call back.
//!
//! Every body goes through [`guard`]: a panic is stashed on the context and
//! the plugin sees `PF_Err_INTERNAL_STRUCT_DAMAGED` instead, so unwinding
//! never crosses into the plugin's C frames. `call_command_at` resumes the
//! stashed panic once the command returns (crash strategy, docs/crash.md §3).

use std::ptr::null_mut;

use after_effects_sys::{
	A_long, A_u_long, PF_Cmd_PARAMS_SETUP, PF_CustomUIInfo, PF_Err, PF_Err_BAD_CALLBACK_PARAM,
	PF_Err_INTERNAL_STRUCT_DAMAGED, PF_Err_INVALID_CALLBACK, PF_Err_INVALID_INDEX, PF_Err_NONE, PF_InteractCallbacks,
	PF_LayerAudio, PF_ParamDef, PF_ParamDefPtr, PF_ParamIndex, PF_SndSamplePtr, PF_UFixed,
};

use super::guard;

use crate::{instance::CommandContext, param::capture, raw::StaticTable, time::TimePoint};

/// # Safety
/// `effect_ref` is null or the [`CommandContext`] of the command in progress.
unsafe fn context<'a>(effect_ref: after_effects_sys::PF_ProgPtr) -> Option<&'a mut CommandContext> {
	if effect_ref.is_null() {
		return None;
	}
	// SAFETY: guaranteed by the caller.
	Some(unsafe { &mut *effect_ref.cast::<CommandContext>() })
}

unsafe extern "C" fn checkout_param(
	effect_ref: after_effects_sys::PF_ProgPtr,
	index: PF_ParamIndex,
	what_time: A_long,
	_time_step: A_long,
	time_scale: A_u_long,
	param: *mut PF_ParamDef,
) -> PF_Err {
	let code = guard(PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err, effect_ref, || {
		let Some(context) = (unsafe { context(effect_ref) }) else {
			return PF_Err_BAD_CALLBACK_PARAM as PF_Err;
		};
		if param.is_null() {
			return PF_Err_BAD_CALLBACK_PARAM as PF_Err;
		}
		let Ok(index) = usize::try_from(index) else {
			return PF_Err_INVALID_INDEX as PF_Err;
		};
		let Some(at) = TimePoint::new(what_time, time_scale) else {
			return PF_Err_BAD_CALLBACK_PARAM as PF_Err;
		};
		// SAFETY: the context names the instance that is running this command.
		let instance = unsafe { &*context.instance };
		match instance.param_store().raw_at(index, at) {
			Some(def) => {
				// SAFETY: `param` is non-null and points at the plugin's slot.
				unsafe { param.write(def) };
				PF_Err_NONE as PF_Err
			}
			None => PF_Err_INVALID_INDEX as PF_Err,
		}
	});
	// A plugin may read a failed checkout back, so every failure — a panic the
	// guard caught included — leaves the slot an empty parameter rather than
	// stack garbage or a half-written definition.
	if code != PF_Err_NONE as PF_Err && !param.is_null() {
		// SAFETY: `param` is non-null and points at the plugin's slot; `write`
		// does not read the uninitialized value.
		unsafe { param.write(std::mem::zeroed()) };
	}
	code
}

unsafe extern "C" fn checkin_param(effect_ref: after_effects_sys::PF_ProgPtr, param: *mut PF_ParamDef) -> PF_Err {
	guard(PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err, effect_ref, || {
		if param.is_null() {
			return PF_Err_BAD_CALLBACK_PARAM as PF_Err;
		}
		PF_Err_NONE as PF_Err
	})
}

unsafe extern "C" fn add_param(
	effect_ref: after_effects_sys::PF_ProgPtr,
	_index: PF_ParamIndex,
	def: PF_ParamDefPtr,
) -> PF_Err {
	guard(PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err, effect_ref, || {
		let Some(context) = (unsafe { context(effect_ref) }) else {
			return PF_Err_BAD_CALLBACK_PARAM as PF_Err;
		};
		if context.cmd != PF_Cmd_PARAMS_SETUP as _ {
			return PF_Err_INVALID_CALLBACK as PF_Err;
		}
		if def.is_null() {
			return PF_Err_BAD_CALLBACK_PARAM as PF_Err;
		}
		// SAFETY: `def` is non-null and points at the plugin's definition for
		// this call. The capture copies every string before returning.
		let captured = unsafe { capture(*def) };
		context.added_params.push(captured);
		PF_Err_NONE as PF_Err
	})
}

unsafe extern "C" fn abort(effect_ref: after_effects_sys::PF_ProgPtr) -> PF_Err {
	guard(PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err, effect_ref, || {
		PF_Err_NONE as PF_Err
	})
}

unsafe extern "C" fn progress(effect_ref: after_effects_sys::PF_ProgPtr, _current: A_long, _total: A_long) -> PF_Err {
	guard(PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err, effect_ref, || {
		PF_Err_NONE as PF_Err
	})
}

unsafe extern "C" fn register_ui(
	effect_ref: after_effects_sys::PF_ProgPtr,
	_custom_info: *mut PF_CustomUIInfo,
) -> PF_Err {
	guard(PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err, effect_ref, || {
		PF_Err_NONE as PF_Err
	})
}

unsafe extern "C" fn checkout_layer_audio(
	effect_ref: after_effects_sys::PF_ProgPtr,
	_index: PF_ParamIndex,
	_start_time: A_long,
	_duration: A_long,
	_time_scale: A_u_long,
	_rate: PF_UFixed,
	_bytes_per_sample: A_long,
	_num_channels: A_long,
	_fmt_signed: A_long,
	_audio: *mut PF_LayerAudio,
) -> PF_Err {
	guard(PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err, effect_ref, || {
		PF_Err_INVALID_CALLBACK as PF_Err
	})
}

unsafe extern "C" fn checkin_layer_audio(effect_ref: after_effects_sys::PF_ProgPtr, _audio: PF_LayerAudio) -> PF_Err {
	guard(PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err, effect_ref, || {
		PF_Err_INVALID_CALLBACK as PF_Err
	})
}

unsafe extern "C" fn get_audio_data(
	effect_ref: after_effects_sys::PF_ProgPtr,
	_audio: PF_LayerAudio,
	_data: *mut PF_SndSamplePtr,
	_num_samples: *mut A_long,
	_rate: *mut PF_UFixed,
	_bytes_per_sample: *mut A_long,
	_num_channels: *mut A_long,
	_fmt_signed: *mut A_long,
) -> PF_Err {
	guard(PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err, effect_ref, || {
		PF_Err_INVALID_CALLBACK as PF_Err
	})
}

/// Table for [`PF_InteractCallbacks`].
pub(crate) static CALLBACKS: StaticTable<PF_InteractCallbacks> = StaticTable::new(PF_InteractCallbacks {
	checkout_param: Some(checkout_param),
	checkin_param: Some(checkin_param),
	add_param: Some(add_param),
	abort: Some(abort),
	progress: Some(progress),
	register_ui: Some(register_ui),
	checkout_layer_audio: Some(checkout_layer_audio),
	checkin_layer_audio: Some(checkin_layer_audio),
	get_audio_data: Some(get_audio_data),
	reserved_str: [null_mut(); 3],
	reserved: [null_mut(); 10],
});

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_callback_is_present() {
		assert!(CALLBACKS.0.checkout_param.is_some());
		assert!(CALLBACKS.0.checkin_param.is_some());
		assert!(CALLBACKS.0.add_param.is_some());
		assert!(CALLBACKS.0.abort.is_some());
		assert!(CALLBACKS.0.progress.is_some());
		assert!(CALLBACKS.0.register_ui.is_some());
	}
}
