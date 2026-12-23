//! Files, where the standard library has no counterpart.

use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows::Win32::Foundation::{ERROR_HANDLE_EOF, ERROR_INSUFFICIENT_BUFFER, HANDLE};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, GetFileSecurityW, PSECURITY_DESCRIPTOR, SetKernelObjectSecurity};
use windows::Win32::Storage::FileSystem::{
	FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard, GetDriveTypeW, WIN32_FIND_STREAM_DATA,
};
use windows::Win32::System::WindowsProgramming::DRIVE_REMOTE;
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

/// Whether the drive letter `drive` is given to a network share. Windows knows
/// that by itself: the share is not asked.
pub fn is_remote_drive(drive: &str) -> bool {
	let root = HSTRING::from(format!(r"{drive}:\"));
	// SAFETY: a valid wide string.
	unsafe { GetDriveTypeW(&root) == DRIVE_REMOTE }
}

/// Whether the file has data streams of its own, besides its content: a
/// new file in its place would not have them. An error if they cannot all be
/// looked at.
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
	let mut first = true;
	let names = std::iter::from_fn(|| {
		if !std::mem::take(&mut first) {
			// SAFETY: the search handle from above, and room for a description.
			match unsafe { FindNextStreamW(find, (&raw mut found).cast()) } {
				Ok(()) => {}
				Err(e) if e.code() == ERROR_HANDLE_EOF.to_hresult() => return None,
				Err(e) => return Some(Err(e.into())),
			}
		}
		Some(Ok(String::from_utf16_lossy(&found.cStreamName).trim_end_matches('\0').to_owned()))
	});
	let other = any_other(names);
	// SAFETY: the search handle from above, closed once.
	let _ = unsafe { FindClose(find) };
	other
}

/// Whether any of the streams named is not the file's content, the first
/// error if one comes before such a stream.
fn any_other(names: impl Iterator<Item = io::Result<String>>) -> io::Result<bool> {
	for name in names {
		if name? != "::$DATA" {
			return Ok(true);
		}
	}
	Ok(false)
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

#[cfg(test)]
mod tests {
	use super::*;

	fn names(list: Vec<io::Result<&str>>) -> io::Result<bool> {
		any_other(list.into_iter().map(|n| n.map(str::to_owned)))
	}

	#[test]
	fn a_stream_that_cannot_be_looked_at_is_not_taken_for_none() {
		assert!(!names(vec![Ok("::$DATA")]).unwrap());
		assert!(names(vec![Ok("::$DATA"), Ok(":note:$DATA")]).unwrap());
		// the search fails before the rest are seen: not "none"
		let failed = names(vec![Ok("::$DATA"), Err(io::Error::other("cannot go on"))]);
		assert_eq!(failed.unwrap_err().to_string(), "cannot go on");
		// one is enough, whatever comes after it
		assert!(names(vec![Ok(":note:$DATA"), Err(io::Error::other("cannot go on"))]).unwrap());
	}
}
