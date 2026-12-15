//! Files, where the standard library has no counterpart.

use std::io;
use std::path::Path;

use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, GetFileSecurityW, PSECURITY_DESCRIPTOR, SetFileSecurityW};
use windows::core::HSTRING;

/// Give `to` the access rights `from` has, exactly: its list of rules as it
/// is, those it took from its folder marked so, and whether it takes them.
/// Nothing is worked out again from the folder, so `to` gets no rule that
/// `from` does not have.
pub fn copy_access(from: &Path, to: &Path) -> io::Result<()> {
	let mut descriptor = access(from)?;
	let to = HSTRING::from(to);
	// SAFETY: a valid wide string, and a whole descriptor read by `access`.
	unsafe { SetFileSecurityW(&to, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR(descriptor.as_mut_ptr().cast())) }.ok()?;
	Ok(())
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
