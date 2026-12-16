use std::fmt::Display;

#[derive(Debug)]
pub enum PluginRuntimeError {
	Failed,
}

impl Display for PluginRuntimeError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			PluginRuntimeError::Failed => write!(f, "Plugin runtime error: Failed"),
		}
	}
}

impl std::error::Error for PluginRuntimeError {}
