//! The C API end to end, on an in-process plugin made for these tests.
//!
//! The plugin declares a float slider, a checkbox and a popup, and its legacy
//! render fills the output with a color made from them.

use std::ffi::{CStr, c_char, c_void};
use std::ptr;

use aexlo::sys::*;
use aexlo_capi::*;

const AMOUNT: usize = 1;
const INVERT: usize = 2;
const MODE: usize = 3;

fn set_name(def: &mut PF_ParamDef, name: &str) {
	for (d, s) in def.name_do_not_use_directly.iter_mut().zip(name.bytes()) {
		*d = s as A_char;
	}
}

unsafe fn add(in_data: *mut PF_InData, mut def: PF_ParamDef) {
	unsafe {
		let add_param = (*in_data).inter.add_param.unwrap();
		assert_eq!(add_param((*in_data).effect_ref, -1, &mut def), PF_Err_NONE as PF_Err);
	}
}

unsafe extern "C" fn fake(
	cmd: i32,
	in_data: *mut c_void,
	out_data: *mut c_void,
	params: *mut c_void,
	output: *mut c_void,
	_extra: *mut c_void,
) -> i32 {
	let in_data = in_data.cast::<PF_InData>();
	let out_data = out_data.cast::<PF_OutData>();
	let params = params as PF_ParamList;
	let output = output.cast::<PF_LayerDef>();
	unsafe {
		match cmd {
			c if c == PF_Cmd_ABOUT => {
				for (d, s) in (*out_data).return_msg.iter_mut().zip(b"Fake effect\0") {
					*d = *s as A_char;
				}
			}
			c if c == PF_Cmd_PARAMS_SETUP => {
				let mut amount: PF_ParamDef = std::mem::zeroed();
				amount.param_type = PF_Param_FLOAT_SLIDER as PF_ParamType;
				set_name(&mut amount, "Amount");
				amount.u.fs_d.valid_max = 1.0;
				amount.u.fs_d.slider_max = 1.0;
				amount.u.fs_d.dephault = 0.5;
				add(in_data, amount);

				let mut invert: PF_ParamDef = std::mem::zeroed();
				invert.param_type = PF_Param_CHECKBOX as PF_ParamType;
				set_name(&mut invert, "Invert");
				add(in_data, invert);

				let mut mode: PF_ParamDef = std::mem::zeroed();
				mode.param_type = PF_Param_POPUP as PF_ParamType;
				set_name(&mut mode, "Mode");
				mode.u.pd.num_choices = 3;
				mode.u.pd.dephault = 2;
				mode.u.pd.u.namesptr = c"One|Two|Three".as_ptr();
				add(in_data, mode);

				(*out_data).num_params = 4;
			}
			c if c == PF_Cmd_RENDER => {
				let amount = (**params.add(AMOUNT)).u.fs_d.value;
				let invert = (**params.add(INVERT)).u.bd.value != 0;
				let mode = (**params.add(MODE)).u.pd.value;
				let pixel = PF_Pixel8 {
					alpha: 255,
					red: (amount * 255.0).round() as u8,
					green: if invert { 255 } else { 0 },
					blue: (mode * 10) as u8,
				};
				let world = &*output;
				for y in 0..world.height as isize {
					let row = world
						.data
						.cast::<u8>()
						.offset(y * world.rowbytes as isize)
						.cast::<PF_Pixel8>();
					for x in 0..world.width as usize {
						row.add(x).write(pixel);
					}
				}
			}
			_ => {}
		}
	}
	PF_Err_NONE as PF_Err
}

fn last_error() -> String {
	let mut buf = [0 as c_char; 512];
	unsafe {
		assert_eq!(aexlo_last_error(buf.as_mut_ptr(), buf.len(), ptr::null_mut()), AEXLO_OK);
		CStr::from_ptr(buf.as_ptr()).to_str().unwrap().to_string()
	}
}

fn load(opts: Option<&AexloLoadOptions>) -> *mut AexloInstance {
	let mut fx = ptr::null_mut();
	let opts = opts.map_or(ptr::null(), |o| o as *const _);
	let status = unsafe { aexlo_load_entry(Some(fake), opts, &mut fx) };
	assert_eq!(status, AEXLO_OK, "{}", last_error());
	assert!(!fx.is_null());
	fx
}

fn string(f: impl Fn(*mut c_char, usize, *mut usize) -> AexloStatus) -> String {
	let mut len = 0;
	assert_eq!(f(ptr::null_mut(), 0, &mut len), AEXLO_OK);
	let mut buf = vec![0 as c_char; len + 1];
	assert_eq!(f(buf.as_mut_ptr(), buf.len(), &mut len), AEXLO_OK);
	unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap().to_string()
}

fn info(fx: *mut AexloInstance, index: usize) -> AexloParamInfo {
	let mut info: AexloParamInfo = unsafe { std::mem::zeroed() };
	info.struct_size = size_of::<AexloParamInfo>() as u32;
	assert_eq!(unsafe { aexlo_param_info(fx, index, &mut info) }, AEXLO_OK);
	assert_eq!(
		info.struct_size as usize,
		size_of::<AexloParamInfo>(),
		"the library writes back the size it knows"
	);
	info
}

#[test]
fn describes_the_plugin_and_its_parameters() {
	let fx = load(None);
	unsafe {
		assert_eq!(string(|b, c, l| aexlo_about(fx, b, c, l)), "Fake effect");

		let mut count = 0;
		assert_eq!(aexlo_param_count(fx, &mut count), AEXLO_OK);
		assert_eq!(count, 4);

		let names: Vec<String> = (0..count)
			.map(|i| string(|b, c, l| aexlo_param_name(fx, i, b, c, l)))
			.collect();
		assert_eq!(names[1..], ["Amount", "Invert", "Mode"]);

		assert_eq!(info(fx, 0).kind, AEXLO_PARAM_LAYER);
		let amount = info(fx, AMOUNT);
		assert_eq!(amount.kind, AEXLO_PARAM_FLOAT_SLIDER);
		assert!(amount.has_range);
		assert_eq!((amount.range_min, amount.range_max), (0.0, 1.0));
		assert_eq!(info(fx, INVERT).kind, AEXLO_PARAM_CHECKBOX);
		let mode = info(fx, MODE);
		assert_eq!(mode.kind, AEXLO_PARAM_POPUP);
		assert_eq!(mode.choice_count, 3);
		assert_eq!(string(|b, c, l| aexlo_param_choice(fx, MODE, 3, b, c, l)), "Three");
		assert_eq!(
			aexlo_param_choice(fx, MODE, 0, ptr::null_mut(), 0, ptr::null_mut()),
			AEXLO_ERR_PARAM
		);
		assert_eq!(
			aexlo_param_choice(fx, MODE, -1, ptr::null_mut(), 0, ptr::null_mut()),
			AEXLO_ERR_PARAM
		);

		let mut value: AexloParamValue = std::mem::zeroed();
		assert_eq!(aexlo_get_param(fx, AMOUNT, &mut value), AEXLO_OK);
		assert_eq!((value.kind, value.v.f), (AEXLO_PARAM_FLOAT_SLIDER, 0.5));
		assert_eq!(aexlo_get_param(fx, MODE, &mut value), AEXLO_OK);
		assert_eq!((value.kind, value.v.popup), (AEXLO_PARAM_POPUP, 2));

		assert_eq!(aexlo_free(fx), AEXLO_OK);
	}
}

#[test]
fn renders_with_the_parameters_it_was_given() {
	let opts = AexloLoadOptions {
		struct_size: size_of::<AexloLoadOptions>() as u32,
		width: 4,
		height: 3,
		output_width: 0,
		output_height: 0,
		flags: 0,
	};
	let fx = load(Some(&opts));
	unsafe {
		let set = |kind, v| AexloParamValue { kind, v };
		let mut amount = set(AEXLO_PARAM_FLOAT_SLIDER, AexloParamData { f: 0.2 });
		assert_eq!(aexlo_set_param(fx, AMOUNT, &amount), AEXLO_OK);
		let invert = set(AEXLO_PARAM_CHECKBOX, AexloParamData { checkbox: true });
		assert_eq!(aexlo_set_param(fx, INVERT, &invert), AEXLO_OK);
		let mode = set(AEXLO_PARAM_POPUP, AexloParamData { popup: 3 });
		assert_eq!(aexlo_set_param(fx, MODE, &mode), AEXLO_OK);

		amount.kind = AEXLO_PARAM_CHECKBOX;
		assert_eq!(aexlo_set_param(fx, AMOUNT, &amount), AEXLO_ERR_PARAM);
		assert!(last_error().contains("type mismatch"), "{}", last_error());

		assert_eq!(
			aexlo_set_time(
				fx,
				AexloTime {
					value: 3,
					step: 1,
					scale: 30
				}
			),
			AEXLO_OK
		);
		assert_eq!(
			aexlo_set_time(
				fx,
				AexloTime {
					value: 0,
					step: 0,
					scale: 30
				}
			),
			AEXLO_ERR_INVALID_ARGUMENT
		);
		assert_eq!(aexlo_render(fx, AEXLO_RENDER_AUTO), AEXLO_OK, "{}", last_error());

		let (mut w, mut h, mut depth) = (0, 0, 0);
		assert_eq!(aexlo_output_info(fx, &mut w, &mut h, &mut depth), AEXLO_OK);
		assert_eq!((w, h, depth), (4, 3, AEXLO_DEPTH_U8));

		let mut rgba = vec![0u8; 4 * 3 * 4];
		let dst = AexloImage {
			width: 4,
			height: 3,
			depth: AEXLO_DEPTH_U8,
			order: AEXLO_ORDER_RGBA,
			row_bytes: 0,
			data: rgba.as_mut_ptr().cast(),
		};
		assert_eq!(aexlo_read_output(fx, &dst), AEXLO_OK, "{}", last_error());
		for px in rgba.chunks(4) {
			assert_eq!(px, [51, 255, 30, 255]);
		}

		let mut float = vec![0f32; 4 * 3 * 4];
		let dst = AexloImage {
			depth: AEXLO_DEPTH_F32,
			data: float.as_mut_ptr().cast(),
			..dst
		};
		assert_eq!(aexlo_read_output(fx, &dst), AEXLO_OK, "{}", last_error());
		assert_eq!(float[1], 1.0, "green is full intensity at 32 bpc");

		let small = AexloImage { width: 2, ..dst };
		assert_eq!(aexlo_read_output(fx, &small), AEXLO_ERR_LAYER);

		assert_eq!(aexlo_free(fx), AEXLO_OK);
	}
}

#[test]
fn a_new_input_and_output_size_carry_into_the_render() {
	let fx = load(None);
	unsafe {
		let mut pixels = vec![0u16; 5 * 2 * 4];
		let input = AexloImage {
			width: 5,
			height: 2,
			depth: AEXLO_DEPTH_U16,
			order: AEXLO_ORDER_ARGB,
			row_bytes: 0,
			data: pixels.as_mut_ptr().cast(),
		};
		assert_eq!(aexlo_set_input(fx, &input), AEXLO_OK, "{}", last_error());
		assert_eq!(aexlo_set_output_size(fx, 5, 2), AEXLO_OK);
		assert_eq!(aexlo_set_output_size(fx, 0, 2), AEXLO_ERR_LAYER);
		assert_eq!(aexlo_set_output_size(fx, 600_000_000, 1), AEXLO_ERR_LAYER);
		assert_eq!(aexlo_set_output_size(fx, AEXLO_MAX_SIZE + 1, 2), AEXLO_ERR_LAYER);

		let (mut w, mut h, mut depth) = (0, 0, 0);
		assert_eq!(aexlo_output_info(fx, &mut w, &mut h, &mut depth), AEXLO_OK);
		assert_eq!((w, h), (5, 2));
		assert_eq!(depth, AEXLO_DEPTH_U16);

		let bad = AexloImage { depth: 12, ..input };
		assert_eq!(aexlo_set_input(fx, &bad), AEXLO_ERR_INVALID_ARGUMENT);
		assert!(last_error().contains("depth 12"));

		// Refused before any pixel is read, so the small buffer is safe.
		let wide = AexloImage {
			width: AEXLO_MAX_SIZE + 1,
			height: 1,
			..input
		};
		assert_eq!(aexlo_set_input(fx, &wide), AEXLO_ERR_LAYER);
		assert!(last_error().contains("30000"), "{}", last_error());

		assert_eq!(aexlo_free(fx), AEXLO_OK);
	}
}

#[test]
fn reports_the_depths_the_plugin_supports() {
	let fx = load(None);
	unsafe {
		let mut supported = false;
		assert_eq!(aexlo_supports_depth(fx, AEXLO_DEPTH_U8, &mut supported), AEXLO_OK);
		assert!(supported, "8 bpc is always supported");
		for depth in [AEXLO_DEPTH_U16, AEXLO_DEPTH_F32] {
			assert_eq!(aexlo_supports_depth(fx, depth, &mut supported), AEXLO_OK);
			assert!(!supported, "the fake plugin declares no deep color support");
		}
		assert_eq!(aexlo_supports_depth(fx, 12, &mut supported), AEXLO_ERR_INVALID_ARGUMENT);
		assert!(last_error().contains("depth 12"), "{}", last_error());
		assert_eq!(
			aexlo_supports_depth(ptr::null(), AEXLO_DEPTH_U8, &mut supported),
			AEXLO_ERR_INVALID_ARGUMENT
		);
		assert_eq!(
			aexlo_supports_depth(fx, AEXLO_DEPTH_U8, ptr::null_mut()),
			AEXLO_ERR_INVALID_ARGUMENT
		);
		assert_eq!(aexlo_free(fx), AEXLO_OK);
	}
}

#[test]
fn another_thread_cannot_use_or_free_the_instance() {
	let fx = load(None);
	let address = fx as usize;
	let (count, free, message) = std::thread::spawn(move || {
		let fx = address as *mut AexloInstance;
		let mut count = 0;
		unsafe { (aexlo_param_count(fx, &mut count), aexlo_free(fx), last_error()) }
	})
	.join()
	.unwrap();
	assert_eq!(count, AEXLO_ERR_WRONG_THREAD);
	assert_eq!(free, AEXLO_ERR_WRONG_THREAD);
	assert!(message.contains("thread"));
	assert_eq!(
		unsafe { aexlo_free(fx) },
		AEXLO_OK,
		"the owner thread can still free it"
	);
}

#[test]
fn bad_arguments_fail_with_a_message() {
	unsafe {
		let mut fx = ptr::null_mut();
		assert_eq!(
			aexlo_load(ptr::null(), ptr::null(), &mut fx),
			AEXLO_ERR_INVALID_ARGUMENT
		);
		assert_eq!(
			aexlo_load(c"no/such/plugin.aex".as_ptr(), ptr::null(), &mut fx),
			AEXLO_ERR_NOT_FOUND
		);
		assert!(last_error().contains("no/such/plugin.aex"), "{}", last_error());
		assert!(fx.is_null());

		assert_eq!(aexlo_load_entry(None, ptr::null(), &mut fx), AEXLO_ERR_INVALID_ARGUMENT);
		assert_eq!(
			aexlo_load_entry(Some(fake), ptr::null(), ptr::null_mut()),
			AEXLO_ERR_INVALID_ARGUMENT
		);

		let zero_size = AexloLoadOptions {
			struct_size: 0,
			width: 0,
			height: 0,
			output_width: 0,
			output_height: 0,
			flags: 0,
		};
		assert_eq!(
			aexlo_load_entry(Some(fake), &zero_size, &mut fx),
			AEXLO_ERR_INVALID_ARGUMENT
		);
		assert!(last_error().contains("struct_size"));

		let half_size = AexloLoadOptions {
			struct_size: size_of::<AexloLoadOptions>() as u32,
			width: 10,
			..zero_size
		};
		assert_eq!(
			aexlo_load_entry(Some(fake), &half_size, &mut fx),
			AEXLO_ERR_INVALID_ARGUMENT
		);

		let huge = AexloLoadOptions {
			width: 1 << 20,
			height: 1 << 20,
			..half_size
		};
		assert_eq!(aexlo_load_entry(Some(fake), &huge, &mut fx), AEXLO_ERR_LAYER);

		// A `struct_size` far past the struct is refused before the bytes
		// past it are read.
		let mut block = vec![0u8; 4096];
		block[..4].copy_from_slice(&4096u32.to_ne_bytes());
		let lying = block.as_ptr().cast::<AexloLoadOptions>();
		assert_eq!(aexlo_load_entry(Some(fake), lying, &mut fx), AEXLO_ERR_INVALID_ARGUMENT);
		assert!(fx.is_null());

		let mut count = 0;
		assert_eq!(aexlo_param_count(ptr::null(), &mut count), AEXLO_ERR_INVALID_ARGUMENT);
		assert_eq!(aexlo_free(ptr::null_mut()), AEXLO_OK);
	}
}

#[test]
fn a_short_buffer_reports_the_length_it_needs() {
	let fx = load(None);
	unsafe {
		let mut buf = [0 as c_char; 5];
		let mut len = 0;
		assert_eq!(
			aexlo_about(fx, buf.as_mut_ptr(), buf.len(), &mut len),
			AEXLO_ERR_BUFFER_TOO_SMALL
		);
		assert_eq!(len, "Fake effect".len());
		assert_eq!(CStr::from_ptr(buf.as_ptr()).to_str().unwrap(), "Fake");
		assert_eq!(aexlo_free(fx), AEXLO_OK);
	}
}

#[test]
fn the_library_reports_its_abi_version() {
	assert_eq!(aexlo_abi_version(), AEXLO_ABI_VERSION);
}
