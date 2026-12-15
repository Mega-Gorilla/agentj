//! The session list on disk (`agents.json` in the data folder), so that names,
//! desktops and states survive a restart of OpenDeck.

use std::collections::HashMap;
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
	store().read(now).unwrap_or_default()
}

/// The sessions saved last time, if they could not be read so far and can
/// be now, as they were when the plugin first tried to read them; the caller
/// joins them to those that came since (`Tracker::recover`).
pub fn recover(now: u64) -> Option<HashMap<String, Session>> {
	let mut store = store();
	if store.read { None } else { store.read(now) }
}

/// Save the sessions, unless the file could not be read so far.
pub fn save(sessions: &HashMap<String, Session>) {
	store().save(sessions)
}

/// The session list as kept in its file. When the file is there but cannot
/// be read or parsed (another program holding it, or writing it, say), it is
/// not written over: nothing is saved until it can be read.
struct Store {
	path: PathBuf,
	read: bool,
	/// Why it could not be read, as last told in the log.
	told: Option<String>,
	/// When it was first tried and could not be read: what was saved is
	/// brought up to then, as it would have been had it been read.
	first_tried: Option<u64>,
}

impl Store {
	fn new(path: PathBuf) -> Self {
		Store { path, read: false, told: None, first_tried: None }
	}

	/// What is in the file, brought up to date; None if it cannot be read,
	/// logged once for each reason.
	fn read(&mut self, now: u64) -> Option<HashMap<String, Session>> {
		match paths::load_json(&self.path) {
			Ok(saved) => {
				if self.told.take().is_some() {
					log::info!("{} can be read again", self.path.display());
				}
				self.read = true;
				Some(migrate(saved.unwrap_or_default(), self.first_tried.take().unwrap_or(now)))
			}
			Err(e) => {
				self.first_tried.get_or_insert(now);
				let why = e.to_string();
				if self.told.as_deref() != Some(&why) {
					log::warn!(
						"cannot read {} ({why}): the sessions are not saved until it can be (remove it to start afresh)",
						self.path.display()
					);
					self.told = Some(why);
				}
				None
			}
		}
	}

	fn save(&mut self, sessions: &HashMap<String, Session>) {
		if !self.read {
			return;
		}
		if let Err(e) = paths::write_json(&self.path, sessions) {
			log::warn!("could not save the sessions: {e}");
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
		{
			// held open by another program when the plugin starts
			let _held = OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
			assert!(store.read(2).is_none());
			// a session comes in meanwhile: not saved over the file
			let came = HashMap::from([("Codex:new".to_owned(), Session::new(Tool::Codex, "new", 2))]);
			store.save(&came);
			assert!(!store.read);
		}
		assert!(std::fs::read_to_string(&path).unwrap().contains("Claude:earlier"));
		// once it can be read, it is, and saving goes on
		let back = store.read(3).unwrap();
		assert_eq!(back["Claude:earlier"].name.as_deref(), Some("saved"));
		store.save(&HashMap::new());
		assert_eq!(paths::load_json::<HashMap<String, Session>>(&path).unwrap().unwrap().len(), 0);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn sessions_read_late_are_as_they_were_when_first_tried() {
		use crate::agents::session::FORGET_MS;
		use std::fs::OpenOptions;
		use std::os::windows::fs::OpenOptionsExt;
		let dir = crate::paths::test_folder("late");
		let path = dir.join("agents.json");
		let mut ended = Session::new(Tool::Codex, "e", 1);
		ended.ended = Some(1_000);
		paths::write_json(&path, &HashMap::from([("Codex:e".to_owned(), ended)])).unwrap();

		let mut store = Store::new(path.clone());
		{
			let _held = OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
			assert!(store.read(1_000 + FORGET_MS - 120_000).is_none());
			assert!(store.read(1_000 + FORGET_MS - 60_000).is_none());
		}
		// past keeping now, not when it was first tried: kept, for the caller
		// to see whether it came back meanwhile
		assert!(store.read(1_000 + FORGET_MS + 60_000).unwrap().contains_key("Codex:e"));
		std::fs::remove_dir_all(&dir).unwrap();
	}
}
