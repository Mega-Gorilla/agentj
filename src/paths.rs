//! Where things are: AgentJ's own data (session list, settings, log), the
//! agents' folders, and reading and writing JSON files there safely.
//!
//! AgentJ's data is not kept next to the exe, because OpenDeck replaces the
//! whole plugin folder when the plugin is updated.

use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// `%LOCALAPPDATA%\AgentJ`, created if need be. Falls back to the exe's
/// folder when that cannot be had.
pub fn data_dir() -> PathBuf {
	let dir = std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("AgentJ"));
	match dir {
		Some(dir) if std::fs::create_dir_all(&dir).is_ok() => dir,
		_ => exe_dir(),
	}
}

/// The path of a file in the data folder.
pub fn data_file(name: &str) -> PathBuf {
	data_dir().join(name)
}

/// The folder the running exe is in: the plugin folder.
pub fn exe_dir() -> PathBuf {
	std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)).unwrap_or_default()
}

/// The user's home folder.
pub fn home() -> PathBuf {
	PathBuf::from(std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap_or_default())
}

/// Claude Code's folder: `~/.claude`.
pub fn claude_home() -> PathBuf {
	home().join(".claude")
}

/// Codex's folder: `CODEX_HOME`, or `~/.codex`.
pub fn codex_home() -> PathBuf {
	std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".codex"))
}

/// A JSON file read into `T`, or None when there is no such file. An error
/// when it is there but cannot be read or does not parse (now: another
/// program may be holding it, or writing it): the caller must not take that
/// for a missing file, or it writes over what is in it.
pub fn load_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
	let bytes = match std::fs::read(path) {
		Ok(bytes) => bytes,
		Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
		Err(e) => return Err(e),
	};
	serde_json::from_slice(&bytes).map(Some).map_err(|e| io::Error::new(ErrorKind::InvalidData, format!("does not parse: {e}")))
}

/// Write `value` to a JSON file (pretty, with a final newline), atomically.
pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
	let mut json = serde_json::to_vec_pretty(value)?;
	json.push(b'\n');
	write_atomic(path, &json)
}

/// Write a file so that it is either all old or all new, even if the program
/// stops halfway: into a new file next to it first, which then takes its
/// place in one step (`rename`). For AgentJ's own files: a file of the user's
/// is written in place (see `hooks`).
///
/// A file that is there already keeps its access rights: the new file gets
/// them before anything is written to it, and nobody else can open it until
/// then. What else a file can carry, a new one would not keep, so a file
/// that has it is not written: data streams of its own, and encryption (EFS)
/// that a new file in its folder would not get. A link is followed, and the
/// file it points to is the one written.
///
/// On failure the file is as it was, and the new file is removed.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
	let path = &followed(path)?;
	let original = match std::fs::metadata(path) {
		Ok(meta) => Some(meta),
		Err(e) if e.kind() == ErrorKind::NotFound => None,
		Err(e) => return Err(e),
	};
	if original.is_some() && crate::win::file::has_other_streams(path)? {
		return Err(io::Error::new(ErrorKind::Unsupported, "it has data streams of its own, which a new file would not keep"));
	}
	let (temp, file) = create_temp(path)?;
	let written = fill(path, original.as_ref(), file, bytes).and_then(|()| std::fs::rename(&temp, path));
	if written.is_err() {
		let _ = std::fs::remove_file(&temp);
	}
	written
}

/// The new file for `path`, as made by `create_temp`: the access rights and
/// encryption of what is there, then the content.
fn fill(path: &Path, original: Option<&Metadata>, mut file: File, bytes: &[u8]) -> io::Result<()> {
	if let Some(original) = original {
		crate::win::file::copy_access(path, &file)?;
		if !keeps_encryption(original.file_attributes(), file.metadata()?.file_attributes()) {
			return Err(io::Error::new(ErrorKind::Unsupported, "it is encrypted, and a new file in its folder would not be"));
		}
	}
	file.write_all(bytes)?;
	file.sync_all()
}

/// Whether a new file with `new` attributes keeps the encryption of the file
/// with `old` ones.
fn keeps_encryption(old: u32, new: u32) -> bool {
	const ENCRYPTED: u32 = 0x4000; // FILE_ATTRIBUTE_ENCRYPTED
	old & ENCRYPTED == 0 || new & ENCRYPTED != 0
}

/// `path`, or the file it points to if it is a link.
pub fn followed(path: &Path) -> io::Result<PathBuf> {
	match std::fs::symlink_metadata(path) {
		Ok(meta) if meta.is_symlink() => std::fs::canonicalize(path),
		Ok(_) => Ok(path.to_owned()),
		Err(e) if e.kind() == ErrorKind::NotFound => Ok(path.to_owned()),
		Err(e) => Err(e),
	}
}

/// Temporary files made by this process so far, for their names.
static TEMPS: AtomicU64 = AtomicU64::new(0);

/// A new, empty file next to `path`, under a name no file had: a file that is
/// there already, of whoever, is never opened. Nobody else can open it while
/// the file returned is open, and it may have its access rights set.
fn create_temp(path: &Path) -> io::Result<(PathBuf, File)> {
	// GENERIC_WRITE, to write it; WRITE_DAC, to set its access rights;
	// FILE_READ_ATTRIBUTES, to see whether it is encrypted.
	const ACCESS: u32 = 0x4000_0000 | 0x0004_0000 | 0x0080;
	let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	for _ in 0..16 {
		let n = TEMPS.fetch_add(1, Ordering::Relaxed);
		let temp = path.with_file_name(format!("{name}.{}-{n}.tmp", std::process::id()));
		match OpenOptions::new().write(true).access_mode(ACCESS).share_mode(0).create_new(true).open(&temp) {
			Ok(file) => return Ok((temp, file)),
			Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
			Err(e) => return Err(e),
		}
	}
	Err(io::Error::new(ErrorKind::AlreadyExists, format!("no free name for a temporary file next to {}", path.display())))
}

/// Make `link` a link to `file`, for a test; false if this computer does
/// not let it (making links takes developer mode or an administrator), and
/// the test is skipped. Never skipped in CI (`CI` set, as GitHub Actions
/// does): there, not making it is a failure, so that a test passing there
/// has run.
#[cfg(test)]
pub fn link_made(file: &Path, link: &Path) -> bool {
	match std::os::windows::fs::symlink_file(file, link) {
		Ok(()) => true,
		Err(e) if e.raw_os_error() == Some(1314) && std::env::var_os("CI").is_none() => {
			eprintln!("no link made, not tested: {e}");
			false
		}
		Err(e) => panic!("cannot make a link: {e}"),
	}
}

/// A new, empty folder for one test, made by it: a folder that is there
/// already is never used, so removing this one afterwards removes nothing else.
#[cfg(test)]
pub fn test_folder(test: &str) -> PathBuf {
	static FOLDERS: AtomicU64 = AtomicU64::new(0);
	loop {
		let n = FOLDERS.fetch_add(1, Ordering::Relaxed);
		let dir = std::env::temp_dir().join(format!("agentj-test-{test}-{}-{n}", std::process::id()));
		match std::fs::create_dir(&dir) {
			Ok(()) => return dir,
			Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
			Err(e) => panic!("cannot make {}: {e}", dir.display()),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn names(dir: &Path) -> Vec<String> {
		let mut names: Vec<String> =
			std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
		names.sort();
		names
	}

	fn read(path: &Path) -> Option<Vec<i32>> {
		load_json(path).unwrap()
	}

	/// What `icacls` says about the access rights of `file`, after doing `args`.
	fn icacls(file: &Path, args: &[&str]) -> String {
		let out = std::process::Command::new("icacls").arg(file).args(args).output().unwrap();
		assert!(out.status.success(), "icacls {args:?}: {}", String::from_utf8_lossy(&out.stdout));
		String::from_utf8_lossy(&out.stdout).into_owned()
	}

	#[test]
	fn json_written_is_read_back_and_replaces_what_was_there() {
		let dir = test_folder("json");
		let file = dir.join("x.json");
		write_json(&file, &vec![1, 2]).unwrap();
		write_json(&file, &vec![3]).unwrap();
		assert_eq!(read(&file), Some(vec![3]));
		assert_eq!(names(&dir), ["x.json"]); // no temporary file left
		assert_eq!(read(&dir.join("missing.json")), None);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_file_that_does_not_parse_is_not_taken_for_a_missing_one() {
		let dir = test_folder("parse");
		let file = dir.join("x.json");
		for text in ["{ not json", "", "[1, 2"] {
			std::fs::write(&file, text).unwrap();
			assert_eq!(load_json::<Vec<i32>>(&file).unwrap_err().kind(), ErrorKind::InvalidData, "{text:?}");
		}
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_file_that_is_there_already_is_never_written_over() {
		let dir = test_folder("others");
		let file = dir.join("x.json");
		let theirs = dir.join("x.json.tmp");
		std::fs::write(&theirs, "someone else's").unwrap();
		write_json(&file, &1).unwrap();
		assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "someone else's");
		assert_eq!(names(&dir), ["x.json", "x.json.tmp"]);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_failed_write_leaves_what_was_there_and_no_temporary_file() {
		let dir = test_folder("fail");
		// a folder where the file would go: the new file is written, but
		// cannot take its place
		let file = dir.join("x.json");
		std::fs::create_dir(&file).unwrap();
		assert!(write_json(&file, &1).is_err());
		assert!(file.is_dir());
		assert_eq!(names(&dir), ["x.json"]);
		// a folder that is not there: nothing is made
		assert!(write_json(&dir.join("missing").join("x.json"), &1).is_err());
		assert_eq!(names(&dir), ["x.json"]);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	/// Save `file` again: its access rights must be just as they were.
	fn saved_with_the_same_rights(file: &Path, value: i32) {
		let before = (icacls(file, &[]), crate::win::file::takes_none_from_its_folder(file).unwrap());
		write_json(file, &vec![value]).unwrap();
		assert_eq!((icacls(file, &[]), crate::win::file::takes_none_from_its_folder(file).unwrap()), before);
		assert_eq!(read(file), Some(vec![value]));
	}

	#[test]
	fn a_file_keeps_its_own_access_rights() {
		let dir = test_folder("rights");
		let file = dir.join("x.json");
		// as made: only what it takes from the folder
		std::fs::write(&file, "[1]").unwrap();
		saved_with_the_same_rights(&file, 2);
		// a rule of its own on top of those (Users may read)
		icacls(&file, &["/grant", "*S-1-5-32-545:(R)"]);
		saved_with_the_same_rights(&file, 3);
		// only rules of its own, none taken from the folder (marked (I))
		icacls(&file, &["/inheritance:d"]);
		assert!(!icacls(&file, &[]).contains("(I)"));
		assert!(crate::win::file::takes_none_from_its_folder(&file).unwrap());
		saved_with_the_same_rights(&file, 4);
		assert_eq!(names(&dir), ["x.json"]);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_file_moved_in_gets_no_rules_of_its_folder() {
		// made in a folder that passes nothing on, then moved: it takes rules
		// from its new folder, but has none of them yet
		let dir = test_folder("moved");
		let other = dir.join("other");
		std::fs::create_dir(&other).unwrap();
		let me = std::env::var("USERNAME").unwrap();
		icacls(&other, &["/inheritance:r", "/grant:r", &format!("{me}:(F)"), "*S-1-5-18:(F)"]);
		std::fs::write(other.join("x.json"), "[1]").unwrap();
		let file = dir.join("x.json");
		std::fs::rename(other.join("x.json"), &file).unwrap();
		// (how a new file's rules are set differs between machines, so what it
		// has here is not checked: whatever it has, it keeps)
		saved_with_the_same_rights(&file, 2);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_file_whose_access_rights_cannot_be_read_is_left_as_it_was() {
		let dir = test_folder("unreadable-rights");
		let file = dir.join("x.json");
		std::fs::write(&file, "[1]").unwrap();
		// nobody, its owner included (OWNER RIGHTS), may read its rights
		icacls(&file, &["/deny", "*S-1-3-4:(RC)"]);
		assert!(write_json(&file, &vec![2]).is_err());
		assert_eq!(names(&dir), ["x.json"]);
		// reading it, or changing its rights back, takes that right too: its
		// size, as the folder lists it, shows it is still "[1]"
		let listed = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
		assert_eq!(listed.metadata().unwrap().len(), 3);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_link_stays_a_link_and_its_file_is_written() {
		let dir = test_folder("link");
		let file = dir.join("real.json");
		let link = dir.join("link.json");
		std::fs::write(&file, "[1]").unwrap();
		if !link_made(&file, &link) {
			std::fs::remove_dir_all(&dir).unwrap();
			return;
		}
		write_json(&link, &vec![2]).unwrap();
		assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
		assert_eq!(read(&file), Some(vec![2]));
		assert_eq!(names(&dir), ["link.json", "real.json"]);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn nobody_else_can_open_the_new_file_while_it_is_made() {
		let dir = test_folder("exclusive");
		let (temp, file) = create_temp(&dir.join("x.json")).unwrap();
		assert!(File::open(&temp).is_err());
		assert!(OpenOptions::new().write(true).open(&temp).is_err());
		drop(file);
		assert!(File::open(&temp).is_ok());
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_file_with_data_streams_of_its_own_is_left_as_it_was() {
		let dir = test_folder("streams");
		let file = dir.join("x.json");
		std::fs::write(&file, "[1]").unwrap();
		write_json(&file, &vec![2]).unwrap(); // its content alone: written
		let mut stream = file.clone().into_os_string();
		stream.push(":note");
		std::fs::write(&stream, "kept").unwrap();
		assert_eq!(write_json(&file, &vec![3]).unwrap_err().kind(), ErrorKind::Unsupported);
		assert_eq!(read(&file), Some(vec![2]));
		assert_eq!(std::fs::read_to_string(&stream).unwrap(), "kept");
		assert_eq!(names(&dir), ["x.json"]);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn an_encrypted_file_is_written_only_if_the_new_one_is_encrypted_too() {
		const ENCRYPTED: u32 = 0x4000;
		assert!(keeps_encryption(0, 0));
		assert!(keeps_encryption(0, ENCRYPTED)); // in an encrypted folder
		assert!(keeps_encryption(ENCRYPTED, ENCRYPTED));
		assert!(!keeps_encryption(ENCRYPTED, 0));
		assert!(!keeps_encryption(ENCRYPTED | 0x20, 0x20));
	}

	#[test]
	fn a_file_held_open_cannot_be_read_and_says_so() {
		let dir = test_folder("held");
		let file = dir.join("x.json");
		std::fs::write(&file, "[1]").unwrap();
		{
			// no sharing: nobody else can open it meanwhile
			let _held = OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
			assert!(load_json::<Vec<i32>>(&file).is_err());
		}
		assert_eq!(read(&file), Some(vec![1]));
		std::fs::remove_dir_all(&dir).unwrap();
	}
}
