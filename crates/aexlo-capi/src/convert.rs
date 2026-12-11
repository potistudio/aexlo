//! Conversions between the C types and aexlo's types.

use std::ffi::c_char;
use std::mem::{offset_of, size_of};

use aexlo::{AnyLayer, Depth8, Depth16, Depth32, Layer, ParamKind, ParamValue, Pixel, PixelDepth, PixelDepthKind};

use crate::status::{AEXLO_ERR_BUFFER_TOO_SMALL, AEXLO_ERR_LAYER, AEXLO_ERR_PARAM, Failure};
use crate::types::*;

// --- Strings ---------------------------------------------------------------

/// Write `s` into the caller's buffer as a NUL-terminated string and its
/// length in bytes, without the NUL, into `out_len`.
///
/// `buf` NULL with `cap` 0 only asks for the length. A buffer shorter than
/// `len + 1` gets the string cut at a character boundary and
/// `AEXLO_ERR_BUFFER_TOO_SMALL`.
///
/// # Safety
/// `buf` must be NULL or valid for `cap` bytes of writes, and `out_len` NULL
/// or valid for a write.
pub(crate) unsafe fn write_string(s: &str, buf: *mut c_char, cap: usize, out_len: *mut usize) -> Result<(), Failure> {
	if !out_len.is_null() {
		// SAFETY: the caller passes NULL or a writable `size_t`.
		unsafe { out_len.write(s.len()) };
	}
	if buf.is_null() {
		return match cap {
			0 => Ok(()),
			_ => Err(Failure::invalid("buf is NULL but cap is not 0")),
		};
	}
	let fits = s.len() < cap;
	let n = if fits {
		s.len()
	} else {
		s.floor_char_boundary(cap.saturating_sub(1))
	};
	if cap > 0 {
		// SAFETY: `n < cap` bytes and the NUL at `n` lie inside the caller's
		// `cap`-byte buffer, which cannot overlap the Rust string.
		unsafe {
			std::ptr::copy_nonoverlapping(s.as_ptr(), buf.cast::<u8>(), n);
			buf.add(n).write(0);
		}
	}
	if fits {
		Ok(())
	} else {
		Err(Failure::new(
			AEXLO_ERR_BUFFER_TOO_SMALL,
			format!(
				"the string needs {} bytes with its NUL, the buffer has {cap}",
				s.len() + 1
			),
		))
	}
}

// --- Structs that carry their size -------------------------------------------

/// The largest `struct_size` accepted from a caller. Far above any size the
/// API's structs will grow to.
const MAX_STRUCT_SIZE: usize = 1024;

/// The bytes of a caller's `struct_size`-prefixed struct `T`, as many as both
/// sides know, zero-filled past what the caller's struct holds.
///
/// A caller whose struct is larger than this library's `T` (a newer header)
/// is accepted only when the bytes this library does not know are all zero,
/// so a setting it asked for is never ignored without a word. A size over
/// [`MAX_STRUCT_SIZE`] is refused before anything past `T` is read, so a
/// wrong `struct_size` cannot send the scan far outside the struct.
///
/// # Safety
/// `ptr` must point to a readable struct that starts with a `uint32_t`
/// holding its own size.
pub(crate) unsafe fn read_sized<T>(ptr: *const T, what: &str) -> Result<Vec<u8>, Failure> {
	// SAFETY: the caller's struct starts with its `uint32_t` size.
	let size = unsafe { ptr.cast::<u32>().read_unaligned() } as usize;
	if size < size_of::<u32>() || size > MAX_STRUCT_SIZE {
		return Err(Failure::invalid(format!(
			"{what}.struct_size is {size}; set it to sizeof({what})"
		)));
	}
	// SAFETY: the caller's struct is `size` bytes long, as it says.
	let theirs = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size) };
	let ours = size_of::<T>();
	if size > ours && theirs[ours..].iter().any(|&b| b != 0) {
		return Err(Failure::invalid(format!(
			"{what} sets fields this aexlo does not know ({size} bytes, this aexlo knows {ours}); \
			 update the aexlo library"
		)));
	}
	let mut bytes = vec![0u8; ours];
	let n = size.min(ours);
	bytes[..n].copy_from_slice(&theirs[..n]);
	Ok(bytes)
}

/// A field of a struct read with [`read_sized`].
pub(crate) fn field<F: Copy>(bytes: &[u8], offset: usize) -> F {
	assert!(offset + size_of::<F>() <= bytes.len());
	// SAFETY: in bounds, as checked above; `F` is only ever an integer type,
	// valid for any bits, and the read is unaligned.
	unsafe { bytes.as_ptr().add(offset).cast::<F>().read_unaligned() }
}

/// The load options, decoded.
pub(crate) struct LoadOptions {
	pub(crate) size: Option<(u32, u32)>,
	pub(crate) output_size: Option<(u32, u32)>,
	pub(crate) keep_loaded: bool,
}

/// # Safety
/// `opts` must be NULL or point to a readable `AexloLoadOptions` whose
/// `struct_size` is right.
pub(crate) unsafe fn load_options(opts: *const AexloLoadOptions) -> Result<LoadOptions, Failure> {
	if opts.is_null() {
		return Ok(LoadOptions {
			size: None,
			output_size: None,
			keep_loaded: false,
		});
	}
	// SAFETY: the caller's contract.
	let bytes = unsafe { read_sized(opts, "AexloLoadOptions") }?;
	let flags: AexloLoadFlags = field(&bytes, offset_of!(AexloLoadOptions, flags));
	let unknown = flags & !AEXLO_LOAD_KNOWN_FLAGS;
	if unknown != 0 {
		return Err(Failure::invalid(format!(
			"AexloLoadOptions.flags sets bits this aexlo does not know ({unknown:#x}); update the aexlo library"
		)));
	}
	let pair = |w: usize, h: usize, what: &str| -> Result<Option<(u32, u32)>, Failure> {
		match (field::<u32>(&bytes, w), field::<u32>(&bytes, h)) {
			(0, 0) => Ok(None),
			(0, _) | (_, 0) => Err(Failure::invalid(format!("{what}: set both or neither"))),
			(w, h) => Ok(Some((w, h))),
		}
	};
	Ok(LoadOptions {
		size: pair(
			offset_of!(AexloLoadOptions, width),
			offset_of!(AexloLoadOptions, height),
			"width and height",
		)?,
		output_size: pair(
			offset_of!(AexloLoadOptions, output_width),
			offset_of!(AexloLoadOptions, output_height),
			"output_width and output_height",
		)?,
		keep_loaded: flags & AEXLO_LOAD_KEEP_LOADED != 0,
	})
}

/// Copy `info` into the caller's struct, as many bytes as its `struct_size`
/// says it has, and write back the size this aexlo knows, so a caller can
/// tell whether the library is older or newer than its header. A size over
/// [`MAX_STRUCT_SIZE`] is refused, as [`read_sized`] refuses it.
///
/// # Safety
/// `out` must point to a writable struct that starts with its `uint32_t`
/// size.
pub(crate) unsafe fn write_sized<T>(out: *mut T, value: &T, what: &str) -> Result<(), Failure> {
	// SAFETY: the caller's struct starts with its `uint32_t` size.
	let size = unsafe { out.cast::<u32>().read_unaligned() } as usize;
	if size < size_of::<u32>() || size > MAX_STRUCT_SIZE {
		return Err(Failure::invalid(format!(
			"{what}.struct_size is {size}; set it to sizeof({what})"
		)));
	}
	let n = size.min(size_of::<T>());
	let skip = size_of::<u32>();
	// SAFETY: bytes `skip..n` lie inside both `value` and the caller's
	// `size`-byte struct, which are distinct objects, and the size field is
	// inside it too, whatever `struct_size` says.
	unsafe {
		out.cast::<u32>().write_unaligned(size_of::<T>() as u32);
		std::ptr::copy_nonoverlapping(
			(value as *const T).cast::<u8>().add(skip),
			out.cast::<u8>().add(skip),
			n - skip,
		);
	}
	Ok(())
}

// --- Images ------------------------------------------------------------------

/// Fail with `AEXLO_ERR_LAYER` when the frames, `(width, height, depth)`
/// each, cannot be allocated now, instead of letting the allocation abort
/// the process later.
///
/// Rust aborts the process when an allocation fails, and aexlo allocates
/// frames with infallible allocations. This asks the allocator for each
/// frame as its own block, as aexlo allocates them, holds every block until
/// all are given, and then gives them back untouched.
///
/// It is a check, not a promise. Other threads, or the plugin, may take the
/// memory before aexlo allocates the frames. Where the system overcommits
/// memory, as Linux and macOS do by default, the allocator gives far more
/// than exists, and the system ends the process later instead. On Windows
/// the allocator refuses what does not fit in the commit limit.
pub(crate) fn reserve_frames(frames: &[(u32, u32, PixelDepthKind)]) -> Result<(), Failure> {
	let reserve = |&(w, h, kind): &(u32, u32, PixelDepthKind)| {
		let bytes = (w as usize)
			.checked_mul(h as usize)?
			.checked_mul(4 * kind.bits() as usize / 8)?;
		let mut block = Vec::<u8>::new();
		block.try_reserve_exact(bytes).ok()?;
		Some(block)
	};
	let reserved: Option<Vec<Vec<u8>>> = frames.iter().map(reserve).collect();
	reserved.map(drop).ok_or_else(|| {
		let sizes: Vec<String> = frames
			.iter()
			.map(|(w, h, kind)| format!("{w}x{h} at {} bpc", kind.bits()))
			.collect();
		Failure::new(
			AEXLO_ERR_LAYER,
			format!("not enough memory for frames of {}", sizes.join(" and ")),
		)
	})
}

/// The depth an `AexloDepth` names.
pub(crate) fn depth_kind(depth: AexloDepth) -> Result<PixelDepthKind, Failure> {
	match depth {
		AEXLO_DEPTH_U8 => Ok(PixelDepthKind::U8),
		AEXLO_DEPTH_U16 => Ok(PixelDepthKind::U16),
		AEXLO_DEPTH_F32 => Ok(PixelDepthKind::F32),
		other => Err(Failure::invalid(format!("depth {other} is not 8, 16 or 32"))),
	}
}

pub(crate) fn depth_of(kind: PixelDepthKind) -> AexloDepth {
	match kind {
		PixelDepthKind::U8 => AEXLO_DEPTH_U8,
		PixelDepthKind::U16 => AEXLO_DEPTH_U16,
		PixelDepthKind::F32 => AEXLO_DEPTH_F32,
	}
}

/// An image's layout, checked.
struct Layout {
	width: usize,
	height: usize,
	row_bytes: usize,
	argb: bool,
}

fn layout<D: PixelDepth>(image: &AexloImage) -> Result<Layout, Failure> {
	if image.data.is_null() {
		return Err(Failure::invalid("image data is NULL"));
	}
	if image.width == 0 || image.height == 0 || image.width > i32::MAX as u32 || image.height > i32::MAX as u32 {
		return Err(Failure::new(
			AEXLO_ERR_LAYER,
			format!("image size {}x{} is zero or too large", image.width, image.height),
		));
	}
	let argb = match image.order {
		AEXLO_ORDER_RGBA => false,
		AEXLO_ORDER_ARGB => true,
		other => return Err(Failure::invalid(format!("order {other} is not RGBA (0) or ARGB (1)"))),
	};
	let (width, height) = (image.width as usize, image.height as usize);
	let packed = width
		.checked_mul(4 * size_of::<D::Depth>())
		.ok_or_else(|| Failure::new(AEXLO_ERR_LAYER, "image row is too large"))?;
	let row_bytes = match image.row_bytes {
		0 => packed,
		n if n < packed => {
			return Err(Failure::new(
				AEXLO_ERR_LAYER,
				format!("row_bytes {n} is less than a row of {width} pixels ({packed} bytes)"),
			));
		}
		n => n,
	};
	row_bytes
		.checked_mul(height)
		.ok_or_else(|| Failure::new(AEXLO_ERR_LAYER, "image is too large"))?;
	Ok(Layout {
		width,
		height,
		row_bytes,
		argb,
	})
}

/// # Safety
/// `image.data` must be readable for `height` rows of `row_bytes` bytes
/// (a packed row when `row_bytes` is 0).
unsafe fn read_layer<D: PixelDepth>(image: &AexloImage) -> Result<Layer<D>, Failure> {
	let l = layout::<D>(image)?;
	let channel = size_of::<D::Depth>();
	let mut pixels = Vec::new();
	pixels.try_reserve_exact(l.width * l.height).map_err(|_| {
		Failure::new(
			AEXLO_ERR_LAYER,
			format!("not enough memory to copy a {}x{} image", l.width, l.height),
		)
	})?;
	for y in 0..l.height {
		// SAFETY: row `y` starts inside the caller's buffer (checked size).
		let row = unsafe { image.data.cast::<u8>().add(y * l.row_bytes) };
		for x in 0..l.width {
			// SAFETY: pixel `x` of the row, four channels, lies within the
			// row's `4 * channel * width` bytes; reads are unaligned.
			let c: [D::Depth; 4] =
				std::array::from_fn(|i| unsafe { row.add((x * 4 + i) * channel).cast::<D::Depth>().read_unaligned() });
			pixels.push(if l.argb {
				Pixel::from_argb(c)
			} else {
				Pixel::from_rgba(c)
			});
		}
	}
	Layer::new(image.width, image.height, pixels).map_err(|e| Failure::new(AEXLO_ERR_LAYER, e.to_string()))
}

/// The caller's image as a layer, copied.
///
/// # Safety
/// `image.data` must be readable for `height` rows of `row_bytes` bytes
/// (a packed row when `row_bytes` is 0).
pub(crate) unsafe fn image_to_layer(image: &AexloImage) -> Result<AnyLayer, Failure> {
	// SAFETY: the caller's contract.
	unsafe {
		Ok(match depth_kind(image.depth)? {
			PixelDepthKind::U8 => AnyLayer::new(read_layer::<Depth8>(image)?),
			PixelDepthKind::U16 => AnyLayer::new(read_layer::<Depth16>(image)?),
			PixelDepthKind::F32 => AnyLayer::new(read_layer::<Depth32>(image)?),
		})
	}
}

/// # Safety
/// `image.data` must be writable for `height` rows of `row_bytes` bytes
/// (a packed row when `row_bytes` is 0).
unsafe fn write_layer<D: PixelDepth>(layer: &Layer<D>, image: &AexloImage) -> Result<(), Failure> {
	let l = layout::<D>(image)?;
	let channel = size_of::<D::Depth>();
	for (y, row_pixels) in layer.pixels().chunks(l.width).enumerate() {
		// SAFETY: row `y` starts inside the caller's buffer (checked size).
		let row = unsafe { image.data.cast::<u8>().add(y * l.row_bytes) };
		for (x, pixel) in row_pixels.iter().enumerate() {
			let c = if l.argb { pixel.to_argb() } else { pixel.to_rgba() };
			for (i, value) in c.into_iter().enumerate() {
				// SAFETY: within the row's `4 * channel * width` bytes;
				// writes are unaligned.
				unsafe { row.add((x * 4 + i) * channel).cast::<D::Depth>().write_unaligned(value) };
			}
		}
	}
	Ok(())
}

/// Copy `layer` into the caller's image, converting to the image's depth
/// and channel order. The sizes must match.
///
/// # Safety
/// `image.data` must be writable for `height` rows of `row_bytes` bytes
/// (a packed row when `row_bytes` is 0).
pub(crate) unsafe fn layer_to_image(layer: &AnyLayer, image: &AexloImage) -> Result<(), Failure> {
	if (image.width, image.height) != (layer.width(), layer.height()) {
		return Err(Failure::new(
			AEXLO_ERR_LAYER,
			format!(
				"the image is {}x{}, the output is {}x{}",
				image.width,
				image.height,
				layer.width(),
				layer.height()
			),
		));
	}
	let kind = depth_kind(image.depth)?;
	let converted;
	let layer = if layer.kind() == kind {
		layer
	} else {
		reserve_frames(&[(layer.width(), layer.height(), kind)])?;
		converted = layer.convert(kind);
		&converted
	};
	// SAFETY: the caller's contract.
	unsafe {
		match layer {
			AnyLayer::U8(l) => write_layer(l, image),
			AnyLayer::U16(l) => write_layer(l, image),
			AnyLayer::F32(l) => write_layer(l, image),
		}
	}
}

// --- Parameters --------------------------------------------------------------

pub(crate) fn kind_of(kind: ParamKind) -> AexloParamKind {
	match kind {
		ParamKind::Layer => AEXLO_PARAM_LAYER,
		ParamKind::Slider => AEXLO_PARAM_SLIDER,
		ParamKind::FixedSlider => AEXLO_PARAM_FIXED_SLIDER,
		ParamKind::Angle => AEXLO_PARAM_ANGLE,
		ParamKind::Checkbox => AEXLO_PARAM_CHECKBOX,
		ParamKind::Color => AEXLO_PARAM_COLOR,
		ParamKind::Point => AEXLO_PARAM_POINT,
		ParamKind::Popup => AEXLO_PARAM_POPUP,
		ParamKind::Custom => AEXLO_PARAM_CUSTOM,
		ParamKind::NoData => AEXLO_PARAM_NO_DATA,
		ParamKind::FloatSlider => AEXLO_PARAM_FLOAT_SLIDER,
		ParamKind::ArbitraryData => AEXLO_PARAM_ARBITRARY_DATA,
		ParamKind::Path => AEXLO_PARAM_PATH,
		ParamKind::GroupStart => AEXLO_PARAM_GROUP_START,
		ParamKind::GroupEnd => AEXLO_PARAM_GROUP_END,
		ParamKind::Button => AEXLO_PARAM_BUTTON,
		ParamKind::Point3D => AEXLO_PARAM_POINT_3D,
		ParamKind::Other(raw) => raw,
		_ => AEXLO_PARAM_UNKNOWN,
	}
}

/// A value from C as a [`ParamValue`].
pub(crate) fn value_from_c(value: &AexloParamValue) -> Result<ParamValue, Failure> {
	let v = &value.v;
	// SAFETY: every member read is the one `kind` names, and every member
	// type except `bool` is valid for any bits. `checkbox` is read as its byte.
	unsafe {
		Ok(match value.kind {
			AEXLO_PARAM_FLOAT_SLIDER => ParamValue::Float(v.f),
			AEXLO_PARAM_FIXED_SLIDER => ParamValue::Fixed(v.fixed),
			AEXLO_PARAM_SLIDER => ParamValue::Slider(v.slider),
			AEXLO_PARAM_CHECKBOX => ParamValue::Checkbox(v.reserved[0] != 0),
			AEXLO_PARAM_POPUP => ParamValue::Popup(v.popup),
			AEXLO_PARAM_ANGLE => ParamValue::Angle(v.angle),
			AEXLO_PARAM_POINT => ParamValue::Point {
				x: v.point.x,
				y: v.point.y,
			},
			AEXLO_PARAM_COLOR => ParamValue::Color {
				red: v.color.r,
				green: v.color.g,
				blue: v.color.b,
				alpha: v.color.a,
			},
			AEXLO_PARAM_PATH => ParamValue::Path(v.path),
			AEXLO_PARAM_POINT_3D => ParamValue::Point3D {
				x: v.point3d.x,
				y: v.point3d.y,
				z: v.point3d.z,
			},
			other => {
				return Err(Failure::new(
					AEXLO_ERR_PARAM,
					format!("kind {other} is not a kind of parameter that has a value"),
				));
			}
		})
	}
}

/// A [`ParamValue`] as the C value, or `None` for a kind of value this
/// version of the C API has no member for.
pub(crate) fn value_to_c(value: &ParamValue) -> Option<AexloParamValue> {
	let mut v = AexloParamData { reserved: [0; 64] };
	let kind = match *value {
		ParamValue::Float(f) => {
			v.f = f;
			AEXLO_PARAM_FLOAT_SLIDER
		}
		ParamValue::Fixed(f) => {
			v.fixed = f;
			AEXLO_PARAM_FIXED_SLIDER
		}
		ParamValue::Slider(n) => {
			v.slider = n;
			AEXLO_PARAM_SLIDER
		}
		ParamValue::Checkbox(b) => {
			v.checkbox = b;
			AEXLO_PARAM_CHECKBOX
		}
		ParamValue::Popup(n) => {
			v.popup = n;
			AEXLO_PARAM_POPUP
		}
		ParamValue::Angle(a) => {
			v.angle = a;
			AEXLO_PARAM_ANGLE
		}
		ParamValue::Point { x, y } => {
			v.point = AexloPoint { x, y };
			AEXLO_PARAM_POINT
		}
		ParamValue::Color {
			red,
			green,
			blue,
			alpha,
		} => {
			v.color = AexloColor {
				r: red,
				g: green,
				b: blue,
				a: alpha,
			};
			AEXLO_PARAM_COLOR
		}
		ParamValue::Path(id) => {
			v.path = id;
			AEXLO_PARAM_PATH
		}
		ParamValue::Point3D { x, y, z } => {
			v.point3d = AexloPoint3D { x, y, z };
			AEXLO_PARAM_POINT_3D
		}
		_ => return None,
	};
	Some(AexloParamValue { kind, v })
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_short_buffer_gets_the_string_cut_at_a_character_boundary() {
		let mut buf = [0x7f as c_char; 4];
		let mut len = 0;
		let err = unsafe { write_string("aé漢", buf.as_mut_ptr(), buf.len(), &mut len) }.unwrap_err();
		assert_eq!(err.status, AEXLO_ERR_BUFFER_TOO_SMALL);
		assert_eq!(len, "aé漢".len());
		assert_eq!(buf.map(|c| c as u8), [b'a', 0xc3, 0xa9, 0]);
	}

	#[test]
	fn a_null_buffer_asks_for_the_length() {
		let mut len = 0;
		unsafe { write_string("about", std::ptr::null_mut(), 0, &mut len) }.unwrap();
		assert_eq!(len, 5);
	}

	#[test]
	fn values_round_trip() {
		let values = [
			ParamValue::Float(0.25),
			ParamValue::Fixed(1.5),
			ParamValue::Slider(-3),
			ParamValue::Checkbox(true),
			ParamValue::Popup(2),
			ParamValue::Angle(90.0),
			ParamValue::Point { x: 1.0, y: 2.0 },
			ParamValue::Color {
				red: 1,
				green: 2,
				blue: 3,
				alpha: 4,
			},
			ParamValue::Path(7),
			ParamValue::Point3D { x: 1.0, y: 2.0, z: 3.0 },
		];
		for value in values {
			assert_eq!(value_from_c(&value_to_c(&value).unwrap()).unwrap(), value);
		}
	}

	#[test]
	fn a_checkbox_byte_other_than_one_is_true() {
		let mut value = value_to_c(&ParamValue::Checkbox(false)).unwrap();
		// SAFETY: every byte of the union is a valid `u8`.
		unsafe { value.v.reserved[0] = 2 };
		assert_eq!(value_from_c(&value).unwrap(), ParamValue::Checkbox(true));
	}

	#[test]
	fn options_from_a_newer_header_need_their_extra_fields_zero() {
		#[repr(C)]
		struct Newer {
			old: AexloLoadOptions,
			extra: u64,
		}
		let mut newer = Newer {
			old: AexloLoadOptions {
				struct_size: size_of::<Newer>() as u32,
				width: 0,
				height: 0,
				output_width: 0,
				output_height: 0,
				flags: AEXLO_LOAD_KEEP_LOADED,
			},
			extra: 0,
		};
		let ptr = (&raw const newer).cast::<AexloLoadOptions>();
		assert!(unsafe { load_options(ptr) }.unwrap().keep_loaded);
		newer.extra = 1;
		let ptr = (&raw const newer).cast::<AexloLoadOptions>();
		assert!(unsafe { load_options(ptr) }.is_err());
	}

	#[test]
	fn unknown_load_flags_are_refused() {
		let opts = AexloLoadOptions {
			struct_size: size_of::<AexloLoadOptions>() as u32,
			width: 0,
			height: 0,
			output_width: 0,
			output_height: 0,
			flags: AEXLO_LOAD_KEEP_LOADED | 1 << 31,
		};
		let err = unsafe { load_options(&opts) }.err().unwrap();
		assert!(err.message.contains("0x80000000"), "{}", err.message);
	}

	#[test]
	fn a_param_info_size_over_the_limit_is_refused() {
		let mut block = vec![0u8; 4096];
		block[..4].copy_from_slice(&4096u32.to_ne_bytes());
		let info = AexloParamInfo {
			struct_size: 0,
			kind: 0,
			flags: 0,
			ui_flags: 0,
			choice_count: 0,
			hidden: false,
			disabled: false,
			has_range: false,
			range_min: 0.0,
			range_max: 0.0,
		};
		let out = block.as_mut_ptr().cast::<AexloParamInfo>();
		assert!(unsafe { write_sized(out, &info, "AexloParamInfo") }.is_err());
		assert!(block[4..].iter().all(|&b| b == 0), "nothing is written");
	}

	#[test]
	fn a_written_struct_gets_the_size_the_library_knows() {
		let info = AexloParamInfo {
			struct_size: 8,
			kind: AEXLO_PARAM_POPUP,
			flags: 0,
			ui_flags: 0,
			choice_count: 3,
			hidden: false,
			disabled: false,
			has_range: false,
			range_min: 0.0,
			range_max: 0.0,
		};
		// A caller compiled against a smaller struct: only `kind` fits.
		let mut out: AexloParamInfo = unsafe { std::mem::zeroed() };
		out.struct_size = 8;
		unsafe { write_sized(&mut out as *mut AexloParamInfo, &info, "AexloParamInfo") }.unwrap();
		assert_eq!(out.struct_size, size_of::<AexloParamInfo>() as u32);
		assert_eq!(out.kind, AEXLO_PARAM_POPUP);
		assert_eq!(out.choice_count, 0, "past struct_size, nothing is written");
	}

	#[test]
	fn frames_that_cannot_be_allocated_fail_instead_of_aborting() {
		// The byte count overflows `usize`.
		let overflow = (u32::MAX, u32::MAX, PixelDepthKind::F32);
		// The byte count fits in `usize`, but no allocator can give it.
		let refused = (u32::MAX, 1 << 29, PixelDepthKind::U8);
		for frame in [overflow, refused] {
			let err = reserve_frames(&[frame]).unwrap_err();
			assert_eq!(err.status, AEXLO_ERR_LAYER);
			assert!(err.message.contains("not enough memory"), "{}", err.message);
		}
		reserve_frames(&[(4, 3, PixelDepthKind::U8), (4, 3, PixelDepthKind::F32)]).unwrap();
	}

	#[test]
	fn images_round_trip_through_a_padded_argb_buffer() {
		let rgba: Vec<u8> = (0..2 * 3 * 4).map(|i| i as u8).collect();
		let mut src = rgba.clone();
		let input = AexloImage {
			width: 2,
			height: 3,
			depth: AEXLO_DEPTH_U8,
			order: AEXLO_ORDER_RGBA,
			row_bytes: 0,
			data: src.as_mut_ptr().cast(),
		};
		let layer = unsafe { image_to_layer(&input) }.unwrap();

		let mut padded = vec![0u8; 3 * 12];
		let argb = AexloImage {
			order: AEXLO_ORDER_ARGB,
			row_bytes: 12,
			data: padded.as_mut_ptr().cast(),
			..input
		};
		unsafe { layer_to_image(&layer, &argb) }.unwrap();
		assert_eq!(&padded[..8], &[3, 0, 1, 2, 7, 4, 5, 6]);
		assert_eq!(&padded[8..12], &[0, 0, 0, 0], "the padding is left alone");

		let back = unsafe { image_to_layer(&argb) }.unwrap();
		let mut out = vec![0u8; rgba.len()];
		back.write_rgba8(&mut out).unwrap();
		assert_eq!(out, rgba);
	}
}
