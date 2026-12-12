//! The C API of aexlo: load After Effects plugins and render with them from
//! any language that can call C.
//!
//! The header is `include/aexlo.h`, generated from this crate by cbindgen.
//!
//! # Rules every function follows
//!
//! - Each function that can fail returns an `AexloStatus`. `AEXLO_OK` is
//!   success; for any other code, `aexlo_last_error` gives the message. The
//!   message belongs to the calling thread.
//! - Results come back through pointer arguments.
//! - Strings in are UTF-8 and NUL-terminated. Strings out are written into a
//!   buffer the caller owns (see `aexlo_last_error`), so the caller never
//!   frees memory aexlo allocated.
//! - An instance belongs to the thread that loaded it. Every call on it from
//!   another thread, `aexlo_free` included, returns `AEXLO_ERR_WRONG_THREAD`
//!   and does nothing: plugins keep per-thread state such as GPU contexts and
//!   window handles.
//! - A panic inside aexlo returns `AEXLO_ERR_PANIC` instead of unwinding into
//!   C. A crash inside the plugin cannot be caught: the plugin runs in the
//!   caller's process.
//! - Callbacks (`aexlo_set_abort_callback`, `aexlo_set_progress_callback`)
//!   run on whichever thread the plugin calls from, and must be thread-safe.
//! - Structs that may grow start with `struct_size`.

#![warn(missing_docs, clippy::undocumented_unsafe_blocks)]
// Tests call the unsafe conversions on buffers they own; their blocks need no proof.
#![cfg_attr(test, allow(clippy::undocumented_unsafe_blocks))]

mod callbacks;
mod convert;
mod status;
mod types;

use std::ffi::{CStr, c_char};
use std::path::PathBuf;
use std::thread::{self, ThreadId};

use aexlo::{Downsample, Loader, PixelDepthKind, PluginInstance, RenderPath, Time};

use convert::*;
pub use status::*;
pub use types::*;

/// The version of the C API this header describes. `aexlo_abi_version`
/// returns the library's; they differ when the header and the library come
/// from different releases.
pub const AEXLO_ABI_VERSION: u32 = 1;

/// The largest width or height `aexlo_load`, `aexlo_set_input` and
/// `aexlo_set_output_size` accept: the largest layer and composition After
/// Effects allows.
pub const AEXLO_MAX_SIZE: u32 = 30000;

/// A loaded plugin instance. Create it with `aexlo_load` or
/// `aexlo_load_entry`, and free it with `aexlo_free` on the same thread.
pub struct AexloInstance {
	owner: ThreadId,
	fx: PluginInstance,
}

/// Fail unless `fx` is an instance of the calling thread.
///
/// Only `owner` is read, through the raw pointer, before any reference to the
/// instance exists: a call from another thread may run while the owner
/// thread holds a reference to `fx` in a call of its own, and must not make
/// one too. `owner` never changes after the instance is made, and the
/// references [`instance_mut`] and [`instance`] return cover `fx` only.
///
/// # Safety
/// `fx` must be NULL or an instance from `aexlo_load*` not yet freed.
unsafe fn check_owner(fx: *const AexloInstance) -> Result<(), Failure> {
	if fx.is_null() {
		return Err(Failure::invalid("instance is NULL"));
	}
	// SAFETY: a live instance, by the caller's contract; `owner` is never
	// written after the instance is made, so reading it races with nothing.
	let owner = unsafe { (&raw const (*fx).owner).read() };
	if thread::current().id() == owner {
		Ok(())
	} else {
		Err(Failure::new(
			AEXLO_ERR_WRONG_THREAD,
			"the instance was used from a thread other than the one that loaded it",
		))
	}
}

/// # Safety
/// `fx` must be NULL or an instance from `aexlo_load*` not yet freed. On the
/// owner thread, no other reference to its plugin instance may be alive.
unsafe fn instance_mut<'a>(fx: *mut AexloInstance) -> Result<&'a mut PluginInstance, Failure> {
	// SAFETY: the caller's contract.
	unsafe { check_owner(fx) }?;
	// SAFETY: a live instance used from its owner thread, which holds no other
	// reference to it, by the caller's contract.
	Ok(unsafe { &mut (*fx).fx })
}

/// # Safety
/// `fx` must be NULL or an instance from `aexlo_load*` not yet freed. Unlike
/// [`instance_mut`], other shared references to its plugin instance may be
/// alive.
unsafe fn instance<'a>(fx: *const AexloInstance) -> Result<&'a PluginInstance, Failure> {
	// SAFETY: the caller's contract.
	unsafe { check_owner(fx) }?;
	// SAFETY: a live instance used from its owner thread, by the caller's
	// contract.
	Ok(unsafe { &(*fx).fx })
}

/// Write `value` through `out`, or fail when `out` is NULL.
///
/// # Safety
/// `out` must be NULL or valid for a write.
unsafe fn put<T>(out: *mut T, value: T, what: &str) -> Result<(), Failure> {
	if out.is_null() {
		return Err(Failure::invalid(format!("{what} is NULL")));
	}
	// SAFETY: not NULL, and the caller's contract.
	unsafe { out.write(value) };
	Ok(())
}

/// Write a frame's `(width, height, depth)` through whichever pointers are
/// not NULL.
///
/// # Safety
/// Each pointer must be NULL or valid for a write.
unsafe fn put_info(width: *mut u32, height: *mut u32, depth: *mut AexloDepth, info: (u32, u32, AexloDepth)) {
	// SAFETY: each is NULL or writable, by the caller's contract.
	unsafe {
		if let Some(width) = width.as_mut() {
			*width = info.0;
		}
		if let Some(height) = height.as_mut() {
			*height = info.1;
		}
		if let Some(depth) = depth.as_mut() {
			*depth = info.2;
		}
	}
}

/// A frame size within After Effects' limit. It does not promise the frame
/// fits in memory; see [`reserve_frames`] for that.
fn check_size(width: u32, height: u32) -> Result<(), Failure> {
	let fits = |n: u32| (1..=AEXLO_MAX_SIZE).contains(&n);
	if !fits(width) || !fits(height) {
		return Err(Failure::new(
			AEXLO_ERR_LAYER,
			format!("size {width}x{height} is not within 1x1 to {AEXLO_MAX_SIZE}x{AEXLO_MAX_SIZE}"),
		));
	}
	Ok(())
}

/// # Safety
/// `opts` as for `aexlo_load`, and `out` NULL or writable.
unsafe fn finish_load(
	loader: Loader,
	opts: *const AexloLoadOptions,
	out: *mut *mut AexloInstance,
) -> Result<(), Failure> {
	if out.is_null() {
		return Err(Failure::invalid("out is NULL"));
	}
	// SAFETY: the caller's contract.
	let opts = unsafe { load_options(opts) }?;
	let mut loader = loader.keep_loaded(opts.keep_loaded);
	let mut frames = Vec::new();
	if let Some((w, h)) = opts.size {
		check_size(w, h)?;
		loader = loader.size(w, h);
		frames.push((w, h, PixelDepthKind::U8));
	}
	if let Some((w, h)) = opts.output_size {
		check_size(w, h)?;
		loader = loader.output_size(w, h);
	}
	if let Some((w, h)) = opts.output_size.or(opts.size) {
		frames.push((w, h, PixelDepthKind::U8));
	}
	reserve_frames(&frames)?;
	let fx = loader.load()?;
	let handle = Box::into_raw(Box::new(AexloInstance {
		owner: thread::current().id(),
		fx,
	}));
	// SAFETY: checked not NULL above; the caller's contract.
	unsafe { out.write(handle) };
	Ok(())
}

// --- Library -----------------------------------------------------------------

/// The version of the C API this library implements. Compare it with
/// `AEXLO_ABI_VERSION` from the header you compiled against.
#[unsafe(no_mangle)]
pub extern "C" fn aexlo_abi_version() -> u32 {
	AEXLO_ABI_VERSION
}

/// The message for the last call on this thread that did not return
/// `AEXLO_OK`, or an empty string when none has failed. Successful calls do
/// not change it.
///
/// Every function that returns a string works like this one: it writes the
/// length in bytes, without the NUL, to `out_len` (when not NULL), and the
/// string with its NUL into `buf`. Pass `buf` NULL and `cap` 0 to ask for the
/// length only. A buffer shorter than the length plus one gets the string
/// cut short and `AEXLO_ERR_BUFFER_TOO_SMALL`.
///
/// This function does not change the message, even when it fails.
///
/// # Safety
/// `buf` must be NULL or writable for `cap` bytes, and `out_len` NULL or
/// writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_last_error(buf: *mut c_char, cap: usize, out_len: *mut usize) -> AexloStatus {
	let result = std::panic::catch_unwind(|| {
		let message = last_error();
		// SAFETY: the caller's contract.
		unsafe { write_string(&message, buf, cap, out_len) }
	});
	match result {
		Ok(Ok(())) => AEXLO_OK,
		Ok(Err(failure)) => failure.status,
		Err(_) => AEXLO_ERR_PANIC,
	}
}

// --- Loading -----------------------------------------------------------------

/// Load the plugin at `path` and run its global, parameter and sequence
/// setup. `path` is the `.aex` file on Windows and the `.plugin` bundle on
/// macOS, in UTF-8. `opts` may be NULL for the defaults.
///
/// The instance belongs to the calling thread.
///
/// # Safety
/// `path` must be NULL or a NUL-terminated string, `opts` NULL or a readable
/// `AexloLoadOptions` with a correct `struct_size`, and `out` NULL or
/// writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_load(
	path: *const c_char,
	opts: *const AexloLoadOptions,
	out: *mut *mut AexloInstance,
) -> AexloStatus {
	guard(|| {
		if path.is_null() {
			return Err(Failure::invalid("path is NULL"));
		}
		// SAFETY: not NULL, and NUL-terminated by the caller's contract.
		let path = unsafe { CStr::from_ptr(path) }
			.to_str()
			.map_err(|_| Failure::invalid("path is not UTF-8"))?;
		let loader = callbacks::host().loader(PathBuf::from(path));
		// SAFETY: the caller's contract.
		unsafe { finish_load(loader, opts, out) }
	})
}

/// Drive a plugin whose entry point is already in this process, such as one
/// linked into the program, and run its global, parameter and sequence
/// setup. `opts` may be NULL for the defaults.
///
/// # Safety
/// `entry` must be an After Effects effect entry point that stays callable
/// while the instance lives. `opts` and `out` as for `aexlo_load`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_load_entry(
	entry: AexloEntryPoint,
	opts: *const AexloLoadOptions,
	out: *mut *mut AexloInstance,
) -> AexloStatus {
	guard(|| {
		let entry = entry.ok_or_else(|| Failure::invalid("entry is NULL"))?;
		// SAFETY: `AexloEntryPoint` has the ABI of the SDK entry point, with
		// its pointers spelled `void *`; the caller vouches for the function.
		let loader = unsafe { callbacks::host().entry_loader_raw(entry as usize) };
		// SAFETY: the caller's contract.
		unsafe { finish_load(loader, opts, out) }
	})
}

/// Free an instance: run its sequence and global setdown and unload the
/// plugin, unless it was loaded with `AEXLO_LOAD_KEEP_LOADED`. NULL does
/// nothing.
///
/// From a thread other than the one that loaded it, this frees nothing and
/// returns `AEXLO_ERR_WRONG_THREAD`.
///
/// # Safety
/// `fx` must be NULL or an instance from `aexlo_load*` not yet freed. After
/// `AEXLO_OK`, it must not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_free(fx: *mut AexloInstance) -> AexloStatus {
	guard(|| {
		if fx.is_null() {
			return Ok(());
		}
		// SAFETY: the caller's contract.
		let effect = unsafe { instance(fx) }?.effect_ref();
		// Setdown may still ask the callbacks, so they are forgotten after it,
		// even if it panics: the address is then free for another instance.
		let _forget = callbacks::Forget(effect);
		// SAFETY: made by `Box::into_raw` in `finish_load`, used from its
		// owner thread, and the caller does not use it again.
		drop(unsafe { Box::from_raw(fx) });
		Ok(())
	})
}

// --- Information -------------------------------------------------------------

/// The text the plugin shows in its About box (`PF_Cmd_ABOUT`). Written as
/// `aexlo_last_error` describes.
///
/// `fx` is not `const` here, unlike the other queries: the command may change
/// the plugin's state, so it takes the instance exclusively, as the render
/// calls do.
///
/// # Safety
/// `fx` a live instance or NULL; `buf` and `out_len` as for
/// `aexlo_last_error`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_about(
	fx: *mut AexloInstance,
	buf: *mut c_char,
	cap: usize,
	out_len: *mut usize,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let about = unsafe { instance_mut(fx) }?.about()?;
		// SAFETY: the caller's contract.
		unsafe { write_string(&about, buf, cap, out_len) }
	})
}

/// The number of parameters, counting the input layer at index 0. The
/// plugin's own parameters are at `1..count`.
///
/// # Safety
/// `fx` a live instance or NULL; `out` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_param_count(fx: *const AexloInstance, out: *mut usize) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let count = unsafe { instance(fx) }?.param_count();
		// SAFETY: the caller's contract.
		unsafe { put(out, count, "out") }
	})
}

fn check_index(fx: &PluginInstance, index: usize) -> Result<(), Failure> {
	let count = fx.param_count();
	if index < count {
		Ok(())
	} else {
		Err(Failure::new(
			AEXLO_ERR_PARAM,
			format!("parameter index {index} is out of range (count {count})"),
		))
	}
}

/// What the parameter at `index` is. Set `out->struct_size` first.
///
/// # Safety
/// `fx` a live instance or NULL; `out` NULL or a writable `AexloParamInfo`
/// whose `struct_size` is set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_param_info(
	fx: *const AexloInstance,
	index: usize,
	out: *mut AexloParamInfo,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance(fx) }?;
		check_index(fx, index)?;
		if out.is_null() {
			return Err(Failure::invalid("out is NULL"));
		}
		let range = fx.param_slider_range(index);
		let info = AexloParamInfo {
			struct_size: 0,
			kind: fx.param_kind(index).map_or(AEXLO_PARAM_UNKNOWN, kind_of),
			flags: fx.param_flags(index).map_or(0, |f| f.bits()),
			ui_flags: fx.param_ui_flags(index).map_or(0, |f| f.bits()),
			choice_count: fx.param_choices(index).map_or(0, |c| c.len() as u32),
			hidden: fx.param_hidden(index),
			disabled: fx.param_disabled(index),
			has_range: range.is_some(),
			range_min: range.map_or(0.0, |r| r.0),
			range_max: range.map_or(0.0, |r| r.1),
		};
		// SAFETY: the caller's contract.
		unsafe { write_sized(out, &info, "AexloParamInfo") }
	})
}

/// The name of the parameter at `index`. Written as `aexlo_last_error`
/// describes.
///
/// # Safety
/// `fx` a live instance or NULL; `buf` and `out_len` as for
/// `aexlo_last_error`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_param_name(
	fx: *const AexloInstance,
	index: usize,
	buf: *mut c_char,
	cap: usize,
	out_len: *mut usize,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance(fx) }?;
		check_index(fx, index)?;
		let name = fx.param_name(index).unwrap_or_default();
		// SAFETY: the caller's contract.
		unsafe { write_string(&name, buf, cap, out_len) }
	})
}

/// The label of choice `choice` of the popup parameter at `index`. `choice`
/// is 1-based, like the popup value: `1..=choice_count` from
/// `aexlo_param_info`, so `AexloParamData::popup` can be passed as it is.
/// Written as `aexlo_last_error` describes.
///
/// # Safety
/// `fx` a live instance or NULL; `buf` and `out_len` as for
/// `aexlo_last_error`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_param_choice(
	fx: *const AexloInstance,
	index: usize,
	choice: i32,
	buf: *mut c_char,
	cap: usize,
	out_len: *mut usize,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance(fx) }?;
		check_index(fx, index)?;
		let choices = fx
			.param_choices(index)
			.ok_or_else(|| Failure::new(AEXLO_ERR_PARAM, format!("parameter {index} has no choices")))?;
		let label = usize::try_from(choice)
			.ok()
			.and_then(|choice| choice.checked_sub(1))
			.and_then(|i| choices.get(i))
			.ok_or_else(|| {
				Failure::new(
					AEXLO_ERR_PARAM,
					format!("choice {choice} is not in 1..={}", choices.len()),
				)
			})?;
		// SAFETY: the caller's contract.
		unsafe { write_string(label, buf, cap, out_len) }
	})
}

// --- Parameters --------------------------------------------------------------

/// The value of the parameter at `index`. Fails with `AEXLO_ERR_PARAM` for
/// kinds that carry no value, such as layers, groups and buttons.
///
/// # Safety
/// `fx` a live instance or NULL; `out` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_get_param(
	fx: *const AexloInstance,
	index: usize,
	out: *mut AexloParamValue,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance(fx) }?;
		check_index(fx, index)?;
		let value = fx
			.get_param(index)
			.ok_or_else(|| Failure::new(AEXLO_ERR_PARAM, format!("parameter {index} has no value")))?;
		let value = value_to_c(&value).ok_or_else(|| {
			Failure::new(
				AEXLO_ERR_PARAM,
				format!("parameter {index} holds a kind of value this C API cannot carry"),
			)
		})?;
		// SAFETY: the caller's contract.
		unsafe { put(out, value, "out") }
	})
}

/// Set the parameter at `index`. `value->kind` must be the parameter's kind.
///
/// # Safety
/// `fx` a live instance or NULL; `value` NULL or readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_set_param(
	fx: *mut AexloInstance,
	index: usize,
	value: *const AexloParamValue,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance_mut(fx) }?;
		// SAFETY: the caller's contract; `AexloParamValue` is an integer and a
		// union, valid for any bits.
		let value = unsafe { value.as_ref() }.ok_or_else(|| Failure::invalid("value is NULL"))?;
		fx.set_param(index, value_from_c(value)?)?;
		Ok(())
	})
}

/// Link the layer parameter at `index` to a copy of `image`, up to
/// `AEXLO_MAX_SIZE` on each side: the layer the plugin reads through
/// `PF_CHECKOUT_PARAM` and smart-render layer checkouts. Index 0, the input
/// layer, is set with `aexlo_set_input` instead. The plugin reads the layer at
/// the depth it is given, so pass it at the input's depth.
///
/// # Safety
/// `fx` a live instance or NULL; `image` as for `aexlo_set_input`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_set_layer_param(
	fx: *mut AexloInstance,
	index: usize,
	image: *const AexloImage,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance_mut(fx) }?;
		// SAFETY: the caller's contract; every field is an integer or pointer.
		let image = unsafe { image.as_ref() }.ok_or_else(|| Failure::invalid("image is NULL"))?;
		check_size(image.width, image.height)?;
		// SAFETY: the caller's contract.
		let layer = unsafe { image_to_layer(image) }?;
		match layer {
			aexlo::AnyLayer::U8(layer) => fx.set_layer_param(index, Some(layer))?,
			aexlo::AnyLayer::U16(layer) => fx.set_layer_param(index, Some(layer))?,
			aexlo::AnyLayer::F32(layer) => fx.set_layer_param(index, Some(layer))?,
		}
		Ok(())
	})
}

/// Unlink the layer parameter at `index`, as when its popup in After Effects
/// is set to "None". Unlinking a parameter that has no layer does nothing.
///
/// # Safety
/// `fx` a live instance or NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_clear_layer_param(fx: *mut AexloInstance, index: usize) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		unsafe { instance_mut(fx) }?.clear_layer_param(index)?;
		Ok(())
	})
}

// --- Rendering ---------------------------------------------------------------

/// Set the function `PF_ABORT` asks whether the render should stop, as After
/// Effects asks whether the user cancelled. When it returns `true`, the
/// plugin's `PF_ABORT` call gets `PF_Interrupt_CANCEL`; a plugin that passes
/// it on ends the render, and `aexlo_render` returns `AEXLO_ERR_CANCELLED`.
/// Only plugins that poll `PF_ABORT` can be stopped this way. NULL removes
/// the callback, and the render is never asked to stop.
///
/// The plugin calls it from any of its threads, during any command, so it
/// must be safe to call from several threads at once, must return quickly,
/// and must not call `aexlo_*` functions on the instance. It must not unwind
/// (a C++ exception) into aexlo.
///
/// # Safety
/// `fx` a live instance or NULL. `callback` NULL or a function safe to call with
/// `user_data` as described, until the instance is freed or the callback is
/// replaced.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_set_abort_callback(
	fx: *mut AexloInstance,
	callback: AexloAbortFn,
	user_data: *mut std::ffi::c_void,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let effect = unsafe { instance_mut(fx) }?.effect_ref();
		let callback = callback.map(|f| (Some(f), callbacks::UserData(user_data)));
		callbacks::update(effect, |c| c.abort = callback);
		Ok(())
	})
}

/// Set the function `PF_PROGRESS` reports the render's progress to,
/// `current` out of `total`. When it returns `true`, the render is cancelled
/// as with `aexlo_set_abort_callback`. NULL removes the callback. It is
/// called as the abort callback is, under the same rules.
///
/// # Safety
/// As for `aexlo_set_abort_callback`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_set_progress_callback(
	fx: *mut AexloInstance,
	callback: AexloProgressFn,
	user_data: *mut std::ffi::c_void,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let effect = unsafe { instance_mut(fx) }?.effect_ref();
		let callback = callback.map(|f| (Some(f), callbacks::UserData(user_data)));
		callbacks::update(effect, |c| c.progress = callback);
		Ok(())
	})
}

/// Whether the plugin renders at `depth`, one of `AEXLO_DEPTH_*`: 8 bpc always,
/// 16 bpc when the plugin declared `PF_OutFlag_DEEP_COLOR_AWARE`, 32 bpc when
/// it declared `PF_OutFlag2_FLOAT_COLOR_AWARE`. Check it before
/// `aexlo_set_input`, whose depth becomes the render's depth.
///
/// # Safety
/// `fx` a live instance or NULL; `out` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_supports_depth(
	fx: *const AexloInstance,
	depth: AexloDepth,
	out: *mut bool,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance(fx) }?;
		let depth = depth_kind(depth)?;
		// SAFETY: the caller's contract.
		unsafe { put(out, fx.supports_depth(depth), "out") }
	})
}

/// Whether the plugin renders on the GPU: it declared
/// `PF_OutFlag2_SUPPORTS_GPU_RENDER_F32`, and the `AEXLO_DISABLE_GPU`
/// environment variable is not set. `AEXLO_RENDER_AUTO` tries the GPU path
/// first when this is true. Whether a GPU device is there shows only when
/// that path runs.
///
/// # Safety
/// `fx` a live instance or NULL; `out` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_supports_gpu(fx: *const AexloInstance, out: *mut bool) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance(fx) }?;
		// SAFETY: the caller's contract.
		unsafe { put(out, fx.supports_gpu(), "out") }
	})
}

/// Whether the plugin renders through smart render
/// (`PF_OutFlag2_SUPPORTS_SMART_RENDER`), which `AEXLO_RENDER_SMART` needs.
///
/// # Safety
/// `fx` a live instance or NULL; `out` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_supports_smart_render(fx: *const AexloInstance, out: *mut bool) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance(fx) }?;
		// SAFETY: the caller's contract.
		unsafe { put(out, fx.supports_smart_render(), "out") }
	})
}

/// Set the input layer to a copy of `image`, up to `AEXLO_MAX_SIZE` on each
/// side. Its depth becomes the depth of the render; check
/// `aexlo_supports_depth` first, as a plugin handed a depth it never declared
/// typically errors or renders garbage. The output size does not follow; set
/// it with `aexlo_set_output_size`.
///
/// # Safety
/// `fx` a live instance or NULL; `image` NULL or readable, with `data`
/// readable for `height` rows of `row_bytes` bytes (`width * 4 * bytes per
/// channel` when `row_bytes` is 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_set_input(fx: *mut AexloInstance, image: *const AexloImage) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance_mut(fx) }?;
		// SAFETY: the caller's contract; every field is an integer or pointer.
		let image = unsafe { image.as_ref() }.ok_or_else(|| Failure::invalid("image is NULL"))?;
		check_size(image.width, image.height)?;
		// SAFETY: the caller's contract.
		let layer = unsafe { image_to_layer(image) }?;
		if layer.kind() != fx.output_depth() {
			// The output is made again at the new depth.
			let (w, h) = fx.output_size();
			reserve_frames(&[(w, h, layer.kind())])?;
		}
		match layer {
			aexlo::AnyLayer::U8(layer) => fx.set_input_layer(layer),
			aexlo::AnyLayer::U16(layer) => fx.set_input_layer(layer),
			aexlo::AnyLayer::F32(layer) => fx.set_input_layer(layer),
		}
		Ok(())
	})
}

/// The size and depth of the input layer: the size from `AexloLoadOptions`
/// until `aexlo_set_input` sets one. Any of the pointers may be NULL.
///
/// # Safety
/// `fx` a live instance or NULL; each pointer NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_input_info(
	fx: *const AexloInstance,
	width: *mut u32,
	height: *mut u32,
	depth: *mut AexloDepth,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance(fx) }?;
		let (w, h) = fx.input_size();
		// SAFETY: the caller's contract.
		unsafe { put_info(width, height, depth, (w, h, depth_of(fx.input_depth()))) };
		Ok(())
	})
}

/// Set the size of the output frame, up to `AEXLO_MAX_SIZE` on each side.
///
/// # Safety
/// `fx` a live instance or NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_set_output_size(fx: *mut AexloInstance, width: u32, height: u32) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance_mut(fx) }?;
		check_size(width, height)?;
		reserve_frames(&[(width, height, fx.output_depth())])?;
		fx.set_render_size(width, height);
		Ok(())
	})
}

/// Set the time the next render is at.
///
/// # Safety
/// `fx` a live instance or NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_set_time(fx: *mut AexloInstance, time: AexloTime) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance_mut(fx) }?;
		let time = Time::new(time.value, time.step, time.scale)
			.ok_or_else(|| Failure::invalid("time step and scale must be positive"))?;
		fx.set_time(time);
		Ok(())
	})
}

/// Tell the plugin the next frames render at `x` and `y` of full resolution
/// (`PF_InData.downsample_x` and `downsample_y`), as After Effects does at
/// Half resolution with `{ 1, 2 }`. Plugins start at `{ 1, 1 }`.
///
/// This only reports the factor: set an input and an output of the reduced
/// size yourself. `PF_InData.width` and `height` then report the input
/// scaled back up to full resolution, as the SDK describes them. Parameter
/// values are passed as they are set: a point stays in the coordinates it was
/// given in.
///
/// # Safety
/// `fx` a live instance or NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_set_downsample(
	fx: *mut AexloInstance,
	x: AexloDownsample,
	y: AexloDownsample,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance_mut(fx) }?;
		let factor = |d: AexloDownsample, axis: &str| {
			Downsample::new(d.num, d.den).ok_or_else(|| {
				Failure::invalid(format!(
					"downsample {axis} {}/{} is not within 0 < num <= den",
					d.num, d.den
				))
			})
		};
		let (x, y) = (factor(x, "x")?, factor(y, "y")?);
		fx.set_downsample(x, y);
		Ok(())
	})
}

/// Render a frame along `path`, one of `AEXLO_RENDER_*`.
///
/// `AEXLO_RENDER_AUTO` picks the path as After Effects does, and renders on
/// the CPU when the GPU staging frames do not fit in memory.
///
/// # Safety
/// `fx` a live instance or NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_render(fx: *mut AexloInstance, path: AexloRenderPath) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance_mut(fx) }?;
		match path {
			AEXLO_RENDER_AUTO => render_auto(fx)?,
			AEXLO_RENDER_LEGACY => fx.render_with(RenderPath::Legacy)?,
			AEXLO_RENDER_SMART => fx.render_with(RenderPath::Smart)?,
			AEXLO_RENDER_GPU => {
				reserve_gpu_frames(fx)?;
				fx.render_with(RenderPath::Gpu)?;
			}
			other => {
				return Err(Failure::invalid(format!(
					"render path {other} is not one of AEXLO_RENDER_*"
				)));
			}
		}
		Ok(())
	})
}

/// Reserve the 32-bit float frames the GPU path stages the input and the
/// output in, so a render that cannot fit them fails instead of aborting.
fn reserve_gpu_frames(fx: &PluginInstance) -> Result<(), Failure> {
	let (iw, ih) = fx.input_size();
	let (ow, oh) = fx.output_size();
	reserve_frames(&[(iw, ih, PixelDepthKind::F32), (ow, oh, PixelDepthKind::F32)])
}

/// Render the way After Effects picks the path, as `render_frame` does.
///
/// The GPU path needs the float staging frames. Without the memory for them
/// the frame can still be made on the CPU, so render through smart render or
/// the legacy path instead of failing a frame that would have succeeded.
fn render_auto(fx: &mut PluginInstance) -> Result<(), Failure> {
	if !fx.supports_gpu() || reserve_gpu_frames(fx).is_ok() {
		return Ok(fx.render_frame()?);
	}
	// `render_frame` would take the GPU path and fail to allocate its frames.
	if fx.supports_smart_render() {
		match fx.render_with(RenderPath::Smart) {
			Ok(()) => return Ok(()),
			// A cancelled render is not retried on another path.
			Err(error) if error.is_cancelled() => return Err(error.into()),
			Err(_) => {}
		}
	}
	Ok(fx.render_with(RenderPath::Legacy)?)
}

/// The size and depth of the output frame. Any of the pointers may be NULL.
///
/// # Safety
/// `fx` a live instance or NULL; each pointer NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_output_info(
	fx: *const AexloInstance,
	width: *mut u32,
	height: *mut u32,
	depth: *mut AexloDepth,
) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance(fx) }?;
		let (w, h) = fx.output_size();
		// SAFETY: the caller's contract.
		unsafe { put_info(width, height, depth, (w, h, depth_of(fx.output_depth()))) };
		Ok(())
	})
}

/// Copy the output frame into `dst`, converting to `dst->depth` and
/// `dst->order`. `dst` must have the output's width and height.
///
/// # Safety
/// `fx` a live instance or NULL; `dst` NULL or readable, with `data`
/// writable for `height` rows of `row_bytes` bytes (`width * 4 * bytes per
/// channel` when `row_bytes` is 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aexlo_read_output(fx: *const AexloInstance, dst: *const AexloImage) -> AexloStatus {
	guard(|| {
		// SAFETY: the caller's contract.
		let fx = unsafe { instance(fx) }?;
		// SAFETY: the caller's contract; every field is an integer or pointer.
		let dst = unsafe { dst.as_ref() }.ok_or_else(|| Failure::invalid("dst is NULL"))?;
		// SAFETY: the caller's contract.
		unsafe { layer_to_image(fx.output(), dst) }
	})
}
