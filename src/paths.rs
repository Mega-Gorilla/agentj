//! Where things are: AgentJ's own data (session list, settings, log), the
//! agents' folders, and reading and writing JSON files there safely.
//!
//! AgentJ's data is not kept next to the exe, because OpenDeck replaces the
//! whole plugin folder when the plugin is updated.

use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Write};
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

/// A JSON file read into `T`: None when it is missing or does not parse (the
/// latter logged), an error when it is there and cannot be read now, as when
/// another program holds it open.
pub fn load_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
	let bytes = match std::fs::read(path) {
		Ok(bytes) => bytes,
		Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
		Err(e) => return Err(e),
	};
	match serde_json::from_slice(&bytes) {
		Ok(value) => Ok(Some(value)),
		Err(e) => {
			log::warn!("{} does not parse, not used: {e}", path.display());
			Ok(None)
		}
	}
}

/// `load_json`, with a file that cannot be read taken as missing (logged).
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
	load_json(path).unwrap_or_else(|e| {
		log::warn!("cannot read {}: {e}", path.display());
		None
	})
}

/// Write `value` to a JSON file (pretty, with a final newline), atomically.
pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
	let mut json = serde_json::to_vec_pretty(value)?;
	json.push(b'\n');
	write_atomic(path, &json)
}

/// Write a file so that it is either all old or all new, even if the program
/// stops halfway: into a new file next to it first, then put that in its
/// place. A file that is there already keeps its access rights and attributes
/// (`win::file::replace`).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
	let (temp, mut file) = create_temp(path)?;
	let written = file.write_all(bytes).and_then(|()| file.sync_all());
	drop(file);
	let placed = written.and_then(|()| put_in_place(&temp, path));
	// Only while the file is still there: a failed replacement can leave the
	// new content under the temporary name alone.
	if placed.is_err() && path.exists() {
		let _ = std::fs::remove_file(&temp);
	}
	placed
}

/// Put `temp` where `path` is, or would be.
fn put_in_place(temp: &Path, path: &Path) -> io::Result<()> {
	if !path.exists() {
		return std::fs::rename(temp, path);
	}
	crate::win::file::replace(path, temp).or_else(|e| {
		// The replacement got as far as taking the old file away.
		if !path.exists() && temp.exists() { std::fs::rename(temp, path) } else { Err(e) }
	})
}

/// Temporary files made by this process so far, for their names.
static TEMPS: AtomicU64 = AtomicU64::new(0);

/// A new, empty file next to `path`, under a name no file had: a file that is
/// there already, of whoever, is never opened.
fn create_temp(path: &Path) -> io::Result<(PathBuf, File)> {
	let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	for _ in 0..16 {
		let n = TEMPS.fetch_add(1, Ordering::Relaxed);
		let temp = path.with_file_name(format!("{name}.{}-{n}.tmp", std::process::id()));
		match OpenOptions::new().write(true).create_new(true).open(&temp) {
			Ok(file) => return Ok((temp, file)),
			Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
			Err(e) => return Err(e),
		}
	}
	Err(io::Error::new(ErrorKind::AlreadyExists, format!("no free name for a temporary file next to {}", path.display())))
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A new empty folder for one test.
	fn folder(test: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("agentj-paths-{test}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).unwrap();
		dir
	}

	fn names(dir: &Path) -> Vec<String> {
		let mut names: Vec<String> =
			std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
		names.sort();
		names
	}

	#[test]
	fn json_written_is_read_back_and_replaces_what_was_there() {
		let dir = folder("json");
		let file = dir.join("x.json");
		write_json(&file, &vec![1, 2]).unwrap();
		write_json(&file, &vec![3]).unwrap();
		assert_eq!(read_json::<Vec<i32>>(&file), Some(vec![3]));
		assert_eq!(names(&dir), ["x.json"]); // no temporary file left
		std::fs::write(&file, "{ not json").unwrap();
		assert_eq!(read_json::<Vec<i32>>(&file), None);
		assert_eq!(read_json::<Vec<i32>>(&dir.join("missing.json")), None);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_file_that_is_there_already_is_never_written_over() {
		let dir = folder("others");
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
		let dir = folder("fail");
		// a folder where the file would go: it cannot be replaced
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

	#[test]
	fn a_file_keeps_its_own_access_rights() {
		let dir = folder("rights");
		let file = dir.join("x.json");
		std::fs::write(&file, "[1]").unwrap();
		let icacls = |args: &[&str]| {
			let out = std::process::Command::new("icacls").arg(&file).args(args).output().unwrap();
			assert!(out.status.success(), "icacls {args:?}");
			String::from_utf8_lossy(&out.stdout).into_owned()
		};
		// rights of its own, not taken from the folder: none marked (I)
		icacls(&["/inheritance:d"]);
		let own = icacls(&[]);
		assert!(!own.contains("(I)"), "{own}");
		write_json(&file, &vec![2]).unwrap();
		assert_eq!(icacls(&[]), own);
		assert_eq!(read_json::<Vec<i32>>(&file), Some(vec![2]));
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_file_held_open_cannot_be_read_and_says_so() {
		use std::os::windows::fs::OpenOptionsExt;
		let dir = folder("held");
		let file = dir.join("x.json");
		std::fs::write(&file, "[1]").unwrap();
		{
			// no sharing: nobody else can open it meanwhile
			let _held = OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
			assert!(load_json::<Vec<i32>>(&file).is_err());
			assert_eq!(read_json::<Vec<i32>>(&file), None);
		}
		assert_eq!(load_json::<Vec<i32>>(&file).unwrap(), Some(vec![1]));
		assert_eq!(load_json::<Vec<i32>>(&dir.join("missing.json")).unwrap(), None);
		std::fs::remove_dir_all(&dir).unwrap();
	}
}
