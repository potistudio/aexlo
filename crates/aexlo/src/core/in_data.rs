//! The pieces `PF_InData` is composed from, split by lifetime.
//!
//! After Effects hands the plugin a fresh `PF_InData` on every command. Rather
//! than keeping one mutable struct around, the host keeps its three sources
//! separately and assembles the struct right before each call:
//!
//! - [`HostInfo`]: the host's identity (version, app id, callbacks); immutable.
//! - [`EffectState`]: plugin-owned state carried across commands (`global_data`,
//!   `sequence_data`).
//! - [`RenderContext`]: the frame being processed (size, time, downsampling).

use crate::core::constants::{DEFAULT_HEIGHT, DEFAULT_WIDTH};
use crate::suites::layer::COMP_DURATION_SECONDS;
use crate::sys::*;
use std::ptr::null_mut;

const AE_VERSION_26_3_0: PF_SpecVersion = PF_SpecVersion { major: 13, minor: 29 };

/// Values that describe the host itself.
///
/// Fields are private and there are no setters: once built, the only thing
/// outside this module can do is hand it to [`compose`].
#[derive(Clone, Copy)]
pub(crate) struct HostInfo {
	version: PF_SpecVersion,
	serial_num: A_long,
	appl_id: A_long,
	what_cpu: A_long,
	inter: PF_InteractCallbacks,
}

impl HostInfo {
	pub fn new(inter: PF_InteractCallbacks) -> Self {
		Self {
			version: AE_VERSION_26_3_0,
			serial_num: -2147483648,
			appl_id: 1180193859,
			what_cpu: 3,
			inter,
		}
	}
}

/// Plugin-allocated handles that persist across commands.
///
/// Only the plugin (via [`EffectState::absorb`]) or an explicit
/// [`EffectState::reset_sequence`] can change them.
#[derive(Clone, Copy)]
pub(crate) struct EffectState {
	global_data: PF_Handle,
	sequence_data: PF_Handle,
}

impl Default for EffectState {
	fn default() -> Self {
		Self {
			global_data: null_mut(),
			sequence_data: null_mut(),
		}
	}
}

impl EffectState {
	/// Adopt any handle the plugin returned in `out_data`.
	pub fn absorb(&mut self, out_data: &PF_OutData) {
		if !out_data.global_data.is_null() {
			self.global_data = out_data.global_data;
		}
		if !out_data.sequence_data.is_null() {
			self.sequence_data = out_data.sequence_data;
		}
	}

	/// The `global_data` and `sequence_data` handles.
	pub fn handles(&self) -> (PF_Handle, PF_Handle) {
		(self.global_data, self.sequence_data)
	}

	/// Drop the sequence handle so the next `SEQUENCE_SETUP` allocates from scratch.
	pub fn reset_sequence(&mut self) {
		self.sequence_data = null_mut();
	}
}

/// The frame the next command operates on.
///
/// Changed only through its methods, so derived fields such as `extent_hint`
/// can't drift out of sync with the size.
#[derive(Clone, Copy)]
pub(crate) struct RenderContext {
	width: A_long,
	height: A_long,
	extent_hint: PF_UnionableRect,
	current_time: A_long,
	time_step: A_long,
	local_time_step: A_long,
	time_scale: A_u_long,
	field: PF_Field,
	downsample_x: PF_RationalScale,
	downsample_y: PF_RationalScale,
	pixel_aspect_ratio: PF_RationalScale,
	/// How long the effect's layer is, in layer time, when a project says.
	layer_duration: Option<crate::animation::TimePoint>,
}

impl Default for RenderContext {
	fn default() -> Self {
		let one = PF_RationalScale { num: 1, den: 1 };
		let mut ctx = Self {
			width: 0,
			height: 0,
			extent_hint: PF_UnionableRect {
				left: 0,
				top: 0,
				right: 0,
				bottom: 0,
			},
			// Frame 0 of a 30 fps comp. `time_scale` must be non-zero: plugins
			// divide by it to get seconds.
			current_time: 0,
			time_step: 1,
			local_time_step: 1,
			time_scale: 30,
			// Progressive frames. A field value makes field-aware effects treat
			// alternate scanlines as separate interlaced fields.
			field: PF_Field_FRAME,
			// Rational scales default to 1/1 to avoid division by zero.
			downsample_x: one,
			downsample_y: one,
			pixel_aspect_ratio: one,
			layer_duration: None,
		};
		ctx.set_size(DEFAULT_WIDTH as i32, DEFAULT_HEIGHT as i32);
		ctx
	}
}

impl RenderContext {
	/// Frame size in pixels (width, height).
	#[cfg(test)]
	pub fn size(&self) -> (A_long, A_long) {
		(self.width, self.height)
	}

	/// The frame's time as `(current_time, time_step, time_scale)`.
	pub fn time(&self) -> (A_long, A_long, A_u_long) {
		(self.current_time, self.time_step, self.time_scale)
	}

	/// Move to `current_time` in a comp whose frames are `time_step / time_scale`
	/// seconds long. The effect isn't time-remapped, so its local step matches.
	pub fn set_time(&mut self, current_time: A_long, time_step: A_long, time_scale: A_u_long) {
		self.current_time = current_time;
		self.time_step = time_step;
		self.local_time_step = time_step;
		self.time_scale = time_scale;
	}

	/// Say how long the effect's layer is, in layer time.
	pub fn set_layer_duration(&mut self, duration: Option<crate::animation::TimePoint>) {
		self.layer_duration = duration;
	}

	/// `in_data.total_time`: the layer's duration in units of `time_scale`.
	fn total_time(&self) -> A_long {
		let scale = i64::from(self.time_scale);
		let total = match self.layer_duration {
			// A layer played backwards is as long as forwards.
			Some(duration) => {
				let num = i128::from(duration.value()).abs() * i128::from(scale);
				let den = i128::from(duration.scale());
				i64::try_from((num + den / 2) / den).unwrap_or(i64::MAX)
			}
			None => i64::from(COMP_DURATION_SECONDS) * scale,
		};
		A_long::try_from(total).unwrap_or(A_long::MAX)
	}

	/// Tell the plugin the frame renders at `x` and `y` of full resolution.
	pub fn set_downsample(&mut self, x: crate::Downsample, y: crate::Downsample) {
		let scale = |d: crate::Downsample| PF_RationalScale {
			num: d.num() as A_long,
			den: d.den() as A_u_long,
		};
		self.downsample_x = scale(x);
		self.downsample_y = scale(y);
	}

	/// The factors set by [`Self::set_downsample`].
	pub fn downsample(&self) -> (crate::Downsample, crate::Downsample) {
		let factor = |s: PF_RationalScale| {
			// Only `set_downsample` writes the factors, and it takes `Downsample`s.
			crate::Downsample::new(s.num as u32, s.den).expect("the render context holds a valid downsample")
		};
		(factor(self.downsample_x), factor(self.downsample_y))
	}

	/// Set the frame size and cover it entirely with `extent_hint`.
	pub fn set_size(&mut self, width: i32, height: i32) {
		self.width = width;
		self.height = height;
		self.extent_hint = PF_UnionableRect {
			left: 0,
			top: 0,
			right: width,
			bottom: height,
		};
	}
}

/// What one call hands the plugin. `effect_ref` and `utils` point into the
/// calling instance and are valid only for the duration of the call; `pica`
/// is the process-wide suite, shared by every instance and never freed.
pub(crate) struct CallBindings {
	pub effect_ref: PF_ProgPtr,
	pub utils: *mut _PF_UtilCallbacks,
	pub pica: *mut SPBasicSuite,
	pub num_params: A_long,
}

/// The full-resolution length of `pixels` downsampled by `scale`, rounded to
/// the nearest pixel.
fn full_resolution(pixels: A_long, scale: PF_RationalScale) -> A_long {
	if scale.num == scale.den as A_long {
		return pixels;
	}
	let num = i64::from(scale.num).max(1);
	let full = (i64::from(pixels) * i64::from(scale.den) + num / 2) / num;
	A_long::try_from(full).unwrap_or(A_long::MAX)
}

/// Assemble the `PF_InData` handed to the plugin for one command.
pub(crate) fn compose(
	host: &HostInfo,
	effect: &EffectState,
	render: &RenderContext,
	bindings: CallBindings,
) -> PF_InData {
	// SAFETY: `PF_InData` is a plain C struct (integers, raw pointers, unions of those), for which all-zero bytes are a valid value.
	let mut in_data = unsafe { std::mem::zeroed::<PF_InData>() };

	in_data.version = host.version;
	in_data.serial_num = host.serial_num;
	in_data.appl_id = host.appl_id;
	in_data.what_cpu = host.what_cpu;
	in_data.inter = host.inter;

	in_data.global_data = effect.global_data;
	in_data.sequence_data = effect.sequence_data;

	// The source layer at full resolution: the SDK guide lists these as not
	// affected by downsampling, unlike the layers' own sizes.
	in_data.width = full_resolution(render.width, render.downsample_x);
	in_data.height = full_resolution(render.height, render.downsample_y);
	in_data.extent_hint = render.extent_hint;
	in_data.current_time = render.current_time;
	in_data.time_step = render.time_step;
	in_data.local_time_step = render.local_time_step;
	in_data.time_scale = render.time_scale;
	// The layer is as long as the one the AEGP suites report. Plugins divide by
	// this (transitions, for their progress), so it must not be zero.
	in_data.total_time = render.total_time();
	in_data.field = render.field;
	in_data.downsample_x = render.downsample_x;
	in_data.downsample_y = render.downsample_y;
	in_data.pixel_aspect_ratio = render.pixel_aspect_ratio;

	in_data.effect_ref = bindings.effect_ref;
	in_data.utils = bindings.utils;
	in_data.pica_basicP = bindings.pica;
	in_data.num_params = bindings.num_params;

	in_data
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn total_time_is_the_synthetic_layer_duration() {
		let host = HostInfo::new(crate::host::interact::create_interact_callbacks());
		let mut render = RenderContext::default();
		let total_time = |render: &RenderContext| {
			let bindings = CallBindings {
				effect_ref: null_mut(),
				utils: null_mut(),
				pica: null_mut(),
				num_params: 1,
			};
			compose(&host, &EffectState::default(), render, bindings).total_time
		};
		assert_eq!(total_time(&render), COMP_DURATION_SECONDS * 30);
		render.set_time(0, 1001, 24000);
		assert_eq!(total_time(&render), COMP_DURATION_SECONDS * 24000);
		render.set_time(0, 1, A_long::MAX as A_u_long);
		assert_eq!(total_time(&render), A_long::MAX, "saturates rather than wrapping");
	}

	#[test]
	fn downsample_reaches_in_data_and_keeps_the_full_resolution_size() {
		let host = HostInfo::new(crate::host::interact::create_interact_callbacks());
		let in_data = |render: &RenderContext| {
			let bindings = CallBindings {
				effect_ref: null_mut(),
				utils: null_mut(),
				pica: null_mut(),
				num_params: 1,
			};
			compose(&host, &EffectState::default(), render, bindings)
		};
		let mut render = RenderContext::default();
		render.set_size(961, 540);
		let full = in_data(&render);
		assert_eq!((full.downsample_x.num, full.downsample_x.den), (1, 1));
		assert_eq!((full.width, full.height), (961, 540));

		let half = crate::Downsample::new(1, 2).unwrap();
		let third = crate::Downsample::new(1, 3).unwrap();
		render.set_downsample(half, third);
		assert_eq!(render.downsample(), (half, third));
		let reduced = in_data(&render);
		assert_eq!((reduced.downsample_x.num, reduced.downsample_x.den), (1, 2));
		assert_eq!((reduced.downsample_y.num, reduced.downsample_y.den), (1, 3));
		assert_eq!(
			(reduced.width, reduced.height),
			(1922, 1620),
			"the source layer at full resolution"
		);
		assert_eq!(reduced.extent_hint.right, 961, "the extent stays in the frame's pixels");

		render.set_downsample(crate::Downsample::new(2, 3).unwrap(), crate::Downsample::FULL);
		assert_eq!(in_data(&render).width, 1442, "961 * 3 / 2, rounded");
	}
}
