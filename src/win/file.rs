//! Files, where the standard library has no counterpart.

use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path, PathBuf, Prefix};

use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows::Wdk::Storage::FileSystem::{FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile};
use windows::Win32::Foundation::{
	ERROR_HANDLE_EOF, ERROR_INSUFFICIENT_BUFFER, HANDLE, RtlNtStatusToDosError, STATUS_REPARSE_POINT_ENCOUNTERED, UNICODE_STRING,
};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, GetFileSecurityW, PSECURITY_DESCRIPTOR, SetKernelObjectSecurity};
use windows::Win32::Storage::FileSystem::{
	FILE_ATTRIBUTE_NORMAL, FILE_FLAG_BACKUP_SEMANTICS, FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
	FILE_TRAVERSE, FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard, GetDriveTypeW, WIN32_FIND_STREAM_DATA,
};
use windows::Win32::System::IO::IO_STATUS_BLOCK;
use windows::Win32::System::Kernel::{OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE};
use windows::Win32::System::WindowsProgramming::{DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE};
use windows::core::{HSTRING, PWSTR};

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

/// Open the file at the full path `path` to read, if it is on a drive of this
/// computer and no link is on the way: the file itself, or a folder anywhere
/// up to the drive, may lead to a network share. `None` = it is not, or there
/// is one. Windows refuses the link as it opens the file, so there is no time
/// between a check and the opening for one to be put there.
pub fn open_here(path: &Path) -> io::Result<Option<File>> {
	let mut parts = path.components();
	let (Some(Component::Prefix(drive)), Some(Component::RootDir)) = (parts.next(), parts.next()) else { return Ok(None) };
	let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = drive.kind() else { return Ok(None) };
	let root = format!(r"{}:\", char::from(letter));
	// SAFETY: a valid wide string. Windows knows this by itself: a drive that
	// is a network share is not asked.
	if !is_own_drive(unsafe { GetDriveTypeW(&HSTRING::from(&root)) }) {
		return Ok(None);
	}
	// a link can only be refused below a folder that is open already
	let root = File::options().access_mode(FILE_TRAVERSE.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(root)?;

	let mut name: Vec<u16> = parts.collect::<PathBuf>().as_os_str().encode_wide().collect();
	let bytes = u16::try_from(name.len() * 2).map_err(|_| io::Error::from(io::ErrorKind::InvalidFilename))?;
	let name = UNICODE_STRING { Length: bytes, MaximumLength: bytes, Buffer: PWSTR(name.as_mut_ptr()) };
	let attributes = OBJECT_ATTRIBUTES {
		Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
		RootDirectory: HANDLE(root.as_raw_handle()),
		ObjectName: &name,
		Attributes: (OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE) as u32,
		..Default::default()
	};
	let mut file = HANDLE::default();
	let mut done = IO_STATUS_BLOCK::default();
	// SAFETY: `attributes` points to a name and an open folder that outlive the
	// call, and there is room for the handle and the status.
	let status = unsafe {
		NtCreateFile(
			&mut file,
			FILE_GENERIC_READ,
			&attributes,
			&mut done,
			None,
			FILE_ATTRIBUTE_NORMAL,
			FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
			FILE_OPEN,
			FILE_SYNCHRONOUS_IO_NONALERT | FILE_NON_DIRECTORY_FILE,
			None,
			0,
		)
	};
	if status == STATUS_REPARSE_POINT_ENCOUNTERED {
		return Ok(None);
	}
	if status.is_err() {
		// SAFETY: only looks the number up.
		return Err(io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32));
	}
	// SAFETY: a file handle just opened, owned by nothing else.
	Ok(Some(unsafe { File::from_raw_handle(file.0) }))
}

/// Whether a drive of the kind `kind` (`GetDriveTypeW`) is surely one of this
/// computer: not a network share, and not unknown.
fn is_own_drive(kind: u32) -> bool {
	[DRIVE_FIXED, DRIVE_REMOVABLE, DRIVE_CDROM, DRIVE_RAMDISK].contains(&kind)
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
	fn a_file_is_opened_only_on_a_drive_of_this_computer() {
		// unknown, no such drive, removable, fixed, network, CD, RAM disk
		assert_eq!([0, 1, 2, 3, 4, 5, 6].map(is_own_drive), [false, false, true, true, false, true, true]);
		for path in [r"\\server\share\a", r"\\?\UNC\server\share\a", r"\\.\pipe\a", r"C:a", r"\a", "a", ""] {
			assert!(open_here(Path::new(path)).unwrap().is_none(), "{path}");
		}
	}

	#[test]
	fn what_is_read_is_the_file_that_was_opened() {
		use std::io::Read;
		let dir = crate::paths::test_folder("open");
		let path = dir.join("a.txt");
		std::fs::write(&path, "first").unwrap();
		let mut file = open_here(&path).unwrap().unwrap();
		// another one put in its place meanwhile is not looked at
		std::fs::rename(&path, dir.join("b.txt")).unwrap();
		std::fs::write(&path, "second").unwrap();
		let mut text = String::new();
		file.read_to_string(&mut text).unwrap();
		assert_eq!(text, "first");
		// not there, or a folder: an error, as from opening it otherwise
		assert_eq!(open_here(&dir.join("c.txt")).unwrap_err().kind(), io::ErrorKind::NotFound);
		assert_eq!(open_here(&dir.join(r"c\c.txt")).unwrap_err().kind(), io::ErrorKind::NotFound);
		assert!(open_here(&dir).is_err());
		drop(file);
		std::fs::remove_dir_all(&dir).unwrap();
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
