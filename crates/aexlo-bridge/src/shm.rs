//! Shared memory: a file both processes map.
//!
//! The client creates the file (in `/dev/shm` on Linux) and maps it with
//! `mmap`. The server opens the same file and maps it too: with `mmap` when
//! it runs natively, and with `CreateFileMapping`/`MapViewOfFile` under
//! Wine, which backs a file mapping with the same Unix file, so both see the
//! same memory.

use std::io;
use std::path::Path;

/// A mapped file. Unmapped on drop.
pub struct Mapping {
	ptr: *mut u8,
	len: usize,
	#[cfg(windows)]
	handles: [*mut std::ffi::c_void; 2],
}

// SAFETY: the mapping is plain memory owned by this value; callers that
// share it across processes synchronize through the protocol.
unsafe impl Send for Mapping {}

impl Mapping {
	/// Create (or truncate) the file at `path`, size it to `len` bytes, and
	/// map it.
	#[cfg(unix)]
	pub fn create(path: &Path, len: usize) -> io::Result<Self> {
		let file = std::fs::OpenOptions::new()
			.read(true)
			.write(true)
			.create(true)
			.truncate(true)
			.open(path)?;
		file.set_len(len as u64)?;
		Self::map_file(&file, len)
	}

	/// Map the existing file at `path`, `len` bytes of it.
	pub fn open(path: &Path, len: usize) -> io::Result<Self> {
		#[cfg(unix)]
		{
			let file = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
			Self::map_file(&file, len)
		}
		#[cfg(windows)]
		{
			Self::map_windows(path, len)
		}
	}

	#[cfg(unix)]
	fn map_file(file: &std::fs::File, len: usize) -> io::Result<Self> {
		use std::os::fd::AsRawFd;
		if len == 0 {
			return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty mapping"));
		}
		// SAFETY: maps `len` bytes of an open file we can read and write.
		let ptr = unsafe {
			libc::mmap(
				std::ptr::null_mut(),
				len,
				libc::PROT_READ | libc::PROT_WRITE,
				libc::MAP_SHARED,
				file.as_raw_fd(),
				0,
			)
		};
		if ptr == libc::MAP_FAILED {
			return Err(io::Error::last_os_error());
		}
		Ok(Self { ptr: ptr.cast(), len })
	}

	#[cfg(windows)]
	fn map_windows(path: &Path, len: usize) -> io::Result<Self> {
		use std::ffi::c_void;
		use std::os::windows::ffi::OsStrExt;
		type Handle = *mut c_void;
		const GENERIC_READ_WRITE: u32 = 0xC000_0000;
		const FILE_SHARE_READ_WRITE: u32 = 0x3;
		const OPEN_EXISTING: u32 = 3;
		const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
		const PAGE_READWRITE: u32 = 0x4;
		const FILE_MAP_ALL_ACCESS: u32 = 0xF001F;
		#[link(name = "kernel32")]
		unsafe extern "system" {
			fn CreateFileW(
				name: *const u16,
				access: u32,
				share: u32,
				security: *mut c_void,
				disposition: u32,
				flags: u32,
				template: Handle,
			) -> Handle;
			fn CreateFileMappingW(
				file: Handle,
				security: *mut c_void,
				protect: u32,
				size_high: u32,
				size_low: u32,
				name: *const u16,
			) -> Handle;
			fn MapViewOfFile(mapping: Handle, access: u32, offset_high: u32, offset_low: u32, bytes: usize) -> *mut u8;
			fn CloseHandle(handle: Handle) -> i32;
		}
		let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
		// SAFETY: plain Win32 calls on handles this function owns; every
		// failure closes what was opened before it.
		unsafe {
			let file = CreateFileW(
				wide.as_ptr(),
				GENERIC_READ_WRITE,
				FILE_SHARE_READ_WRITE,
				std::ptr::null_mut(),
				OPEN_EXISTING,
				FILE_ATTRIBUTE_NORMAL,
				std::ptr::null_mut(),
			);
			if file as isize == -1 {
				return Err(io::Error::last_os_error());
			}
			let mapping = CreateFileMappingW(file, std::ptr::null_mut(), PAGE_READWRITE, 0, 0, std::ptr::null());
			if mapping.is_null() {
				let error = io::Error::last_os_error();
				CloseHandle(file);
				return Err(error);
			}
			let ptr = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, len);
			if ptr.is_null() {
				let error = io::Error::last_os_error();
				CloseHandle(mapping);
				CloseHandle(file);
				return Err(error);
			}
			Ok(Self {
				ptr,
				len,
				handles: [mapping, file],
			})
		}
	}

	/// The mapped bytes.
	pub fn bytes(&self) -> &[u8] {
		// SAFETY: `ptr` maps `len` bytes for as long as `self` lives.
		unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
	}

	/// The mapped bytes, writable.
	pub fn bytes_mut(&mut self) -> &mut [u8] {
		// SAFETY: as above, and `&mut self` makes this the only borrow.
		unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
	}

	/// How many bytes are mapped.
	pub fn len(&self) -> usize {
		self.len
	}
}

impl Drop for Mapping {
	fn drop(&mut self) {
		#[cfg(unix)]
		// SAFETY: unmaps exactly what `map_file` mapped.
		unsafe {
			libc::munmap(self.ptr.cast(), self.len);
		}
		#[cfg(windows)]
		{
			#[link(name = "kernel32")]
			unsafe extern "system" {
				fn UnmapViewOfFile(base: *const u8) -> i32;
				fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
			}
			// SAFETY: releases exactly what `map_windows` opened.
			unsafe {
				UnmapViewOfFile(self.ptr);
				for handle in self.handles {
					CloseHandle(handle);
				}
			}
		}
	}
}

#[cfg(all(test, unix))]
mod tests {
	use super::*;

	#[test]
	fn two_mappings_of_one_file_share_memory() {
		let path = std::env::temp_dir().join(format!("aexlo-bridge-shm-test-{}", std::process::id()));
		let mut a = Mapping::create(&path, 4096).unwrap();
		let b = Mapping::open(&path, 4096).unwrap();
		a.bytes_mut()[4095] = 42;
		assert_eq!(b.bytes()[4095], 42);
		drop((a, b));
		std::fs::remove_file(path).unwrap();
	}
}
