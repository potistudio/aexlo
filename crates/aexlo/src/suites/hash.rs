//! Deterministic 128-bit hashes for plugin-defined cache keys.
//!
//! Digests are XXH3-128, whose output is fixed by the XXH3 specification, so a
//! key stays the same across runs, builds, and Rust releases. It is not
//! collision resistant against crafted input; that is not needed here, because
//! the bytes come from the plugin itself, which already runs in-process, and
//! compute cache entries are scoped per class.
use crate::sys::*;
use std::ffi::c_void;
use xxhash_rust::xxh3::{Xxh3, xxh3_128};

unsafe fn hash(size: A_u_longlong, data: *const c_void, out: *mut AEGP_GUID, mix: bool) -> A_Err {
	if out.is_null() || (size != 0 && data.is_null()) || size > isize::MAX as u64 {
		return PF_Err_BAD_CALLBACK_PARAM;
	}
	let bytes: &[u8] = if size == 0 {
		&[]
	} else {
		// SDK callers supply a readable buffer of the stated size.
		unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size as usize) }
	};
	let digest = if mix {
		let mut hasher = Xxh3::new();
		for word in unsafe { (*out).bytes } {
			hasher.update(&word.to_le_bytes());
		}
		hasher.update(bytes);
		hasher.digest128()
	} else {
		xxh3_128(bytes)
	};
	let digest = digest.to_le_bytes();
	let mut words = [0; 4];
	let (chunks, _) = digest.as_chunks::<4>();
	for (word, chunk) in words.iter_mut().zip(chunks) {
		*word = i32::from_le_bytes(*chunk);
	}
	unsafe {
		(*out).bytes = words;
	}
	PF_Err_NONE
}
unsafe extern "C" fn create(size: A_u_longlong, data: *const c_void, out: *mut AEGP_GUID) -> A_Err {
	crate::core::ffi::guard("create_hash_from_ptr", || unsafe { hash(size, data, out, false) })
}
unsafe extern "C" fn mix(size: A_u_longlong, data: *const c_void, out: *mut AEGP_GUID) -> A_Err {
	crate::core::ffi::guard("hash_mix_in_ptr", || unsafe { hash(size, data, out, true) })
}
pub(crate) static SUITE: AEGP_HashSuite1 = AEGP_HashSuite1 {
	AEGP_CreateHashFromPtr: Some(create),
	AEGP_HashMixInPtr: Some(mix),
};

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn stable_hash_and_mix_depend_on_bytes() {
		let mut first = AEGP_GUID { bytes: [0; 4] };
		let mut second = first;
		let data = b"abc";
		unsafe {
			assert_eq!(create(3, data.as_ptr().cast(), &mut first), 0);
			assert_eq!(create(3, data.as_ptr().cast(), &mut second), 0);
			assert_eq!(first.bytes, second.bytes);
			assert_eq!(mix(1, data.as_ptr().cast(), &mut second), 0);
			assert_ne!(first.bytes, second.bytes);
			assert_ne!(create(1, std::ptr::null(), &mut first), 0);
		}
	}

	#[test]
	fn create_matches_the_xxh3_128_reference_vector() {
		// XXH3_128bits of empty input from the xxHash sanity tests:
		// high64 0x99AA06D3014798D8, low64 0x6001C324468D497F.
		let mut guid = AEGP_GUID { bytes: [7; 4] };
		unsafe {
			assert_eq!(create(0, std::ptr::null(), &mut guid), 0);
		}
		assert_eq!(guid.bytes, [0x468D497F, 0x6001C324, 0x014798D8, 0x99AA06D3_u32 as i32]);
	}

	#[test]
	fn mix_hashes_the_previous_guid_before_the_data() {
		let prev = [1, -2, 3, -4];
		let mut guid = AEGP_GUID { bytes: prev };
		unsafe {
			assert_eq!(mix(3, b"abc".as_ptr().cast(), &mut guid), 0);
		}
		let mut joined: Vec<u8> = prev.iter().flat_map(|w: &i32| w.to_le_bytes()).collect();
		joined.extend_from_slice(b"abc");
		let mut expected = AEGP_GUID { bytes: [0; 4] };
		unsafe {
			assert_eq!(create(joined.len() as u64, joined.as_ptr().cast(), &mut expected), 0);
		}
		assert_eq!(guid.bytes, expected.bytes);
	}
}
