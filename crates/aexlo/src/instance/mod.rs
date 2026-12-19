mod load;

use std::{
	any::Any,
	ffi::CStr,
	path::{Path, PathBuf},
	ptr::null_mut,
	sync::Mutex,
};

pub use load::LoadOptions;

use after_effects_sys::{
	_PF_UtilCallbacks, A_AppID, A_long, A_short, PF_Cmd, PF_Cmd_ABOUT, PF_Cmd_DO_DIALOG, PF_Cmd_GLOBAL_SETDOWN,
	PF_Cmd_GLOBAL_SETUP, PF_Cmd_PARAMS_SETUP, PF_Cmd_UPDATE_PARAMS_UI, PF_Cmd_USER_CHANGED_PARAM, PF_ColorCallbacks,
	PF_Err, PF_Err_INTERNAL_STRUCT_DAMAGED, PF_Err_NONE, PF_Handle, PF_InData, PF_LayerDef, PF_OutData, PF_OutFlags,
	PF_PLUG_IN_SUBVERS, PF_PLUG_IN_VERSION, PF_ParamIndex, PF_ParamList, PF_RationalScale, PF_SpecVersion,
	PF_UserChangedParamExtra,
};

use crate::{
	animation::Track,
	error::{PluginLoadError, PluginRuntimeError, PluginSetupStage},
	info::PluginInfo,
	param::{CapturedParam, ParamBlock, ParamDef, ParamStore, ParamValue},
	raw::{CommandScope, StaticTable, ansi, interact},
	time::{Time, TimePoint},
};

const HOST_VERSION: PF_SpecVersion = PF_SpecVersion {
	major: PF_PLUG_IN_VERSION as A_short,
	minor: PF_PLUG_IN_SUBVERS as A_short,
};
const HOST_APPL_ID: A_AppID = i32::from_be_bytes(*b"FXTC");
const HOST_SERIAL_NUM: A_long = i32::MIN;
const HOST_WHAT_CPU: A_long = 3;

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
		ansi: ansi::CALLBACKS,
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

type PluginEntryPoint = unsafe extern "C" fn(
	cmd: PF_Cmd,
	in_data: *mut PF_InData,
	out_data: *mut PF_OutData,
	params: PF_ParamList,
	output: *mut PF_LayerDef,
	extra: *mut std::ffi::c_void,
) -> PF_Err;

/// What the interaction callbacks need while one command runs.
///
/// A new context is made for every command and lives on [`InstanceCore::call_command_at`]'s
/// stack, so `effect_ref` is only ever valid for that one call into the plugin.
pub(crate) struct CommandContext {
	/// The command being run, which decides what callbacks are valid.
	pub(crate) cmd: PF_Cmd,
	/// The instance running the command.
	pub(crate) instance: *mut InstanceCore,
	/// Parameters the plugin added during `PF_Cmd_PARAMS_SETUP`, copied while
	/// their strings are still alive.
	pub(crate) added_params: Vec<CapturedParam>,
	/// The first panic a callback caught during this command, to be resumed
	/// once the plugin returns (crash strategy, docs/crash.md §3). A mutex so
	/// a plugin can call back from a thread of its own.
	pub(crate) stashed_panic: Mutex<Option<Box<dyn Any + Send>>>,
}

impl CommandContext {
	/// Stashes the first panic of the command; later ones are dropped in favor
	/// of it (docs/crash.md §3).
	pub(crate) fn stash_panic(&self, payload: Box<dyn Any + Send>) {
		let mut slot = self.stashed_panic.lock().expect("the stash never poisons its lock");
		if slot.is_none() {
			*slot = Some(payload);
		}
	}

	/// Takes the stashed panic, if a callback caught one during the command.
	pub(crate) fn take_stashed_panic(&mut self) -> Option<Box<dyn Any + Send>> {
		self.stashed_panic
			.lock()
			.expect("the stash never poisons its lock")
			.take()
	}
}

/// Internal state of a plugin instance without teardown on drop.
///
/// Used during loading before `PF_Cmd_GLOBAL_SETUP` succeeds so a failed setup
/// never triggers `PF_Cmd_GLOBAL_SETDOWN`. Once wrapped in [`PluginInstance`],
/// `GLOBAL_SETUP` is guaranteed to have succeeded and `Drop` tears it down
/// unconditionally.
#[derive(Debug)]
pub(crate) struct InstanceCore {
	/// The path to the plugin file.
	path: Option<PathBuf>,

	/// The entry point function of the plugin.
	entry_point: PluginEntryPoint,

	/// Static metadata and capabilities declared during `PF_Cmd_GLOBAL_SETUP`.
	info: PluginInfo,

	/// Plugin-allocated global state handle returned by `PF_Cmd_GLOBAL_SETUP`.
	global_data: PF_Handle,

	/// Parameters declared during `PF_Cmd_PARAMS_SETUP` and their current
	/// values and tracks. Index 0 is the implicit input layer.
	params: ParamStore,

	/// Set when a command caught a panic in one of aexlo's callbacks: the
	/// instance then refuses further plugin calls, including setdown on drop
	/// (crash strategy, docs/crash.md §4).
	poisoned: bool,
}

impl InstanceCore {
	fn new(path: Option<PathBuf>, entry_point: PluginEntryPoint) -> Self {
		Self {
			path,
			entry_point,
			info: PluginInfo::default(),
			global_data: null_mut(),
			params: ParamStore::default(),
			poisoned: false,
		}
	}

	fn build_in_data(&self, cmd: PF_Cmd, effect_ref: *mut CommandContext) -> PF_InData {
		let one = PF_RationalScale { num: 1, den: 1 };
		// SAFETY: `PF_InData` is a C struct of integers and pointers for which all-zero bytes are valid.
		let mut in_data: PF_InData = unsafe { std::mem::zeroed() };
		in_data.inter = *interact::CALLBACKS.get();
		in_data.utils = UTIL_CALLBACKS.as_mut_ptr();
		in_data.effect_ref = effect_ref.cast();
		in_data.version = HOST_VERSION;
		in_data.serial_num = HOST_SERIAL_NUM;
		in_data.appl_id = HOST_APPL_ID;
		in_data.what_cpu = HOST_WHAT_CPU;
		in_data.downsample_x = one;
		in_data.downsample_y = one;
		in_data.pixel_aspect_ratio = one;
		in_data.global_data = self.global_data;
		// After Effects fills this only while the plugin builds its parameter
		// list: the implicit layer parameter alone on a fresh setup.
		in_data.num_params = if cmd == PF_Cmd_PARAMS_SETUP as PF_Cmd {
			self.params.len() as A_long
		} else {
			0
		};
		in_data
	}

	fn call_command(&mut self, cmd: PF_Cmd) -> Result<PF_OutData, PF_Err> {
		self.call_command_at(cmd, None, null_mut())
			.map(|(out_data, _)| out_data)
	}

	/// Run one command, optionally with the `params[]` array and `in_data`
	/// time of a moment, and the command's `extra` pointer.
	///
	/// Returns the definitions handed to the plugin so the caller can commit
	/// writes the plugin made to them.
	fn call_command_at(
		&mut self,
		cmd: PF_Cmd,
		time: Option<Time>,
		extra: *mut std::ffi::c_void,
	) -> Result<(PF_OutData, Option<ParamBlock>), PF_Err> {
		let mut params = time.map(|time| self.params.block_at(TimePoint::from(time)));
		let mut context = CommandContext {
			cmd,
			// SAFETY: the context lives only for this call, during which `self`
			// is not otherwise borrowed.
			instance: std::ptr::from_mut(self),
			added_params: Vec::new(),
			stashed_panic: Mutex::new(None),
		};
		// Registers the context for callbacks that take no `effect_ref`, and
		// restores the previous registration on the way out, unwind included
		// (crash strategy, docs/crash.md §3).
		let _scope = CommandScope::new(&mut context);
		let context_ptr = std::ptr::from_mut(&mut context);
		let mut in_data = self.build_in_data(cmd, context_ptr);
		if let Some(time) = time {
			in_data.current_time = time.value();
			in_data.time_step = time.step();
			in_data.local_time_step = time.step();
			in_data.time_scale = time.scale();
		}
		let params_ptr = params.as_mut().map_or(null_mut(), ParamBlock::as_mut_ptr);
		// SAFETY: `PF_OutData` is a C struct of integers and pointers for which all-zero bytes are valid.
		let mut out_data: PF_OutData = unsafe { std::mem::zeroed() };

		let result = unsafe { (self.entry_point)(cmd, &mut in_data, &mut out_data, params_ptr, null_mut(), extra) };

		// Crash strategy, docs/crash.md §3–4: a callback that panicked during
		// the command resumes its panic here, before anything is committed.
		self.resolve_stashed_panic(&mut context)?;

		if !out_data.global_data.is_null() {
			self.global_data = out_data.global_data;
		}

		if result == PF_Err_NONE as PF_Err {
			if cmd == PF_Cmd_PARAMS_SETUP as PF_Cmd {
				for param in context.added_params {
					self.params.push(param);
				}
			}
			Ok((out_data, params))
		} else {
			Err(result)
		}
	}

	/// Ends a command by resuming the panic a callback stashed, if any (crash
	/// strategy, docs/crash.md §3–4): the instance is poisoned first, and the
	/// original panic is re-raised for the caller to see — unless another panic
	/// is already in flight, which resuming would turn into a double-panic
	/// abort, so the command ends as an error instead.
	fn resolve_stashed_panic(&mut self, context: &mut CommandContext) -> Result<(), PF_Err> {
		let Some(payload) = context.take_stashed_panic() else {
			return Ok(());
		};
		self.poisoned = true;
		if std::thread::panicking() {
			return Err(PF_Err_INTERNAL_STRUCT_DAMAGED as PF_Err);
		}
		std::panic::resume_unwind(payload)
	}

	/// Runs `PF_Cmd_GLOBAL_SETUP` and records the version, flags, and `global_data` declared by the plugin.
	fn global_setup(&mut self) -> Result<(), PluginLoadError> {
		let out_data =
			self.call_command(PF_Cmd_GLOBAL_SETUP as PF_Cmd)
				.map_err(|code| PluginLoadError::SetupFailed {
					stage: PluginSetupStage::GlobalSetup,
					code,
				})?;

		self.info = PluginInfo::from_global_setup(
			out_data.my_version,
			out_data.out_flags as u32,
			out_data.out_flags2 as u32,
		);
		self.global_data = out_data.global_data;

		Ok(())
	}

	/// Runs `PF_Cmd_PARAMS_SETUP` and keeps the definitions the plugin added.
	fn params_setup(&mut self) -> Result<(), PluginLoadError> {
		self.call_command(PF_Cmd_PARAMS_SETUP as PF_Cmd)
			.map_err(|code| PluginLoadError::SetupFailed {
				stage: PluginSetupStage::ParamsSetup,
				code,
			})?;
		Ok(())
	}

	pub(crate) fn param_store(&self) -> &ParamStore {
		&self.params
	}
}

/// Represents a loaded plugin instance.
#[derive(Debug)]
pub struct PluginInstance {
	core: InstanceCore,
}

impl PluginInstance {
	/// Returns the path to the plugin file, if it was loaded from a file.
	pub fn path(&self) -> Option<&Path> {
		self.core.path.as_deref()
	}

	/// Returns the static metadata and capabilities declared during setup.
	#[must_use]
	pub fn info(&self) -> &PluginInfo {
		&self.core.info
	}

	/// The parameter definitions the plugin declared during `PF_Cmd_PARAMS_SETUP`.
	///
	/// Index 0 is the implicit input layer, as in the `params[]` array the
	/// plugin receives.
	#[must_use]
	pub fn param_defs(&self) -> &[ParamDef] {
		self.core.params.defs()
	}

	/// The definition at `index`, or `None` past the last parameter.
	#[must_use]
	pub fn param_def(&self, index: usize) -> Option<&ParamDef> {
		self.core.params.def(index)
	}

	/// Indices of the parameters whose declared name is `name`, compared
	/// case-insensitively and ignoring surrounding whitespace.
	///
	/// Index 0 (the input layer) never matches.
	#[must_use]
	pub fn param_indices(&self, name: &str) -> Vec<usize> {
		let name = name.trim();
		self.core
			.params
			.defs()
			.iter()
			.enumerate()
			.skip(1)
			.filter(|(_, def)| def.name().trim().eq_ignore_ascii_case(name))
			.map(|(index, _)| index)
			.collect()
	}

	/// Set a parameter's constant value, replacing any track it had.
	///
	/// Index 0 is the input layer, which the embedding application supplies
	/// separately; real parameters start at 1.
	///
	/// # Errors
	/// [`PluginRuntimeError::ParamIndexOutOfBounds`] past the last parameter or
	/// for index 0, and [`PluginRuntimeError::ParamTypeMismatch`] when `value`
	/// is not of the parameter's [`kind`](ParamDef::kind).
	pub fn set_param(&mut self, index: usize, value: ParamValue) -> Result<(), PluginRuntimeError> {
		let def =
			self.core
				.params
				.def(index)
				.filter(|_| index != 0)
				.ok_or(PluginRuntimeError::ParamIndexOutOfBounds {
					index,
					count: self.core.params.len(),
				})?;
		if def.kind() != value.kind() {
			return Err(PluginRuntimeError::ParamTypeMismatch {
				index,
				expected: def.kind(),
				actual: value.kind(),
			});
		}
		self.core.params.set_value(index, value);
		Ok(())
	}

	/// Keyframe a parameter, or with a constant track set its value.
	///
	/// Every way the plugin reads the parameter follows the track: checkouts at
	/// the time they ask for, and the constant value a command sees. Times are
	/// in the effect layer's time.
	///
	/// # Errors
	/// As [`Self::set_param`], for the parameter and for every value in the
	/// track.
	pub fn set_param_track(&mut self, index: usize, track: Track<ParamValue>) -> Result<(), PluginRuntimeError> {
		let def =
			self.core
				.params
				.def(index)
				.filter(|_| index != 0)
				.ok_or(PluginRuntimeError::ParamIndexOutOfBounds {
					index,
					count: self.core.params.len(),
				})?;
		let expected = def.kind();
		let check = |value: &ParamValue| {
			if value.kind() != expected {
				Err(PluginRuntimeError::ParamTypeMismatch {
					index,
					expected,
					actual: value.kind(),
				})
			} else {
				Ok(())
			}
		};
		if let Some(value) = track.constant() {
			check(value)?;
		}
		for key in track.keys() {
			check(&key.value)?;
		}
		self.core.params.set_track(index, track);
		Ok(())
	}

	/// The value at `time`: a track evaluated there, else the constant value.
	#[must_use]
	pub fn param_at(&self, index: usize, time: impl Into<TimePoint>) -> Option<ParamValue> {
		self.core.params.value_at(index, time.into())
	}

	/// The track keyframing the parameter at `index`, or `None` for a constant.
	#[must_use]
	pub fn param_track(&self, index: usize) -> Option<&Track<ParamValue>> {
		self.core.params.track(index)
	}

	/// Refuses commands once a callback panicked during an earlier command
	/// (crash strategy, docs/crash.md §4).
	fn require_not_poisoned(&self) -> Result<(), PluginRuntimeError> {
		if self.core.poisoned {
			Err(PluginRuntimeError::Poisoned)
		} else {
			Ok(())
		}
	}

	/// Tell the plugin that the user changed the parameter at `index`
	/// (`PF_Cmd_USER_CHANGED_PARAM`), at `time`.
	///
	/// This is where an effect reacts to an edit, adjusting dependent
	/// parameters. If the plugin asks for a parameter-UI refresh, aexlo follows
	/// with [`Self::update_params_ui`].
	///
	/// # Errors
	/// [`PluginRuntimeError::ParamIndexOutOfBounds`] for index 0 or past the last
	/// parameter, [`PluginRuntimeError::Poisoned`] once an earlier command caught
	/// a panic, and [`PluginRuntimeError::Failed`] if the plugin rejects either
	/// command.
	pub fn user_changed_param(&mut self, index: usize, time: Time) -> Result<(), PluginRuntimeError> {
		self.require_not_poisoned()?;
		self.core
			.params
			.def(index)
			.filter(|_| index != 0)
			.ok_or(PluginRuntimeError::ParamIndexOutOfBounds {
				index,
				count: self.core.params.len(),
			})?;
		let mut extra = PF_UserChangedParamExtra {
			param_index: index as PF_ParamIndex,
		};
		let (out_data, params) = self
			.core
			.call_command_at(
				PF_Cmd_USER_CHANGED_PARAM as PF_Cmd,
				Some(time),
				std::ptr::from_mut(&mut extra).cast(),
			)
			.map_err(|code| PluginRuntimeError::Failed { code })?;
		if let Some(params) = params {
			self.commit_plugin_writes(params, time);
		}
		let wants_ui = out_data.out_flags & (after_effects_sys::PF_OutFlag_SEND_UPDATE_PARAMS_UI as PF_OutFlags) != 0
			|| self
				.core
				.info
				.out_flags()
				.contains(crate::OutFlags::SEND_UPDATE_PARAMS_UI);
		if wants_ui {
			self.update_params_ui(time)?;
		}
		Ok(())
	}

	/// Ask the plugin to refresh its parameter UI at `time`
	/// (`PF_Cmd_UPDATE_PARAMS_UI`).
	///
	/// # Errors
	/// [`PluginRuntimeError::Poisoned`] once an earlier command caught a panic,
	/// and [`PluginRuntimeError::Failed`] if the plugin rejects the command.
	pub fn update_params_ui(&mut self, time: Time) -> Result<(), PluginRuntimeError> {
		self.require_not_poisoned()?;
		self.core
			.call_command_at(PF_Cmd_UPDATE_PARAMS_UI as PF_Cmd, Some(time), null_mut())
			.map(|_| ())
			.map_err(|code| PluginRuntimeError::Failed { code })
	}

	/// Bring up the plugin's options dialog (`PF_Cmd_DO_DIALOG`) at `time` and
	/// return the message the plugin left in `out_data.return_msg`.
	///
	/// # Errors
	/// [`PluginRuntimeError::Poisoned`] once an earlier command caught a panic,
	/// [`PluginRuntimeError::Failed`] if the plugin rejects the command, and
	/// [`PluginRuntimeError::UnreadableMessage`] if it leaves no readable
	/// message.
	pub fn open_options_dialog(&mut self, time: Time) -> Result<String, PluginRuntimeError> {
		self.require_not_poisoned()?;
		let (out_data, _) = self
			.core
			.call_command_at(PF_Cmd_DO_DIALOG as PF_Cmd, Some(time), null_mut())
			.map_err(|code| PluginRuntimeError::Failed { code })?;
		message_of(&out_data)
	}

	/// Commit the values a plugin wrote into the `params[]` array it was handed,
	/// replacing any track whose current value it changed.
	fn commit_plugin_writes(&mut self, params: ParamBlock, time: Time) {
		let at = TimePoint::from(time);
		for (index, raw) in params.defs().iter().enumerate().skip(1) {
			let Some(value) = self.core.params.value_from_raw(index, raw) else {
				continue;
			};
			if self.core.params.value_at(index, at) != Some(value.clone()) {
				self.core.params.set_value(index, value);
			}
		}
	}

	/// Calls the plugin with `PF_Cmd_ABOUT`.
	///
	/// # Errors
	/// Returns a `PluginRuntimeError` if the plugin fails to respond correctly.
	pub fn about(&mut self) -> Result<String, PluginRuntimeError> {
		self.require_not_poisoned()?;
		let out_data = self
			.core
			.call_command(PF_Cmd_ABOUT as PF_Cmd)
			.map_err(|code| PluginRuntimeError::Failed { code })?;

		message_of(&out_data)
	}
}

/// The text a plugin left in `out_data.return_msg`.
fn message_of(out_data: &PF_OutData) -> Result<String, PluginRuntimeError> {
	let bytes = out_data.return_msg.map(|c| c as u8);
	match CStr::from_bytes_until_nul(&bytes) {
		Ok(cstr) => Ok(cstr.to_string_lossy().into_owned()),
		Err(_) => Err(PluginRuntimeError::UnreadableMessage),
	}
}

impl Drop for PluginInstance {
	fn drop(&mut self) {
		// A poisoned instance is never called again, not even for setdown
		// (crash strategy, docs/crash.md §4); Rust-side state still releases
		// normally below.
		if !self.core.poisoned {
			let _ = self.core.call_command(PF_Cmd_GLOBAL_SETDOWN as PF_Cmd);
		}
		self.core.global_data = null_mut();
	}
}

#[cfg(test)]
mod tests {
	use std::cell::RefCell;

	use after_effects_sys::{
		A_char, PF_Err_INVALID_INDEX, PF_Err_OUT_OF_MEMORY, PF_Param_SLIDER, PF_ParamDef, PF_SliderDef,
	};

	use super::*;
	use crate::{
		Keyframe, LoadOptions, OutFlags, OutFlags2, ParamFlags, ParamKind, PluginVersion, Stage, TimePoint, Track,
	};

	#[derive(Default)]
	struct RecordedCalls {
		commands: Vec<PF_Cmd>,
		global_data_seen: Vec<usize>,
		in_data_ok: bool,
		/// `(current_time, param_index, value the plugin was given)` for
		/// `PF_Cmd_USER_CHANGED_PARAM`.
		user_changed: Option<(A_long, PF_ParamIndex, i32)>,
		/// `in_data.current_time` for `PF_Cmd_UPDATE_PARAMS_UI`.
		ui_time: Option<A_long>,
	}

	thread_local! {
		static CALLS: RefCell<RecordedCalls> = RefCell::new(RecordedCalls::default());
		static CHECKOUT: RefCell<Option<(PF_Err, i32, bool)>> = const { RefCell::new(None) };
		static FAILED_CHECKOUT: RefCell<Option<(PF_Err, bool)>> = const { RefCell::new(None) };
	}

	const SENTINEL_GLOBAL_DATA: usize = 0x1234_5678;

	/// Declare the slider both test plugins use.
	fn declare_slider(in_ref: &PF_InData) {
		let mut def: PF_ParamDef = unsafe { std::mem::zeroed() };
		def.param_type = PF_Param_SLIDER;
		def.flags = ParamFlags::SUPERVISE.bits() as _;
		def.ui_width = 100;
		for (dst, &src) in def.name_do_not_use_directly.iter_mut().zip(b"Noise variation\0") {
			*dst = src as A_char;
		}
		unsafe {
			def.u.sd = PF_SliderDef {
				value: 99,
				dephault: 25,
				valid_min: 0,
				valid_max: 100,
				slider_min: 0,
				slider_max: 100,
				..std::mem::zeroed()
			};
		}
		let add_param = in_ref.inter.add_param.expect("add_param is wired");
		let code = unsafe { add_param(in_ref.effect_ref, 1, &mut def) };
		assert_eq!(code, PF_Err_NONE as PF_Err);
	}

	unsafe extern "C" fn fake_plugin(
		cmd: PF_Cmd,
		in_data: *mut PF_InData,
		out_data: *mut PF_OutData,
		params: PF_ParamList,
		_output: *mut PF_LayerDef,
		extra: *mut std::ffi::c_void,
	) -> PF_Err {
		let in_ref = unsafe { &*in_data };
		let out_ref = unsafe { &mut *out_data };

		CALLS.with(|calls| {
			let mut calls = calls.borrow_mut();
			calls.commands.push(cmd);
			calls.global_data_seen.push(in_ref.global_data as usize);

			if cmd == PF_Cmd_GLOBAL_SETUP as PF_Cmd {
				calls.in_data_ok = !in_ref.utils.is_null()
					&& in_ref.inter.add_param.is_some()
					&& !in_ref.effect_ref.is_null()
					&& in_ref.version.major == PF_PLUG_IN_VERSION as A_short
					&& in_ref.version.minor == PF_PLUG_IN_SUBVERS as A_short
					&& in_ref.appl_id == HOST_APPL_ID
					&& in_ref.global_data.is_null();
			}
		});

		if cmd == PF_Cmd_GLOBAL_SETUP as PF_Cmd {
			out_ref.my_version = PluginVersion {
				major: 2,
				minor: 3,
				bugfix: 4,
				stage: Stage::Release,
				build: 7,
			}
			.bits();
			out_ref.out_flags = (OutFlags::DEEP_COLOR_AWARE | OutFlags::I_DO_DIALOG).bits() as _;
			out_ref.out_flags2 = (OutFlags2::SUPPORTS_SMART_RENDER | OutFlags2::FLOAT_COLOR_AWARE).bits() as _;
			out_ref.global_data = SENTINEL_GLOBAL_DATA as PF_Handle;
		} else if cmd == PF_Cmd_PARAMS_SETUP as PF_Cmd {
			// A slider whose value written at setup differs from its default:
			// a newly applied effect must start at the default.
			declare_slider(in_ref);
			out_ref.num_params = 2;
		} else if cmd == PF_Cmd_USER_CHANGED_PARAM as PF_Cmd {
			let extra = unsafe { &*(extra as *const PF_UserChangedParamExtra) };
			let param = unsafe { *params.add(1) };
			let value = unsafe { (*param).u.sd.value };
			CALLS.with(|calls| {
				calls.borrow_mut().user_changed = Some((in_ref.current_time, extra.param_index, value));
			});
			// The plugin's write must be committed after the command.
			unsafe {
				(*param).u.sd.value = 77;
				(*param).uu.change_flags = after_effects_sys::PF_ChangeFlag_CHANGED_VALUE as _;
			}
			out_ref.out_flags = after_effects_sys::PF_OutFlag_SEND_UPDATE_PARAMS_UI as _;
		} else if cmd == PF_Cmd_UPDATE_PARAMS_UI as PF_Cmd {
			CALLS.with(|calls| calls.borrow_mut().ui_time = Some(in_ref.current_time));
		} else if cmd == PF_Cmd_ABOUT as PF_Cmd {
			// Overwriting out_flags here must not clobber the capabilities recorded at GLOBAL_SETUP.
			out_ref.out_flags = OutFlags::CUSTOM_UI.bits() as _;
			out_ref.out_flags2 = OutFlags2::SUPPORTS_GPU_RENDER_F32.bits() as _;
			let msg = b"Fake Plugin\0";
			for (dst, &src) in out_ref.return_msg.iter_mut().zip(msg) {
				*dst = src as A_char;
			}
		} else if cmd == PF_Cmd_DO_DIALOG as PF_Cmd {
			let msg = b"Options\0";
			for (dst, &src) in out_ref.return_msg.iter_mut().zip(msg) {
				*dst = src as A_char;
			}
		}

		PF_Err_NONE as PF_Err
	}

	unsafe extern "C" fn checkout_plugin(
		cmd: PF_Cmd,
		in_data: *mut PF_InData,
		_out_data: *mut PF_OutData,
		_params: PF_ParamList,
		_output: *mut PF_LayerDef,
		_extra: *mut std::ffi::c_void,
	) -> PF_Err {
		let in_ref = unsafe { &*in_data };
		if cmd == PF_Cmd_PARAMS_SETUP as PF_Cmd {
			declare_slider(in_ref);
		} else if cmd == PF_Cmd_ABOUT as PF_Cmd {
			let mut def: PF_ParamDef = unsafe { std::mem::zeroed() };
			let checkout = in_ref.inter.checkout_param.expect("checkout_param is wired");
			// One second into a 30 fps comp.
			let code = unsafe { checkout(in_ref.effect_ref, 1, 30, 1, 30, &mut def) };
			let value = if def.param_type == PF_Param_SLIDER {
				unsafe { def.u.sd.value }
			} else {
				-1
			};
			let checkin = in_ref.inter.checkin_param.expect("checkin_param is wired");
			let checked_in = unsafe { checkin(in_ref.effect_ref, &mut def) } == PF_Err_NONE as PF_Err;
			CHECKOUT.with(|seen| *seen.borrow_mut() = Some((code, value, checked_in)));
		}
		PF_Err_NONE as PF_Err
	}

	unsafe extern "C" fn failed_checkout_plugin(
		cmd: PF_Cmd,
		in_data: *mut PF_InData,
		_out_data: *mut PF_OutData,
		_params: PF_ParamList,
		_output: *mut PF_LayerDef,
		_extra: *mut std::ffi::c_void,
	) -> PF_Err {
		let in_ref = unsafe { &*in_data };
		if cmd == PF_Cmd_PARAMS_SETUP as PF_Cmd {
			declare_slider(in_ref);
		} else if cmd == PF_Cmd_ABOUT as PF_Cmd {
			let mut def: PF_ParamDef = unsafe { std::mem::zeroed() };
			// Pre-fill garbage so the test can see the host overwrite the slot.
			unsafe {
				std::ptr::write_bytes(
					&mut def as *mut PF_ParamDef as *mut u8,
					0xFF,
					std::mem::size_of::<PF_ParamDef>(),
				);
			}
			let checkout = in_ref.inter.checkout_param.expect("checkout_param is wired");
			// No plugin has a parameter 99, and no command runs at time 0/30.
			let code = unsafe { checkout(in_ref.effect_ref, 99, 0, 1, 30, &mut def) };
			let zeroed = unsafe {
				std::slice::from_raw_parts((&raw const def).cast::<u8>(), std::mem::size_of::<PF_ParamDef>())
					.iter()
					.all(|&byte| byte == 0)
			};
			FAILED_CHECKOUT.with(|seen| *seen.borrow_mut() = Some((code, zeroed)));
		}
		PF_Err_NONE as PF_Err
	}

	unsafe extern "C" fn failing_global_setup_plugin(
		cmd: PF_Cmd,
		_in_data: *mut PF_InData,
		_out_data: *mut PF_OutData,
		_params: PF_ParamList,
		_output: *mut PF_LayerDef,
		_extra: *mut std::ffi::c_void,
	) -> PF_Err {
		CALLS.with(|calls| calls.borrow_mut().commands.push(cmd));

		if cmd == PF_Cmd_GLOBAL_SETUP as PF_Cmd {
			PF_Err_OUT_OF_MEMORY as PF_Err
		} else {
			PF_Err_NONE as PF_Err
		}
	}

	unsafe extern "C" fn failing_params_setup_plugin(
		cmd: PF_Cmd,
		_in_data: *mut PF_InData,
		out_data: *mut PF_OutData,
		_params: PF_ParamList,
		_output: *mut PF_LayerDef,
		_extra: *mut std::ffi::c_void,
	) -> PF_Err {
		CALLS.with(|calls| calls.borrow_mut().commands.push(cmd));

		if cmd == PF_Cmd_PARAMS_SETUP as PF_Cmd {
			PF_Err_OUT_OF_MEMORY as PF_Err
		} else if cmd == PF_Cmd_GLOBAL_SETUP as PF_Cmd {
			let out_ref = unsafe { &mut *out_data };
			out_ref.global_data = SENTINEL_GLOBAL_DATA as PF_Handle;
			PF_Err_NONE as PF_Err
		} else {
			PF_Err_NONE as PF_Err
		}
	}

	unsafe extern "C" fn failing_about_plugin(
		cmd: PF_Cmd,
		_in_data: *mut PF_InData,
		_out_data: *mut PF_OutData,
		_params: PF_ParamList,
		_output: *mut PF_LayerDef,
		_extra: *mut std::ffi::c_void,
	) -> PF_Err {
		CALLS.with(|calls| calls.borrow_mut().commands.push(cmd));

		if cmd == PF_Cmd_ABOUT as PF_Cmd {
			PF_Err_OUT_OF_MEMORY as PF_Err
		} else {
			PF_Err_NONE as PF_Err
		}
	}

	unsafe extern "C" fn unterminated_message_plugin(
		cmd: PF_Cmd,
		_in_data: *mut PF_InData,
		out_data: *mut PF_OutData,
		_params: PF_ParamList,
		_output: *mut PF_LayerDef,
		_extra: *mut std::ffi::c_void,
	) -> PF_Err {
		if cmd == PF_Cmd_DO_DIALOG as PF_Cmd {
			let out_ref = unsafe { &mut *out_data };
			for byte in out_ref.return_msg.iter_mut() {
				*byte = b'x' as A_char;
			}
		}
		PF_Err_NONE as PF_Err
	}

	#[test]
	fn from_entry_with_options_runs_setup_and_setdown() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let options = LoadOptions::default();
		let instance = unsafe { PluginInstance::from_entry_with(fake_plugin, options) }
			.expect("global setup with options should succeed");
		assert!(instance.path().is_none());
		drop(instance);

		CALLS.with(|calls| {
			assert_eq!(
				calls.borrow().commands,
				vec![
					PF_Cmd_GLOBAL_SETUP as PF_Cmd,
					PF_Cmd_PARAMS_SETUP as PF_Cmd,
					PF_Cmd_GLOBAL_SETDOWN as PF_Cmd,
				]
			);
		});
	}

	#[test]
	fn global_setup_populates_host_in_data() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let _instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("global setup should succeed");

		CALLS.with(|calls| {
			assert!(
				calls.borrow().in_data_ok,
				"in_data was not populated as expected during GLOBAL_SETUP"
			);
		});
	}

	#[test]
	fn global_setup_records_version_and_flags() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("global setup should succeed");
		let info = instance.info();

		assert_eq!(
			info.version(),
			PluginVersion {
				major: 2,
				minor: 3,
				bugfix: 4,
				stage: Stage::Release,
				build: 7,
			}
		);
		assert_eq!(info.out_flags(), OutFlags::DEEP_COLOR_AWARE | OutFlags::I_DO_DIALOG);
		assert_eq!(
			info.out_flags2(),
			OutFlags2::SUPPORTS_SMART_RENDER | OutFlags2::FLOAT_COLOR_AWARE
		);
		assert!(info.supports_smart_render());
		assert!(info.has_options_button());
		assert!(!info.supports_gpu());
		assert!(!info.has_custom_ui());
	}

	#[test]
	fn later_commands_do_not_clobber_global_setup_info() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let mut instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("global setup should succeed");
		let about = instance.about().expect("about should succeed");
		assert_eq!(about, "Fake Plugin");

		assert_eq!(
			instance.info().out_flags(),
			OutFlags::DEEP_COLOR_AWARE | OutFlags::I_DO_DIALOG
		);
		assert!(!instance.info().has_custom_ui());
		assert!(!instance.info().supports_gpu());
	}

	#[test]
	fn global_data_persists_across_commands_and_setdown() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		{
			let mut instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("global setup should succeed");
			instance.about().expect("about should succeed");
		}

		CALLS.with(|calls| {
			let calls = calls.borrow();
			assert_eq!(
				calls.commands,
				vec![
					PF_Cmd_GLOBAL_SETUP as PF_Cmd,
					PF_Cmd_PARAMS_SETUP as PF_Cmd,
					PF_Cmd_ABOUT as PF_Cmd,
					PF_Cmd_GLOBAL_SETDOWN as PF_Cmd,
				]
			);
			assert_eq!(
				calls.global_data_seen,
				vec![0, SENTINEL_GLOBAL_DATA, SENTINEL_GLOBAL_DATA, SENTINEL_GLOBAL_DATA]
			);
		});
	}

	#[test]
	fn params_setup_captures_the_declared_parameters() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("setup should succeed");
		let defs = instance.param_defs();
		assert_eq!(defs.len(), 2);
		assert_eq!(defs[0].kind(), ParamKind::Layer);
		assert_eq!(defs[1].name(), "Noise variation");
		assert_eq!(defs[1].kind(), ParamKind::Slider);
		assert_eq!(defs[1].flags(), ParamFlags::SUPERVISE);
		assert_eq!(defs[1].ui_size(), (100, 0));
		assert_eq!(defs[1].default_value(), Some(&ParamValue::Slider(25)));
		assert_eq!(instance.param_indices("  noise VARIATION "), vec![1]);
		assert!(instance.param_indices("noise").is_empty());
	}

	#[test]
	fn params_start_at_their_defaults_and_follow_values_and_tracks() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let mut instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("setup should succeed");
		assert_eq!(instance.param_at(1, TimePoint::ZERO), Some(ParamValue::Slider(25)));
		assert!(instance.param_track(1).is_none());

		instance
			.set_param(1, ParamValue::Slider(50))
			.expect("a slider takes a slider");
		assert_eq!(instance.param_at(1, TimePoint::ZERO), Some(ParamValue::Slider(50)));
		assert!(matches!(
			instance.set_param(1, ParamValue::Float(1.0)),
			Err(PluginRuntimeError::ParamTypeMismatch {
				expected: ParamKind::Slider,
				actual: ParamKind::FloatSlider,
				..
			})
		));
		assert!(matches!(
			instance.set_param(0, ParamValue::Layer(None)),
			Err(PluginRuntimeError::ParamIndexOutOfBounds { index: 0, .. })
		));
		assert!(matches!(
			instance.set_param(9, ParamValue::Slider(0)),
			Err(PluginRuntimeError::ParamIndexOutOfBounds { index: 9, .. })
		));

		let track = Track::keyed(vec![
			Keyframe::linear(TimePoint::new(0, 30).unwrap(), ParamValue::Slider(0)),
			Keyframe::linear(TimePoint::new(30, 30).unwrap(), ParamValue::Slider(100)),
		])
		.expect("two different times");
		instance
			.set_param_track(1, track)
			.expect("a slider track takes sliders");
		assert_eq!(
			instance.param_at(1, TimePoint::new(15, 30).unwrap()),
			Some(ParamValue::Slider(50))
		);
		assert_eq!(
			instance.param_at(1, TimePoint::new(60, 30).unwrap()),
			Some(ParamValue::Slider(100))
		);
		assert!(instance.param_track(1).is_some());

		// Setting a constant replaces the track.
		instance
			.set_param(1, ParamValue::Slider(7))
			.expect("a slider takes a slider");
		assert!(instance.param_track(1).is_none());
		assert_eq!(
			instance.param_at(1, TimePoint::new(15, 30).unwrap()),
			Some(ParamValue::Slider(7))
		);
	}

	#[test]
	fn a_track_whose_values_do_not_match_the_parameter_is_refused() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let mut instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("setup should succeed");
		let track = Track::keyed(vec![
			Keyframe::linear(TimePoint::new(0, 30).unwrap(), ParamValue::Slider(0)),
			Keyframe::linear(TimePoint::new(30, 30).unwrap(), ParamValue::Float(1.0)),
		])
		.expect("two different times");
		assert!(matches!(
			instance.set_param_track(1, track),
			Err(PluginRuntimeError::ParamTypeMismatch { .. })
		));
		assert_eq!(instance.param_at(1, TimePoint::ZERO), Some(ParamValue::Slider(25)));
	}

	#[test]
	fn user_changed_param_passes_time_and_commits_plugin_writes() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let mut instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("setup should succeed");
		instance
			.user_changed_param(1, Time::new(15, 1, 30).unwrap())
			.expect("user changed should succeed");

		assert_eq!(CALLS.with(|calls| calls.borrow().user_changed), Some((15, 1, 25)));
		assert_eq!(CALLS.with(|calls| calls.borrow().ui_time), Some(15));
		assert_eq!(instance.param_at(1, TimePoint::ZERO), Some(ParamValue::Slider(77)));
		drop(instance);

		CALLS.with(|calls| {
			assert_eq!(
				calls.borrow().commands,
				vec![
					PF_Cmd_GLOBAL_SETUP as PF_Cmd,
					PF_Cmd_PARAMS_SETUP as PF_Cmd,
					PF_Cmd_USER_CHANGED_PARAM as PF_Cmd,
					PF_Cmd_UPDATE_PARAMS_UI as PF_Cmd,
					PF_Cmd_GLOBAL_SETDOWN as PF_Cmd,
				]
			);
		});
	}

	#[test]
	fn user_changed_param_refuses_an_index_the_plugin_does_not_have() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let mut instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("setup should succeed");
		for index in [0, 2, 99] {
			assert!(matches!(
				instance.user_changed_param(index, Time::default()),
				Err(PluginRuntimeError::ParamIndexOutOfBounds { index: bad, .. }) if bad == index
			));
		}
	}

	#[test]
	fn a_failed_checkout_leaves_an_empty_parameter_in_the_slot() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());
		FAILED_CHECKOUT.with(|seen| *seen.borrow_mut() = None);

		let mut instance = unsafe { PluginInstance::from_entry(failed_checkout_plugin) }.expect("setup should succeed");
		instance.about().expect("about should succeed");

		let (code, zeroed) = FAILED_CHECKOUT.with(|seen| *seen.borrow()).expect("the checkout ran");
		assert_eq!(code, PF_Err_INVALID_INDEX as PF_Err);
		assert!(
			zeroed,
			"a failed checkout must read back as an empty parameter, not garbage"
		);
	}

	#[test]
	fn checkout_param_answers_the_value_at_the_time_asked_for() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());
		CHECKOUT.with(|seen| *seen.borrow_mut() = None);

		let mut instance = unsafe { PluginInstance::from_entry(checkout_plugin) }.expect("setup should succeed");
		let track = Track::keyed(vec![
			Keyframe::linear(TimePoint::new(0, 30).unwrap(), ParamValue::Slider(0)),
			Keyframe::linear(TimePoint::new(30, 30).unwrap(), ParamValue::Slider(100)),
		])
		.expect("two different times");
		instance
			.set_param_track(1, track)
			.expect("a slider track takes sliders");
		instance.about().expect("about should succeed");

		assert_eq!(
			CHECKOUT.with(|seen| *seen.borrow()),
			Some((PF_Err_NONE as PF_Err, 100, true))
		);
	}

	#[test]
	fn open_options_dialog_returns_the_plugins_message() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let mut instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("setup should succeed");
		assert_eq!(
			instance
				.open_options_dialog(Time::new(0, 1, 30).unwrap())
				.expect("dialog should succeed"),
			"Options"
		);
	}

	#[test]
	fn failed_params_setup_returns_error_and_still_sets_down() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let err =
			unsafe { PluginInstance::from_entry(failing_params_setup_plugin) }.expect_err("params setup should fail");
		assert!(matches!(
			err,
			PluginLoadError::SetupFailed {
				stage: PluginSetupStage::ParamsSetup,
				code,
			} if code == PF_Err_OUT_OF_MEMORY as PF_Err
		));

		CALLS.with(|calls| {
			assert_eq!(
				calls.borrow().commands,
				vec![
					PF_Cmd_GLOBAL_SETUP as PF_Cmd,
					PF_Cmd_PARAMS_SETUP as PF_Cmd,
					PF_Cmd_GLOBAL_SETDOWN as PF_Cmd,
				]
			);
		});
	}

	#[test]
	fn failed_global_setup_returns_error_and_skips_setdown() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let err =
			unsafe { PluginInstance::from_entry(failing_global_setup_plugin) }.expect_err("global setup should fail");
		assert!(matches!(
			err,
			PluginLoadError::SetupFailed {
				stage: PluginSetupStage::GlobalSetup,
				code,
			} if code == PF_Err_OUT_OF_MEMORY as PF_Err
		));

		CALLS.with(|calls| {
			assert_eq!(calls.borrow().commands, vec![PF_Cmd_GLOBAL_SETUP as PF_Cmd]);
		});
	}

	#[test]
	#[cfg(target_os = "macos")]
	fn sdk_noise_global_setup_reports_version_and_flags() {
		let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
			.parent()
			.unwrap()
			.parent()
			.unwrap()
			.join("fixtures/plugins/macos/SDK_Noise.plugin/Contents/MacOS/SDK_Noise");
		if !path.exists() {
			return;
		}

		let mut instance = PluginInstance::load(&path).expect("SDK_Noise should load and complete GLOBAL_SETUP");
		let info = instance.info();

		assert_eq!(
			info.version(),
			PluginVersion {
				major: 5,
				minor: 6,
				bugfix: 0,
				stage: Stage::Develop,
				build: 1,
			}
		);
		assert_eq!(
			info.out_flags(),
			OutFlags::NON_PARAM_VARY | OutFlags::PIX_INDEPENDENT | OutFlags::DEEP_COLOR_AWARE
		);
		assert_eq!(
			info.out_flags2(),
			OutFlags2::SUPPORTS_SMART_RENDER | OutFlags2::FLOAT_COLOR_AWARE | OutFlags2::SUPPORTS_THREADED_RENDERING
		);
		assert!(info.supports_smart_render());
		assert!(!info.supports_gpu());
		assert!(!info.has_options_button());
		assert!(!info.has_custom_ui());

		let defs = instance.param_defs();
		assert_eq!(defs.len(), 2);
		assert_eq!(defs[0].kind(), ParamKind::Layer);
		let noise = &defs[1];
		assert_eq!(noise.name(), "Noise variation");
		assert_eq!(noise.kind(), ParamKind::FloatSlider);
		assert_eq!(noise.default_value(), Some(&ParamValue::Float(10.0)));
		assert_eq!(noise.slider_range(), Some((0.0, 100.0)));
		assert_eq!(instance.param_at(1, TimePoint::ZERO), Some(ParamValue::Float(10.0)));
		assert_eq!(instance.param_indices("noise variation"), vec![1]);

		let about = instance.about().expect("SDK_Noise about should succeed");
		assert!(about.contains("SDK_Noise"), "unexpected about text: {about}");
	}

	#[test]
	fn a_plugin_error_code_surfaces_in_the_failure() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let mut instance = unsafe { PluginInstance::from_entry(failing_about_plugin) }.expect("setup should succeed");
		assert!(matches!(
			instance.about(),
			Err(PluginRuntimeError::Failed { code }) if code == PF_Err_OUT_OF_MEMORY as PF_Err
		));
	}

	#[test]
	fn an_unterminated_dialog_message_is_reported_as_unreadable() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let mut instance =
			unsafe { PluginInstance::from_entry(unterminated_message_plugin) }.expect("setup should succeed");
		assert!(matches!(
			instance.open_options_dialog(Time::default()),
			Err(PluginRuntimeError::UnreadableMessage)
		));
	}

	#[test]
	fn a_poisoned_instance_refuses_commands_and_skips_setdown() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let mut instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("setup should succeed");
		instance.core.poisoned = true;
		assert!(matches!(instance.about(), Err(PluginRuntimeError::Poisoned)));
		assert!(matches!(
			instance.update_params_ui(Time::default()),
			Err(PluginRuntimeError::Poisoned)
		));
		assert!(matches!(
			instance.open_options_dialog(Time::default()),
			Err(PluginRuntimeError::Poisoned)
		));
		assert!(matches!(
			instance.user_changed_param(1, Time::default()),
			Err(PluginRuntimeError::Poisoned)
		));
		drop(instance);

		CALLS.with(|calls| {
			assert_eq!(
				calls.borrow().commands,
				vec![PF_Cmd_GLOBAL_SETUP as PF_Cmd, PF_Cmd_PARAMS_SETUP as PF_Cmd,]
			);
		});
	}

	#[test]
	fn a_stashed_panic_poisons_the_instance_and_resumes_as_the_original() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let previous_hook = std::panic::take_hook();
		std::panic::set_hook(Box::new(|_| {}));
		let mut instance = unsafe { PluginInstance::from_entry(fake_plugin) }.expect("setup should succeed");
		let mut context = CommandContext {
			cmd: PF_Cmd_ABOUT as PF_Cmd,
			instance: std::ptr::from_mut(&mut instance.core),
			added_params: Vec::new(),
			stashed_panic: Mutex::new(None),
		};
		let payload = std::panic::catch_unwind(|| panic!("callback bug")).unwrap_err();
		context.stash_panic(payload);

		let resumed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
			instance.core.resolve_stashed_panic(&mut context)
		}));
		std::panic::set_hook(previous_hook);

		let payload = resumed.expect_err("the stashed panic must be resumed, not swallowed");
		assert_eq!(payload.downcast_ref::<&str>(), Some(&"callback bug"));
		assert!(instance.core.poisoned);
		assert!(context.take_stashed_panic().is_none(), "the stash must be drained");
	}
}
