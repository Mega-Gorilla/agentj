//! Files, where the standard library has no counterpart.

use std::io;
use std::path::Path;

use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree, WIN32_ERROR};
use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT, SetNamedSecurityInfoW};
use windows::Win32::Security::{
	ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorControl, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
	SE_DACL_PROTECTED, UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows::core::HSTRING;

/// Give `to` the access rights `from` has: the same rules of its own, and
/// taking those of its folder or not, as `from` does. Both are files in the
/// same folder, so what they take from it is the same too.
pub fn copy_access(from: &Path, to: &Path) -> io::Result<()> {
	let (from, to) = (HSTRING::from(from), HSTRING::from(to));
	let mut dacl: *mut ACL = std::ptr::null_mut();
	let mut descriptor = PSECURITY_DESCRIPTOR::default();
	// SAFETY: the name is a valid wide string; on success the descriptor is
	// allocated for us, `dacl` points into it, and it is freed by `Local`.
	ok(unsafe {
		GetNamedSecurityInfoW(&from, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(&mut dacl), None, &mut descriptor)
	})?;
	let descriptor = Local(descriptor);
	let (mut control, mut revision) = (0u16, 0u32);
	// SAFETY: a valid descriptor, from the call above.
	unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) }?;
	let inheritance =
		if control & SE_DACL_PROTECTED.0 != 0 { PROTECTED_DACL_SECURITY_INFORMATION } else { UNPROTECTED_DACL_SECURITY_INFORMATION };
	// SAFETY: a valid wide string, and the list of rules in the descriptor,
	// which lives until the end of this function.
	ok(unsafe {
		SetNamedSecurityInfoW(
			&to,
			SE_FILE_OBJECT,
			DACL_SECURITY_INFORMATION | inheritance,
			PSID::default(),
			PSID::default(),
			Some(dacl),
			None,
		)
	})
}

fn ok(error: WIN32_ERROR) -> io::Result<()> {
	if error == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(error.0 as i32)) }
}

/// Memory Windows allocated for us, freed when dropped.
struct Local(PSECURITY_DESCRIPTOR);

impl Drop for Local {
	fn drop(&mut self) {
		// SAFETY: allocated by GetNamedSecurityInfoW, freed once.
		unsafe { LocalFree(HLOCAL(self.0.0)) };
	}
}
