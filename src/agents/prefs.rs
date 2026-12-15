//! What the user has set on the deck itself. Kept in `prefs.json` in the data
//! folder (`paths`), so it survives restarts, updates and re-applied layouts.

use std::io;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};

use super::Tool;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
	/// The summary key goes to Claude sessions.
	pub jump_claude: bool,
	/// The summary key goes to Codex sessions.
	pub jump_codex: bool,
}

impl Default for Prefs {
	fn default() -> Self {
		Prefs { jump_claude: true, jump_codex: true }
	}
}

impl Prefs {
	/// Whether the summary key goes to this tool's sessions.
	pub fn jumps_to(&self, tool: Tool) -> bool {
		match tool {
			Tool::Claude => self.jump_claude,
			Tool::Codex => self.jump_codex,
		}
	}

	fn toggle_jump(&mut self, tool: Tool) {
		match tool {
			Tool::Claude => self.jump_claude = !self.jump_claude,
			Tool::Codex => self.jump_codex = !self.jump_codex,
		}
	}
}

static PREFS: LazyLock<Mutex<Saved>> = LazyLock::new(|| Mutex::new(Saved::new(crate::paths::data_file("prefs.json"))));

/// The settings as kept in their file. Read on first use, and again later if
/// the file was there but could not be read or parsed then (another program
/// holding it, or writing it, say): until it is read, the defaults are shown and nothing is saved, so
/// the settings in the file are never written over with them.
struct Saved {
	path: PathBuf,
	read: Option<Prefs>,
}

impl Saved {
	fn new(path: PathBuf) -> Self {
		Saved { path, read: None }
	}

	/// The settings, read from the file if not yet; the error is why not.
	fn read(&mut self) -> io::Result<Prefs> {
		if let Some(prefs) = self.read {
			return Ok(prefs);
		}
		let prefs = crate::paths::load_json(&self.path)?.unwrap_or_default();
		self.read = Some(prefs);
		Ok(prefs)
	}

	fn get(&mut self) -> Prefs {
		self.read().unwrap_or_else(|e| {
			log::warn!("cannot read {}, the defaults shown meanwhile: {e}", self.path.display());
			Prefs::default()
		})
	}

	fn toggle_jump(&mut self, tool: Tool) -> Prefs {
		let mut prefs = match self.read() {
			Ok(prefs) => prefs,
			Err(e) => {
				log::warn!("cannot read {}, nothing changed: {e}", self.path.display());
				return Prefs::default();
			}
		};
		prefs.toggle_jump(tool);
		self.read = Some(prefs);
		if let Err(e) = crate::paths::write_json(&self.path, &prefs) {
			log::warn!("could not save the settings: {e}");
		}
		prefs
	}
}

fn saved() -> std::sync::MutexGuard<'static, Saved> {
	PREFS.lock().unwrap_or_else(|p| p.into_inner())
}

pub fn get() -> Prefs {
	saved().get()
}

/// Flip whether the summary key goes to this tool's sessions, and save.
pub fn toggle_jump(tool: Tool) -> Prefs {
	saved().toggle_jump(tool)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn jumps_everywhere_unless_told_otherwise() {
		let mut prefs: Prefs = serde_json::from_str("{}").unwrap();
		assert!(prefs.jumps_to(Tool::Claude) && prefs.jumps_to(Tool::Codex));
		prefs.toggle_jump(Tool::Codex);
		assert!(prefs.jumps_to(Tool::Claude) && !prefs.jumps_to(Tool::Codex));
		let saved = serde_json::to_string(&prefs).unwrap();
		assert_eq!(serde_json::from_str::<Prefs>(&saved).unwrap(), prefs);
	}

	#[test]
	fn settings_that_cannot_be_read_yet_are_not_written_over() {
		use std::fs::OpenOptions;
		use std::os::windows::fs::OpenOptionsExt;
		let dir = crate::paths::test_folder("prefs");
		let path = dir.join("prefs.json");
		let read = |path: &std::path::Path| crate::paths::load_json::<Prefs>(path).unwrap();
		let saved_text = r#"{ "jump_claude": false, "jump_codex": true }"#;
		std::fs::write(&path, saved_text).unwrap();
		let mut saved = Saved::new(path.clone());
		{
			// held open by another program: defaults shown, nothing changed
			let _held = OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
			assert_eq!(saved.get(), Prefs::default());
			assert_eq!(saved.toggle_jump(Tool::Codex), Prefs::default());
		}
		// caught half written by another program: the same
		std::fs::write(&path, r#"{ "jump_claude": fal"#).unwrap();
		assert_eq!(saved.get(), Prefs::default());
		assert_eq!(saved.toggle_jump(Tool::Codex), Prefs::default());
		assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"{ "jump_claude": fal"#);
		// once it can be read, it is, and the change keeps what was saved
		std::fs::write(&path, saved_text).unwrap();
		assert!(!saved.get().jump_claude);
		let prefs = saved.toggle_jump(Tool::Codex);
		assert!(!prefs.jump_claude && !prefs.jump_codex);
		assert_eq!(read(&path), Some(prefs));
		// a file that is not there is the defaults, and is made on a change
		let mut fresh = Saved::new(dir.join("missing.json"));
		assert_eq!(fresh.get(), Prefs::default());
		fresh.toggle_jump(Tool::Claude);
		assert_eq!(read(&dir.join("missing.json")).map(|p| p.jump_claude), Some(false));
		std::fs::remove_dir_all(&dir).unwrap();
	}
}
