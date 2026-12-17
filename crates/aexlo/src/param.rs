//! Parameter definitions and values, as a plugin declares them and as the
//! embedding application sets them.

// `after_effects_sys` generates `u32` constants on macOS/Linux and `i32` on Windows.
#![allow(clippy::unnecessary_cast)]

use std::{
	ffi::{CStr, CString},
	fmt,
	ptr::null,
};

use after_effects_sys::{
	A_char, PF_Fixed, PF_Param_ANGLE, PF_Param_ARBITRARY_DATA, PF_Param_BUTTON, PF_Param_CHECKBOX, PF_Param_COLOR,
	PF_Param_CUSTOM, PF_Param_FIX_SLIDER, PF_Param_FLOAT_SLIDER, PF_Param_GROUP_END, PF_Param_GROUP_START,
	PF_Param_LAYER, PF_Param_NO_DATA, PF_Param_PATH, PF_Param_POINT, PF_Param_POINT_3D, PF_Param_POPUP,
	PF_Param_RESERVED, PF_Param_RESERVED2, PF_Param_RESERVED3, PF_Param_SLIDER, PF_ParamDef, PF_ParamType, PF_Pixel,
};
use bitflags::bitflags;

use crate::{animation::Track, time::TimePoint};

/// An opaque layer chosen by the embedding application.
///
/// It is the identity a layer parameter holds ([`ParamValue::Layer`]); aexlo
/// itself only carries the value and never dereferences it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LayerId(u64);

impl LayerId {
	/// A layer identity from a value the embedding application chose.
	#[must_use]
	pub const fn new(value: u64) -> Self {
		Self(value)
	}

	/// The value this identity was made with.
	#[must_use]
	pub const fn get(self) -> u64 {
		self.0
	}
}

/// The declared type of a plugin parameter (`PF_ParamType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParamKind {
	/// `PF_Param_RESERVED`
	Reserved,
	/// `PF_Param_LAYER` - index 0 is the effect's own input layer.
	Layer,
	/// `PF_Param_SLIDER` - an integer slider ([`ParamValue::Slider`]).
	Slider,
	/// `PF_Param_FIX_SLIDER` - a 16.16 fixed-point slider ([`ParamValue::Fixed`]).
	FixedSlider,
	/// `PF_Param_ANGLE` - an angle ([`ParamValue::Angle`]).
	Angle,
	/// `PF_Param_CHECKBOX` - a toggle ([`ParamValue::Checkbox`]).
	Checkbox,
	/// `PF_Param_COLOR` - an 8-bit color ([`ParamValue::Color`]).
	Color,
	/// `PF_Param_POINT` - a 2D point ([`ParamValue::Point`]).
	Point,
	/// `PF_Param_POPUP` - a choice list ([`ParamValue::Popup`]).
	Popup,
	/// `PF_Param_CUSTOM` - a parameter drawn by the plugin's own UI.
	Custom,
	/// `PF_Param_NO_DATA` - a parameter with a UI but no value.
	NoData,
	/// `PF_Param_FLOAT_SLIDER` - a floating-point slider ([`ParamValue::Float`]).
	FloatSlider,
	/// `PF_Param_ARBITRARY_DATA` - plugin-defined data the host stores opaquely.
	ArbitraryData,
	/// `PF_Param_PATH` - a mask selector ([`ParamValue::Path`]).
	Path,
	/// `PF_Param_GROUP_START` - the following parameters, up to the matching
	/// [`ParamKind::GroupEnd`], form a twirl-down group named after this one.
	GroupStart,
	/// `PF_Param_GROUP_END` - closes the group opened by the matching
	/// [`ParamKind::GroupStart`].
	GroupEnd,
	/// `PF_Param_BUTTON` - a push button.
	Button,
	/// `PF_Param_RESERVED2`
	Reserved2,
	/// `PF_Param_RESERVED3`
	Reserved3,
	/// `PF_Param_POINT_3D` - a 3D point ([`ParamValue::Point3D`]).
	Point3D,
	/// Any other `PF_ParamType` value.
	Other(i32),
}

impl ParamKind {
	pub(crate) fn from_sys(kind: PF_ParamType) -> Self {
		#[allow(non_upper_case_globals)]
		match kind {
			PF_Param_RESERVED => Self::Reserved,
			PF_Param_LAYER => Self::Layer,
			PF_Param_SLIDER => Self::Slider,
			PF_Param_FIX_SLIDER => Self::FixedSlider,
			PF_Param_ANGLE => Self::Angle,
			PF_Param_CHECKBOX => Self::Checkbox,
			PF_Param_COLOR => Self::Color,
			PF_Param_POINT => Self::Point,
			PF_Param_POPUP => Self::Popup,
			PF_Param_CUSTOM => Self::Custom,
			PF_Param_NO_DATA => Self::NoData,
			PF_Param_FLOAT_SLIDER => Self::FloatSlider,
			PF_Param_ARBITRARY_DATA => Self::ArbitraryData,
			PF_Param_PATH => Self::Path,
			PF_Param_GROUP_START => Self::GroupStart,
			PF_Param_GROUP_END => Self::GroupEnd,
			PF_Param_BUTTON => Self::Button,
			PF_Param_RESERVED2 => Self::Reserved2,
			PF_Param_RESERVED3 => Self::Reserved3,
			PF_Param_POINT_3D => Self::Point3D,
			other => Self::Other(other),
		}
	}

	/// Whether this kind carries a [`ParamValue`].
	#[must_use]
	pub const fn has_value(self) -> bool {
		matches!(
			self,
			Self::Layer
				| Self::Slider
				| Self::FixedSlider
				| Self::Angle
				| Self::Checkbox
				| Self::Color
				| Self::Point
				| Self::Popup
				| Self::FloatSlider
				| Self::Path
				| Self::Point3D
		)
	}
}

bitflags! {
	/// `PF_ParamFlags`: behavior a plugin declares for a parameter.
	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
	pub struct ParamFlags: u32 {
		/// `PF_ParamFlag_CANNOT_TIME_VARY`
		const CANNOT_TIME_VARY = after_effects_sys::PF_ParamFlag_CANNOT_TIME_VARY as u32;
		/// `PF_ParamFlag_CANNOT_INTERP`
		const CANNOT_INTERP = after_effects_sys::PF_ParamFlag_CANNOT_INTERP as u32;
		/// `PF_ParamFlag_COLLAPSE_TWIRLY`
		const COLLAPSE_TWIRLY = after_effects_sys::PF_ParamFlag_COLLAPSE_TWIRLY as u32;
		/// `PF_ParamFlag_START_COLLAPSED` (the same bit as [`Self::COLLAPSE_TWIRLY`]).
		const START_COLLAPSED = after_effects_sys::PF_ParamFlag_START_COLLAPSED as u32;
		/// `PF_ParamFlag_SUPERVISE`
		const SUPERVISE = after_effects_sys::PF_ParamFlag_SUPERVISE as u32;
		/// `PF_ParamFlag_USE_VALUE_FOR_OLD_PROJECTS`
		const USE_VALUE_FOR_OLD_PROJECTS = after_effects_sys::PF_ParamFlag_USE_VALUE_FOR_OLD_PROJECTS as u32;
		/// `PF_ParamFlag_LAYER_PARAM_IS_TRACKMATTE` (the same bit as
		/// [`Self::USE_VALUE_FOR_OLD_PROJECTS`]).
		const LAYER_PARAM_IS_TRACKMATTE = after_effects_sys::PF_ParamFlag_LAYER_PARAM_IS_TRACKMATTE as u32;
		/// `PF_ParamFlag_EXCLUDE_FROM_HAVE_INPUTS_CHANGED`
		const EXCLUDE_FROM_HAVE_INPUTS_CHANGED =
			after_effects_sys::PF_ParamFlag_EXCLUDE_FROM_HAVE_INPUTS_CHANGED as u32;
		/// `PF_ParamFlag_SKIP_REVEAL_WHEN_UNHIDDEN`
		const SKIP_REVEAL_WHEN_UNHIDDEN = after_effects_sys::PF_ParamFlag_SKIP_REVEAL_WHEN_UNHIDDEN as u32;
	}
}

bitflags! {
	/// `PF_ParamUIFlags`: how the host draws a parameter.
	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
	pub struct ParamUiFlags: u32 {
		/// `PF_PUI_TOPIC`
		const TOPIC = after_effects_sys::PF_PUI_TOPIC as u32;
		/// `PF_PUI_CONTROL`
		const CONTROL = after_effects_sys::PF_PUI_CONTROL as u32;
		/// `PF_PUI_STD_CONTROL_ONLY`
		const STD_CONTROL_ONLY = after_effects_sys::PF_PUI_STD_CONTROL_ONLY as u32;
		/// `PF_PUI_NO_ECW_UI`
		const NO_ECW_UI = after_effects_sys::PF_PUI_NO_ECW_UI as u32;
		/// `PF_PUI_ECW_SEPARATOR`
		const ECW_SEPARATOR = after_effects_sys::PF_PUI_ECW_SEPARATOR as u32;
		/// `PF_PUI_DISABLED`
		const DISABLED = after_effects_sys::PF_PUI_DISABLED as u32;
		/// `PF_PUI_DONT_ERASE_TOPIC`
		const DONT_ERASE_TOPIC = after_effects_sys::PF_PUI_DONT_ERASE_TOPIC as u32;
		/// `PF_PUI_DONT_ERASE_CONTROL`
		const DONT_ERASE_CONTROL = after_effects_sys::PF_PUI_DONT_ERASE_CONTROL as u32;
		/// `PF_PUI_RADIO_BUTTON`
		const RADIO_BUTTON = after_effects_sys::PF_PUI_RADIO_BUTTON as u32;
		/// `PF_PUI_INVISIBLE`
		const INVISIBLE = after_effects_sys::PF_PUI_INVISIBLE as u32;
	}
}

/// A parameter value, in the units After Effects gives the plugin.
///
/// New parameter types get new variants, so matches need a wildcard arm.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ParamValue {
	/// `PF_Param_FLOAT_SLIDER` - a floating-point slider value.
	Float(f64),
	/// `PF_Param_FIX_SLIDER` - a fixed-point slider value (surfaced as `f32`).
	Fixed(f32),
	/// `PF_Param_SLIDER` - an integer slider value.
	Slider(i32),
	/// `PF_Param_CHECKBOX` - a boolean toggle.
	Checkbox(bool),
	/// `PF_Param_POPUP` - the selected 1-based choice index.
	Popup(i32),
	/// `PF_Param_ANGLE` - an angle in degrees.
	Angle(f32),
	/// `PF_Param_POINT` - a 2D point. After Effects stores it as 16.16 fixed
	/// point; aexlo gives it as pixels with the fractional part as `f32`.
	Point {
		/// Horizontal position.
		x: f32,
		/// Vertical position.
		y: f32,
	},
	/// `PF_Param_COLOR` - an 8-bit RGBA color.
	Color {
		/// Red, `0..=255`.
		red: u8,
		/// Green, `0..=255`.
		green: u8,
		/// Blue, `0..=255`.
		blue: u8,
		/// Alpha, `0..=255`.
		alpha: u8,
	},
	/// `PF_Param_PATH` - the selected mask (`0` for none).
	Path(u32),
	/// `PF_Param_POINT_3D` - a 3D point.
	Point3D {
		/// Horizontal position.
		x: f64,
		/// Vertical position.
		y: f64,
		/// Position along the comp's depth.
		z: f64,
	},
	/// `PF_Param_LAYER` - the layer linked to the parameter, or `None` for the
	/// parameter's "None" choice.
	Layer(Option<LayerId>),
}

impl ParamValue {
	/// The parameter kind this value can be set on.
	#[must_use]
	pub fn kind(&self) -> ParamKind {
		match self {
			Self::Float(_) => ParamKind::FloatSlider,
			Self::Fixed(_) => ParamKind::FixedSlider,
			Self::Slider(_) => ParamKind::Slider,
			Self::Checkbox(_) => ParamKind::Checkbox,
			Self::Popup(_) => ParamKind::Popup,
			Self::Angle(_) => ParamKind::Angle,
			Self::Point { .. } => ParamKind::Point,
			Self::Color { .. } => ParamKind::Color,
			Self::Path(_) => ParamKind::Path,
			Self::Point3D { .. } => ParamKind::Point3D,
			Self::Layer(_) => ParamKind::Layer,
		}
	}
}

/// Kind-specific attributes a plugin declared for a parameter.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub enum ParamAttributes {
	/// A parameter with no attributes beyond its value.
	#[default]
	None,
	/// `PF_Param_SLIDER`'s valid and displayed range.
	Slider {
		/// The values accepted as input.
		valid_min: i32,
		/// The values accepted as input.
		valid_max: i32,
		/// The ends of the slider the user drags.
		slider_min: i32,
		/// The ends of the slider the user drags.
		slider_max: i32,
	},
	/// `PF_Param_FIX_SLIDER`'s ranges and precision.
	FixedSlider {
		/// The values accepted as input.
		valid_min: f32,
		/// The values accepted as input.
		valid_max: f32,
		/// The ends of the slider the user drags.
		slider_min: f32,
		/// The ends of the slider the user drags.
		slider_max: f32,
		/// Digits after the decimal point.
		precision: i16,
	},
	/// `PF_Param_FLOAT_SLIDER`'s ranges and precision.
	FloatSlider {
		/// The values accepted as input.
		valid_min: f64,
		/// The values accepted as input.
		valid_max: f64,
		/// The ends of the slider the user drags.
		slider_min: f64,
		/// The ends of the slider the user drags.
		slider_max: f64,
		/// Digits after the decimal point.
		precision: i16,
	},
	/// `PF_Param_ANGLE`'s valid range.
	Angle {
		/// The values accepted as input.
		valid_min: f32,
		/// The values accepted as input.
		valid_max: f32,
	},
	/// `PF_Param_CHECKBOX`'s label beside the box.
	Checkbox {
		/// The plugin's label, if it gave one.
		label: Option<String>,
	},
	/// `PF_Param_POPUP`'s choices, in display order.
	Popup {
		/// The choices; a [`ParamValue::Popup`] of `1` selects the first.
		choices: Vec<String>,
	},
	/// `PF_Param_BUTTON`'s text on the button.
	Button {
		/// The plugin's label, if it gave one.
		label: Option<String>,
	},
	/// `PF_Param_POINT`'s bounds hint.
	Point {
		/// Whether the user is limited to the layer's bounds.
		restrict_bounds: bool,
	},
	/// `PF_Param_LAYER`
	Layer,
	/// `PF_Param_GROUP_START` or `PF_Param_GROUP_END`.
	Group,
	/// `PF_Param_PATH`
	Path,
	/// `PF_Param_ARBITRARY_DATA`'s plugin-defined id.
	ArbitraryData {
		/// The id the plugin uses in arbitrary-data callbacks.
		id: i16,
	},
}

/// A parameter a plugin declared during `PF_Cmd_PARAMS_SETUP`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ParamDef {
	name: String,
	kind: ParamKind,
	flags: ParamFlags,
	ui_flags: ParamUiFlags,
	ui_size: (u16, u16),
	default_value: Option<ParamValue>,
	attributes: ParamAttributes,
}

impl ParamDef {
	pub(crate) fn implicit_layer() -> Self {
		Self {
			name: String::new(),
			kind: ParamKind::Layer,
			flags: ParamFlags::empty(),
			ui_flags: ParamUiFlags::empty(),
			ui_size: (0, 0),
			default_value: Some(ParamValue::Layer(None)),
			attributes: ParamAttributes::Layer,
		}
	}

	/// The parameter's display name.
	#[must_use]
	pub fn name(&self) -> &str {
		&self.name
	}

	/// The parameter's type.
	#[must_use]
	pub const fn kind(&self) -> ParamKind {
		self.kind
	}

	/// The behavior flags the plugin declared.
	#[must_use]
	pub const fn flags(&self) -> ParamFlags {
		self.flags
	}

	/// The UI flags the plugin declared.
	#[must_use]
	pub const fn ui_flags(&self) -> ParamUiFlags {
		self.ui_flags
	}

	/// The custom control's declared size, in pixels; `(0, 0)` when the
	/// plugin left it to the host.
	#[must_use]
	pub const fn ui_size(&self) -> (u16, u16) {
		self.ui_size
	}

	/// The value the plugin declared for a newly applied effect.
	#[must_use]
	pub const fn default_value(&self) -> Option<&ParamValue> {
		self.default_value.as_ref()
	}

	/// Kind-specific attributes, such as slider ranges and popup choices.
	#[must_use]
	pub const fn attributes(&self) -> &ParamAttributes {
		&self.attributes
	}

	/// A popup's choices, in display order.
	#[must_use]
	pub fn choices(&self) -> &[String] {
		match &self.attributes {
			ParamAttributes::Popup { choices } => choices,
			_ => &[],
		}
	}

	/// A button's text on the button.
	#[must_use]
	pub fn button_label(&self) -> Option<&str> {
		match &self.attributes {
			ParamAttributes::Button { label } => label.as_deref(),
			_ => None,
		}
	}

	/// A checkbox's label, or a button's.
	#[must_use]
	pub fn label(&self) -> Option<&str> {
		match &self.attributes {
			ParamAttributes::Checkbox { label } | ParamAttributes::Button { label } => label.as_deref(),
			_ => None,
		}
	}

	/// A slider-like parameter's displayed range, when it has one.
	#[must_use]
	pub fn slider_range(&self) -> Option<(f64, f64)> {
		match &self.attributes {
			ParamAttributes::Slider {
				slider_min, slider_max, ..
			} => Some((f64::from(*slider_min), f64::from(*slider_max))),
			ParamAttributes::FixedSlider {
				slider_min, slider_max, ..
			} => Some((f64::from(*slider_min), f64::from(*slider_max))),
			ParamAttributes::FloatSlider {
				slider_min, slider_max, ..
			} => Some((*slider_min, *slider_max)),
			_ => None,
		}
	}
}

/// A captured parameter definition and the state that starts it.
pub(crate) struct CapturedParam {
	pub(crate) def: ParamDef,
	pub(crate) raw: PF_ParamDef,
	pub(crate) value: Option<ParamValue>,
	pub(crate) label: Option<CString>,
}

/// Copy the definition a plugin passed to `add_param` while its strings are
/// still alive.
///
/// # Safety
/// `raw` is a valid `PF_ParamDef` for the duration of this call, and its
/// `param_type` selects the union member the plugin filled in.
pub(crate) unsafe fn capture(raw: PF_ParamDef) -> CapturedParam {
	let kind = ParamKind::from_sys(raw.param_type);
	let name = c_chars_to_string(&raw.name_do_not_use_directly);
	let label = match kind {
		ParamKind::Checkbox => unsafe { c_string(raw.u.bd.u.nameptr) },
		ParamKind::Popup => unsafe { c_string(raw.u.pd.u.namesptr) },
		ParamKind::Button => unsafe { c_string(raw.u.button_d.u.namesptr) },
		_ => None,
	};
	let attributes = attributes_of(&raw, kind, label.as_deref());
	let value = default_value_of(&raw, kind);
	let mut raw = raw;
	// The plugin's label pointer only has to live for the add-param call; the
	// captured `CString` is what later commands point at.
	match kind {
		ParamKind::Checkbox => raw.u.bd.u.nameptr = null(),
		ParamKind::Popup => raw.u.pd.u.namesptr = null(),
		ParamKind::Button => raw.u.button_d.u.namesptr = null(),
		_ => {}
	}

	CapturedParam {
		def: ParamDef {
			name,
			kind,
			flags: ParamFlags::from_bits_retain(raw.flags as u32),
			ui_flags: ParamUiFlags::from_bits_retain(raw.ui_flags as u32),
			ui_size: (raw.ui_width.max(0) as u16, raw.ui_height.max(0) as u16),
			default_value: value.clone(),
			attributes,
		},
		raw,
		value,
		label,
	}
}

fn attributes_of(raw: &PF_ParamDef, kind: ParamKind, label: Option<&CStr>) -> ParamAttributes {
	match kind {
		ParamKind::Slider => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.sd };
			ParamAttributes::Slider {
				valid_min: d.valid_min,
				valid_max: d.valid_max,
				slider_min: d.slider_min,
				slider_max: d.slider_max,
			}
		}
		ParamKind::FixedSlider => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.fd };
			ParamAttributes::FixedSlider {
				valid_min: fixed_to_f32(d.valid_min),
				valid_max: fixed_to_f32(d.valid_max),
				slider_min: fixed_to_f32(d.slider_min),
				slider_max: fixed_to_f32(d.slider_max),
				precision: d.precision,
			}
		}
		ParamKind::FloatSlider => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.fs_d };
			ParamAttributes::FloatSlider {
				valid_min: f64::from(d.valid_min),
				valid_max: f64::from(d.valid_max),
				slider_min: f64::from(d.slider_min),
				slider_max: f64::from(d.slider_max),
				precision: d.precision,
			}
		}
		ParamKind::Angle => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.ad };
			ParamAttributes::Angle {
				valid_min: fixed_to_f32(d.valid_min),
				valid_max: fixed_to_f32(d.valid_max),
			}
		}
		ParamKind::Checkbox => ParamAttributes::Checkbox {
			label: label.map(|label| label.to_string_lossy().trim().to_string()),
		},
		ParamKind::Popup => ParamAttributes::Popup {
			choices: label
				.map(|label| split_choices(&label.to_string_lossy()))
				.unwrap_or_default(),
		},
		ParamKind::Button => ParamAttributes::Button {
			label: label
				.map(|label| label.to_string_lossy().trim().to_string())
				.filter(|label| !label.is_empty()),
		},
		ParamKind::Point => {
			// SAFETY: `kind` came from `raw.param_type`.
			ParamAttributes::Point {
				restrict_bounds: unsafe { raw.u.td }.restrict_bounds != 0,
			}
		}
		ParamKind::Layer => ParamAttributes::Layer,
		ParamKind::GroupStart | ParamKind::GroupEnd => ParamAttributes::Group,
		ParamKind::Path => ParamAttributes::Path,
		ParamKind::ArbitraryData => {
			// SAFETY: `kind` came from `raw.param_type`.
			ParamAttributes::ArbitraryData {
				id: unsafe { raw.u.arb_d }.id,
			}
		}
		_ => ParamAttributes::None,
	}
}

fn default_value_of(raw: &PF_ParamDef, kind: ParamKind) -> Option<ParamValue> {
	match kind {
		ParamKind::Layer => Some(ParamValue::Layer(None)),
		_ => value_of(raw, kind, true),
	}
}

/// Read a value out of a parameter definition, either its declared default
/// (`default`) or its current value.
fn value_of(raw: &PF_ParamDef, kind: ParamKind, default: bool) -> Option<ParamValue> {
	match kind {
		ParamKind::Slider => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.sd };
			Some(ParamValue::Slider(if default { d.dephault } else { d.value }))
		}
		ParamKind::FixedSlider => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.fd };
			Some(ParamValue::Fixed(fixed_to_f32(if default {
				d.dephault
			} else {
				d.value
			})))
		}
		ParamKind::FloatSlider => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.fs_d };
			Some(ParamValue::Float(if default { f64::from(d.dephault) } else { d.value }))
		}
		ParamKind::Angle => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.ad };
			Some(ParamValue::Angle(fixed_to_f32(if default {
				d.dephault
			} else {
				d.value
			})))
		}
		ParamKind::Checkbox => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.bd };
			Some(ParamValue::Checkbox(
				(if default { i32::from(d.dephault) } else { d.value }) != 0,
			))
		}
		ParamKind::Color => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.cd };
			let pixel = if default { d.dephault } else { d.value };
			Some(ParamValue::Color {
				red: pixel.red,
				green: pixel.green,
				blue: pixel.blue,
				alpha: pixel.alpha,
			})
		}
		ParamKind::Point => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.td };
			let (x, y) = if default {
				(d.x_dephault, d.y_dephault)
			} else {
				(d.x_value, d.y_value)
			};
			Some(ParamValue::Point {
				x: fixed_to_f32(x),
				y: fixed_to_f32(y),
			})
		}
		ParamKind::Popup => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.pd };
			Some(ParamValue::Popup(if default { i32::from(d.dephault) } else { d.value }))
		}
		ParamKind::Path => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.path_d };
			Some(ParamValue::Path(if default {
				#[allow(clippy::cast_sign_loss)]
				{
					d.dephault as u32
				}
			} else {
				d.path_id
			}))
		}
		ParamKind::Point3D => {
			// SAFETY: `kind` came from `raw.param_type`.
			let d = unsafe { raw.u.point3d_d };
			let (x, y, z) = if default {
				(d.x_dephault, d.y_dephault, d.z_dephault)
			} else {
				(d.x_value, d.y_value, d.z_value)
			};
			Some(ParamValue::Point3D { x, y, z })
		}
		_ => None,
	}
}

/// Write `value` into the union of `raw`.
///
/// # Safety
/// `raw.param_type` must match `value.kind()`.
unsafe fn write_value(raw: &mut PF_ParamDef, value: &ParamValue) {
	match value {
		ParamValue::Float(v) => raw.u.fs_d.value = *v,
		ParamValue::Fixed(v) => raw.u.fd.value = f32_to_fixed(*v),
		ParamValue::Slider(v) => raw.u.sd.value = *v,
		ParamValue::Checkbox(v) => raw.u.bd.value = i32::from(*v),
		ParamValue::Popup(v) => raw.u.pd.value = *v,
		ParamValue::Angle(v) => raw.u.ad.value = f32_to_fixed(*v),
		ParamValue::Point { x, y } => {
			raw.u.td.x_value = f32_to_fixed(*x);
			raw.u.td.y_value = f32_to_fixed(*y);
		}
		ParamValue::Color {
			red,
			green,
			blue,
			alpha,
		} => {
			raw.u.cd.value = PF_Pixel {
				alpha: *alpha,
				red: *red,
				green: *green,
				blue: *blue,
			};
		}
		ParamValue::Path(id) => raw.u.path_d.path_id = *id,
		ParamValue::Point3D { x, y, z } => {
			raw.u.point3d_d.x_value = *x;
			raw.u.point3d_d.y_value = *y;
			raw.u.point3d_d.z_value = *z;
		}
		ParamValue::Layer(_) => {}
	}
}

/// Re-point a captured parameter's label strings at storage that outlives
/// the add-param call.
fn set_label(raw: &mut PF_ParamDef, label: &CString) {
	let ptr = label.as_ptr();
	match ParamKind::from_sys(raw.param_type) {
		ParamKind::Checkbox => raw.u.bd.u.nameptr = ptr,
		ParamKind::Popup => raw.u.pd.u.namesptr = ptr,
		ParamKind::Button => raw.u.button_d.u.namesptr = ptr,
		_ => {}
	}
}

fn split_choices(labels: &str) -> Vec<String> {
	labels
		.split('|')
		.map(str::trim)
		.filter(|choice| !choice.is_empty())
		.map(ToString::to_string)
		.collect()
}

fn c_chars_to_string(chars: &[A_char]) -> String {
	let end = chars.iter().position(|&c| c == 0).unwrap_or(chars.len());
	let bytes: Vec<u8> = chars[..end].iter().map(|&c| c as u8).collect();
	String::from_utf8_lossy(&bytes).trim().to_string()
}

/// # Safety
/// `ptr` must be null or a valid, NUL-terminated string for this call.
unsafe fn c_string(ptr: *const A_char) -> Option<CString> {
	if ptr.is_null() {
		return None;
	}
	// SAFETY: guaranteed by the caller.
	let text = unsafe { CStr::from_ptr(ptr) };
	Some(text.to_owned())
}

fn fixed_to_f32(value: PF_Fixed) -> f32 {
	#[allow(clippy::cast_precision_loss)]
	{
		(value as f32) / 65536.0
	}
}

fn f32_to_fixed(value: f32) -> PF_Fixed {
	#[allow(clippy::cast_possible_truncation)]
	{
		(value * 65536.0).round() as PF_Fixed
	}
}

/// One parameter's runtime, including the raw definition later passed back to
/// the plugin.
struct RawParam {
	raw: PF_ParamDef,
	label: Option<CString>,
}

/// Definitions, values and tracks for one loaded plugin.
///
/// Index 0 is always the implicit input layer, matching the `params[]` array
/// the plugin receives.
pub(crate) struct ParamStore {
	defs: Vec<ParamDef>,
	values: Vec<Option<ParamValue>>,
	tracks: std::collections::BTreeMap<usize, Track<ParamValue>>,
	raws: Vec<RawParam>,
}

impl fmt::Debug for ParamStore {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("ParamStore")
			.field("defs", &self.defs)
			.field("values", &self.values)
			.field("tracks", &self.tracks)
			.finish_non_exhaustive()
	}
}

impl Default for ParamStore {
	fn default() -> Self {
		Self {
			defs: vec![ParamDef::implicit_layer()],
			values: vec![Some(ParamValue::Layer(None))],
			tracks: std::collections::BTreeMap::new(),
			raws: vec![RawParam {
				// SAFETY: `PF_ParamDef` is a C struct of integers, arrays and
				// pointers, for which all-zero bytes are valid.
				raw: unsafe { std::mem::zeroed() },
				label: None,
			}],
		}
	}
}

impl ParamStore {
	/// The declared parameters, index 0 being the input layer.
	pub(crate) fn defs(&self) -> &[ParamDef] {
		&self.defs
	}

	pub(crate) fn def(&self, index: usize) -> Option<&ParamDef> {
		self.defs.get(index)
	}

	pub(crate) fn len(&self) -> usize {
		self.defs.len()
	}

	/// Adopt a parameter the plugin added during `PF_Cmd_PARAMS_SETUP`.
	pub(crate) fn push(&mut self, captured: CapturedParam) {
		self.defs.push(captured.def);
		self.values.push(captured.value);
		self.raws.push(RawParam {
			raw: captured.raw,
			label: captured.label,
		});
	}

	/// The value at `time`: its track when it has one, else its constant.
	pub(crate) fn value_at(&self, index: usize, time: TimePoint) -> Option<ParamValue> {
		if let Some(track) = self.tracks.get(&index) {
			return Some(track.at(time));
		}
		self.values.get(index)?.clone()
	}

	pub(crate) fn set_value(&mut self, index: usize, value: ParamValue) {
		self.values[index] = Some(value);
		self.tracks.remove(&index);
	}

	pub(crate) fn set_track(&mut self, index: usize, track: Track<ParamValue>) {
		self.values[index] = Some(track.at(TimePoint::ZERO));
		self.tracks.insert(index, track);
	}

	pub(crate) fn track(&self, index: usize) -> Option<&Track<ParamValue>> {
		self.tracks.get(&index)
	}

	/// A raw definition with the value at `time` written into it, ready to
	/// hand back through `PF_CHECKOUT_PARAM`.
	pub(crate) fn raw_at(&self, index: usize, time: TimePoint) -> Option<PF_ParamDef> {
		let raw = &self.raws.get(index)?;
		let mut def = raw.raw;
		if let Some(value) = self.value_at(index, time) {
			// SAFETY: the captured raw definition keeps its declared type.
			unsafe { write_value(&mut def, &value) };
		}
		if let Some(label) = &raw.label {
			set_label(&mut def, label);
		}
		Some(def)
	}
}

/// The `params[]` array handed to the plugin for one command.
///
/// The definitions are owned here so a plugin can write into them during the
/// call; [`ParamStore::block_at`] copies the current value at `time` first.
pub(crate) struct ParamBlock {
	defs: Vec<PF_ParamDef>,
	ptrs: Vec<*mut PF_ParamDef>,
}

impl ParamBlock {
	/// The array to pass as `EffectMain`'s `params` argument.
	pub(crate) fn as_mut_ptr(&mut self) -> *mut *mut PF_ParamDef {
		self.ptrs.as_mut_ptr()
	}

	/// The definitions the plugin may have written to.
	pub(crate) fn defs(&self) -> &[PF_ParamDef] {
		&self.defs
	}
}

impl ParamStore {
	/// Build the `params[]` array at `time`.
	pub(crate) fn block_at(&self, time: TimePoint) -> ParamBlock {
		let mut defs: Vec<PF_ParamDef> = (0..self.len()).filter_map(|index| self.raw_at(index, time)).collect();
		let ptrs = defs.iter_mut().map(std::ptr::from_mut).collect();
		ParamBlock { defs, ptrs }
	}

	/// Read a value back out of a definition a plugin may have written to.
	pub(crate) fn value_from_raw(&self, index: usize, raw: &PF_ParamDef) -> Option<ParamValue> {
		let def = self.def(index)?;
		value_of(raw, def.kind(), false)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn zeroed() -> PF_ParamDef {
		// SAFETY: all-zero bytes are a valid `PF_ParamDef`.
		unsafe { std::mem::zeroed() }
	}

	#[test]
	fn captures_a_slider_and_its_default() {
		let mut raw = zeroed();
		raw.param_type = PF_Param_SLIDER;
		raw.name_do_not_use_directly[..3].copy_from_slice(&[b'A' as A_char, b'B' as A_char, 0]);
		raw.flags = ParamFlags::SUPERVISE.bits() as _;
		raw.ui_width = 120;
		unsafe {
			raw.u.sd = after_effects_sys::PF_SliderDef {
				value: 99,
				dephault: 7,
				valid_min: 0,
				valid_max: 10,
				slider_min: 1,
				slider_max: 9,
				..std::mem::zeroed()
			};
		}

		let captured = unsafe { capture(raw) };
		assert_eq!(captured.def.name(), "AB");
		assert_eq!(captured.def.kind(), ParamKind::Slider);
		assert_eq!(captured.def.flags(), ParamFlags::SUPERVISE);
		assert_eq!(captured.def.ui_size(), (120, 0));
		assert_eq!(captured.def.default_value(), Some(&ParamValue::Slider(7)));
		assert_eq!(captured.value, Some(ParamValue::Slider(7)));
		assert_eq!(captured.def.slider_range(), Some((1.0, 9.0)));
	}

	#[test]
	fn captures_popup_choices_as_owned_strings() {
		let mut raw = zeroed();
		raw.param_type = PF_Param_POPUP;
		let labels = CString::new("First | Second |Third").unwrap();
		unsafe {
			raw.u.pd = after_effects_sys::PF_PopupDef {
				dephault: 2,
				..std::mem::zeroed()
			};
			raw.u.pd.u.namesptr = labels.as_ptr();
		}

		let captured = unsafe { capture(raw) };
		assert_eq!(captured.def.choices(), ["First", "Second", "Third"]);
		assert_eq!(captured.value, Some(ParamValue::Popup(2)));
		// The raw definition no longer points at the plugin's string.
		assert!(unsafe { captured.raw.u.pd.u.namesptr }.is_null());
	}

	#[test]
	fn store_starts_with_the_input_layer_and_rejects_nothing_yet() {
		let store = ParamStore::default();
		assert_eq!(store.len(), 1);
		assert_eq!(store.def(0).unwrap().kind(), ParamKind::Layer);
		assert_eq!(store.value_at(0, TimePoint::ZERO), Some(ParamValue::Layer(None)));
		assert_eq!(store.raw_at(0, TimePoint::ZERO).unwrap().param_type, PF_Param_LAYER);
		assert!(store.raw_at(1, TimePoint::ZERO).is_none());
	}
}
