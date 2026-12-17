//! Comp time, in the rational form After Effects hands to plugins.

use std::cmp::Ordering;

/// A point in comp time: `value / scale` seconds, one frame lasting
/// `step / scale` seconds.
///
/// These are `in_data.current_time`, `in_data.time_step` and `in_data.time_scale`
/// as the plugin sees them. Plugins divide by `step` and `scale`, so a [`Time`]
/// can only be built with both positive.
///
/// Equality and hashing compare the three fields as they are, not the instant
/// they describe: `1/2` and `2/4` seconds are different values. Use
/// [`Time::is_same_instant`] to compare instants.
///
/// ```
/// use aexlo::Time;
///
/// // Frame 48 of a 24 fps comp: two seconds in.
/// let t = Time::frame(48, 24);
/// assert_eq!(t.seconds(), 2.0);
///
/// // 29.97 fps: 1001 / 30000 seconds per frame.
/// let ntsc = Time::new(1001 * 10, 1001, 30000).unwrap();
/// assert_eq!(ntsc.seconds(), 10.0 * 1001.0 / 30000.0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Time {
	value: i32,
	step: i32,
	scale: u32,
}

impl Time {
	/// A time at `value / scale` seconds in a comp whose frames last
	/// `step / scale` seconds, or `None` unless both `step` and `scale` are
	/// positive.
	#[must_use]
	pub const fn new(value: i32, step: i32, scale: u32) -> Option<Self> {
		if step > 0 && scale > 0 {
			Some(Self { value, step, scale })
		} else {
			None
		}
	}

	/// Frame `frame` of a comp running at a whole `fps` frames per second.
	///
	/// # Panics
	/// If `fps` is zero.
	#[must_use]
	pub const fn frame(frame: i32, fps: u32) -> Self {
		assert!(fps > 0, "frame rate must be positive");
		Self {
			value: frame,
			step: 1,
			scale: fps,
		}
	}

	/// The time, in units of `1 / scale` seconds (`in_data.current_time`).
	#[must_use]
	pub const fn value(self) -> i32 {
		self.value
	}

	/// The duration of one frame, in units of `1 / scale` seconds
	/// (`in_data.time_step`). Always positive.
	#[must_use]
	pub const fn step(self) -> i32 {
		self.step
	}

	/// Units per second (`in_data.time_scale`). Always positive.
	#[must_use]
	pub const fn scale(self) -> u32 {
		self.scale
	}

	/// `(value, step, scale)`, in the order of the `in_data` fields.
	#[must_use]
	pub const fn into_parts(self) -> (i32, i32, u32) {
		(self.value, self.step, self.scale)
	}

	/// This time in seconds (`value / scale`).
	#[must_use]
	pub fn seconds(self) -> f64 {
		f64::from(self.value) / f64::from(self.scale)
	}

	/// How long one frame lasts, in seconds (`step / scale`).
	#[must_use]
	pub fn frame_duration(self) -> f64 {
		f64::from(self.step) / f64::from(self.scale)
	}

	/// Whether both describe the same instant, whatever their `step` and
	/// `scale` (`1/2` and `2/4` seconds are the same instant). Exact: it
	/// compares by cross-multiplication, not through floating point.
	#[must_use]
	pub const fn is_same_instant(self, other: Self) -> bool {
		// `i32 * u32` always fits in an `i64`.
		self.value as i64 * other.scale as i64 == other.value as i64 * self.scale as i64
	}
}

impl Default for Time {
	/// Frame 0 of a 30 fps comp.
	fn default() -> Self {
		Self::frame(0, 30)
	}
}

impl From<Time> for (i32, i32, u32) {
	fn from(time: Time) -> Self {
		time.into_parts()
	}
}

impl TryFrom<(i32, i32, u32)> for Time {
	type Error = &'static str;

	fn try_from((value, step, scale): (i32, i32, u32)) -> Result<Self, Self::Error> {
		Self::new(value, step, scale).ok_or("a Time needs a positive step and scale")
	}
}

/// An instant: `value / scale` seconds, like the SDK's `A_Time`.
///
/// Unlike [`Time`], it has no frame duration, and two ways of writing the same
/// instant are equal.
///
/// ```
/// use aexlo::TimePoint;
///
/// assert_eq!(TimePoint::new(1, 2), TimePoint::new(15, 30));
/// assert!(TimePoint::new(-1, 30).unwrap() < TimePoint::ZERO);
/// ```
#[derive(Debug, Clone, Copy)]
pub struct TimePoint {
	value: i32,
	scale: u32,
}

impl TimePoint {
	/// Zero seconds.
	pub const ZERO: Self = Self { value: 0, scale: 1 };

	/// `value / scale` seconds, or `None` for a zero `scale`.
	#[must_use]
	pub const fn new(value: i32, scale: u32) -> Option<Self> {
		if scale > 0 { Some(Self { value, scale }) } else { None }
	}

	/// Frame `frame` at a whole `fps` frames per second.
	///
	/// # Panics
	/// If `fps` is zero.
	#[must_use]
	pub const fn frame(frame: i32, fps: u32) -> Self {
		assert!(fps > 0, "frame rate must be positive");
		Self {
			value: frame,
			scale: fps,
		}
	}

	/// A whole number of seconds.
	#[must_use]
	pub const fn whole_seconds(seconds: i32) -> Self {
		Self {
			value: seconds,
			scale: 1,
		}
	}

	/// The time, in units of `1 / scale` seconds.
	#[must_use]
	pub const fn value(self) -> i32 {
		self.value
	}

	/// Units per second. Always positive.
	#[must_use]
	pub const fn scale(self) -> u32 {
		self.scale
	}

	/// This time in seconds.
	#[must_use]
	pub fn seconds(self) -> f64 {
		f64::from(self.value) / f64::from(self.scale)
	}

	/// How far `self` is from `from` towards `to`, in `0..=1`.
	pub(crate) fn fraction(self, from: Self, to: Self) -> f64 {
		let (s, a, b) = (i128::from(self.scale), i128::from(from.scale), i128::from(to.scale));
		let done = (i128::from(self.value) * a - i128::from(from.value) * s) * b;
		let whole = (i128::from(to.value) * a - i128::from(from.value) * b) * s;
		if whole == 0 {
			0.0
		} else {
			(done as f64 / whole as f64).clamp(0.0, 1.0)
		}
	}
}

impl PartialEq for TimePoint {
	fn eq(&self, other: &Self) -> bool {
		self.cmp(other) == Ordering::Equal
	}
}

impl Eq for TimePoint {}

impl PartialOrd for TimePoint {
	fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
		Some(self.cmp(other))
	}
}

impl Ord for TimePoint {
	fn cmp(&self, other: &Self) -> Ordering {
		// `i32 * u32` always fits in an `i64`.
		(i64::from(self.value) * i64::from(other.scale)).cmp(&(i64::from(other.value) * i64::from(self.scale)))
	}
}

impl From<Time> for TimePoint {
	fn from(time: Time) -> Self {
		Self {
			value: time.value(),
			scale: time.scale(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn at(value: i32, scale: u32) -> TimePoint {
		TimePoint::new(value, scale).unwrap()
	}

	#[test]
	fn time_needs_a_positive_step_and_scale() {
		assert!(Time::new(5, 1, 24).is_some());
		assert!(Time::new(5, 0, 24).is_none());
		assert!(Time::new(5, -1, 24).is_none());
		assert!(Time::new(5, 1, 0).is_none());
	}

	#[test]
	fn time_accessors_and_parts_follow_in_data_order() {
		let t = Time::new(10010, 1001, 30000).unwrap();
		assert_eq!((t.value(), t.step(), t.scale()), (10010, 1001, 30000));
		assert_eq!(t.into_parts(), (10010, 1001, 30000));
		assert_eq!(Time::frame(7, 24).into_parts(), (7, 1, 24));
	}

	#[test]
	fn time_equality_is_structural_but_instants_compare_exactly() {
		let a = Time::frame(12, 24);
		let b = Time::frame(24, 48);
		assert_ne!(a, b);
		assert!(a.is_same_instant(b));
		assert!(!a.is_same_instant(Time::frame(13, 24)));
		let max = Time::new(i32::MAX, 1, u32::MAX).unwrap();
		assert!(max.is_same_instant(max));
		assert!(!max.is_same_instant(Time::new(i32::MIN, 1, u32::MAX).unwrap()));
	}

	#[test]
	fn time_default_is_frame_zero_at_30_fps() {
		assert_eq!(Time::default(), Time::frame(0, 30));
	}

	#[test]
	fn instants_compare_across_scales() {
		assert_eq!(at(1001, 30000), at(2002, 60000));
		assert!(at(1001, 30000) > at(1, 30));
		assert!(at(i32::MIN, 1) < at(i32::MAX, u32::MAX));
		assert!(TimePoint::new(1, 0).is_none());
	}
}
