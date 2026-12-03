//! `AEGP Persistent Data Suite` (version 3), the host-preferences store.
//!
//! In real After Effects this suite is a window onto the application preference
//! blob (the `Prefs.txt` files). aexlo is not After Effects and keeps no such
//! blob, so we back it with a process-wide **in-memory** store: reads of unknown
//! keys honestly report "not present" (and return the caller's default, per the
//! SDK contract), while writes round-trip within the session.
//!
//! ## Why this matters beyond preferences
//! Plugins built on the aescripts licensing library (DeepGlow2, and every other
//! aescripts product) call this suite from `getLicense` during
//! `PF_Cmd_SEQUENCE_SETUP` -- `AEGP_GetApplicationBlob`, then `AEGP_DoesKeyExist`
//! on their product section. If the suite is missing, the plugin's
//! `AEGP_SuiteHandler::LoadSuite` throws `MissingSuiteError`, and that C++
//! exception unwinds through our `extern "C"` boundary and aborts the process.
//! Providing a faithful (if empty) suite lets the license check run to
//! completion: a genuinely licensed plugin validates and renders clean; an
//! unactivated (trial) one concludes "no license" and renders its watermark --
//! either way it *runs* instead of aborting (aexlo never bypasses license checks).

use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use crate::core::diagnostics::diag;
use crate::sys::{
	A_Boolean, A_Err, A_FpLong, A_char, A_long, A_u_long, AEGP_MemHandle, AEGP_PersistentBlobH,
	AEGP_PersistentDataSuite3, AEGP_PluginID, PF_Err_BAD_CALLBACK_PARAM, PF_Err_NONE,
};

/// A single stored preference value, tagged by the setter that wrote it.
enum Value {
	Data(Vec<u8>),
	Str(Vec<u8>),
	Long(A_long),
	FpLong(A_FpLong),
}

/// Process-wide preference store, keyed by `(section, value)`.
static STORE: LazyLock<Mutex<HashMap<(String, String), Value>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// [`STORE`], usable even after a guarded callback panicked while holding it.
fn store() -> MutexGuard<'static, HashMap<(String, String), Value>> {
	STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Opaque, never-dereferenced token handed back as the "application blob".
///
/// Plugins treat `AEGP_PersistentBlobH` as opaque and only pass it back to us, so
/// any stable non-null address serves; we ignore it and operate on [`STORE`].
static BLOB_SENTINEL: u8 = 0;

fn blob_handle() -> AEGP_PersistentBlobH {
	&BLOB_SENTINEL as *const u8 as AEGP_PersistentBlobH
}

/// # Safety
/// `p` must be null or a valid null-terminated C string.
unsafe fn key(p: *const A_char) -> String {
	if p.is_null() {
		return String::new();
	}
	unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// Copy `bytes` (plus a NUL) into `bufZ`, honoring `buf_size`, and report the
/// size actually required via `actual` -- matching the `AEGP_GetString` contract
/// (an undersized buffer yields `""` and the needed size).
///
/// # Safety
/// `bufZ` must be null or writable for `buf_size` bytes; `actual` must be null or
/// a writable `A_u_long`.
unsafe fn write_str(bytes: &[u8], bufZ: *mut A_char, buf_size: A_u_long, actual: *mut A_u_long) {
	let needed = bytes.len() as A_u_long + 1;
	if !actual.is_null() {
		unsafe { *actual = needed };
	}
	if bufZ.is_null() || buf_size == 0 {
		return;
	}
	if needed <= buf_size {
		unsafe {
			std::ptr::copy_nonoverlapping(bytes.as_ptr() as *const A_char, bufZ, bytes.len());
			*bufZ.add(bytes.len()) = 0;
		}
	} else {
		unsafe { *bufZ = 0 };
	}
}

unsafe extern "C" fn get_application_blob(blobPH: *mut AEGP_PersistentBlobH) -> A_Err {
	crate::core::ffi::guard("get_application_blob", || {
		diag!("AEGPPersistentDataSuite/AEGP_GetApplicationBlob");
		if !blobPH.is_null() {
			unsafe { *blobPH = blob_handle() };
		}
		0
	})
}

unsafe extern "C" fn get_num_sections(_blobH: AEGP_PersistentBlobH, num: *mut A_long) -> A_Err {
	crate::core::ffi::guard("get_num_sections", || {
		diag!("AEGPPersistentDataSuite/AEGP_GetNumSections");
		if !num.is_null() {
			let store = store();
			let mut sections: Vec<&String> = store.keys().map(|(s, _)| s).collect();
			sections.sort();
			sections.dedup();
			unsafe { *num = sections.len() as A_long };
		}
		0
	})
}

unsafe extern "C" fn get_section_key_by_index(
	_blobH: AEGP_PersistentBlobH,
	section_index: A_long,
	max_section_size: A_long,
	section_keyZ: *mut A_char,
) -> A_Err {
	crate::core::ffi::guard("get_section_key_by_index", || {
		diag!("AEGPPersistentDataSuite/AEGP_GetSectionKeyByIndex",
			"section_index" => section_index,
		);
		let store = store();
		let mut sections: Vec<String> = store.keys().map(|(s, _)| s.clone()).collect();
		sections.sort();
		sections.dedup();
		let name = sections.get(section_index as usize).cloned().unwrap_or_default();
		unsafe {
			write_str(
				name.as_bytes(),
				section_keyZ,
				max_section_size.max(0) as A_u_long,
				std::ptr::null_mut(),
			)
		};
		0
	})
}

unsafe extern "C" fn does_key_exist(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
	existsPB: *mut A_Boolean,
) -> A_Err {
	crate::core::ffi::guard("does_key_exist", || {
		diag!("AEGPPersistentDataSuite/AEGP_DoesKeyExist",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
		);
		log::debug!("AEGP_DoesKeyExist [{}] {}", unsafe { key(section_keyZ) }, unsafe {
			key(value_keyZ)
		});
		let exists = {
			let store = store();
			store.contains_key(&(unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) }))
		};
		if !existsPB.is_null() {
			unsafe { *existsPB = A_Boolean::from(exists) };
		}
		0
	})
}

unsafe extern "C" fn get_num_keys(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	num: *mut A_long,
) -> A_Err {
	crate::core::ffi::guard("get_num_keys", || {
		diag!("AEGPPersistentDataSuite/AEGP_GetNumKeys",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
		);
		if !num.is_null() {
			let section = unsafe { key(section_keyZ) };
			let store = store();
			let count = store.keys().filter(|(s, _)| *s == section).count();
			unsafe { *num = count as A_long };
		}
		0
	})
}

unsafe extern "C" fn get_value_key_by_index(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	key_index: A_long,
	max_key_size: A_long,
	value_keyZ: *mut A_char,
) -> A_Err {
	crate::core::ffi::guard("get_value_key_by_index", || {
		diag!("AEGPPersistentDataSuite/AEGP_GetValueKeyByIndex",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"key_index" => key_index,
		);
		let section = unsafe { key(section_keyZ) };
		let store = store();
		let mut values: Vec<String> = store
			.keys()
			.filter(|(s, _)| *s == section)
			.map(|(_, v)| v.clone())
			.collect();
		values.sort();
		let name = values.get(key_index as usize).cloned().unwrap_or_default();
		unsafe {
			write_str(
				name.as_bytes(),
				value_keyZ,
				max_key_size.max(0) as A_u_long,
				std::ptr::null_mut(),
			)
		};
		0
	})
}

unsafe extern "C" fn get_data_handle(
	_plugin_id: AEGP_PluginID,
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
	defaultH0: AEGP_MemHandle,
	valuePH: *mut AEGP_MemHandle,
) -> A_Err {
	crate::core::ffi::guard("get_data_handle", || {
		diag!("AEGPPersistentDataSuite/AEGP_GetDataHandle",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
		);
		if valuePH.is_null() {
			return PF_Err_BAD_CALLBACK_PARAM;
		}
		let k = (unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) });
		let mut store = store();
		let bytes = match store.get(&k) {
			Some(Value::Data(bytes)) => Some(bytes.clone()),
			_ if defaultH0.is_null() => None,
			_ => {
				// Not found: the default is the value, and is written back as the
				// SDK specifies.
				let Some(default) = super::aegp_memory::handle_bytes(defaultH0) else {
					return PF_Err_BAD_CALLBACK_PARAM;
				};
				store.insert(k, Value::Data(default.clone()));
				Some(default)
			}
		};
		// No value and no default: a null handle, the SDK's "no data".
		let handle = bytes.map_or(std::ptr::null_mut(), super::aegp_memory::handle_from_bytes);
		unsafe { *valuePH = handle };
		PF_Err_NONE
	})
}

unsafe extern "C" fn get_data(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
	data_sizeLu: A_u_long,
	defaultPV0: *const std::os::raw::c_void,
	bufPV: *mut std::os::raw::c_void,
) -> A_Err {
	crate::core::ffi::guard("get_data", || {
		diag!("AEGPPersistentDataSuite/AEGP_GetData",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
			"data_sizeLu" => data_sizeLu,
		);
		let k = (unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) });
		log::debug!("AEGP_PersistentData [{}] {}", k.0, k.1);
		let size = data_sizeLu as usize;
		let mut store = store();
		if let Some(Value::Data(bytes)) = store.get(&k)
			&& bytes.len() == size
			&& !bufPV.is_null()
		{
			unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), bufPV as *mut u8, size) };
			return 0;
		}
		// Not found (or size mismatch): fall back to the default, writing it back to
		// the store as the SDK specifies.
		let default: Vec<u8> = if defaultPV0.is_null() {
			vec![0u8; size]
		} else {
			unsafe { std::slice::from_raw_parts(defaultPV0 as *const u8, size) }.to_vec()
		};
		if !bufPV.is_null() && size > 0 {
			unsafe { std::ptr::copy_nonoverlapping(default.as_ptr(), bufPV as *mut u8, size) };
		}
		store.insert(k, Value::Data(default));
		0
	})
}

unsafe extern "C" fn get_string(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
	defaultZ0: *const A_char,
	buf_sizeLu: A_u_long,
	bufZ: *mut A_char,
	actual_buf_sizeLu0: *mut A_u_long,
) -> A_Err {
	crate::core::ffi::guard("get_string", || {
		diag!("AEGPPersistentDataSuite/AEGP_GetString",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
			"buf_sizeLu" => buf_sizeLu,
		);
		let k = (unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) });
		log::debug!("AEGP_PersistentData [{}] {}", k.0, k.1);
		let mut store = store();
		if let Some(Value::Str(bytes)) = store.get(&k) {
			unsafe { write_str(bytes, bufZ, buf_sizeLu, actual_buf_sizeLu0) };
			return 0;
		}
		let default = unsafe { key(defaultZ0) };
		unsafe { write_str(default.as_bytes(), bufZ, buf_sizeLu, actual_buf_sizeLu0) };
		store.insert(k, Value::Str(default.into_bytes()));
		0
	})
}

unsafe extern "C" fn get_long(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
	defaultL: A_long,
	valuePL: *mut A_long,
) -> A_Err {
	crate::core::ffi::guard("get_long", || {
		diag!("AEGPPersistentDataSuite/AEGP_GetLong",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
			"defaultL" => defaultL,
		);
		let k = (unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) });
		log::debug!("AEGP_PersistentData [{}] {}", k.0, k.1);
		let mut store = store();
		let value = match store.get(&k) {
			Some(Value::Long(v)) => *v,
			_ => {
				store.insert(k, Value::Long(defaultL));
				defaultL
			}
		};
		if !valuePL.is_null() {
			unsafe { *valuePL = value };
		}
		0
	})
}

unsafe extern "C" fn get_fp_long(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
	defaultF: A_FpLong,
	valuePF: *mut A_FpLong,
) -> A_Err {
	crate::core::ffi::guard("get_fp_long", || {
		diag!("AEGPPersistentDataSuite/AEGP_GetFpLong",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
			"defaultF" => defaultF,
		);
		let k = (unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) });
		log::debug!("AEGP_PersistentData [{}] {}", k.0, k.1);
		let mut store = store();
		let value = match store.get(&k) {
			Some(Value::FpLong(v)) => *v,
			_ => {
				store.insert(k, Value::FpLong(defaultF));
				defaultF
			}
		};
		if !valuePF.is_null() {
			unsafe { *valuePF = value };
		}
		0
	})
}

unsafe extern "C" fn set_data_handle(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
	valueH: AEGP_MemHandle,
) -> A_Err {
	crate::core::ffi::guard("set_data_handle", || {
		diag!("AEGPPersistentDataSuite/AEGP_SetDataHandle",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
		);
		let Some(bytes) = super::aegp_memory::handle_bytes(valueH) else {
			return PF_Err_BAD_CALLBACK_PARAM;
		};
		let k = (unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) });
		store().insert(k, Value::Data(bytes));
		PF_Err_NONE
	})
}

unsafe extern "C" fn set_data(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
	data_sizeLu: A_u_long,
	dataPV: *const std::os::raw::c_void,
) -> A_Err {
	crate::core::ffi::guard("set_data", || {
		diag!("AEGPPersistentDataSuite/AEGP_SetData",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
			"data_sizeLu" => data_sizeLu,
		);
		let k = (unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) });
		log::debug!("AEGP_PersistentData [{}] {}", k.0, k.1);
		let bytes = if dataPV.is_null() {
			Vec::new()
		} else {
			unsafe { std::slice::from_raw_parts(dataPV as *const u8, data_sizeLu as usize) }.to_vec()
		};
		store().insert(k, Value::Data(bytes));
		0
	})
}

unsafe extern "C" fn set_string(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
	strZ: *const A_char,
) -> A_Err {
	crate::core::ffi::guard("set_string", || {
		diag!("AEGPPersistentDataSuite/AEGP_SetString",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
		);
		let k = (unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) });
		log::debug!("AEGP_PersistentData [{}] {}", k.0, k.1);
		STORE
			.lock()
			.unwrap()
			.insert(k, Value::Str(unsafe { key(strZ) }.into_bytes()));
		0
	})
}

unsafe extern "C" fn set_long(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
	valueL: A_long,
) -> A_Err {
	crate::core::ffi::guard("set_long", || {
		diag!("AEGPPersistentDataSuite/AEGP_SetLong",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
			"valueL" => valueL,
		);
		let k = (unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) });
		log::debug!("AEGP_PersistentData [{}] {}", k.0, k.1);
		store().insert(k, Value::Long(valueL));
		0
	})
}

unsafe extern "C" fn set_fp_long(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
	valueF: A_FpLong,
) -> A_Err {
	crate::core::ffi::guard("set_fp_long", || {
		diag!("AEGPPersistentDataSuite/AEGP_SetFpLong",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
			"valueF" => valueF,
		);
		let k = (unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) });
		log::debug!("AEGP_PersistentData [{}] {}", k.0, k.1);
		store().insert(k, Value::FpLong(valueF));
		0
	})
}

unsafe extern "C" fn delete_entry(
	_blobH: AEGP_PersistentBlobH,
	section_keyZ: *const A_char,
	value_keyZ: *const A_char,
) -> A_Err {
	crate::core::ffi::guard("delete_entry", || {
		diag!("AEGPPersistentDataSuite/AEGP_DeleteEntry",
			"section_keyZ" => format!("{:?}", unsafe { key(section_keyZ) }),
			"value_keyZ" => format!("{:?}", unsafe { key(value_keyZ) }),
		);
		let k = (unsafe { key(section_keyZ) }, unsafe { key(value_keyZ) });
		log::debug!("AEGP_PersistentData [{}] {}", k.0, k.1);
		store().remove(&k);
		0
	})
}

unsafe extern "C" fn get_prefs_directory(unicode_pathPH: *mut AEGP_MemHandle) -> A_Err {
	crate::core::ffi::guard("get_prefs_directory", || {
		diag!("AEGPPersistentDataSuite/AEGP_GetPrefsDirectory");
		// "empty string if no file": we have no prefs directory, so report none.
		if !unicode_pathPH.is_null() {
			unsafe { *unicode_pathPH = std::ptr::null_mut() };
		}
		0
	})
}

/// Build the `AEGP Persistent Data Suite` v3 vtable.
///
/// `const` so it can initialize the shared [`SUITE_CONTAINER`](crate::suites::SUITE_CONTAINER)
/// static; all per-call state lives in the [`STORE`] global, not the vtable.
pub(super) const fn create_persistent_data_suite_3() -> AEGP_PersistentDataSuite3 {
	AEGP_PersistentDataSuite3 {
		AEGP_GetApplicationBlob: Some(get_application_blob),
		AEGP_GetNumSections: Some(get_num_sections),
		AEGP_GetSectionKeyByIndex: Some(get_section_key_by_index),
		AEGP_DoesKeyExist: Some(does_key_exist),
		AEGP_GetNumKeys: Some(get_num_keys),
		AEGP_GetValueKeyByIndex: Some(get_value_key_by_index),
		AEGP_GetDataHandle: Some(get_data_handle),
		AEGP_GetData: Some(get_data),
		AEGP_GetString: Some(get_string),
		AEGP_GetLong: Some(get_long),
		AEGP_GetFpLong: Some(get_fp_long),
		AEGP_SetDataHandle: Some(set_data_handle),
		AEGP_SetData: Some(set_data),
		AEGP_SetString: Some(set_string),
		AEGP_SetLong: Some(set_long),
		AEGP_SetFpLong: Some(set_fp_long),
		AEGP_DeleteEntry: Some(delete_entry),
		AEGP_GetPrefsDirectory: Some(get_prefs_directory),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::suites::aegp_memory::{handle_bytes, handle_from_bytes};

	#[test]
	fn data_handles_round_trip_through_the_store() {
		let section = c"aexlo-test-handles";
		let value = c"blob";
		let blob = blob_handle();
		let mut out: AEGP_MemHandle = std::ptr::null_mut();

		// Nothing stored and no default: a null handle.
		let err = unsafe {
			get_data_handle(
				0,
				blob,
				section.as_ptr(),
				value.as_ptr(),
				std::ptr::null_mut(),
				&mut out,
			)
		};
		assert_eq!((err, out.is_null()), (PF_Err_NONE, true));

		// The default is returned and written back.
		let default = handle_from_bytes(vec![1, 2, 3]);
		let err = unsafe { get_data_handle(0, blob, section.as_ptr(), value.as_ptr(), default, &mut out) };
		assert_eq!(err, PF_Err_NONE);
		assert_eq!(handle_bytes(out).as_deref(), Some(&[1u8, 2, 3][..]));

		// A set handle is what the next get returns.
		let set = handle_from_bytes(vec![9, 8]);
		assert_eq!(
			unsafe { set_data_handle(blob, section.as_ptr(), value.as_ptr(), set) },
			PF_Err_NONE
		);
		let err = unsafe { get_data_handle(0, blob, section.as_ptr(), value.as_ptr(), default, &mut out) };
		assert_eq!(err, PF_Err_NONE);
		assert_eq!(handle_bytes(out).as_deref(), Some(&[9u8, 8][..]));

		// A handle the memory suite did not hand out is refused.
		let foreign = 0x10 as AEGP_MemHandle;
		assert_eq!(
			unsafe { set_data_handle(blob, section.as_ptr(), value.as_ptr(), foreign) },
			PF_Err_BAD_CALLBACK_PARAM
		);
		store().retain(|(s, _), _| s != "aexlo-test-handles");
	}
}
