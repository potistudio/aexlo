use std::path::Path;

use crate::{
	error::PluginLoadError,
	instance::{PluginEntryPoint, PluginInstance},
};

#[derive(Debug)]
pub struct PluginLoader;

impl PluginLoader {
	pub fn load(path: impl AsRef<Path>) -> Result<PluginInstance, PluginLoadError> {
		let lib = unsafe { libloading::Library::new(path.as_ref()).unwrap() };
		let entry_point_symbol: libloading::Symbol<PluginEntryPoint> = unsafe { lib.get(c"EffectMain").unwrap() };
		let entry_point = *entry_point_symbol;

		Ok(PluginInstance {
			path: Some(path.as_ref().to_path_buf()),
			_library: Some(lib),
			entry_point,
		})
	}
}
