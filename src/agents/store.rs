//! The session list on disk (`agents.json` in the data folder), so that names,
//! desktops and states survive a restart of OpenDeck.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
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
/// while the file is there but cannot be read (see `Store`).
pub fn load(now: u64) -> HashMap<String, Session> {
	store().load(now)
}

/// Save the sessions. Returns whether sessions saved earlier, which could not
/// be read until now, were added to them.
pub fn save(sessions: &mut HashMap<String, Session>, now: u64) -> bool {
	store().save(sessions, now)
}

/// Whether the file is there but could not be read so far: `save` reads it
/// again first.
pub fn unread() -> bool {
	!store().read
}

/// The session list as kept in its file. When the file is there but cannot
/// be read or parsed (another program holding it, or writing it, say), it is
/// not written over: nothing is saved until it can be read, and its sessions
/// then join those that came meanwhile.
struct Store {
	path: PathBuf,
	read: bool,
}

impl Store {
	fn new(path: PathBuf) -> Self {
		Store { path, read: false }
	}

	/// What is in the file, brought up to date; None, logged, if it cannot be
	/// read.
	fn read(&mut self, now: u64) -> Option<HashMap<String, Session>> {
		match paths::load_json(&self.path) {
			Ok(saved) => {
				self.read = true;
				Some(migrate(saved.unwrap_or_default(), now))
			}
			Err(e) => {
				log::warn!(
					"cannot read {} ({e}): the sessions are not saved until it can be (remove it to start afresh)",
					self.path.display()
				);
				None
			}
		}
	}

	fn load(&mut self, now: u64) -> HashMap<String, Session> {
		self.read(now).unwrap_or_default()
	}

	fn save(&mut self, sessions: &mut HashMap<String, Session>, now: u64) -> bool {
		let mut added = false;
		if !self.read {
			let Some(saved) = self.read(now) else { return false };
			for (key, session) in saved {
				if let Entry::Vacant(e) = sessions.entry(key) {
					e.insert(session);
					added = true;
				}
			}
		}
		if let Err(e) = paths::write_json(&self.path, sessions) {
			log::warn!("could not save the sessions: {e}");
		}
		added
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

	#[test]
	fn sessions_that_cannot_be_read_yet_are_not_written_over() {
		use std::fs::OpenOptions;
		use std::os::windows::fs::OpenOptionsExt;
		let dir = crate::paths::test_folder("store");
		let path = dir.join("agents.json");
		let mut earlier = HashMap::new();
		let mut saved = Session::new(Tool::Claude, "earlier", 1);
		saved.name = Some("saved".to_owned());
		earlier.insert("Claude:earlier".to_owned(), saved);
		paths::write_json(&path, &earlier).unwrap();

		let mut store = Store::new(path.clone());
		let mut sessions = {
			// held open by another program when the plugin starts
			let _held = OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
			let mut sessions = store.load(2);
			assert!(sessions.is_empty());
			// a session comes in meanwhile: kept, but not saved over the file
			sessions.insert("Codex:new".to_owned(), Session::new(Tool::Codex, "new", 2));
			assert!(!store.save(&mut sessions, 2));
			sessions
		};
		assert!(std::fs::read_to_string(&path).unwrap().contains("Claude:earlier"));
		// once it can be read, both are kept and saved
		assert!(store.save(&mut sessions, 3));
		let back: HashMap<String, Session> = paths::load_json(&path).unwrap().unwrap();
		assert_eq!(back.len(), 2);
		assert_eq!(back["Claude:earlier"].name.as_deref(), Some("saved"));
		assert!(back.contains_key("Codex:new"));
		// read since: later saves just save
		sessions.remove("Codex:new");
		assert!(!store.save(&mut sessions, 4));
		assert_eq!(paths::load_json::<HashMap<String, Session>>(&path).unwrap().unwrap().len(), 1);
		std::fs::remove_dir_all(&dir).unwrap();
	}
}
