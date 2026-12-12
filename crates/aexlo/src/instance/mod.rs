//! [`PluginInstance`]: one loaded effect and the host state it runs against.
//! Loading, rendering, layers and parameters live in the submodules.

use crate::core::error::{AexloError, Result};
use crate::core::in_data::{CallBindings, EffectState, HostInfo as InDataHost, RenderContext};
use crate::host::app::Host;
use crate::host::host_layer::HostLayer;
use crate::host::layer_param::LinkedLayer;
use crate::host::smart_render::SmartRenderData;
use crate::observe::{CommandEvent, CommandPhase, Installed, ObserveLevel, Observer};
use crate::param_value::ParamValue;
use crate::utils;

use crate::gpu::GPU_BYTES_PER_PIXEL;
use crate::pixel::{AnyLayer, Depth8, Layer, Pixel, PixelDepth, PixelDepthKind};
use crate::sys::{
	PF_ArbParamsExtra, PF_Arbitrary_COPY_FUNC, PF_Arbitrary_DISPOSE_FUNC, PF_Arbitrary_NEW_FUNC, PF_ArbitraryH,
	PF_Err_INVALID_CALLBACK, PF_Err_NONE, PF_GPU_Framework_NONE, PF_GPUDeviceSetdownExtra, PF_GPUDeviceSetdownInput,
	PF_GPUDeviceSetupExtra, PF_GPUDeviceSetupInput, PF_GPUDeviceSetupOutput, PF_OutFlag2_SUPPORTS_GPU_RENDER_F32,
	PF_OutFlags, PF_OutFlags2, PF_ParamDef, PF_ParamDefUnion, PF_ParamType, PF_ProgPtr,
};
use crate::sys::{
	PF_Cmd, PF_Param_ANGLE, PF_Param_ARBITRARY_DATA, PF_Param_CHECKBOX, PF_Param_COLOR, PF_Param_FIX_SLIDER,
	PF_Param_FLOAT_SLIDER, PF_Param_LAYER, PF_Param_PATH, PF_Param_POINT, PF_Param_POINT_3D, PF_Param_POPUP,
	PF_Param_SLIDER,
};
use crate::time::Time;
use dlopen2::raw::Library;
use std::{
	collections::HashMap,
	ffi::{CStr, CString, c_void},
	path::{Path, PathBuf},
	ptr::NonNull,
	ptr::null_mut,
	sync::Arc,
	time::Instant,
};

use crate::core::constants::{DEFAULT_HEIGHT as HEIGHT, DEFAULT_WIDTH as WIDTH};

/// The effect commands (`PF_Cmd_*`) aexlo sends to a plugin.
///
/// The discriminants are the SDK values, so `command as i32` is the wire
/// value. The entry point itself takes the raw [`PF_Cmd`] (see
/// [`PluginEntryPoint`]); this names the ones the host issues and logs them
/// readably.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub(crate) enum RawCommand {
	About = crate::sys::PF_Cmd_ABOUT,
	GlobalSetup = crate::sys::PF_Cmd_GLOBAL_SETUP,
	GlobalSetdown = crate::sys::PF_Cmd_GLOBAL_SETDOWN,
	ParamsSetup = crate::sys::PF_Cmd_PARAMS_SETUP,
	SequenceSetup = crate::sys::PF_Cmd_SEQUENCE_SETUP,
	SequenceSetdown = crate::sys::PF_Cmd_SEQUENCE_SETDOWN,
	DoDialog = crate::sys::PF_Cmd_DO_DIALOG,
	Render = crate::sys::PF_Cmd_RENDER,
	UserChangedParam = crate::sys::PF_Cmd_USER_CHANGED_PARAM,
	UpdateParamsUi = crate::sys::PF_Cmd_UPDATE_PARAMS_UI,
	Event = crate::sys::PF_Cmd_EVENT,
	ArbitraryCallback = crate::sys::PF_Cmd_ARBITRARY_CALLBACK,
	SmartPreRender = crate::sys::PF_Cmd_SMART_PRE_RENDER,
	SmartRender = crate::sys::PF_Cmd_SMART_RENDER,
	SmartRenderGpu = crate::sys::PF_Cmd_SMART_RENDER_GPU,
	GpuDeviceSetup = crate::sys::PF_Cmd_GPU_DEVICE_SETUP,
	GpuDeviceSetdown = crate::sys::PF_Cmd_GPU_DEVICE_SETDOWN,
}

impl RawCommand {
	pub(crate) fn to_sys(self) -> PF_Cmd {
		self as PF_Cmd
	}
}

/// The checkouts seen so far: how far before and after the time it was
/// called at each reached, and the earliest and latest time any reached.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CheckoutSpan {
	before: crate::TimePoint,
	after: crate::TimePoint,
	earliest: crate::TimePoint,
	latest: crate::TimePoint,
}

mod layers;
mod load;
mod params;
#[cfg(test)]
mod project_tests;
mod render;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod time_tests;

pub use load::Loader;
pub use render::RenderPath;

const DEFAULT_ENTRY_POINT_NAME: &str = "EffectMain";

/// Normalized `[r, g, b, a]` of the fresh output world AE hands a plugin.
const OPAQUE_BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// Entry point names to try if the plugin doesn't implement `PluginDataEntryFunction2`.
const FALLBACK_ENTRY_POINT_CANDIDATES: &[&str] = &[DEFAULT_ENTRY_POINT_NAME, "EntryPointFunc"];
/// Fixed symbol name of the AE SDK's self-describing plugin data entry function.
const PLUGIN_DATA_ENTRY_SYMBOL: &str = "PluginDataEntryFunction2";
const HOST_NAME: &str = "AfterEffects";
const HOST_VERSION: &str = "25.2";

// On Windows, an effect that lets a C++ exception leave its entry point would
// cross a Rust frame and abort the process. The call sits in a C handler so
// the host reports a failed command instead. Access violations and other
// structured exceptions are not caught (see seh_call.cpp).
#[cfg(windows)]
unsafe extern "C" {
	fn aexlo_call_entry(
		entry: *const c_void,
		cmd: i32,
		in_data: *mut c_void,
		out_data: *mut c_void,
		params: *mut c_void,
		output: *mut c_void,
		extra: *mut c_void,
		exception_code: *mut u32,
	) -> i32;
}

/// Calls `entry_point`. On Windows a C++ exception that escapes the plugin
/// becomes `PF_Err_INTERNAL_STRUCT_DAMAGED`.
///
/// # Safety
/// `entry_point` must be the plugin's entry point, and the pointers must be
/// the ones [`PluginInstance::call_plugin`] passes to it.
unsafe fn call_entry(
	entry_point: PluginEntryPoint,
	command: RawCommand,
	in_data: *mut crate::sys::PF_InData,
	out_data: *mut crate::sys::PF_OutData,
	params: crate::sys::PF_ParamList,
	output: *mut crate::sys::PF_LayerDef,
	extra: *mut c_void,
) -> crate::sys::PF_Err {
	#[cfg(windows)]
	{
		let mut code = 0u32;
		// SAFETY: the caller upholds `call_entry`'s contract. The C wrapper
		// invokes the same cdecl entry point and catches an exception that
		// would otherwise abort the process.
		let result = unsafe {
			aexlo_call_entry(
				entry_point as usize as *const c_void,
				command.to_sys(),
				in_data.cast(),
				out_data.cast(),
				params.cast(),
				output.cast(),
				extra,
				&mut code,
			)
		};
		if code != 0 {
			log::error!(
				"plugin command {command:?} threw a C++ exception ({code:#x}); reporting PF_Err_INTERNAL_STRUCT_DAMAGED"
			);
			return crate::sys::PF_Err_INTERNAL_STRUCT_DAMAGED;
		}
		result as crate::sys::PF_Err
	}
	#[cfg(not(windows))]
	{
		// SAFETY: the caller upholds `call_entry`'s contract.
		unsafe { entry_point(command.to_sys(), in_data, out_data, params, output, extra) }
	}
}

/// ABI of an After Effects effect entry point (`EffectMain`): the fixed
/// `(cmd, in_data, out_data, params, output, extra)` signature every effect
/// exports. Handed to [`Host::from_entry`] to drive an in-process
/// effect without `dlopen`.
pub type PluginEntryPoint = unsafe extern "C" fn(
	cmd: PF_Cmd,
	in_data: *mut crate::sys::PF_InData,
	out_data: *mut crate::sys::PF_OutData,
	params: crate::sys::PF_ParamList,
	output: *mut crate::sys::PF_LayerDef,
	extra: *mut ::std::os::raw::c_void,
) -> crate::sys::PF_Err;

/// Independent instance of an After Effects Plug-in.
/// It is created by loading a plug-in with [`Host::load`] or by driving an in-process entry point with [`Host::from_entry`].
/// Manages its library, entry point, parameters, and execution state.
/// All operations related to the plug-in should be invoked from this.
pub struct PluginInstance {
	/// Stable identity for the synthetic input footage item.
	source_item_token: Box<u8>,
	/// Identifies AEGP registrations whose callbacks must not outlive this DLL.
	aegp_owner: u64,
	raw_library: Option<Library>,
	/// Set by [`crate::Loader::keep_loaded`]: dropping the instance leaves
	/// `raw_library` loaded until the process ends.
	keep_loaded: bool,
	entry_point: Option<PluginEntryPoint>,
	entry_point_name: Option<String>,
	installed_metadata: Option<crate::suites::effect::EffectMetadata>,
	binary_file_path: PathBuf,

	/// The dynamic library actually `dlopen`ed (resolved from
	/// `binary_file_path`, e.g. the binary inside a `.plugin` bundle), or `None`
	/// for in-process entry points. Reported to the plugin through
	/// `get_platform_data` (`PF_PlatData_EXE_FILE_PATH_W`, ...) - per instance,
	/// so loading a second plugin doesn't clobber the first one's path.
	resolved_binary_path: Option<PathBuf>,

	/// Persistent output world handed back by `checkout_output` during smart render.
	world: crate::sys::PF_LayerDef,

	/// Persistent input world handed back by `checkout_layer_pixels` during smart
	/// render. Kept in sync with `input_layer` so the pointer stays valid across calls.
	input_world: crate::sys::PF_LayerDef,

	utility_callbacks: Box<crate::sys::_PF_UtilCallbacks>,

	/// Host-wide constants composed into every `PF_InData`.
	host_info: InDataHost,
	/// Plugin-owned handles carried across commands.
	effect_state: EffectState,
	/// Frame the next command operates on.
	pub(crate) render_context: RenderContext,
	out_data: crate::sys::PF_OutData,
	/// `out_flags` as declared at `PF_Cmd_GLOBAL_SETUP`.
	global_out_flags: PF_OutFlags,
	/// `out_flags2` as declared at `PF_Cmd_GLOBAL_SETUP`.
	global_out_flags2: PF_OutFlags2,
	/// `my_version` as reported at `PF_Cmd_GLOBAL_SETUP`.
	global_version: crate::sys::A_u_long,

	/// Instance-specific parameters from the host (non-global storage).
	params: Vec<crate::sys::PF_ParamDef>,

	/// Labels captured per parameter at `PF_Cmd_PARAMS_SETUP`, parallel to
	/// `params`: a popup's choices, or a button's one label (empty for other
	/// params). Captured at add time because `namesptr` points into a
	/// plugin-owned string that only lives for the add-param callback; reading
	/// it later is a dangling read.
	param_labels: Vec<Vec<String>>,

	/// Track if instance params need synchronization.
	params_dirty: bool,

	/// Raw pointers into `params`, passed to the plugin entry point on each call.
	/// Rebuilt lazily in `call_plugin` whenever `params_dirty` is set, since pushing
	/// to `params` may reallocate its backing buffer and invalidate old pointers.
	params_ptr_cache: Vec<*mut PF_ParamDef>,

	/// The effect's own layer. Its depth is the project depth: the output
	/// follows it (see [`Self::set_input_layer`]).
	pub(crate) input_layer: HostLayer,
	pub(crate) output_layer: HostLayer,

	smart_render_data: SmartRenderData,

	/// Metal device/queue plus the `MTLBuffer`s backing this instance's GPU worlds,
	/// created lazily when driving a plugin that declared GPU render support.
	gpu_context: Option<crate::gpu::GpuContext>,

	/// Reusable staging buffers for the GPU upload/readback paths, so a preview
	/// loop doesn't reallocate ~66 MB per 1080p frame.
	gpu_upload_staging: Vec<f32>,
	gpu_readback_staging: Vec<f32>,

	/// Whether the GPU input buffer currently holds `input_layer`'s pixels.
	/// Cleared by [`Self::set_input`] (and on context creation) so the next
	/// [`Self::render_gpu`] re-packs and re-uploads; left set otherwise, since a
	/// parameter-only change doesn't touch the input pixels.
	gpu_input_uploaded: bool,

	/// Whether [`Self::render_gpu`] copies the device output buffer back into
	/// `output_layer` after every frame. Benchmarks turn this off during timed
	/// loops so PCIe readback and float-to-8-bit unpacking do not swamp kernel
	/// time, then call [`Self::sync_gpu_output`] once if they need the frame.
	gpu_readback: bool,

	/// Whether the GPU output buffer holds a finished frame that has not yet
	/// been copied into `output_layer` (because [`Self::gpu_readback`] was
	/// false).
	gpu_output_pending: bool,

	/// Opaque, plugin-owned GPU state returned by `PF_Cmd_GPU_DEVICE_SETUP`
	/// (compiled pipelines, etc.), handed back to the plugin during GPU render and
	/// released by `PF_Cmd_GPU_DEVICE_SETDOWN`.
	gpu_data: *mut ::std::os::raw::c_void,

	/// Whether `PF_Cmd_GPU_DEVICE_SETUP` has succeeded and is still awaiting its
	/// `PF_Cmd_GPU_DEVICE_SETDOWN`. Tracked separately from [`Self::gpu_data`]
	/// because plugins may keep their GPU state elsewhere and return null.
	gpu_device_ready: bool,

	/// Label the plugin gave its Options button via `PF_SetOptionsButtonName`.
	options_button_name: Option<String>,

	/// One effect-window context per custom control. After Effects creates it
	/// for `PF_Event_NEW_CONTEXT` and hands the same handle to every later
	/// event, so the plugin's `plugin_state` survives from activation to click.
	ui_contexts: HashMap<usize, LiveUiContext>,
	/// Parameters that have already received `NEW_CONTEXT` and `ACTIVATE`.
	custom_ui_ready: std::collections::HashSet<usize>,
	/// Latest raster of each custom-UI control, keyed by parameter index.
	custom_controls: HashMap<usize, CustomControlImage>,

	/// Pixel formats (FourCCs) registered through the "PF Pixel Format Suite".
	supported_pixel_formats: Vec<crate::PixelFormat>,

	/// Masks on the effect's layer over time, served through the Path
	/// Query/Data suites, the Layer Mask Suite and mask streams.
	masks: Vec<crate::Track<crate::MaskPath>>,
	/// `masks` at the current time.
	mask_paths: Vec<crate::MaskPath>,
	/// Paths checked out at a time of their own (`PF_CheckoutPath`), until
	/// checked in or the instance goes. Boxed: the plugin holds their
	/// addresses while the list grows.
	#[allow(clippy::vec_box)]
	checked_out_paths: std::sync::Mutex<Vec<Box<crate::MaskPath>>>,

	/// The text when the effect's layer is a text layer, served through the
	/// Text Layer Suite.
	text_layer: Option<crate::TextLayer>,

	/// Keyframed parameters, by index. `params` holds their values at the
	/// current time.
	param_tracks: std::collections::BTreeMap<usize, crate::Track<crate::ParamValue>>,

	/// The project around the effect, when the embedder described one.
	project: Option<crate::project::ProjectState>,

	/// Layers linked to the plugin's own `PF_Param_LAYER` parameters, by index.
	linked_layers: HashMap<usize, LinkedLayer>,

	/// Smart-render checkout ids mapped to the layer parameter they checked
	/// out, recorded by `checkout_layer` during pre-render.
	layer_checkouts: HashMap<crate::sys::A_long, usize>,

	/// Whether iterate callbacks may run on worker threads (see
	/// [`Self::set_parallel_iterate`]).
	parallel_iterate: bool,

	/// Indices of the arbitrary-data parameters whose value handle the plugin
	/// created for us at setup (see [`Self::setup_arbitrary_params`]); handed
	/// back through `PF_Arbitrary_DISPOSE_FUNC` on drop.
	owned_arb_values: Vec<usize>,

	/// Whether [`Self::setup_arbitrary_params`] has run since the last
	/// `PF_Cmd_PARAMS_SETUP`; arbitrary streams read `NO_DATA` until it has.
	arb_streams_live: bool,

	/// A hash of each arbitrary-data value as the plugin flattens it, taken
	/// when the host takes a value in: after setup, and after the commands in
	/// which a plugin changes its values. States cover these.
	arb_digests: HashMap<usize, u64>,

	/// The times the plugin has checked parameters and layers out at, for
	/// widening a state's range (`PF_OutFlag2_AUTOMATIC_WIDE_TIME_INPUT`).
	checkout_span: std::sync::Mutex<Option<CheckoutSpan>>,

	/// Who is told about commands and calls (see [`Self::set_observer`]).
	observer: Option<Installed>,

	/// Strict-mode instrumentation (see [`Self::set_strict`]).
	strict: crate::Strict,
	/// Strict-mode bookkeeping, shared with host callbacks during commands.
	tracker: crate::strict::SharedTracker,
	/// The guarded copy of the output a CPU render writes into (strict mode).
	output_guard: Option<crate::strict::Guarded>,
	/// Whether the plugin has been set down (see [`Self::finish`]).
	torn_down: bool,
	/// Only completed setup stages may receive their matching setdown.
	global_setup_complete: bool,
	sequence_setup_complete: bool,
}

struct ControlPointer {
	x: i32,
	y: i32,
	last: bool,
}

fn wants_redraw(flags: i32) -> bool {
	let again = (crate::sys::PF_EO_ALWAYS_UPDATE | crate::sys::PF_EO_UPDATE_NOW) as crate::sys::PF_EventOutFlags;
	flags & again != 0
}

struct LiveUiContext {
	/// Keeps the context allocation alive; the handle points into it.
	#[allow(dead_code)]
	context: Box<crate::sys::PF_Context>,
	handle: Box<*mut crate::sys::PF_Context>,
	/// What the plugin left in `continue_refcon` at the last click or drag.
	/// After Effects hands it back with each `PF_Event_DRAG` that follows.
	continue_refcon: [crate::sys::A_intptr_t; 4],
}

impl LiveUiContext {
	fn new() -> Self {
		let mut context = Box::new(crate::sys::PF_Context {
			magic: crate::sys::PF_CONTEXT_MAGIC,
			w_type: crate::sys::PF_Window_EFFECT as crate::sys::PF_WindowType,
			reserved_flt: std::ptr::null_mut(),
			plugin_state: [0; 4],
			reserved_drawref: std::ptr::null_mut(),
			reserved_paneP: std::ptr::null_mut(),
			reserved_job_manageP: std::ptr::null_mut(),
		});
		let ptr = context.as_mut() as *mut crate::sys::PF_Context;
		Self {
			context,
			handle: Box::new(ptr),
			continue_refcon: [0; 4],
		}
	}

	fn handle(&mut self) -> crate::sys::PF_ContextH {
		self.handle.as_mut()
	}

	fn set_draw_ref(&mut self, draw: crate::sys::DRAWBOT_DrawRef) {
		self.context.reserved_drawref = draw;
	}

	fn clear_draw_ref(&mut self) {
		self.context.reserved_drawref = std::ptr::null_mut();
	}
}

/// A snapshot of an instance's host-side state, from
/// [`PluginInstance::state`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct InstanceState {
	/// The `global_data` handle the plugin returned, if any.
	pub global_data: Option<usize>,
	/// The `sequence_data` handle the plugin returned, if any.
	pub sequence_data: Option<usize>,
	/// `PF_InData::current_time` of the next command.
	pub current_time: i32,
	/// `PF_InData::time_step` of the next command.
	pub time_step: i32,
	/// `PF_InData::time_scale` of the next command.
	pub time_scale: u32,
	/// `PF_OutData::out_flags` as the last command left them.
	pub last_out_flags: crate::OutFlags,
	/// `PF_OutData::out_flags2` as the last command left them.
	pub last_out_flags2: crate::OutFlags2,
	/// `PF_OutData::width` and `height` as the last command left them.
	pub last_out_size: (i32, i32),
	/// `PF_OutData::origin` as the last command left it.
	pub last_origin: (i32, i32),
	/// `PF_OutData::return_msg` as the last command left it.
	pub last_message: String,
	/// Whether `PF_Cmd_GPU_DEVICE_SETUP` succeeded and awaits its setdown.
	pub gpu_device_ready: bool,
	/// Whether the plugin has been set down.
	pub torn_down: bool,
}

/// What a custom-control click or drag asked the host to do next.
pub struct CustomControlEvent {
	/// The plugin set `PF_EO_ALWAYS_UPDATE` or `PF_EO_UPDATE_NOW`.
	pub redraw: bool,
	/// The plugin set `send_drag`. The host keeps sending `PF_Event_DRAG`
	/// until mouse-up, and that last sample has `last_time` set. A click that
	/// never moves still needs this mouse-up; that is what commits the click.
	pub send_drag: bool,
}

/// Straight RGBA image of one custom-UI control after `PF_Event_DRAW`.
#[derive(Clone)]
pub struct CustomControlImage {
	/// Width in pixels.
	pub width: u32,
	/// Height in pixels.
	pub height: u32,
	/// Straight (non-premultiplied) RGBA, 4 bytes per pixel, row-major.
	pub rgba: Vec<u8>,
}

impl PluginInstance {
	/// Call the plugin with `PF_Cmd_ABOUT` and return the text it reports,
	/// typically its name, version and copyright.
	///
	/// # Errors
	/// [`AexloError::PluginExecutionFailed`] if the plugin rejects the command.
	pub fn about(&mut self) -> Result<String> {
		self.call_plugin(RawCommand::About, null_mut())?;

		Ok(self.message())
	}

	/// `out_flags` as the plugin declared them at `PF_Cmd_GLOBAL_SETUP`.
	pub fn out_flags(&self) -> crate::OutFlags {
		crate::OutFlags::from_bits(self.global_out_flags as u32)
	}

	/// `out_flags2` as the plugin declared them at `PF_Cmd_GLOBAL_SETUP`.
	pub fn out_flags2(&self) -> crate::OutFlags2 {
		crate::OutFlags2::from_bits(self.global_out_flags2 as u32)
	}

	/// The version the plugin reported in `my_version` at
	/// `PF_Cmd_GLOBAL_SETUP`. After Effects warns when it differs from the
	/// PiPL's `eVER` ([`Pipl::effect_version`](crate::Pipl::effect_version)).
	pub fn version(&self) -> crate::EffectVersion {
		crate::EffectVersion::from_bits(self.global_version)
	}

	/// Turn strict-mode instrumentation on or off for this instance (see
	/// [`Strict`](crate::Strict)). With everything off, the host behaves and
	/// costs exactly as without strict mode.
	pub fn set_strict(&mut self, strict: crate::Strict) {
		self.strict = strict;
		if let Ok(mut tracker) = self.tracker.lock() {
			tracker.strict = strict;
			tracker.settle();
		}
	}

	/// The strict-mode features in effect.
	pub fn strict(&self) -> crate::Strict {
		self.strict
	}

	/// What strict mode found since the last call (violations are reported
	/// once). Unwritten output pixels are not violations the host can judge;
	/// count them with [`unwritten_pixels`](crate::unwritten_pixels) on
	/// [`Self::output`] after a render.
	pub fn strict_report(&mut self) -> crate::StrictReport {
		self.tracker
			.lock()
			.map(|mut t| std::mem::take(&mut t.report))
			.unwrap_or_default()
	}

	/// Tear the plugin down (`SEQUENCE_SETDOWN`, `GLOBAL_SETDOWN`, as on drop)
	/// and return what strict mode found, including handles and worlds the
	/// plugin never released ([`Strict::track_allocations`](crate::Strict)).
	pub fn finish(mut self) -> crate::StrictReport {
		self.teardown();
		self.strict_report()
	}

	/// Route host callbacks on this thread to this instance's tracker while
	/// the guard lives, when strict mode or an observer wants them.
	fn tracking(&self) -> Option<crate::strict::TrackGuard> {
		let wanted = self.strict.any() || self.observer.is_some();
		wanted.then(|| crate::strict::enter(Some(self.tracker.clone())))
	}

	/// Tell `observer` about every command sent to the plugin from now on and,
	/// at [`ObserveLevel::Calls`], every suite function it calls back on the
	/// dispatching thread. `None` removes it.
	pub fn set_observer(&mut self, observer: Option<Arc<dyn Observer>>, level: ObserveLevel) {
		if let Ok(mut tracker) = self.tracker.lock() {
			tracker.observer = observer.clone();
			tracker.settle();
		}
		self.observer = observer.map(|observer| Installed { observer, level });
	}

	/// The handles and worlds the plugin got from the host and still holds,
	/// by address.
	///
	/// Allocations are kept while an observer is installed or
	/// [`Strict::track_allocations`](crate::Strict) is on, from the command
	/// that turned it on; install the observer with [`Loader::observer`] to
	/// include what setup allocates. Only the thread dispatching a command is
	/// tracked: memory got from iterate worker threads is missed (see
	/// [`Self::set_parallel_iterate`]). Memory freed there is left out, since
	/// the host knows it is gone.
	pub fn allocations(&self) -> Vec<crate::LiveAllocation> {
		let mut live = self.tracker.lock().map(|t| t.live()).unwrap_or_default();
		live.retain(|l| crate::strict::is_host_memory(&self.tracker, l.kind, l.address));
		live
	}

	/// Copy up to `len` bytes, from `offset` on, of a live allocation listed
	/// by [`Self::allocations`]: a handle's data (at its current size, after
	/// any resize), or a world's pixel rows. `None` when nothing live starts
	/// at `address` or `offset` is past its end.
	///
	/// Reads what the plugin left there between commands. Memory the plugin
	/// has freed, on any thread, is not read.
	pub fn read_allocation(&self, address: usize, offset: usize, len: usize) -> Option<Vec<u8>> {
		let (kind, _) = self.tracker.lock().ok()?.find_live(address)?;
		// The host's own record of what is live, not the tracker's: the
		// tracker misses frees on iterate worker threads. It also holds off a
		// dispose while the bytes are copied.
		crate::strict::with_host_memory(&self.tracker, kind, address, |bytes| {
			let (data, size) = match kind {
				// SAFETY: the host handed out this handle and has not had it
				// back, and its disposal waits for this closure.
				crate::AllocationKind::Handle => unsafe { crate::suites::handle::handle_contents(address)? },
				crate::AllocationKind::World => (address as *const u8, bytes),
			};
			if offset > size {
				return None;
			}
			let len = len.min(size - offset);
			// SAFETY: `data..data + size` is the live allocation's own memory.
			Some(unsafe { std::slice::from_raw_parts(data.add(offset), len) }.to_vec())
		})
	}

	/// The `sequence_data` handle the plugin returned, or null before
	/// `PF_Cmd_SEQUENCE_SETUP`.
	pub(crate) fn sequence_handle(&self) -> crate::sys::PF_Handle {
		self.effect_state.handles().1
	}

	/// The host-side state carried between commands, and what the plugin
	/// returned in `PF_OutData` from the last one.
	pub fn state(&self) -> InstanceState {
		let handle = |h: crate::sys::PF_Handle| (!h.is_null()).then_some(h as usize);
		let (global_data, sequence_data) = self.effect_state.handles();
		let (current_time, time_step, time_scale) = self.render_context.time();
		InstanceState {
			global_data: handle(global_data),
			sequence_data: handle(sequence_data),
			current_time,
			time_step,
			time_scale,
			last_out_flags: crate::OutFlags::from_bits(self.out_data.out_flags as u32),
			last_out_flags2: crate::OutFlags2::from_bits(self.out_data.out_flags2 as u32),
			last_out_size: (self.out_data.width, self.out_data.height),
			last_origin: (self.out_data.origin.h, self.out_data.origin.v),
			last_message: self.message(),
			gpu_device_ready: self.gpu_device_ready,
			torn_down: self.torn_down,
		}
	}

	/// Get a pointer to the instance's persistent output world (`PF_LayerDef`/`PF_EffectWorld`).
	///
	/// Used by smart-render callbacks to hand back a stable pointer instead of one
	/// pointing at a temporary value that would dangle after the callback returns.
	pub(crate) fn output_world_ptr(&mut self) -> *mut crate::sys::PF_EffectWorld {
		&mut self.world as *mut crate::sys::PF_LayerDef as *mut crate::sys::PF_EffectWorld
	}

	/// Get a pointer to the instance's persistent input world (`PF_LayerDef`/`PF_EffectWorld`).
	///
	/// Used by smart-render `checkout_layer_pixels` to hand back a stable pointer to
	/// the input layer, kept in sync with `input_layer` by [`Self::set_input`].
	pub(crate) fn input_world_ptr(&mut self) -> *mut crate::sys::PF_EffectWorld {
		&mut self.input_world as *mut crate::sys::PF_LayerDef as *mut crate::sys::PF_EffectWorld
	}

	/// Borrow the instance's GPU context (Metal or CUDA), if GPU rendering is active.
	///
	/// Used by [`PF_GPUDeviceSuite1`](crate::suites) callbacks (recovered via
	/// `effect_ref`) to answer `GetDeviceInfo`/`GetGPUWorldData`.
	pub(crate) fn gpu_context(&self) -> Option<&crate::gpu::GpuContext> {
		self.gpu_context.as_ref()
	}

	/// Mutably borrow the instance's GPU context, if GPU rendering is active.
	///
	/// Used by [`PF_GPUDeviceSuite1`](crate::suites) callbacks that allocate or
	/// release device memory (`AllocateDeviceMemory`/`FreeDeviceMemory`).
	pub(crate) fn gpu_context_mut(&mut self) -> Option<&mut crate::gpu::GpuContext> {
		self.gpu_context.as_mut()
	}

	/// The dynamic library this instance `dlopen`ed, if any. Used by the
	/// `get_platform_data` callback to answer plugin path queries.
	pub(crate) fn resolved_binary_path(&self) -> Option<&Path> {
		self.resolved_binary_path.as_deref()
	}

	/// The `PF_ProgPtr` (`in_data.effect_ref`) the plugin sees, as an
	/// integer: the `effect` that [`AppHost`](crate::AppHost) methods such as
	/// `abort_requested` receive for this instance. It is the instance's
	/// address, so it holds only while the instance stays where it is, such as
	/// in a `Box`.
	pub fn effect_ref(&self) -> usize {
		self as *const Self as usize
	}

	/// Get a PluginInstance pointer from an effect reference pointer.
	///
	/// The returned pointer does not imply unique mutable access.
	/// Callers must uphold aliasing rules before dereferencing.
	pub(crate) fn get_instance_ptr(effect_ref: PF_ProgPtr) -> Option<NonNull<PluginInstance>> {
		if effect_ref.is_null() {
			return None;
		}

		NonNull::new(effect_ref as *mut PluginInstance)
	}

	pub(crate) fn installed_effect_key(&self) -> Option<i32> {
		crate::suites::effect::key_for_owner(self.aegp_owner)
	}

	// ---- Getter ------------------------------------------
	/// Get input layer dimensions in pixels (width, height).
	pub fn input_size(&self) -> (u32, u32) {
		(self.input_layer.width(), self.input_layer.height())
	}

	/// Get output dimensions in pixel (width, height).
	pub fn output_size(&self) -> (u32, u32) {
		(self.output_layer.width(), self.output_layer.height())
	}

	/// The label the plugin set for its Options button
	/// (`PF_EffectUISuite1::PF_SetOptionsButtonName`), if any.
	pub fn options_button_name(&self) -> Option<&str> {
		self.options_button_name.as_deref()
	}

	pub(crate) fn set_options_button_name(&mut self, name: String) {
		self.options_button_name = Some(name);
	}

	/// Pixel formats (`PF_PixelFormat` / `PrPixelFormat` FourCCs) the plugin
	/// registered via the "PF Pixel Format Suite", in registration order. 8-bit
	/// ARGB is implied and only listed if registered explicitly.
	pub fn supported_pixel_formats(&self) -> &[crate::PixelFormat] {
		&self.supported_pixel_formats
	}

	pub(crate) fn add_supported_pixel_format(&mut self, format: u32) {
		let format = crate::PixelFormat::from_fourcc(format);
		if !self.supported_pixel_formats.contains(&format) {
			self.supported_pixel_formats.push(format);
		}
	}

	pub(crate) fn clear_supported_pixel_formats(&mut self) {
		self.supported_pixel_formats.clear();
	}

	/// Whether the plugin's iterate callbacks (`PF_Iterate*Suite`, the legacy
	/// `utils->iterate*` and `iterate_generic`) may run on worker threads.
	///
	/// On by default, as in After Effects. Turn it off for plugins whose pixel
	/// callbacks rely on running on the thread that called iterate -- notably
	/// plugins built on the Rust `after-effects` crate that acquire suites
	/// inside the callback (its suite pointer lives in a thread-local set on
	/// entry to `EffectMain`, so such a call panics on a worker thread and
	/// aborts the process). Every callback then runs in order on the calling
	/// thread.
	pub fn set_parallel_iterate(&mut self, parallel: bool) {
		self.parallel_iterate = parallel;
	}

	/// See [`Self::set_parallel_iterate`].
	pub fn parallel_iterate(&self) -> bool {
		self.parallel_iterate
	}

	/// `out_data.return_msg`, the text the plugin reported (its ABOUT text, a
	/// dialog's message, an error), as [`decode_message`] reads it.
	fn message(&self) -> String {
		let bytes = &self.out_data.return_msg;
		// SAFETY: `c_char` and `u8` share size and alignment; only the sign interpretation differs, which is irrelevant when reading raw bytes.
		let bytes: &[u8] = unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const u8, bytes.len()) };
		decode_message(bytes)
	}
}

/// A message a plugin wrote into `return_msg`, up to its first null byte, with
/// `\n` line breaks.
///
/// After Effects breaks lines with `\r` (the classic Mac line end) or `\r\n`;
/// a lone `\r` sent to a terminal returns to the start of the line and the next
/// line overwrites this one. Text that is not UTF-8 is in an 8-bit code page,
/// where 0xA9 is the copyright sign plugins put in their ABOUT text; it is read
/// as Latin-1, which agrees with Windows-1252 and Mac Roman on that sign.
fn decode_message(bytes: &[u8]) -> String {
	let bytes = &bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len())];
	let text = match std::str::from_utf8(bytes) {
		Ok(text) => text.to_owned(),
		Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
	};
	text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod message_tests {
	use super::decode_message;

	#[test]
	fn carriage_returns_break_lines() {
		assert_eq!(
			decode_message(b"Name - 1.0\r\rWhat it does.\rCopyright\0junk"),
			"Name - 1.0\n\nWhat it does.\nCopyright"
		);
		assert_eq!(decode_message(b"Name, v1.1\r\nMore"), "Name, v1.1\nMore");
	}

	#[test]
	fn an_8_bit_copyright_sign_is_read_as_one() {
		assert_eq!(decode_message(b"\xa9 2025 Someone\0"), "\u{a9} 2025 Someone");
		assert_eq!(decode_message("\u{a9} UTF-8\0".as_bytes()), "\u{a9} UTF-8");
	}
}
