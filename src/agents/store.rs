//! The session list on disk (`agents.json` in the data folder), so that names,
//! desktops and states survive a restart of OpenDeck.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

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

/// Save the sessions (see `Store::save`).
pub fn save(sessions: &HashMap<String, Session>) {
	store().save(sessions)
}

/// If the file that could not be read at the start can be set aside now, do
/// it. Returns whether it was, so that the sessions can be saved at last.
pub fn set_aside() -> bool {
	store().set_aside()
}

/// The session list as kept in its file.
///
/// When the file is there but cannot be read at the start (another program
/// holding it, or it does not parse), it is tried again for a moment, as a
/// program that holds it usually lets go soon. If it still cannot be read,
/// the plugin starts without it, as with no file, and it is never read
/// later: what came meanwhile would not fit with it. It is not written over
/// either: it is set aside under another name, for the user to look at, and
/// nothing is saved until it is.
struct Store {
	path: PathBuf,
	/// Whether the file could not be read at the start and is not set aside yet.
	unread: bool,
	/// Why it could not be set aside, as last told in the log.
	told: Option<String>,
	/// How often, and how far apart, it is tried at the start.
	tries: u32,
	pause: Duration,
}

impl Store {
	fn new(path: PathBuf) -> Self {
		Store { path, unread: false, told: None, tries: 5, pause: Duration::from_millis(200) }
	}

	fn load(&mut self, now: u64) -> HashMap<String, Session> {
		let mut tried = 0;
		loop {
			tried += 1;
			match paths::load_json(&self.path) {
				Ok(saved) => return migrate(saved.unwrap_or_default(), now),
				Err(e) if tried >= self.tries => {
					log::warn!(
						"cannot read {} ({e}): starting without the sessions saved last time; it will be set aside, not written over",
						self.path.display()
					);
					self.unread = true;
					return HashMap::new();
				}
				Err(_) => std::thread::sleep(self.pause),
			}
		}
	}

	fn save(&mut self, sessions: &HashMap<String, Session>) {
		if self.unread && !self.set_aside() {
			return;
		}
		if let Err(e) = paths::write_json(&self.path, sessions) {
			log::warn!("could not save the sessions: {e}");
		}
	}

	fn set_aside(&mut self) -> bool {
		if !self.unread {
			return false;
		}
		let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
		let moved = (0..)
			.map(|n| self.path.with_file_name(format!("{name}.unread-{n}")))
			.find_map(|aside| match aside.try_exists() {
				Ok(false) => Some(std::fs::rename(&self.path, &aside).map(|()| aside)),
				Ok(true) => None,
				Err(e) => Some(Err(e)),
			})
			.expect("an endless list");
		match moved {
			Ok(aside) => log::warn!("{} could not be read at the start: set aside as {}", self.path.display(), aside.display()),
			Err(e) if e.kind() == ErrorKind::NotFound => log::info!("{} is gone: nothing to set aside", self.path.display()),
			Err(e) => {
				let why = e.to_string();
				if self.told.as_deref() != Some(&why) {
					log::warn!("cannot set {} aside yet ({why}): the sessions are not saved until it is", self.path.display());
					self.told = Some(why);
				}
				return false;
			}
		}
		self.unread = false;
		true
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
	fn sessions_that_cannot_be_read_at_the_start_are_set_aside_not_written_over() {
		use std::fs::OpenOptions;
		use std::os::windows::fs::OpenOptionsExt;
		let dir = crate::paths::test_folder("store");
		let path = dir.join("agents.json");
		let mut saved = Session::new(Tool::Claude, "earlier", 1);
		saved.name = Some("saved".to_owned());
		paths::write_json(&path, &HashMap::from([("Claude:earlier".to_owned(), saved)])).unwrap();
		let came = HashMap::from([("Codex:new".to_owned(), Session::new(Tool::Codex, "new", 2))]);

		let mut store = Store { tries: 2, pause: Duration::ZERO, ..Store::new(path.clone()) };
		{
			// held open by another program when the plugin starts, and after
			let _held = OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
			assert!(store.load(2).is_empty());
			store.save(&came);
			assert!(!store.set_aside());
		}
		// let go: set aside as it was, and the sessions saved at last
		assert!(store.set_aside());
		let aside = dir.join("agents.json.unread-0");
		let kept: HashMap<String, Session> = paths::load_json(&aside).unwrap().unwrap();
		assert_eq!(kept["Claude:earlier"].name.as_deref(), Some("saved"));
		store.save(&came);
		let now: HashMap<String, Session> = paths::load_json(&path).unwrap().unwrap();
		assert_eq!(now.keys().collect::<Vec<_>>(), ["Codex:new"]);
		// never read again, nor set aside twice
		assert!(!store.set_aside());
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn sessions_that_do_not_parse_are_set_aside_by_the_first_save_and_one_set_aside_earlier_is_kept() {
		let dir = crate::paths::test_folder("unparsed");
		let path = dir.join("agents.json");
		std::fs::write(&path, "{ half").unwrap();
		std::fs::write(dir.join("agents.json.unread-0"), "earlier").unwrap();
		let mut store = Store { tries: 1, ..Store::new(path.clone()) };
		assert!(store.load(1).is_empty());
		store.save(&HashMap::new());
		assert_eq!(std::fs::read_to_string(dir.join("agents.json.unread-0")).unwrap(), "earlier");
		assert_eq!(std::fs::read_to_string(dir.join("agents.json.unread-1")).unwrap(), "{ half");
		assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}\n");
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_file_let_go_while_tried_at_the_start_is_read() {
		let dir = crate::paths::test_folder("retry");
		let path = dir.join("agents.json");
		paths::write_json(&path, &HashMap::from([("Codex:s".to_owned(), Session::new(Tool::Codex, "s", 1))])).unwrap();
		let held = std::thread::spawn({
			use std::os::windows::fs::OpenOptionsExt;
			let file = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
			move || {
				std::thread::sleep(Duration::from_millis(100));
				drop(file);
			}
		});
		let mut store = Store { tries: 50, pause: Duration::from_millis(20), ..Store::new(path.clone()) };
		assert_eq!(store.load(2).len(), 1);
		assert!(!store.unread);
		held.join().unwrap();
		std::fs::remove_dir_all(&dir).unwrap();
	}
}
