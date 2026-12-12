//! The downsample factor a plugin is told a frame renders at.

/// The share of the full-resolution pixels a frame keeps along one axis:
/// `num / den`, as `in_data.downsample_x` and `downsample_y` give it. After
/// Effects' Half resolution is `1 / 2`, Third `1 / 3`.
///
/// The factor only tells the plugin how far the frame is scaled down, so it
/// can scale what it measures in pixels, such as a blur radius. Rendering the
/// smaller frame is the host's job: give the plugin an input and an output of
/// the reduced size.
///
/// ```
/// use aexlo::Downsample;
///
/// let half = Downsample::new(1, 2).unwrap();
/// assert_eq!((half.num(), half.den()), (1, 2));
/// assert_eq!(Downsample::default(), Downsample::FULL);
///
/// // Zero, and a factor above one, are not downsampling.
/// assert!(Downsample::new(0, 2).is_none());
/// assert!(Downsample::new(2, 1).is_none());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Downsample {
	num: u32,
	den: u32,
}

impl Downsample {
	/// Full resolution, `1 / 1`: what plugins see until told otherwise.
	pub const FULL: Self = Self { num: 1, den: 1 };

	/// The factor `num / den`, or `None` unless `0 < num <= den`. `num` is
	/// then within the SDK's signed `A_long`, as `den` is within `A_u_long`.
	#[must_use]
	pub const fn new(num: u32, den: u32) -> Option<Self> {
		if num > 0 && num <= den && num <= i32::MAX as u32 {
			Some(Self { num, den })
		} else {
			None
		}
	}

	/// The numerator (`PF_RationalScale::num`).
	#[must_use]
	pub const fn num(self) -> u32 {
		self.num
	}

	/// The denominator (`PF_RationalScale::den`).
	#[must_use]
	pub const fn den(self) -> u32 {
		self.den
	}
}

impl Default for Downsample {
	fn default() -> Self {
		Self::FULL
	}
}
