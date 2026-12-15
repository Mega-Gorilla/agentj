//! The session list on disk (`agents.json` in the data folder), so that names,
//! desktops and states survive a restart of OpenDeck.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use super::model::State;
use super::session::Session;
use crate::paths;

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(Store::new(paths::data_file("agents.json"))));

fn store() -> std::sync::MutexGuard<'static, Store> {
	STORE.lock().unwrap_or_else(|p| p.into_inner())
}

/// The sessions saved last time, brought up to date (see `migrate`); none
/// if the file is there but cannot be read (see `Store`).
pub fn load(now: u64) -> HashMap<String, Session> {
	store().load(now)
}

/// The sessions saved last time, if they could not be read at the start and
/// can be now. Only for a tracker that has no session yet (see `Store`).
pub fn read_late(now: u64) -> Option<HashMap<String, Session>> {
	store().read_late(now)
}

/// Save the sessions (see `Store::save`).
pub fn save(sessions: &HashMap<String, Session>) {
	store().save(sessions)
}

/// If the file that could not be read at the start can be kept aside now,
/// do it. Only for a tracker that has sessions. Returns whether it was, so
/// that the sessions can be saved at last.
pub fn keep_aside() -> bool {
	store().keep_aside()
}

/// The session list as kept in its file.
///
/// When the file is there but cannot be read at the start (another program
/// holding it, or it does not parse), the plugin starts without it, as with
/// no file. Until the first session comes, it is read again (`read_late`):
/// then it is used as if read at the start. Once a session has come, it is
/// not read any more: what came meanwhile would not fit with it. It is not
/// written over either: it is first kept under another name as well
/// (`agents.json.unread-N`, a second name of the same file), and only then
/// saved over as usual, so that saving keeps what it always keeps (access
/// rights, and refusing what a new file would lose), and a save that fails
/// leaves it where it was. Until it can be kept aside, nothing is saved.
struct Store {
	path: PathBuf,
	/// Whether the file could not be read at the start and is not read or
	/// kept aside yet.
	unread: bool,
	/// Why it could not be read, kept aside or saved, as last told in the log.
	told: Option<String>,
}

impl Store {
	fn new(path: PathBuf) -> Self {
		Store { path, unread: false, told: None }
	}

	fn load(&mut self, now: u64) -> HashMap<String, Session> {
		match paths::load_json(&self.path) {
			Ok(saved) => migrate(saved.unwrap_or_default(), now),
			Err(e) => {
				self.unread = true;
				self.tell(format!(
					"cannot read {} ({e}): starting without the sessions saved last time; tried again until the first session comes",
					self.path.display()
				));
				HashMap::new()
			}
		}
	}

	fn read_late(&mut self, now: u64) -> Option<HashMap<String, Session>> {
		if !self.unread {
			return None;
		}
		match paths::load_json(&self.path) {
			Ok(saved) => {
				log::info!("{} can be read now: the sessions saved last time are used", self.path.display());
				(self.unread, self.told) = (false, None);
				Some(migrate(saved.unwrap_or_default(), now))
			}
			Err(e) => {
				self.tell(format!("cannot read {} yet ({e})", self.path.display()));
				None
			}
		}
	}

	fn save(&mut self, sessions: &HashMap<String, Session>) {
		// with no session yet, the file may still be read
		if self.unread && (sessions.is_empty() || !self.keep_aside()) {
			return;
		}
		match paths::write_json(&self.path, sessions) {
			Ok(()) => self.told = None,
			Err(e) => self.tell(format!("could not save the sessions: {e}")),
		}
	}

	fn keep_aside(&mut self) -> bool {
		if !self.unread {
			return false;
		}
		let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
		let mut n = 0;
		let kept = loop {
			let aside = self.path.with_file_name(format!("{name}.unread-{n}"));
			// a second name of the same file: never one that is taken
			match std::fs::hard_link(&self.path, &aside) {
				Ok(()) => break Ok(aside),
				Err(e) if e.kind() == ErrorKind::AlreadyExists => n += 1,
				Err(e) => break Err(e),
			}
		};
		match kept {
			Ok(aside) => log::warn!(
				"{} could not be read at the start: kept as {}, and saved over from now on",
				self.path.display(),
				aside.display()
			),
			Err(e) if e.kind() == ErrorKind::NotFound => log::info!("{} is gone: nothing to keep aside", self.path.display()),
			Err(e) => {
				self.tell(format!("cannot keep {} aside yet ({e}): the sessions are not saved until it is", self.path.display()));
				return false;
			}
		}
		(self.unread, self.told) = (false, None);
		true
	}

	/// Log a warning, unless it is the last one told again.
	fn tell(&mut self, warning: String) {
		if self.told.as_deref() != Some(&warning) {
			log::warn!("{warning}");
			self.told = Some(warning);
		}
	}
}

/// What was saved, as it should be now: sessions too old to keep go, and
/// files from before approvals were tracked per call kept them in `state`.
fn migrate(mut sessions: HashMap<String, Session>, now: u64) -> HashMap<String, Session> {
	sessions.retain(|_, s| !s.forgotten(now));
	for s in sessions.values_mut() {
		if matches!(s.state, State::Permission | State::Reviewing) {
			s.state = State::Working;
		}
	}
	sessions
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::agents::model::Tool;

	#[test]
	fn an_older_file_still_loads() {
		// as saved before desktop_from, window, asks and the rest were kept
		let old = r#"{"Claude:s":{"tool":"Claude","id":"s","name":"alpha","cwd":null,"transcript":null,
			"state":"Permission","since":5,"last":5,"desktop":"D1"}}"#;
		let sessions = migrate(serde_json::from_str(old).unwrap(), 10);
		let s = &sessions["Claude:s"];
		assert_eq!((s.name.as_deref(), s.desktop.as_deref(), s.state), (Some("alpha"), Some("D1"), State::Working));
		assert!(s.asks.is_empty() && s.window.is_none() && s.ended.is_none());
	}

	#[test]
	fn sessions_too_old_to_keep_are_not_loaded() {
		let old = r#"{"Codex:s":{"tool":"Codex","id":"s","name":null,"cwd":null,"transcript":null,
			"state":"Done","since":0,"last":0,"desktop":null}}"#;
		let day = 24 * 60 * 60 * 1000;
		assert!(migrate(serde_json::from_str(old).unwrap(), day).is_empty());
		assert_eq!(migrate(serde_json::from_str(old).unwrap(), 1000).len(), 1);
	}

	#[test]
	fn what_is_saved_reads_back() {
		let mut s = Session::new(Tool::Codex, "t", 3);
		s.name = Some("beta".to_owned());
		s.window = Some(42);
		let saved = serde_json::to_string(&HashMap::from([("Codex:t".to_owned(), s)])).unwrap();
		let back: HashMap<String, Session> = serde_json::from_str(&saved).unwrap();
		assert_eq!((back["Codex:t"].name.as_deref(), back["Codex:t"].window), (Some("beta"), Some(42)));
	}

	fn one(tool: Tool, id: &str, name: &str) -> HashMap<String, Session> {
		let mut s = Session::new(tool, id, 1);
		s.name = Some(name.to_owned());
		HashMap::from([(format!("{tool:?}:{id}"), s)])
	}

	fn held(path: &std::path::Path) -> std::fs::File {
		use std::os::windows::fs::OpenOptionsExt;
		std::fs::OpenOptions::new().read(true).share_mode(0).open(path).unwrap()
	}

	#[test]
	fn sessions_that_cannot_be_read_at_the_start_are_read_if_no_session_has_come() {
		let dir = crate::paths::test_folder("late");
		let path = dir.join("agents.json");
		paths::write_json(&path, &one(Tool::Claude, "earlier", "saved")).unwrap();
		let mut store = Store::new(path.clone());
		{
			// held by another program when the plugin starts
			let _held = held(&path);
			assert!(store.load(2).is_empty());
			assert!(store.read_late(3).is_none());
			// nothing to save yet: the file is left alone, not kept aside
			store.save(&HashMap::new());
		}
		let back = store.read_late(4).unwrap();
		assert_eq!(back["Claude:earlier"].name.as_deref(), Some("saved"));
		assert!(store.read_late(5).is_none()); // read once
		assert_eq!(names(&dir), ["agents.json"]);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn sessions_that_cannot_be_read_when_one_comes_are_kept_aside_not_written_over() {
		let dir = crate::paths::test_folder("aside");
		let path = dir.join("agents.json");
		std::fs::write(&path, "{ half").unwrap();
		std::fs::write(dir.join("agents.json.unread-0"), "earlier").unwrap();
		let mut store = Store::new(path.clone());
		assert!(store.load(1).is_empty());
		store.save(&one(Tool::Codex, "new", "came"));
		// an earlier one is never written over
		assert_eq!(std::fs::read_to_string(dir.join("agents.json.unread-0")).unwrap(), "earlier");
		assert_eq!(std::fs::read_to_string(dir.join("agents.json.unread-1")).unwrap(), "{ half");
		let now: HashMap<String, Session> = paths::load_json(&path).unwrap().unwrap();
		assert_eq!(now["Codex:new"].name.as_deref(), Some("came"));
		// never read again, nor kept aside twice
		assert!(store.read_late(2).is_none());
		assert!(!store.keep_aside());
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn sessions_held_when_one_comes_are_kept_aside_once_let_go() {
		let dir = crate::paths::test_folder("held");
		let path = dir.join("agents.json");
		paths::write_json(&path, &one(Tool::Claude, "earlier", "saved")).unwrap();
		let mut store = Store::new(path.clone());
		{
			let _held = held(&path);
			assert!(store.load(1).is_empty());
			// kept aside under a second name even while held; the save itself
			// fails, and leaves the file as it was
			store.save(&one(Tool::Codex, "new", "came"));
			assert!(!store.unread);
		}
		let kept: HashMap<String, Session> = paths::load_json(&path).unwrap().unwrap();
		assert!(kept.contains_key("Claude:earlier"));
		store.save(&one(Tool::Codex, "new", "came"));
		let aside: HashMap<String, Session> = paths::load_json(&dir.join("agents.json.unread-0")).unwrap().unwrap();
		assert!(aside.contains_key("Claude:earlier"));
		let now: HashMap<String, Session> = paths::load_json(&path).unwrap().unwrap();
		assert!(now.contains_key("Codex:new"));
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn sessions_kept_aside_are_saved_over_as_any_save_is() {
		let dir = crate::paths::test_folder("aside-rights");
		let path = dir.join("agents.json");
		std::fs::write(&path, "{ half").unwrap();
		// its own rules: kept by the save that follows
		let icacls = |args: &[&str]| {
			let out = std::process::Command::new("icacls").arg(&path).args(args).output().unwrap();
			assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
			String::from_utf8_lossy(&out.stdout).replace(&*path.to_string_lossy(), "")
		};
		icacls(&["/grant", "*S-1-5-32-545:(R)"]);
		let rights = icacls(&[]);
		let mut store = Store::new(path.clone());
		assert!(store.load(1).is_empty());
		store.save(&one(Tool::Codex, "new", "came"));
		assert!(paths::load_json::<HashMap<String, Session>>(&path).unwrap().is_some());
		assert_eq!(icacls(&[]), rights);

		// what a new file would lose: not saved over, and left where it was
		let path = dir.join("other.json");
		std::fs::write(&path, "{ half").unwrap();
		let mut stream = path.clone().into_os_string();
		stream.push(":note");
		std::fs::write(&stream, "kept").unwrap();
		let mut store = Store::new(path.clone());
		assert!(store.load(1).is_empty());
		store.save(&one(Tool::Codex, "new", "came"));
		assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ half");
		assert_eq!(std::fs::read_to_string(&stream).unwrap(), "kept");
		std::fs::remove_dir_all(&dir).unwrap();
	}

	fn names(dir: &std::path::Path) -> Vec<String> {
		let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
		names.sort();
		names
	}
}
