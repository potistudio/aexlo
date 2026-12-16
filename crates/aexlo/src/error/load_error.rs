use std::{fmt::Display, path::PathBuf};

use after_effects_sys::PF_Err;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginSetupStage {
	PiplLoad,
	GlobalSetup,
	ParamsSetup,
	SequenceSetup,
}

#[derive(Debug)]
pub enum PluginLoadError {
	NotFound { path: PathBuf },
	EntryPointNotFound { path: PathBuf, tried: Vec<String> },
	SetupFailed { stage: PluginSetupStage, code: PF_Err },
	LoadFailed { path: PathBuf, error: String },
}

impl Display for PluginLoadError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			PluginLoadError::NotFound { path } => write!(f, "Plugin not found at path: {:?}", path),
			PluginLoadError::EntryPointNotFound { path, tried } => write!(
				f,
				"Entry point not found in plugin at path: {:?}. Tried symbols: {:?}",
				path, tried
			),
			PluginLoadError::SetupFailed { stage, code } => {
				write!(f, "Plugin setup failed at stage {:?} with error code: {}", stage, code)
			}
			PluginLoadError::LoadFailed { path, error } => {
				write!(f, "Plugin load failed for path {:?} with error: {}", path, error)
			}
		}
	}
}

impl std::error::Error for PluginLoadError {}
