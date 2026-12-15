//! Files, where the standard library has no counterpart.

use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows::Win32::Foundation::{ERROR_HANDLE_EOF, ERROR_INSUFFICIENT_BUFFER, HANDLE};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, GetFileSecurityW, PSECURITY_DESCRIPTOR, SetKernelObjectSecurity};
use windows::Win32::Storage::FileSystem::{FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard, WIN32_FIND_STREAM_DATA};
use windows::core::HSTRING;

/// Give the open file `to` the access rights the file `from` has, exactly:
/// its list of rules as it is, those it took from its folder marked so, and
/// whether it takes them. Nothing is worked out again from the folder, so
/// `to` gets no rule that `from` does not have. `to` must be open with
/// `WRITE_DAC`.
pub fn copy_access(from: &Path, to: &File) -> io::Result<()> {
	let mut descriptor = access(from)?;
	// SAFETY: a handle that is open for as long as `to` is borrowed, and a
	// whole descriptor read by `access`.
	unsafe {
		SetKernelObjectSecurity(HANDLE(to.as_raw_handle()), DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR(descriptor.as_mut_ptr().cast()))
	}?;
	Ok(())
}

/// Whether the file has data streams of its own, besides its content: a
/// new file in its place would not have them.
pub fn has_other_streams(path: &Path) -> io::Result<bool> {
	let path = HSTRING::from(path);
	let mut found = WIN32_FIND_STREAM_DATA::default();
	// SAFETY: a valid wide string, and room for one stream's description.
	let first = unsafe { FindFirstStreamW(&path, FindStreamInfoStandard, (&raw mut found).cast(), 0) };
	let find = match first {
		Ok(find) => find,
		Err(e) if e.code() == ERROR_HANDLE_EOF.to_hresult() => return Ok(false), // no stream at all
		Err(e) => return Err(e.into()),
	};
	let mut other = false;
	loop {
		let name = String::from_utf16_lossy(&found.cStreamName);
		other |= name.trim_end_matches('\0') != "::$DATA";
		// SAFETY: the search handle from above, and room for a description.
		if unsafe { FindNextStreamW(find, (&raw mut found).cast()) }.is_err() {
			break;
		}
	}
	// SAFETY: the search handle from above, closed once.
	let _ = unsafe { FindClose(find) };
	Ok(other)
}

/// Whether the file takes no rules from its folder.
#[cfg(test)]
pub fn takes_none_from_its_folder(path: &Path) -> io::Result<bool> {
	use windows::Win32::Security::{GetSecurityDescriptorControl, SE_DACL_PROTECTED};
	let mut descriptor = access(path)?;
	let (mut control, mut revision) = (0u16, 0u32);
	// SAFETY: a whole descriptor read by `access`.
	unsafe { GetSecurityDescriptorControl(PSECURITY_DESCRIPTOR(descriptor.as_mut_ptr().cast()), &mut control, &mut revision) }?;
	Ok(control & SE_DACL_PROTECTED.0 != 0)
}

/// The file's list of rules (its DACL), in a self-contained descriptor.
fn access(path: &Path) -> io::Result<Vec<u8>> {
	let path = HSTRING::from(path);
	let mut descriptor = vec![0u8; 1024];
	loop {
		let mut needed = 0u32;
		// SAFETY: a valid wide string, and a buffer of the length given.
		let read = unsafe {
			GetFileSecurityW(
				&path,
				DACL_SECURITY_INFORMATION.0,
				PSECURITY_DESCRIPTOR(descriptor.as_mut_ptr().cast()),
				descriptor.len() as u32,
				&mut needed,
			)
		}
		.ok();
		match read {
			Ok(()) => return Ok(descriptor),
			Err(e) if e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() && needed as usize > descriptor.len() => {
				descriptor.resize(needed as usize, 0)
			}
			Err(e) => return Err(e.into()),
		}
	}
}
