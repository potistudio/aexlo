use std::{
	collections::HashMap,
	path::{Path, PathBuf},
	sync::{Mutex, OnceLock},
};

use super::{InstanceCore, PluginEntryPoint, PluginInstance};
use crate::error::PluginLoadError;

/// A loaded plugin binary kept mapped for the lifetime of the process.
///
/// After Effects never unloads a plugin while running, and plugins whose
/// background threads or static state outlive `PF_Cmd_GLOBAL_SETDOWN` crash if
/// their binary is unmapped. Caching by canonical path also avoids accumulating
/// OS loader reference counts when the same plugin is instantiated repeatedly.
struct LoadedLibrary {
	_library: libloading::Library,
	entry_point: PluginEntryPoint,
}

static LOADED_LIBRARIES: OnceLock<Mutex<HashMap<PathBuf, LoadedLibrary>>> = OnceLock::new();

fn load_entry_point(path: &Path) -> Result<PluginEntryPoint, PluginLoadError> {
	let cache = LOADED_LIBRARIES.get_or_init(|| Mutex::new(HashMap::new()));
	let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());

	if let Some(loaded) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
		return Ok(loaded.entry_point);
	}

	// SAFETY: loading a dynamic library is inherently unsafe; the plugin is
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

	let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
	let loaded = guard.entry(key).or_insert(LoadedLibrary {
		_library: lib,
		entry_point,
	});
	Ok(loaded.entry_point)
}

fn setup(path: Option<PathBuf>, entry_point: PluginEntryPoint) -> Result<PluginInstance, PluginLoadError> {
	let mut core = InstanceCore::new(path, entry_point);
	core.global_setup()?;

	// `GLOBAL_SETUP` succeeded, so `PluginInstance::drop` owns `GLOBAL_SETDOWN`
	// from here on even if a later setup command fails.
	let mut instance = PluginInstance { core };
	instance.core.params_setup()?;

	Ok(instance)
}

/// Options controlling how a plugin is loaded and initialized.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadOptions {}

impl PluginInstance {
	/// Loads a plugin at `path` with default [`LoadOptions`].
	///
	/// Loaded plugin binaries stay mapped for the lifetime of the process,
	/// matching After Effects.
	///
	/// # Errors
	/// Returns a [`PluginLoadError`] if the plugin cannot be found or loaded,
	/// the entry point symbol cannot be resolved, or a setup command fails.
	pub fn load(path: impl AsRef<Path>) -> Result<Self, PluginLoadError> {
		Self::load_with(path, LoadOptions::default())
	}

	/// Loads a plugin at `path` with `options`.
	///
	/// Loaded plugin binaries stay mapped for the lifetime of the process,
	/// matching After Effects.
	///
	/// # Errors
	/// Returns a [`PluginLoadError`] if the plugin cannot be found or loaded,
	/// the entry point symbol cannot be resolved, or a setup command fails.
	pub fn load_with(path: impl AsRef<Path>, _options: LoadOptions) -> Result<Self, PluginLoadError> {
		let path = path.as_ref();
		if !path.exists() {
			return Err(PluginLoadError::NotFound {
				path: path.to_path_buf(),
			});
		}

		let entry_point = load_entry_point(path)?;
		setup(Some(path.to_path_buf()), entry_point)
	}

	#[cfg(test)]
	pub(super) unsafe fn from_entry(entry: PluginEntryPoint) -> Result<Self, PluginLoadError> {
		// SAFETY: caller upholds `from_entry_with`'s contract.
		unsafe { Self::from_entry_with(entry, LoadOptions::default()) }
	}

	#[cfg(test)]
	pub(super) unsafe fn from_entry_with(
		entry: PluginEntryPoint,
		_options: LoadOptions,
	) -> Result<Self, PluginLoadError> {
		setup(None, entry)
	}
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use super::*;

	#[test]
	#[cfg(target_os = "macos")]
	fn reloading_plugin_reuses_cached_library() {
		let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
			.parent()
			.unwrap()
			.parent()
			.unwrap()
			.join("fixtures/plugins/macos/SDK_Noise.plugin/Contents/MacOS/SDK_Noise");
		if !path.exists() {
			return;
		}

		let first = PluginInstance::load(&path).expect("first load should succeed");
		let first_entry = first.core.entry_point as usize;
		drop(first);

		let second = PluginInstance::load(&path).expect("second load should succeed");
		assert_eq!(second.core.entry_point as usize, first_entry);
	}
}
