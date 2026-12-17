use std::fmt::Display;

use crate::ParamKind;

#[derive(Debug)]
pub enum PluginRuntimeError {
	Failed,
	ParamIndexOutOfBounds {
		index: usize,
		count: usize,
	},
	ParamTypeMismatch {
		index: usize,
		expected: ParamKind,
		actual: ParamKind,
	},
}

impl Display for PluginRuntimeError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::Failed => write!(f, "Plugin runtime error: Failed"),
			Self::ParamIndexOutOfBounds { index, count } => {
				write!(
					f,
					"Parameter index {index} is out of bounds (the plugin has {count} parameters)"
				)
			}
			Self::ParamTypeMismatch {
				index,
				expected,
				actual,
			} => write!(f, "Parameter {index} is {expected:?} but the value is {actual:?}"),
		}
	}
}

impl std::error::Error for PluginRuntimeError {}
