use std::path::Path;

use crate::{
	error::PluginLoadError,
	instance::{PluginEntryPoint, PluginInstance},
};

/// Options controlling how a plugin is loaded and initialized.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadOptions {
	/// Keeps the dynamic library mapped in memory when the [`PluginInstance`] is dropped.
	pub keep_loaded: bool,
}

impl PluginInstance {
	/// Loads a plugin binary at `path` with default [`LoadOptions`] and runs `PF_Cmd_GLOBAL_SETUP`.
	///
	/// # Errors
	/// Returns a [`PluginLoadError`] if the binary cannot be found or loaded, the entry point
	/// symbol cannot be resolved, or a setup command fails.
	pub fn load(path: impl AsRef<Path>) -> Result<Self, PluginLoadError> {
		Self::load_with(path, LoadOptions::default())
	}

	/// Loads a plugin binary at `path` with `options` and runs `PF_Cmd_GLOBAL_SETUP`.
	///
	/// # Errors
	/// Returns a [`PluginLoadError`] if the binary cannot be found or loaded, the entry point
	/// symbol cannot be resolved, or a setup command fails.
	pub fn load_with(path: impl AsRef<Path>, options: LoadOptions) -> Result<Self, PluginLoadError> {
		let path = path.as_ref();
		if !path.exists() {
			return Err(PluginLoadError::NotFound {
				path: path.to_path_buf(),
			});
		}

		// SAFETY: loading a dynamic library is inherently unsafe; the plugin binary is
		// expected to be a valid shared library for this platform.
		let lib = unsafe { libloading::Library::new(path) }.map_err(|error| PluginLoadError::LoadFailed {
			path: path.to_path_buf(),
			error: error.to_string(),
		})?;
		// SAFETY: `EffectMain` follows the fixed After Effects `PluginEntryPoint` C ABI.
		let entry_point_symbol: libloading::Symbol<PluginEntryPoint> =
			unsafe { lib.get(c"EffectMain") }.map_err(|_| PluginLoadError::EntryPointNotFound {
				path: path.to_path_buf(),
				tried: vec!["EffectMain".to_string()],
			})?;
		let entry_point = *entry_point_symbol;

		let mut instance = Self::new(Some(path.to_path_buf()), Some(lib), entry_point, options.keep_loaded);
		instance.global_setup()?;

		Ok(instance)
	}

	/// Loads an in-process plugin entry point with default [`LoadOptions`] and runs `PF_Cmd_GLOBAL_SETUP`.
	///
	/// # Errors
	/// Returns a [`PluginLoadError`] if a setup command fails.
	///
	/// # Safety
	/// `entry` must be a valid After Effects effect entry point ABI-compatible with
	/// [`PluginEntryPoint`] and remain callable for the lifetime of the loaded instance.
	pub unsafe fn from_entry(entry: PluginEntryPoint) -> Result<Self, PluginLoadError> {
		// SAFETY: caller upholds `from_entry_with`'s contract.
		unsafe { Self::from_entry_with(entry, LoadOptions::default()) }
	}

	/// Loads an in-process plugin entry point with `options` and runs `PF_Cmd_GLOBAL_SETUP`.
	///
	/// # Errors
	/// Returns a [`PluginLoadError`] if a setup command fails.
	///
	/// # Safety
	/// `entry` must be a valid After Effects effect entry point ABI-compatible with
	/// [`PluginEntryPoint`] and remain callable for the lifetime of the loaded instance.
	pub unsafe fn from_entry_with(entry: PluginEntryPoint, options: LoadOptions) -> Result<Self, PluginLoadError> {
		let mut instance = Self::new(None, None, entry, options.keep_loaded);
		instance.global_setup()?;

		Ok(instance)
	}

	/// Loads an in-process plugin entry point given by raw function address with default [`LoadOptions`].
	///
	/// # Errors
	/// Returns a [`PluginLoadError`] if a setup command fails.
	///
	/// # Safety
	/// `addr` must be a valid, non-null address of a function ABI-compatible with
	/// [`PluginEntryPoint`] that remains callable for the lifetime of the loaded instance.
	pub unsafe fn from_entry_raw(addr: usize) -> Result<Self, PluginLoadError> {
		// SAFETY: caller upholds `from_entry_raw_with`'s contract.
		unsafe { Self::from_entry_raw_with(addr, LoadOptions::default()) }
	}

	/// Loads an in-process plugin entry point given by raw function address with `options`.
	///
	/// # Errors
	/// Returns a [`PluginLoadError`] if a setup command fails.
	///
	/// # Safety
	/// `addr` must be a valid, non-null address of a function ABI-compatible with
	/// [`PluginEntryPoint`] that remains callable for the lifetime of the loaded instance.
	pub unsafe fn from_entry_raw_with(addr: usize, options: LoadOptions) -> Result<Self, PluginLoadError> {
		// SAFETY: the caller guarantees `addr` is a valid `PluginEntryPoint` function address.
		let entry: PluginEntryPoint = unsafe { std::mem::transmute(addr) };
		// SAFETY: caller upholds `from_entry_with`'s contract.
		unsafe { Self::from_entry_with(entry, options) }
	}
}
