//! Files, where the standard library has no counterpart.

use std::io;
use std::path::Path;

use windows::Win32::Storage::FileSystem::{REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW};
use windows::core::{HSTRING, PCWSTR};

/// Put the content of `replacement` in the place of `replaced`, an existing
/// file, keeping what belongs to the file itself: its access rights, its
/// attributes and its creation time. `replacement` is gone afterwards.
///
/// On failure, `replaced` may be gone too, with `replacement` still under its
/// own name (`ERROR_UNABLE_TO_MOVE_REPLACEMENT`): the caller has to look.
pub fn replace(replaced: &Path, replacement: &Path) -> io::Result<()> {
	let (replaced, replacement) = (HSTRING::from(replaced), HSTRING::from(replacement));
	// SAFETY: both names are valid wide strings that outlive the call; no
	// backup file, no reserved pointers.
	unsafe { ReplaceFileW(&replaced, &replacement, PCWSTR::null(), REPLACEFILE_IGNORE_MERGE_ERRORS, None, None) }.map_err(io::Error::from)
}
