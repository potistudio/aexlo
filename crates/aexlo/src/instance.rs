use std::{
	ffi::CStr,
	path::{Path, PathBuf},
	ptr::null_mut,
};

use after_effects_sys::{
	_PF_UtilCallbacks, A_AppID, A_long, A_short, PF_Cmd, PF_Cmd_ABOUT, PF_Cmd_GLOBAL_SETDOWN, PF_Cmd_GLOBAL_SETUP,
	PF_ColorCallbacks, PF_Err, PF_Err_NONE, PF_Handle, PF_InData, PF_LayerDef, PF_OutData, PF_PLUG_IN_SUBVERS,
	PF_PLUG_IN_VERSION, PF_ParamList, PF_RationalScale, PF_SpecVersion,
};

use crate::{
	error::{PluginLoadError, PluginRuntimeError, PluginSetupStage},
	info::PluginInfo,
	raw::{StaticTable, ansi},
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

	/// Static metadata and capabilities declared during `PF_Cmd_GLOBAL_SETUP`.
	info: PluginInfo,

	/// Plugin-allocated global state handle returned by `PF_Cmd_GLOBAL_SETUP`.
	global_data: PF_Handle,

	/// Whether `PF_Cmd_GLOBAL_SETUP` completed and requires `PF_Cmd_GLOBAL_SETDOWN` on drop.
	global_setup_complete: bool,

	/// Keeps the dynamic library mapped on drop instead of unloading it.
	keep_loaded: bool,
}

impl PluginInstance {
	pub(crate) fn new(
		path: Option<PathBuf>,
		library: Option<libloading::Library>,
		entry_point: PluginEntryPoint,
		keep_loaded: bool,
	) -> Self {
		Self {
			path,
			_library: library,
			entry_point,
			info: PluginInfo::default(),
			global_data: null_mut(),
			global_setup_complete: false,
			keep_loaded,
		}
	}

	fn build_in_data(&mut self) -> PF_InData {
		let one = PF_RationalScale { num: 1, den: 1 };
		// SAFETY: `PF_InData` is a C struct of integers and pointers for which all-zero bytes are valid.
		let mut in_data: PF_InData = unsafe { std::mem::zeroed() };
		in_data.utils = UTIL_CALLBACKS.as_mut_ptr();
		in_data.effect_ref = std::ptr::from_mut(self).cast();
		in_data.version = HOST_VERSION;
		in_data.serial_num = HOST_SERIAL_NUM;
		in_data.appl_id = HOST_APPL_ID;
		in_data.what_cpu = HOST_WHAT_CPU;
		in_data.downsample_x = one;
		in_data.downsample_y = one;
		in_data.pixel_aspect_ratio = one;
		in_data.global_data = self.global_data;
		in_data
	}

	fn call_command(&mut self, cmd: PF_Cmd) -> Result<PF_OutData, PF_Err> {
		let mut in_data = self.build_in_data();
		// SAFETY: `PF_OutData` is a C struct of integers and pointers for which all-zero bytes are valid.
		let mut out_data: PF_OutData = unsafe { std::mem::zeroed() };

		let result =
			unsafe { (self.entry_point)(cmd, &mut in_data, &mut out_data, null_mut(), null_mut(), null_mut()) };

		if !out_data.global_data.is_null() {
			self.global_data = out_data.global_data;
		}

		if result == PF_Err_NONE as PF_Err {
			Ok(out_data)
		} else {
			Err(result)
		}
	}

	/// Runs `PF_Cmd_GLOBAL_SETUP` and records the version, flags, and `global_data` declared by the plugin.
	pub(crate) fn global_setup(&mut self) -> Result<(), PluginLoadError> {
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
		self.global_setup_complete = true;

		Ok(())
	}

	/// Returns the path to the plugin file, if it was loaded from a file.
	pub fn path(&self) -> Option<&Path> {
		self.path.as_deref()
	}

	/// Returns the static metadata and capabilities declared during setup.
	#[must_use]
	pub fn info(&self) -> &PluginInfo {
		&self.info
	}

	/// Calls the plugin with `PF_Cmd_ABOUT`.
	///
	/// # Errors
	/// Returns a `PluginRuntimeError` if the plugin fails to respond correctly.
	pub fn about(&mut self) -> Result<String, PluginRuntimeError> {
		let out_data = self
			.call_command(PF_Cmd_ABOUT as PF_Cmd)
			.map_err(|_| PluginRuntimeError::Failed)?;

		let bytes = out_data.return_msg.map(|c| c as u8);
		let message = match CStr::from_bytes_until_nul(&bytes) {
			Ok(cstr) => cstr.to_string_lossy().into_owned(),
			Err(_) => return Err(PluginRuntimeError::Failed),
		};

		Ok(message)
	}
}

impl Drop for PluginInstance {
	fn drop(&mut self) {
		if self.global_setup_complete {
			self.global_setup_complete = false;
			let _ = self.call_command(PF_Cmd_GLOBAL_SETDOWN as PF_Cmd);
			self.global_data = null_mut();
		}
		if self.keep_loaded
			&& let Some(library) = self._library.take()
		{
			std::mem::forget(library);
		}
	}
}

#[cfg(test)]
mod tests {
	use std::cell::RefCell;

	use after_effects_sys::{A_char, PF_Err_OUT_OF_MEMORY};

	use super::*;
	use crate::{LoadOptions, OutFlags, OutFlags2, PluginVersion, Stage};

	#[derive(Default)]
	struct RecordedCalls {
		commands: Vec<PF_Cmd>,
		global_data_seen: Vec<usize>,
		in_data_ok: bool,
	}

	thread_local! {
		static CALLS: RefCell<RecordedCalls> = RefCell::new(RecordedCalls::default());
	}

	const SENTINEL_GLOBAL_DATA: usize = 0x1234_5678;

	unsafe extern "C" fn fake_plugin(
		cmd: PF_Cmd,
		in_data: *mut PF_InData,
		out_data: *mut PF_OutData,
		_params: PF_ParamList,
		_output: *mut PF_LayerDef,
		_extra: *mut std::ffi::c_void,
	) -> PF_Err {
		let in_ref = unsafe { &*in_data };
		let out_ref = unsafe { &mut *out_data };

		CALLS.with(|calls| {
			let mut calls = calls.borrow_mut();
			calls.commands.push(cmd);
			calls.global_data_seen.push(in_ref.global_data as usize);

			if cmd == PF_Cmd_GLOBAL_SETUP as PF_Cmd {
				calls.in_data_ok = !in_ref.utils.is_null()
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
		} else if cmd == PF_Cmd_ABOUT as PF_Cmd {
			// Overwriting out_flags here must not clobber the capabilities recorded at GLOBAL_SETUP.
			out_ref.out_flags = OutFlags::CUSTOM_UI.bits() as _;
			out_ref.out_flags2 = OutFlags2::SUPPORTS_GPU_RENDER_F32.bits() as _;
			let msg = b"Fake Plugin\0";
			for (dst, &src) in out_ref.return_msg.iter_mut().zip(msg) {
				*dst = src as A_char;
			}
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

	#[test]
	fn from_entry_with_options_runs_setup_and_setdown() {
		CALLS.with(|calls| *calls.borrow_mut() = RecordedCalls::default());

		let options = LoadOptions { keep_loaded: true };
		let instance = unsafe { PluginInstance::from_entry_with(fake_plugin, options) }
			.expect("global setup with options should succeed");
		assert!(instance.path().is_none());
		assert!(instance.keep_loaded);
		drop(instance);

		CALLS.with(|calls| {
			assert_eq!(
				calls.borrow().commands,
				vec![PF_Cmd_GLOBAL_SETUP as PF_Cmd, PF_Cmd_GLOBAL_SETDOWN as PF_Cmd]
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
					PF_Cmd_ABOUT as PF_Cmd,
					PF_Cmd_GLOBAL_SETDOWN as PF_Cmd,
				]
			);
			assert_eq!(
				calls.global_data_seen,
				vec![0, SENTINEL_GLOBAL_DATA, SENTINEL_GLOBAL_DATA]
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

		let about = instance.about().expect("SDK_Noise about should succeed");
		assert!(about.contains("SDK_Noise"), "unexpected about text: {about}");
	}
}
