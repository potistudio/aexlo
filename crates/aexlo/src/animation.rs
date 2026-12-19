//! Values that change over time: the one evaluator behind parameter values.
//!
//! Times are ratios compared without floating point, so a value asked for at
//! `10/30` and at `1000/3000` seconds is the same value.

use crate::{ParamValue, TimePoint};

/// How a keyframe leads to the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Interpolation {
	/// In a straight line.
	#[default]
	Linear,
	/// This keyframe's value until the next one.
	Hold,
}

/// A value at a time.
#[derive(Debug, Clone, PartialEq)]
pub struct Keyframe<T> {
	/// When, in the time of the layer the value is on.
	pub time: TimePoint,
	/// The value then.
	pub value: T,
	/// How it leads to the next keyframe.
	pub interpolation: Interpolation,
}

impl<T> Keyframe<T> {
	/// A linear keyframe.
	pub fn linear(time: impl Into<TimePoint>, value: T) -> Self {
		Self {
			time: time.into(),
			value,
			interpolation: Interpolation::Linear,
		}
	}

	/// A keyframe that holds until the next one.
	pub fn hold(time: impl Into<TimePoint>, value: T) -> Self {
		Self {
			time: time.into(),
			value,
			interpolation: Interpolation::Hold,
		}
	}
}

/// A value [`Track`] can evaluate between two keyframes.
pub trait Animate: Clone {
	/// The value `amount` (`0..1`) of the way from `self` to `next`. A value
	/// that has nothing in between keeps `self`, which is what this does
	/// unless implemented.
	fn blend(&self, next: &Self, amount: f64) -> Self {
		let _ = (next, amount);
		self.clone()
	}
}

/// A value over time: either constant, or keyframed.
///
/// Before the first keyframe it is the first one's value, after the last the
/// last one's.
///
/// ```
/// use aexlo::{Keyframe, TimePoint, Track};
///
/// let fade = Track::keyed(vec![
///     Keyframe::linear(TimePoint::new(0, 30).unwrap(), 0.0),
///     Keyframe::linear(TimePoint::new(30, 30).unwrap(), 100.0),
/// ])
/// .unwrap();
/// assert_eq!(fade.at(TimePoint::new(15, 30).unwrap()), 50.0);
/// assert_eq!(Track::new(7.0).at(TimePoint::ZERO), 7.0);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Track<T>(Values<T>);

#[derive(Debug, Clone, PartialEq)]
enum Values<T> {
	Constant(T),
	/// Never empty, strictly ascending in time.
	Keyed(Vec<Keyframe<T>>),
}

impl<T> Track<T> {
	/// The same value at every time.
	pub fn new(value: T) -> Self {
		Self(Values::Constant(value))
	}

	/// A keyframed value, whatever order `keys` are in. `None` without keys,
	/// or with two at the same instant.
	#[must_use]
	pub fn keyed(mut keys: Vec<Keyframe<T>>) -> Option<Self> {
		keys.sort_by_key(|key| key.time);
		let usable = !keys.is_empty() && keys.windows(2).all(|pair| pair[0].time != pair[1].time);
		usable.then_some(Self(Values::Keyed(keys)))
	}

	/// The keyframes, in time order. Empty for a constant.
	pub fn keys(&self) -> &[Keyframe<T>] {
		match &self.0 {
			Values::Constant(_) => &[],
			Values::Keyed(keys) => keys,
		}
	}

	/// The constant value, or `None` when keyframed.
	pub const fn constant(&self) -> Option<&T> {
		match &self.0 {
			Values::Constant(value) => Some(value),
			Values::Keyed(_) => None,
		}
	}
}

impl<T: Animate> Track<T> {
	/// The value at `time`.
	pub fn at(&self, time: impl Into<TimePoint>) -> T {
		let time = time.into();
		let keys = match &self.0 {
			Values::Constant(value) => return value.clone(),
			Values::Keyed(keys) => keys,
		};
		let after = keys.partition_point(|key| key.time <= time);
		if after == 0 {
			return keys[0].value.clone();
		}
		let from = &keys[after - 1];
		match keys.get(after) {
			Some(to) if from.interpolation == Interpolation::Linear && time != from.time => {
				from.value.blend(&to.value, time.fraction(from.time, to.time))
			}
			_ => from.value.clone(),
		}
	}
}

impl<T> From<T> for Track<T> {
	fn from(value: T) -> Self {
		Self::new(value)
	}
}

fn lerp(a: f64, b: f64, amount: f64) -> f64 {
	a + (b - a) * amount
}

impl Animate for f64 {
	fn blend(&self, next: &Self, amount: f64) -> Self {
		lerp(*self, *next, amount)
	}
}

impl<const N: usize> Animate for [f64; N] {
	fn blend(&self, next: &Self, amount: f64) -> Self {
		std::array::from_fn(|i| lerp(self[i], next[i], amount))
	}
}

/// Numbers, points and colours interpolate; choices, layers and paths hold.
impl Animate for ParamValue {
	fn blend(&self, next: &Self, amount: f64) -> Self {
		use ParamValue as P;
		let wide = |a: f32, b: f32| lerp(f64::from(a), f64::from(b), amount) as f32;
		let channel = |a: u8, b: u8| lerp(f64::from(a), f64::from(b), amount).round() as u8;
		match (self, next) {
			(&P::Float(a), &P::Float(b)) => P::Float(lerp(a, b, amount)),
			(&P::Fixed(a), &P::Fixed(b)) => P::Fixed(wide(a, b)),
			(&P::Angle(a), &P::Angle(b)) => P::Angle(wide(a, b)),
			(&P::Slider(a), &P::Slider(b)) => P::Slider(lerp(f64::from(a), f64::from(b), amount).round() as i32),
			(&P::Point { x, y }, &P::Point { x: x1, y: y1 }) => P::Point {
				x: wide(x, x1),
				y: wide(y, y1),
			},
			(&P::Point3D { x, y, z }, &P::Point3D { x: x1, y: y1, z: z1 }) => P::Point3D {
				x: lerp(x, x1, amount),
				y: lerp(y, y1, amount),
				z: lerp(z, z1, amount),
			},
			(
				&P::Color {
					red,
					green,
					blue,
					alpha,
				},
				&P::Color {
					red: r1,
					green: g1,
					blue: b1,
					alpha: a1,
				},
			) => P::Color {
				red: channel(red, r1),
				green: channel(green, g1),
				blue: channel(blue, b1),
				alpha: channel(alpha, a1),
			},
			_ => self.clone(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn ramp() -> Track<f64> {
		Track::keyed(vec![
			Keyframe::linear(TimePoint::new(30, 30).unwrap(), 100.0),
			Keyframe::linear(TimePoint::new(-15, 30).unwrap(), -50.0),
			Keyframe::hold(TimePoint::new(60, 30).unwrap(), 10.0),
			Keyframe::linear(TimePoint::new(90, 30).unwrap(), 20.0),
		])
		.unwrap()
	}

	#[test]
	fn the_ends_hold_and_the_middle_interpolates() {
		let track = ramp();
		assert_eq!(track.at(TimePoint::new(-900, 30).unwrap()), -50.0);
		assert_eq!(track.at(TimePoint::new(-15, 30).unwrap()), -50.0);
		assert_eq!(track.at(TimePoint::ZERO), 0.0);
		assert_eq!(track.at(TimePoint::new(45, 30).unwrap()), 55.0);
		assert_eq!(track.at(TimePoint::new(900, 30).unwrap()), 20.0);
	}

	#[test]
	fn hold_lasts_until_the_next_key_exactly() {
		let track = ramp();
		assert_eq!(track.at(TimePoint::whole_seconds(2)), 10.0);
		assert_eq!(track.at(TimePoint::new(89_999, 30_000).unwrap()), 10.0);
		assert_eq!(track.at(TimePoint::whole_seconds(3)), 20.0);
	}

	#[test]
	fn the_same_instant_is_the_same_value_in_any_scale_and_order() {
		let track = ramp();
		for frame in [80, -40, 3, 44, 3, 0, 61, -15] {
			let value = track.at(TimePoint::new(frame, 30).unwrap());
			assert_eq!(value, track.at(TimePoint::new(frame * 1000, 30_000).unwrap()));
			assert_eq!(value, track.at(TimePoint::new(frame * 7, 210).unwrap()));
		}
	}

	#[test]
	fn keys_need_times_of_their_own() {
		assert!(Track::<f64>::keyed(vec![]).is_none());
		let twice = vec![
			Keyframe::linear(TimePoint::new(1, 2).unwrap(), 0.0),
			Keyframe::hold(TimePoint::new(15, 30).unwrap(), 1.0),
		];
		assert!(Track::keyed(twice).is_none());
	}

	#[test]
	fn values_without_a_between_hold() {
		assert_eq!(
			ParamValue::Popup(1).blend(&ParamValue::Popup(4), 0.9),
			ParamValue::Popup(1)
		);
		assert_eq!(
			ParamValue::Slider(0).blend(&ParamValue::Slider(3), 0.5),
			ParamValue::Slider(2)
		);
	}
}
