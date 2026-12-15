//! Where things are: AgentJ's own data (session list, settings, log), the
//! agents' folders, and reading and writing JSON files there safely.
//!
//! AgentJ's data is not kept next to the exe, because OpenDeck replaces the
//! whole plugin folder when the plugin is updated.

use std::io;
use std::path::{Path, PathBuf};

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

/// A JSON file read into `T`; None when it is missing or does not parse.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
	let bytes = std::fs::read(path).ok()?;
	match serde_json::from_slice(&bytes) {
		Ok(value) => Some(value),
		Err(e) => {
			log::warn!("{} does not parse, not used: {e}", path.display());
			None
		}
	}
}

/// Write `value` to a JSON file (pretty, with a final newline), atomically.
pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
	let mut json = serde_json::to_vec_pretty(value)?;
	json.push(b'\n');
	write_atomic(path, &json)
}

/// Write a file so that it is either all old or all new, even if the program
/// stops halfway: into a file next to it first, then put that in its place.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
	let mut temp = path.as_os_str().to_owned();
	temp.push(".tmp");
	let temp = PathBuf::from(temp);
	std::fs::write(&temp, bytes)?;
	std::fs::rename(&temp, path).inspect_err(|_| {
		let _ = std::fs::remove_file(&temp);
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn json_written_is_read_back_and_replaces_what_was_there() {
		let dir = std::env::temp_dir().join(format!("agentj-paths-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let file = dir.join("x.json");
		write_json(&file, &vec![1, 2]).unwrap();
		write_json(&file, &vec![3]).unwrap();
		assert_eq!(read_json::<Vec<i32>>(&file), Some(vec![3]));
		assert!(!dir.join("x.json.tmp").exists());
		std::fs::write(&file, "{ not json").unwrap();
		assert_eq!(read_json::<Vec<i32>>(&file), None);
		assert_eq!(read_json::<Vec<i32>>(&dir.join("missing.json")), None);
		std::fs::remove_dir_all(&dir).unwrap();
	}
}
