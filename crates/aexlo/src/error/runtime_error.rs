use std::fmt::Display;

use after_effects_sys::PF_Err;

use crate::ParamKind;

#[derive(Debug)]
pub enum PluginRuntimeError {
	/// The plugin rejected a command with this `PF_Err`.
	Failed {
		/// The error code the plugin returned for the command.
		code: PF_Err,
	},
	/// A command caught a panic in one of aexlo's callbacks; the instance
	/// refuses further plugin calls, including setdown on drop (crash
	/// strategy, docs/crash.md §4).
	Poisoned,
	/// The plugin left a `return_msg` that is not terminated text.
	UnreadableMessage,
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
			Self::Failed { code } => write!(f, "The plugin failed the command with error code {code}"),
			Self::Poisoned => write!(
				f,
				"The instance is poisoned by an earlier panic and runs no further commands"
			),
			Self::UnreadableMessage => write!(f, "The plugin left a message that is not readable text"),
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
