//! Loading a plugin: library and entry point resolution, setup commands,
//! dispatching commands, and teardown.

use super::*;

/// Signature of `PluginDataEntryFunction2`: the AE SDK's cross-platform replacement
/// for a binary PiPL resource. Plugins export this under a fixed symbol name and,
/// when called, report their real entry point name (and other PiPL metadata) back
/// through the `PF_PluginDataCB2` callback instead of the host parsing a resource.
type PluginDataEntryFn = unsafe extern "C" fn(
	crate::sys::PF_PluginDataPtr,
	crate::sys::PF_PluginDataCB2,
	*const crate::sys::SPBasicSuite,
	*const std::os::raw::c_char,
	*const std::os::raw::c_char,
) -> crate::sys::PF_Err;

#[derive(Default)]
struct PluginDataInfo {
	entry_point_name: Option<String>,
	metadata: crate::suites::effect::EffectMetadata,
}

unsafe extern "C" fn receive_plugin_data(
	in_ptr: crate::sys::PF_PluginDataPtr,
	in_name: *const crate::sys::A_u_char,
	in_match_name: *const crate::sys::A_u_char,
	in_category: *const crate::sys::A_u_char,
	in_entry_point_name: *const crate::sys::A_u_char,
	_in_kind: crate::sys::A_long,
	_in_api_version_major: crate::sys::A_long,
	_in_api_version_minor: crate::sys::A_long,
	_in_reserved_info: crate::sys::A_long,
	_in_support_url: *const crate::sys::A_u_char,
) -> crate::sys::A_Err {
	crate::core::ffi::guard("receive_plugin_data", || {
		if in_ptr.is_null() || in_entry_point_name.is_null() {
			return PF_Err_INVALID_CALLBACK;
		}

		// SAFETY: Both pointers are non-null (checked above): `in_ptr` is the `PluginDataInfo` aexlo passed to `PluginDataEntryFunction2`, and the name is the plugin's NUL-terminated string.
		let info = unsafe { &mut *(in_ptr as *mut PluginDataInfo) };
		// SAFETY: As above, for the entry point name.
		let name = unsafe { CStr::from_ptr(in_entry_point_name as *const std::os::raw::c_char) };
		info.entry_point_name = Some(name.to_string_lossy().into_owned());
		let bytes = |ptr: *const crate::sys::A_u_char| {
			if ptr.is_null() {
				None
			} else {
				// SAFETY: `ptr` is non-null (checked above) and is one of the plugin's
				// NUL-terminated strings, valid for this call.
				Some(unsafe { CStr::from_ptr(ptr.cast()) }.to_bytes().to_vec())
			}
		};
		info.metadata = crate::suites::effect::EffectMetadata {
			name: bytes(in_name),
			match_name: bytes(in_match_name),
			category: bytes(in_category),
		};

		PF_Err_NONE
	})
}

/// Plugin constructors. Taking a [`Host`] guarantees the process-wide
/// [`AppHost`](crate::AppHost) is fixed before any plugin code runs.
///
/// The plugin's code runs inside this process with no sandbox: see
/// [the crate docs](crate#trust-and-process-model).
impl Host {
	/// Load the plugin at `path` with default options and run it through
	/// `PF_Cmd_GLOBAL_SETUP`, `PF_Cmd_PARAMS_SETUP` and `PF_Cmd_SEQUENCE_SETUP`.
	///
	/// Shorthand for `host.loader(path).load()`; use [`Self::loader`] to set
	/// strict mode or the frame size before setup runs.
	///
	/// # Errors
	/// As [`Loader::load`].
	pub fn load(self, path: impl AsRef<Path>) -> Result<PluginInstance> {
		self.loader(path).load()
	}

	/// Start loading the plugin at `path`; finish with [`Loader::load`].
	///
	/// `path` is the plugin artifact exactly as it exists on disk: a bare
	/// `.aex`/`.dll` file on Windows, or a `.plugin` bundle directory on macOS.
	/// Callers never need to branch on platform -- if `path` is a directory it's
	/// treated as a bundle and the actual binary under `Contents/MacOS/` is
	/// resolved automatically; if it's a file, it's loaded as-is.
	pub fn loader(self, path: impl AsRef<Path>) -> Loader {
		Loader::new(Source::Path(path.as_ref().to_path_buf()))
	}

	/// Drive an entry point that already lives in this process with default
	/// options. Shorthand for `host.entry_loader(entry).load()`.
	///
	/// # Errors
	/// As [`Loader::load`].
	///
	/// # Safety
	/// As [`Self::entry_loader`].
	pub unsafe fn from_entry(self, entry: PluginEntryPoint) -> Result<PluginInstance> {
		// SAFETY: The caller upholds `entry_loader`'s contract.
		unsafe { self.entry_loader(entry) }.load()
	}

	/// [`Self::from_entry`] for an entry point given by address. Shorthand for
	/// `host.entry_loader_raw(entry_addr).load()`.
	///
	/// # Errors
	/// As [`Loader::load`].
	///
	/// # Safety
	/// As [`Self::entry_loader_raw`].
	pub unsafe fn from_entry_raw(self, entry_addr: usize) -> Result<PluginInstance> {
		// SAFETY: The caller upholds `entry_loader_raw`'s contract.
		unsafe { self.entry_loader_raw(entry_addr) }.load()
	}

	/// Start driving an entry point that already lives in this process,
	/// skipping the whole `dlopen` → cdylib → bundle path.
	///
	/// The intended caller is a plugin's own `#[test]`/example: the
	/// `after-effects` `define_effect!` macro exports `EffectMain` as a plain
	/// `#[no_mangle] extern "C"` function, so it can be handed here directly for
	/// a fast, in-process preview that also happens to be debuggable (breakpoints
	/// and real backtraces, unlike a `dlopen`ed cdylib).
	///
	/// Use this when the plugin crate is built against the *same*
	/// `after-effects-sys` version as aexlo ([`crate::sys`]), so
	/// `EffectMain as PluginEntryPoint` coerces. Otherwise reach for
	/// [`Self::entry_loader_raw`].
	///
	/// # Safety
	/// `entry` must be a valid AE effect entry point that is ABI-compatible with
	/// [`PluginEntryPoint`] and stays callable for the lifetime of the instance.
	pub unsafe fn entry_loader(self, entry: PluginEntryPoint) -> Loader {
		Loader::new(Source::Entry(entry))
	}

	/// Like [`Self::entry_loader`], but takes the entry point's raw address and
	/// transmutes it to the expected ABI.
	///
	/// This exists for the common case where the plugin crate pulls a *different*
	/// `after-effects-sys` version than aexlo: the two `PluginEntryPoint` types
	/// are then nominally distinct and won't coerce, even though the C ABI is
	/// identical. Passing the address (`EffectMain as usize`) sidesteps the type
	/// mismatch, making ABI compatibility the caller's explicit promise.
	///
	/// # Safety
	/// `entry_addr` must be the address of a function that is ABI-compatible with
	/// [`PluginEntryPoint`] and stays callable for the lifetime of the instance.
	pub unsafe fn entry_loader_raw(self, entry_addr: usize) -> Loader {
		// SAFETY: the caller promises `entry_addr` is such a function.
		let entry: PluginEntryPoint = unsafe { std::mem::transmute(entry_addr) };
		Loader::new(Source::Entry(entry))
	}
}

/// Where a [`Loader`] gets the plugin's entry point from.
enum Source {
	/// A plugin binary or bundle on disk, `dlopen`ed by [`Loader::load`].
	Path(PathBuf),
	/// An entry point already resident in this process.
	Entry(PluginEntryPoint),
}

/// Options for loading a plugin, applied before its first command runs.
///
/// Made by [`Host::loader`] (a plugin on disk) or [`Host::entry_loader`] (an
/// in-process entry point):
///
/// ```no_run
/// use aexlo::{Depth8, Host, Layer, Strict};
///
/// # fn main() -> aexlo::Result<()> {
/// let fx = Host::get()
///     .loader("MyEffect.aex")
///     .strict(Strict::all())
///     .input(Layer::<Depth8>::black(1920, 1080))
///     .load()?;
/// # Ok(())
/// # }
/// ```
#[must_use = "a Loader does nothing until `load` is called"]
pub struct Loader {
	source: Source,
	strict: crate::Strict,
	observer: Option<(Arc<dyn crate::Observer>, crate::ObserveLevel)>,
	size: Option<(u32, u32)>,
	input: Option<AnyLayer>,
	output_size: Option<(u32, u32)>,
	keep_loaded: bool,
}

impl Loader {
	fn new(source: Source) -> Self {
		Self {
			source,
			strict: crate::Strict::default(),
			observer: None,
			size: None,
			input: None,
			output_size: None,
			keep_loaded: false,
		}
	}

	/// Keep the plugin's binary loaded after the instance is dropped, until
	/// the process ends, as After Effects does.
	///
	/// By default, dropping the instance unloads the binary after
	/// `PF_Cmd_GLOBAL_SETDOWN`. A plugin whose threads outlive the setdown,
	/// such as a Rust plugin's rayon pool, then crashes the process when one
	/// of those threads runs again. With `keep_loaded`, later loads of the
	/// same binary in this process reuse the loaded module, so a rebuilt
	/// binary is not picked up; on Windows the file also stays locked.
	///
	/// Has no effect on [`Host::entry_loader`], whose entry point is already
	/// resident.
	pub fn keep_loaded(mut self, keep: bool) -> Self {
		self.keep_loaded = keep;
		self
	}

	/// Turn strict mode on from the very first command, so what the plugin
	/// allocates during setup is tracked too (see [`PluginInstance::finish`]).
	pub fn strict(mut self, strict: crate::Strict) -> Self {
		self.strict = strict;
		self
	}

	/// Install an observer before the first command, so it sees setup too:
	/// `GLOBAL_SETUP`, `PARAMS_SETUP`, `SEQUENCE_SETUP` and what they call
	/// and allocate (see [`PluginInstance::set_observer`]).
	pub fn observer(mut self, observer: Arc<dyn crate::Observer>, level: crate::ObserveLevel) -> Self {
		self.observer = Some((observer, level));
		self
	}

	/// Set the frame size every setup command sees: an opaque black 8 bpc
	/// input and an output of `width` x `height`. [`Self::input`] and
	/// [`Self::output_size`] override either side.
	pub fn size(mut self, width: u32, height: u32) -> Self {
		self.size = Some((width, height));
		self
	}

	/// Set the input layer every setup command sees. Its depth is the
	/// project depth. The output takes its size unless [`Self::output_size`]
	/// or [`Self::size`] sets one.
	pub fn input(mut self, input: impl Into<AnyLayer>) -> Self {
		self.input = Some(input.into());
		self
	}

	/// Set the output size every setup command sees.
	pub fn output_size(mut self, width: u32, height: u32) -> Self {
		self.output_size = Some((width, height));
		self
	}

	/// Load the plugin and run it through `PF_Cmd_GLOBAL_SETUP`,
	/// `PF_Cmd_PARAMS_SETUP` and `PF_Cmd_SEQUENCE_SETUP`.
	///
	/// # Errors
	/// - [`AexloError::InvalidSize`] if a size is zero or does not fit in `i32`.
	/// - [`AexloError::PluginNotFound`] / [`AexloError::AmbiguousBundle`] if the
	///   binary can't be located, [`AexloError::PluginLoad`] if it can't be
	///   opened or exports no entry point.
	/// - [`AexloError::PluginExecutionFailed`] if the plugin rejects a setup
	///   command.
	pub fn load(self) -> Result<PluginInstance> {
		let input = match (self.input, self.size) {
			(Some(input), _) => Some(input),
			(None, Some((width, height))) => {
				check_size(width, height)?;
				Some(AnyLayer::filled(PixelDepthKind::U8, width, height, OPAQUE_BLACK))
			}
			(None, None) => None,
		};
		let output_size = self
			.output_size
			.or(self.size)
			.or_else(|| input.as_ref().map(|layer| (layer.width(), layer.height())));
		if let Some(input) = &input {
			check_size(input.width(), input.height())?;
		}
		if let Some((width, height)) = output_size {
			check_size(width, height)?;
		}

		let path = match &self.source {
			Source::Path(path) => path.as_path(),
			Source::Entry(_) => Path::new("<in-process>"),
		};
		let mut instance = PluginInstance::new(path);
		if let Some(input) = input {
			match input {
				AnyLayer::U8(layer) => instance.set_input_layer(layer),
				AnyLayer::U16(layer) => instance.set_input_layer(layer),
				AnyLayer::F32(layer) => instance.set_input_layer(layer),
			}
		}
		if let Some((width, height)) = output_size {
			instance.set_render_size(width, height);
		}
		instance.set_strict(self.strict);
		instance.keep_loaded = self.keep_loaded;
		if let Some((observer, level)) = self.observer {
			instance.set_observer(Some(observer), level);
		}

		match self.source {
			Source::Path(_) => instance.load()?,
			Source::Entry(entry) => {
				instance.entry_point = Some(entry);
				instance.entry_point_name = Some(DEFAULT_ENTRY_POINT_NAME.to_string());
				// No `raw_library`: the entry point is already resident in this process.
			}
		}
		instance.finalize()?;

		Ok(instance)
	}
}

/// [`AexloError::InvalidSize`] unless `width` x `height` is a size After
/// Effects can represent.
fn check_size(width: u32, height: u32) -> Result<()> {
	if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
		return Err(AexloError::InvalidSize { width, height });
	}
	Ok(())
}

impl Drop for PluginInstance {
	/// Tears the plugin down in the same order as After Effects so that the
	/// state it allocated is released.
	///
	/// Failures are only logged, because panicking in `drop` would abort the
	/// process. The binary is then unloaded, unless the instance was loaded
	/// with [`Loader::keep_loaded`].
	fn drop(&mut self) {
		self.teardown();
		if self.keep_loaded
			&& let Some(library) = self.raw_library.take()
		{
			// The module's reference count is never decremented, so the
			// binary stays mapped for threads the plugin left running.
			std::mem::forget(library);
		}
	}
}

impl PluginInstance {
	/// Run the post-load setup shared by every constructor: `GLOBAL_SETUP`,
	/// `PARAMS_SETUP`, then `SEQUENCE_SETUP`. Independent of where the entry point
	/// came from (`dlopen`ed or handed in directly).
	pub(super) fn finalize(&mut self) -> Result<()> {
		crate::suites::effect::register_metadata(self.aegp_owner, self.installed_metadata.clone());
		self.setup_global()?;
		self.setup_params()?;
		self.setup_arbitrary_params();
		self.setup_sequence()?;

		Ok(())
	}

	/// Create a new PluginInstance with default values.
	pub(super) fn new(path: &Path) -> Self {
		let interact_callbacks = crate::host::interact::create_interact_callbacks();
		let utility_callbacks = crate::host::utility::create_utility_callbacks();

		let input_layer = HostLayer::new(AnyLayer::new(Self::build_layer(
			WIDTH,
			HEIGHT,
			Pixel::<Depth8>::green(),
		)));
		let output_layer = HostLayer::new(AnyLayer::filled(PixelDepthKind::U8, WIDTH, HEIGHT, OPAQUE_BLACK));

		{
			let mut instance_placeholder = PluginInstance {
				source_item_token: Box::new(0),
				aegp_owner: crate::suites::register::new_owner(),
				raw_library: None,
				keep_loaded: false,
				entry_point: None,
				entry_point_name: None,
				installed_metadata: None,
				binary_file_path: path.to_path_buf(),
				resolved_binary_path: None,
				utility_callbacks,
				host_info: InDataHost::new(interact_callbacks),
				effect_state: EffectState::default(),
				// Match the output world / default layers so the frame size the plugin
				// sees is consistent across in_data, the checkout rects, and the worlds.
				render_context: {
					let mut ctx = RenderContext::default();
					ctx.set_size(WIDTH as i32, HEIGHT as i32);
					ctx
				},
				out_data: crate::core::helpers::OutDataBuilder::new().build(),
				global_out_flags: 0,
				global_out_flags2: 0,
				global_version: 0,
				params: Vec::new(),
				param_labels: Vec::new(),
				params_dirty: false,
				params_ptr_cache: Vec::new(),
				input_layer,
				output_layer,
				world: crate::core::helpers::LayerDefBuilder::new()
					.with_size(WIDTH as i32, HEIGHT as i32)
					.build(),
				// Placeholder; wired to `input_layer`'s pixels in `wire_self_pointers`.
				input_world: crate::core::helpers::LayerDefBuilder::new()
					.with_size(WIDTH as i32, HEIGHT as i32)
					.build(),

				smart_render_data: SmartRenderData::new(),
				gpu_context: None,
				gpu_upload_staging: Vec::new(),
				gpu_readback_staging: Vec::new(),
				gpu_input_uploaded: false,
				gpu_readback: true,
				gpu_output_pending: false,
				gpu_data: null_mut(),
				gpu_device_ready: false,
				options_button_name: None,
				ui_contexts: HashMap::new(),
				custom_ui_ready: std::collections::HashSet::new(),
				custom_controls: HashMap::new(),
				supported_pixel_formats: Vec::new(),
				masks: Vec::new(),
				mask_paths: Vec::new(),
				checked_out_paths: std::sync::Mutex::new(Vec::new()),
				text_layer: None,
				project: None,
				param_tracks: std::collections::BTreeMap::new(),
				linked_layers: HashMap::new(),
				layer_checkouts: HashMap::new(),
				parallel_iterate: true,
				owned_arb_values: Vec::new(),
				arb_streams_live: false,
				arb_digests: HashMap::new(),
				checkout_span: std::sync::Mutex::new(None),
				observer: None,
				strict: crate::Strict::default(),
				tracker: Default::default(),
				output_guard: None,
				torn_down: false,
				global_setup_complete: false,
				sequence_setup_complete: false,
			};

			instance_placeholder.wire_self_pointers();
			instance_placeholder.push_input_layer_param();

			instance_placeholder
		}
	}

	/// The `SPBasicSuite` handed to every plugin for acquiring host suites. As
	/// in After Effects, there is one for the whole process and it is never
	/// freed: plugins keep `in_data->pica_basicP` in a static on their first
	/// command and use it from every instance after (AutoFill2 does), so one
	/// per instance left them calling through freed memory once the first
	/// instance was dropped.
	pub(crate) fn pica_suite() -> *mut crate::sys::SPBasicSuite {
		static PICA: std::sync::OnceLock<&'static crate::sys::SPBasicSuite> = std::sync::OnceLock::new();
		let suite = *PICA.get_or_init(|| {
			Box::leak(Box::new(crate::sys::SPBasicSuite {
				AcquireSuite: Some(crate::suites::rusty_acquire_suite),
				ReleaseSuite: Some(crate::suites::rusty_release_suite),
				IsEqual: None,
				AllocateBlock: None,
				FreeBlock: None,
				ReallocateBlock: None,
				Undefined: None,
			}))
		});
		// `PF_InData::pica_basicP` is `*mut`; aexlo never writes through it.
		std::ptr::from_ref(suite).cast_mut()
	}

	fn wire_self_pointers(&mut self) {
		self.sync_output_world();
		self.input_world = self.input_layer.as_sys();
	}

	/// Call the plugin with `PF_Cmd_GLOBAL_SETUP` command.
	fn setup_global(&mut self) -> Result<()> {
		self.call_plugin(RawCommand::GlobalSetup, null_mut())?;
		self.global_setup_complete = true;
		self.global_out_flags = self.out_data.out_flags;
		// The capabilities declared here are what count. `out_data` is shared
		// by every later command, and plugins overwrite its flags in some of
		// them (the SDK samples set `out_flags2` in GPU device setup), so it
		// must not be consulted afterwards.
		self.global_out_flags2 = self.out_data.out_flags2;
		self.global_version = self.out_data.my_version;
		Ok(())
	}

	/// Call the plugin with `PF_Cmd_PARAMS_SETUP` command.
	fn setup_params(&mut self) -> Result<()> {
		self.arb_streams_live = false;
		self.call_plugin(RawCommand::ParamsSetup, null_mut())
	}

	/// Give every arbitrary-data parameter a value, as After Effects does when
	/// the effect is applied: the parameter starts at its default, so the
	/// plugin copies `dephault` through `PF_Cmd_ARBITRARY_CALLBACK`
	/// (`PF_Arbitrary_COPY_FUNC`). Without a default, or when the copy fails,
	/// it allocates one through `PF_Arbitrary_NEW_FUNC`. Plugins dereference the
	/// value handle they check out, so leaving it null crashes them; and some
	/// (TextGrad) make `NEW_FUNC` an empty placeholder, so the default must win.
	fn setup_arbitrary_params(&mut self) {
		for index in 0..self.params.len() {
			if self.params[index].param_type != PF_Param_ARBITRARY_DATA as PF_ParamType {
				continue;
			}
			// SAFETY: the parameter was verified to be arbitrary data above.
			let arb = unsafe { self.params[index].u.arb_d };
			if !arb.value.is_null() {
				continue;
			}

			let mut value: PF_ArbitraryH = null_mut();
			if !arb.dephault.is_null() {
				// SAFETY: `PF_ArbParamsExtra` is a plain C struct (integers, raw pointers, unions of those), for which all-zero bytes are a valid value.
				let mut extra: PF_ArbParamsExtra = unsafe { std::mem::zeroed() };
				extra.which_function = PF_Arbitrary_COPY_FUNC as _;
				extra.id = arb.id;
				extra.u.copy_func_params.refconPV = arb.refconPV;
				extra.u.copy_func_params.src_arbH = arb.dephault;
				extra.u.copy_func_params.dst_arbPH = &mut value;
				if let Err(err) = self.call_plugin(RawCommand::ArbitraryCallback, &mut extra as *mut _ as *mut c_void) {
					log::warn!("arbitrary param #{index}: copying the default failed: {err:?}");
					value = null_mut();
				}
			}

			if value.is_null() {
				// SAFETY: `PF_ArbParamsExtra` is a plain C struct (integers, raw pointers, unions of those), for which all-zero bytes are a valid value.
				let mut extra: PF_ArbParamsExtra = unsafe { std::mem::zeroed() };
				extra.which_function = PF_Arbitrary_NEW_FUNC as _;
				extra.id = arb.id;
				extra.u.new_func_params.refconPV = arb.refconPV;
				extra.u.new_func_params.arbPH = &mut value;
				if let Err(err) = self.call_plugin(RawCommand::ArbitraryCallback, &mut extra as *mut _ as *mut c_void) {
					log::warn!("arbitrary param #{index}: creating a value failed: {err:?}");
					value = null_mut();
				}
			}

			if value.is_null() {
				// Legitimate for arbs that only carry a custom UI.
				log::debug!("arbitrary param #{index}: the plugin created no value");
				continue;
			}
			self.params[index].u.arb_d.value = value;
			self.owned_arb_values.push(index);
		}
		self.arb_streams_live = true;
		self.digest_arbitrary();
	}

	/// Hash each arbitrary-data value as the plugin flattens it
	/// (`PF_Arbitrary_FLAT_SIZE_FUNC`, then `PF_Arbitrary_FLATTEN_FUNC`), so a
	/// state covers what the value points to as well. Only between commands:
	/// the plugin is never asked while another of its commands runs. A value
	/// the plugin cannot flatten has no digest, and a state falls back to the
	/// bytes of its handle.
	pub(super) fn digest_arbitrary(&mut self) {
		use std::hash::{DefaultHasher, Hash, Hasher};
		self.arb_digests.clear();
		if !self.arb_streams_live {
			return;
		}
		for index in 0..self.params.len() {
			if self.params[index].param_type != PF_Param_ARBITRARY_DATA as PF_ParamType {
				continue;
			}
			// SAFETY: the parameter was verified to be arbitrary data above.
			let arb = unsafe { self.params[index].u.arb_d };
			if arb.value.is_null() {
				continue;
			}
			let mut size: crate::sys::A_u_long = 0;
			// SAFETY: `PF_ArbParamsExtra` is a plain C struct (integers, raw pointers, unions of those), for which all-zero bytes are a valid value.
			let mut extra: PF_ArbParamsExtra = unsafe { std::mem::zeroed() };
			extra.which_function = crate::sys::PF_Arbitrary_FLAT_SIZE_FUNC as _;
			extra.id = arb.id;
			extra.u.flat_size_func_params.refconPV = arb.refconPV;
			extra.u.flat_size_func_params.arbH = arb.value;
			extra.u.flat_size_func_params.flat_data_sizePLu = &mut size;
			if let Err(err) = self.call_plugin(RawCommand::ArbitraryCallback, &mut extra as *mut _ as *mut c_void) {
				log::debug!("arbitrary param #{index}: the plugin gave no flat size: {err:?}");
				continue;
			}
			// A size beyond reason is a value the plugin did not write.
			if size == 0 || size > 1 << 28 {
				continue;
			}
			let mut flat = vec![0u8; size as usize];
			// SAFETY: as above.
			let mut extra: PF_ArbParamsExtra = unsafe { std::mem::zeroed() };
			extra.which_function = crate::sys::PF_Arbitrary_FLATTEN_FUNC as _;
			extra.id = arb.id;
			extra.u.flatten_func_params.refconPV = arb.refconPV;
			extra.u.flatten_func_params.arbH = arb.value;
			extra.u.flatten_func_params.buf_sizeLu = size;
			extra.u.flatten_func_params.flat_dataPV = flat.as_mut_ptr().cast();
			if let Err(err) = self.call_plugin(RawCommand::ArbitraryCallback, &mut extra as *mut _ as *mut c_void) {
				log::debug!("arbitrary param #{index}: the plugin did not flatten its value: {err:?}");
				continue;
			}
			let mut hasher = DefaultHasher::new();
			flat.hash(&mut hasher);
			self.arb_digests.insert(index, hasher.finish());
		}
	}

	/// Hand the arbitrary-data values created by [`Self::setup_arbitrary_params`]
	/// back to the plugin (`PF_Arbitrary_DISPOSE_FUNC`).
	fn dispose_arbitrary_params(&mut self) {
		for index in std::mem::take(&mut self.owned_arb_values) {
			// SAFETY: only arbitrary-data parameters are recorded as owned.
			let arb = unsafe { self.params[index].u.arb_d };
			// SAFETY: `PF_ArbParamsExtra` is a plain C struct (integers, raw pointers, unions of those), for which all-zero bytes are a valid value.
			let mut extra: PF_ArbParamsExtra = unsafe { std::mem::zeroed() };
			extra.which_function = PF_Arbitrary_DISPOSE_FUNC as _;
			extra.id = arb.id;
			extra.u.dispose_func_params.refconPV = arb.refconPV;
			extra.u.dispose_func_params.arbH = arb.value;
			if let Err(err) = self.call_plugin(RawCommand::ArbitraryCallback, &mut extra as *mut _ as *mut c_void) {
				log::warn!("arbitrary param #{index}: disposing the value failed: {err:?}");
			}
			self.params[index].u.arb_d.value = null_mut();
		}
	}

	/// Call the plugin with `PF_Cmd_SEQUENCE_SETUP` command.
	///
	/// This gives the plugin a chance to allocate its per-instance
	/// `sequence_data` (which [`Self::call_plugin`] then propagates back into
	/// `in_data` for subsequent commands). Some effects also perform work here
	/// that later render commands depend on -- e.g. plugins built on the
	/// aescripts licensing library run their license check during
	/// `SEQUENCE_SETUP`/`SEQUENCE_RESETUP`, and render a watermark if it never
	/// runs -- so we always issue it before rendering.
	///
	/// A fresh setup expects a null incoming `sequence_data`; make sure any
	/// stale pointer is cleared so the plugin allocates from scratch rather than
	/// treating garbage as a flattened blob to resurrect.
	fn setup_sequence(&mut self) -> Result<()> {
		self.effect_state.reset_sequence();
		self.out_data.sequence_data = null_mut();
		self.call_plugin(RawCommand::SequenceSetup, null_mut())?;
		self.sequence_setup_complete = true;
		Ok(())
	}

	/// Ask the plugin what its real entry point symbol is via the modern
	/// `PluginDataEntryFunction2` protocol -- the same self-description mechanism
	/// After Effects itself uses instead of parsing a binary PiPL resource.
	fn query_declared_entry_point(lib: &Library, pica: &crate::sys::SPBasicSuite) -> Option<PluginDataInfo> {
		// SAFETY: The SDK fixes `PluginDataEntryFunction2`'s signature as `PluginDataEntryFn`.
		let entry_fn = unsafe { lib.symbol::<PluginDataEntryFn>(PLUGIN_DATA_ENTRY_SYMBOL) }.ok()?;

		let mut info = PluginDataInfo::default();
		let host_name = CString::new(HOST_NAME).ok()?;
		let host_version = CString::new(HOST_VERSION).ok()?;

		// SAFETY: `entry_fn` has the SDK's signature; every argument is a live local or the process's PICA suite.
		let result = unsafe {
			entry_fn(
				&mut info as *mut PluginDataInfo as crate::sys::PF_PluginDataPtr,
				Some(receive_plugin_data),
				pica as *const crate::sys::SPBasicSuite,
				host_name.as_ptr(),
				host_version.as_ptr(),
			)
		};

		if result != PF_Err_NONE {
			log::debug!("{} reported error code {}.", PLUGIN_DATA_ENTRY_SYMBOL, result);
			return None;
		}

		Some(info)
	}

	/// Resolve the plugin's entry point. `PluginDataEntryFunction2` wins, then the
	/// platform symbol recorded in the PiPL resource, then [`FALLBACK_ENTRY_POINT_CANDIDATES`].
	fn resolve_entry_point(
		lib: &Library,
		pica: &crate::sys::SPBasicSuite,
		binary: &Path,
	) -> Result<(PluginEntryPoint, String, Option<crate::suites::effect::EffectMetadata>)> {
		let declared = Self::query_declared_entry_point(lib, pica);
		let from_pipl = match crate::Pipl::read(binary) {
			Ok(pipl) => pipl.and_then(|pipl| pipl.entry_point()),
			Err(err) => {
				log::debug!("PiPL not read: {err}");
				None
			}
		};
		if let Some(name) = &from_pipl {
			log::debug!("PiPL entry point '{name}'.");
		}
		let mut names = Vec::new();
		for name in declared
			.as_ref()
			.and_then(|info| info.entry_point_name.clone())
			.into_iter()
			.chain(from_pipl)
		{
			if !names.iter().any(|existing: &String| existing == &name) {
				names.push(name);
			}
		}
		for name in FALLBACK_ENTRY_POINT_CANDIDATES {
			if !names.iter().any(|existing| existing == name) {
				names.push((*name).to_string());
			}
		}

		let mut last_error = None;
		for candidate in &names {
			// SAFETY: Every AE effect entry point has the SDK's fixed `EffectMain` signature, `PluginEntryPoint`.
			match unsafe { lib.symbol::<PluginEntryPoint>(candidate) } {
				Ok(symbol) => {
					log::info!("Resolved entry point '{candidate}'.");
					let metadata = declared
						.filter(|info| info.entry_point_name.as_deref() == Some(candidate.as_str()))
						.map(|info| info.metadata);
					return Ok((symbol, candidate.clone(), metadata));
				}
				Err(err) => {
					log::debug!("Entry point symbol '{}' not resolved: {}", candidate, err);
					last_error = Some(err);
				}
			}
		}

		Err(AexloError::PluginLoad {
			path: binary.to_path_buf(),
			source: Box::new(last_error.expect("FALLBACK_ENTRY_POINT_CANDIDATES is non-empty")),
		})
	}

	/// Resolve `artifact_path` -- the plugin as it exists on disk -- to the concrete
	/// dynamic library that should be `dlopen`'d.
	///
	/// Callers hand us whatever they'd double-click to install the plugin: a bare
	/// `.aex`/`.dll` file on Windows, or a `.plugin` bundle directory on macOS. Rather
	/// than branching on the compiled/runtime OS (which breaks the moment a flat test
	/// `.dylib` is loaded on macOS, or a bundle is inspected from another host), we
	/// dispatch on the shape of `artifact_path` itself: a directory is a bundle to dig
	/// into, a file is already the binary to load.
	fn resolve_binary_path(artifact_path: &Path) -> Result<PathBuf> {
		if artifact_path.is_dir() {
			return Self::resolve_bundle_binary(artifact_path);
		}

		if artifact_path.is_file() {
			return Ok(artifact_path.to_path_buf());
		}

		Err(AexloError::PluginNotFound {
			path: artifact_path.to_path_buf(),
		})
	}

	/// Find the executable inside a macOS `.plugin` bundle's `Contents/MacOS/`.
	///
	/// AE plugin bundles are required to contain exactly one binary there, so we
	/// use that instead of assuming the binary is named after the bundle.
	fn resolve_bundle_binary(bundle_path: &Path) -> Result<PathBuf> {
		let macos_dir = bundle_path.join("Contents").join("MacOS");

		let mut binaries = std::fs::read_dir(&macos_dir)
			.map_err(|_| AexloError::PluginNotFound {
				path: macos_dir.clone(),
			})?
			.filter_map(|entry| entry.ok())
			.map(|entry| entry.path())
			.filter(|path| path.is_file());

		match (binaries.next(), binaries.next()) {
			(Some(binary), None) => Ok(binary),
			(None, _) => Err(AexloError::PluginNotFound { path: macos_dir }),
			(Some(_), Some(_)) => Err(AexloError::AmbiguousBundle {
				path: bundle_path.to_path_buf(),
			}),
		}
	}

	/// Resolve `self.path` to a binary, `dlopen` it, and resolve its entry point,
	/// storing the results on `self`.
	fn load(&mut self) -> Result<()> {
		let module_path = Self::resolve_binary_path(&self.binary_file_path)?;
		let module_path_str = module_path.display().to_string();

		log::info!("Loading plugin from '{module_path_str}'.");

		let lib = Library::open(&module_path).map_err(|e| AexloError::PluginLoad {
			path: module_path.clone(),
			source: Box::new(e),
		})?;
		// SAFETY: `pica_suite` is never freed and aexlo never writes through it;
		// this borrow ends with `resolve_entry_point`.
		let pica = unsafe { &*Self::pica_suite() };
		let (entry_point, resolved_name, metadata) = Self::resolve_entry_point(&lib, pica, &module_path)?;

		self.entry_point = Some(entry_point);
		self.entry_point_name = Some(resolved_name.clone());
		self.installed_metadata = metadata;
		self.raw_library = Some(lib);

		// Remembered for the get_platform_data callback (plugin path queries).
		self.resolved_binary_path = Some(module_path.clone());

		log::info!("Resolved entry point symbol: {resolved_name}.");
		log::info!("Loaded plugin '{module_path_str}' successfully.");

		Ok(())
	}

	/// Invoke the resolved entry point with `self.cmd`, updating `self` before and
	/// after the call so the next invocation sees a consistent state.
	///
	/// Before calling: composes a fresh `PF_InData` from the host info, effect
	/// state and render context, with `effect_ref` pointing at `self` (so suite
	/// callbacks can recover the instance via [`Self::get_instance_ptr`]), and
	/// rebuilds the cached param pointer list if `params` was mutated.
	///
	/// After calling: adopts a non-null `out_data.global_data`/`sequence_data`
	/// into the effect state, so plugin-allocated state persists across commands.
	///
	/// `extra_data` is the command-specific extra struct (e.g. `PF_PreRenderExtra`
	/// for `SmartPreRender`), or null for commands that don't take one.
	///
	/// # Errors
	/// Returns [`AexloError::ContainerNotLoaded`] if no entry point has been
	/// resolved yet (see [`Self::load`]), before any other state is touched.
	/// Returns [`AexloError::PluginExecutionFailed`] if the plugin returns a
	/// non-`PF_Err_NONE` code.
	pub(super) fn call_plugin(&mut self, command: RawCommand, extra_data: *mut ::std::os::raw::c_void) -> Result<()> {
		let entry_point = self.entry_point.ok_or(AexloError::PluginNotLoaded)?;
		if !matches!(command, RawCommand::SequenceSetdown | RawCommand::GlobalSetdown) {
			crate::suites::register::dispatch_idle(self.aegp_owner);
		}
		let _aegp_scope = crate::suites::register::enter_owner(self.aegp_owner);
		let effect_ref = self as *mut _ as PF_ProgPtr;
		let source_token = (&raw mut *self.source_item_token).cast();
		let _current_effect = crate::suites::enter_effect(effect_ref, source_token);

		let entry_point_name = self.entry_point_name.as_deref().unwrap_or(DEFAULT_ENTRY_POINT_NAME);

		// debug, not info: this runs for every render command, so at info level a
		// preview loop drowns the log.
		log::debug!("Executing command: {command:?}");

		if self.params_dirty {
			self.params_ptr_cache = self.params.iter_mut().map(|p| p as *mut _).collect();
			// The SDK passes the list argv-style, with a NULL after the last
			// parameter (AE_Effect.h, "The params list"), so a plugin that walks
			// it stops at the end instead of reading past the cache.
			self.params_ptr_cache.push(std::ptr::null_mut());
			self.params_dirty = false;
		}

		let mut in_data = crate::core::in_data::compose(
			&self.host_info,
			&self.effect_state,
			&self.render_context,
			CallBindings {
				effect_ref,
				utils: self.utility_callbacks.as_mut() as *mut _,
				pica: Self::pica_suite(),
				// InData carries num_params once: the ParamsSetup starting value,
				// which counts the implicit layer parameter (AE_Effect.h,
				// PF_OutData.num_params). After Effects leaves the field at 0 in
				// every other command the probe received, RENDER and
				// SMART_PRE_RENDER inclusive; both variants of the playground probe
				// measure this on After Effects 2027 (trace-ae.jsonl,
				// trace-ae-smart.jsonl).
				num_params: in_data_num_params(command, self.params.len()),
			},
		);

		let observer = self.observer.clone();
		let started = observer.as_ref().map(|installed| {
			installed.observer.command(&CommandEvent {
				command: command as i32,
				name: crate::observe::command_name(command as i32),
				phase: CommandPhase::Begin,
				duration: None,
				error: None,
			});
			Instant::now()
		});
		let calls_guard = crate::observe::enter(observer.as_ref());
		let name = crate::observe::command_name(command as i32);
		let tracking = self.tracking();
		let resumed = tracking
			.as_ref()
			.and_then(|_| self.tracker.lock().ok().map(|mut t| t.begin(name)));

		// SAFETY: `call_entry`'s contract: the entry point comes from this plugin, and every pointer is this instance's live `in_data`/`out_data`/params/output.
		let result = crate::suites::iterate::with_parallel_iterate(self.parallel_iterate, || unsafe {
			call_entry(
				entry_point,
				command,
				&mut in_data,
				&mut self.out_data,
				self.params_ptr_cache.as_mut_ptr(),
				&mut self.world,
				extra_data,
			)
		});

		if let Some(resumed) = resumed
			&& let Ok(mut tracker) = self.tracker.lock()
		{
			tracker.end(name, resumed);
		}
		drop(tracking);
		drop(calls_guard);
		if let (Some(installed), Some(started)) = (&observer, started) {
			let code = result as i64;
			installed.observer.command(&CommandEvent {
				command: command as i32,
				name: crate::observe::command_name(command as i32),
				phase: CommandPhase::End,
				duration: Some(started.elapsed()),
				error: (code != PF_Err_NONE as i64).then_some(code as i32),
			});
		}

		self.effect_state.absorb(&self.out_data);

		// The commands in which a plugin changes its own values.
		let may_change_values = matches!(
			command,
			RawCommand::UserChangedParam | RawCommand::UpdateParamsUi | RawCommand::Event | RawCommand::DoDialog
		);
		// aexlo cannot tell whether the plugin changed any values, so each of
		// the commands below, even a failed one, moves the project timestamp.
		// That includes `PF_Cmd_UPDATE_PARAMS_UI`: the SDK forbids changing
		// values there, but the plugin holds the `params` array and can write
		// to it anyway. `dispatch_effect_event` moves it only for the events
		// that may change values, so drawing a control leaves it unchanged.
		if matches!(
			command,
			RawCommand::UserChangedParam | RawCommand::UpdateParamsUi | RawCommand::DoDialog
		) {
			crate::timestamp::touch();
		}

		//* ---- Check for errors ---------------------- *//
		#[allow(non_upper_case_globals)]
		match result {
			PF_Err_NONE => {
				log::debug!(
					"Executed command '{command:?}' successfully ({entry_point_name} exited with code {result})."
				);
				if may_change_values
					&& self
						.params
						.iter()
						.any(|param| param.param_type == PF_Param_ARBITRARY_DATA as PF_ParamType)
				{
					self.digest_arbitrary();
				}
			}
			code => {
				// The format! only runs on the failure path, never per frame.
				return Err(AexloError::PluginExecutionFailed {
					command: format!("{command:?}"),
					code: code.into(),
				});
			}
		}
		//* -------------------------------------------- *//

		Ok(())
	}

	/// Set the plugin down once, in After Effects' order.
	pub(super) fn teardown(&mut self) {
		// The entry point is missing only when `load` failed to resolve it,
		// in which case the plugin was never set up.
		if self.entry_point.is_none() || self.torn_down {
			crate::suites::effect::remove_metadata(self.aegp_owner);
			crate::suites::compute_cache::remove_owner(self.aegp_owner);
			crate::suites::register::remove_owner(self.aegp_owner);
			return;
		}
		self.torn_down = true;

		// Release pre-render data left by an interrupted render while the
		// plugin's code (which owns the delete callback) is still loaded.
		self.end_output_guard();
		self.dispose_pre_render();

		if let Err(err) = self.gpu_device_setdown() {
			log::warn!("PF_Cmd_GPU_DEVICE_SETDOWN failed during drop: {err:?}");
		}

		if self.sequence_setup_complete {
			self.sequence_setup_complete = false;
			if let Err(err) = self.call_plugin(RawCommand::SequenceSetdown, null_mut()) {
				log::warn!("PF_Cmd_SEQUENCE_SETDOWN failed during drop: {err:?}");
			}
		}

		self.dispose_arbitrary_params();

		if self.global_setup_complete {
			self.global_setup_complete = false;
			if let Err(err) = self.call_plugin(RawCommand::GlobalSetdown, null_mut()) {
				log::warn!("PF_Cmd_GLOBAL_SETDOWN failed during drop: {err:?}");
			}
		}
		crate::suites::compute_cache::remove_owner(self.aegp_owner);
		crate::suites::effect::remove_metadata(self.aegp_owner);
		crate::suites::register::remove_owner(self.aegp_owner);
		if let Ok(mut tracker) = self.tracker.lock() {
			tracker.torn_down();
		}
	}
}

/// The `InData.num_params` one command carries.
///
/// After Effects fills the field only while the plugin builds its parameter
/// list, with the count registered when the command starts — the implicit
/// layer parameter alone on a fresh PARAMS_SETUP — and leaves 0 in every
/// other command the probe received (measured in `trace-ae.jsonl` and
/// `trace-ae-smart.jsonl`).
fn in_data_num_params(command: RawCommand, registered: usize) -> crate::sys::A_long {
	if command == RawCommand::ParamsSetup {
		registered as crate::sys::A_long
	} else {
		0
	}
}

#[cfg(test)]
mod lifecycle_tests {
	use super::*;
	use std::sync::Mutex;

	static COMMANDS: Mutex<Vec<crate::sys::PF_Cmd>> = Mutex::new(Vec::new());
	static FAIL: Mutex<crate::sys::PF_Cmd> = Mutex::new(-1);

	#[test]
	fn in_data_num_params_is_the_registered_count_only_at_params_setup() {
		// A fresh session registers only the implicit layer parameter before
		// the plugin adds its own controls.
		assert_eq!(in_data_num_params(RawCommand::ParamsSetup, 1), 1);
		for command in [
			RawCommand::GlobalSetup,
			RawCommand::SequenceSetup,
			RawCommand::Render,
			RawCommand::SmartPreRender,
			RawCommand::SmartRender,
			RawCommand::GpuDeviceSetup,
			RawCommand::UserChangedParam,
		] {
			assert_eq!(in_data_num_params(command, 1), 0, "{command:?}");
		}
	}

	#[test]
	fn plugin_registration_copies_identity_bytes() {
		let mut info = PluginDataInfo::default();
		let result = unsafe {
			receive_plugin_data(
				(&raw mut info).cast(),
				c"Example".as_ptr().cast(),
				c"Vendor Example".as_ptr().cast(),
				c"Category".as_ptr().cast(),
				c"EffectMain".as_ptr().cast(),
				0,
				0,
				0,
				0,
				std::ptr::null(),
			)
		};
		assert_eq!(result, PF_Err_NONE);
		assert_eq!(info.entry_point_name.as_deref(), Some("EffectMain"));
		assert_eq!(info.metadata.name.as_deref(), Some(&b"Example"[..]));
		assert_eq!(info.metadata.match_name.as_deref(), Some(&b"Vendor Example"[..]));
		assert_eq!(info.metadata.category.as_deref(), Some(&b"Category"[..]));
	}

	unsafe extern "C" fn entry(
		cmd: crate::sys::PF_Cmd,
		_: *mut crate::sys::PF_InData,
		_: *mut crate::sys::PF_OutData,
		_: crate::sys::PF_ParamList,
		_: *mut crate::sys::PF_LayerDef,
		_: *mut std::ffi::c_void,
	) -> crate::sys::PF_Err {
		COMMANDS.lock().unwrap().push(cmd);
		if cmd == *FAIL.lock().unwrap() {
			PF_Err_INVALID_CALLBACK
		} else {
			PF_Err_NONE
		}
	}

	#[test]
	fn setdown_only_follows_successful_setup() {
		use crate::sys::*;
		for (fail, expected) in [
			(PF_Cmd_GLOBAL_SETUP, vec![PF_Cmd_GLOBAL_SETUP]),
			(
				PF_Cmd_PARAMS_SETUP,
				vec![PF_Cmd_GLOBAL_SETUP, PF_Cmd_PARAMS_SETUP, PF_Cmd_GLOBAL_SETDOWN],
			),
			(
				PF_Cmd_SEQUENCE_SETUP,
				vec![
					PF_Cmd_GLOBAL_SETUP,
					PF_Cmd_PARAMS_SETUP,
					PF_Cmd_SEQUENCE_SETUP,
					PF_Cmd_GLOBAL_SETDOWN,
				],
			),
		] {
			COMMANDS.lock().unwrap().clear();
			*FAIL.lock().unwrap() = fail;
			let mut instance = PluginInstance::new(Path::new("test"));
			instance.entry_point = Some(entry);
			assert!(instance.finalize().is_err());
			drop(instance);
			assert_eq!(*COMMANDS.lock().unwrap(), expected);
		}
		COMMANDS.lock().unwrap().clear();
		*FAIL.lock().unwrap() = -1;
		let mut instance = PluginInstance::new(Path::new("test"));
		instance.entry_point = Some(entry);
		instance.finalize().unwrap();
		instance.teardown();
		drop(instance);
		assert_eq!(
			*COMMANDS.lock().unwrap(),
			vec![
				PF_Cmd_GLOBAL_SETUP,
				PF_Cmd_PARAMS_SETUP,
				PF_Cmd_SEQUENCE_SETUP,
				PF_Cmd_SEQUENCE_SETDOWN,
				PF_Cmd_GLOBAL_SETDOWN
			]
		);
	}

	static RECEIVED_NUM_PARAMS: Mutex<Vec<(crate::sys::PF_Cmd, crate::sys::A_long)>> = Mutex::new(Vec::new());

	unsafe extern "C" fn entry_receiving_in_data(
		cmd: crate::sys::PF_Cmd,
		input: *mut crate::sys::PF_InData,
		_: *mut crate::sys::PF_OutData,
		_: crate::sys::PF_ParamList,
		_: *mut crate::sys::PF_LayerDef,
		_: *mut std::ffi::c_void,
	) -> crate::sys::PF_Err {
		RECEIVED_NUM_PARAMS
			.lock()
			.unwrap()
			.push((cmd, unsafe { (*input).num_params }));
		crate::sys::PF_Err_NONE
	}

	#[test]
	fn the_entry_point_receives_num_params_only_during_params_setup() {
		RECEIVED_NUM_PARAMS.lock().unwrap().clear();
		let mut instance = unsafe { crate::Host::get().entry_loader(entry_receiving_in_data) }
			.size(16, 16)
			.load()
			.unwrap();
		instance.render_with(crate::RenderPath::Smart).unwrap();
		instance.render_with(crate::RenderPath::Legacy).unwrap();
		drop(instance);
		let received = RECEIVED_NUM_PARAMS.lock().unwrap().clone();
		assert!(!received.is_empty(), "the lifecycle alone must reach the entry point");
		for (cmd, num_params) in received {
			let expected = if cmd == crate::sys::PF_Cmd_PARAMS_SETUP { 1 } else { 0 };
			assert_eq!(num_params, expected, "command {cmd}");
		}
	}
}
