//! What the AI keys are showing (`Screen`), and telling a press from a hold
//! (`Presses`). State only, no keys: unit tested.
//!
//! Two screens can be drawn over the AI Session keys, one at a time:
//! - Settings: holding the summary key. Which tools' sessions the summary key
//!   goes to, as checkboxes. On every device.
//! - Detail: holding a session key. What is known about that session, and keys
//!   to jump to it or take it off the deck. On that key's device only.
//!
//! A plugin cannot switch profiles in OpenDeck, so a screen is drawn over the
//! keys that are there. Either closes by itself after `IDLE` without a press.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A screen closes by itself after this long without a press.
pub const IDLE: Duration = Duration::from_secs(20);
/// Holding a key this long opens its screen, without waiting for the release.
pub const LONG_PRESS: Duration = Duration::from_millis(600);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Screen {
	/// The sessions, as usual.
	#[default]
	Keys,
	/// The summary key's settings.
	Settings { touched: Instant },
	/// About one session (`View::id`), on one device.
	Detail { device: String, session: String, touched: Instant },
}

impl Screen {
	/// The screen as it is at `now`: one left alone too long has closed.
	pub fn at(&mut self, now: Instant) -> &Screen {
		let touched = match self {
			Screen::Keys => None,
			Screen::Settings { touched } | Screen::Detail { touched, .. } => Some(*touched),
		};
		if touched.is_some_and(|t| now.saturating_duration_since(t) > IDLE) {
			*self = Screen::Keys;
		}
		self
	}

	pub fn settings_open(&mut self, now: Instant) -> bool {
		matches!(self.at(now), Screen::Settings { .. })
	}

	/// The open detail screen as (device, session).
	pub fn detail(&mut self, now: Instant) -> Option<(String, String)> {
		match self.at(now) {
			Screen::Detail { device, session, .. } => Some((device.clone(), session.clone())),
			_ => None,
		}
	}

	/// Whether the detail screen is open on `device`.
	pub fn detail_on(&mut self, device: &str, now: Instant) -> bool {
		self.detail(now).is_some_and(|(d, _)| d == device)
	}

	/// Open the detail screen about `session` on `device`, unless the
	/// settings screen is open: that one stays until it is closed. Returns
	/// whether it opened.
	pub fn open_detail(&mut self, device: &str, session: &str, now: Instant) -> bool {
		if self.settings_open(now) {
			return false;
		}
		*self = Screen::Detail { device: device.to_owned(), session: session.to_owned(), touched: now };
		true
	}

	/// Open the settings screen, in place of whatever is open.
	pub fn open_settings(&mut self, now: Instant) {
		*self = Screen::Settings { touched: now };
	}

	/// A press on the open screen: it stays open for another `IDLE`.
	pub fn touch(&mut self, now: Instant) {
		if let Screen::Settings { touched } | Screen::Detail { touched, .. } = self {
			*touched = now;
		}
	}
}

/// How a key that can be held was let go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Release {
	/// A press: do what the key does.
	Short,
	/// The end of a hold, which has opened a screen already.
	Long,
	/// Not the end of a press that was counted (it began while a screen was
	/// open, or another key has been pressed since).
	Stray,
}

/// A session key held down.
#[derive(Clone, Debug, PartialEq)]
struct Held {
	key: String,
	/// AI Session keys: the session the key showed when it went down.
	session: Option<String>,
	press: u64,
	/// It has turned into a hold.
	long: bool,
}

/// The presses of the keys that can be held: the summary key, the session
/// keys, and the Desktop Agents keys. Each press is numbered, so that the
/// timer of a press that has ended does not turn a later press into a hold.
#[derive(Debug, Default)]
pub struct Presses {
	count: u64,
	summary: Option<u64>,
	session: Option<Held>,
	/// The Desktop Agents key held on each device, by device: one device's
	/// presses never end or take over another's.
	agents: HashMap<String, Held>,
}

impl Presses {
	fn next(&mut self) -> u64 {
		self.count += 1;
		self.count
	}

	/// The summary key went down. Returns the press, for `summary_held`.
	pub fn summary_down(&mut self) -> u64 {
		let press = self.next();
		self.summary = Some(press);
		press
	}

	/// `LONG_PRESS` after the summary key went down: whether it is still that
	/// press, now a hold.
	pub fn summary_held(&mut self, press: u64) -> bool {
		if self.summary != Some(press) {
			return false; // let go, or pressed again, meanwhile
		}
		self.summary = None; // its release is not a press
		true
	}

	pub fn summary_up(&mut self) -> Release {
		if self.summary.take().is_some() { Release::Short } else { Release::Long }
	}

	/// Session key `key` went down, showing `session` (`View::id`; `None` for
	/// an empty slot). Returns the press, for `session_held`.
	pub fn session_down(&mut self, key: &str, session: Option<String>) -> u64 {
		let press = self.next();
		self.session = Some(Held { key: key.to_owned(), session, press, long: false });
		press
	}

	/// The session that key `key`, held down, showed when it went down: the
	/// one the press is about, whatever the key shows since.
	pub fn session_on(&self, key: &str) -> Option<String> {
		self.session.as_ref().filter(|h| h.key == key)?.session.clone()
	}

	/// `LONG_PRESS` after session key `key` went down: whether it is still
	/// that press, now a hold.
	pub fn session_held(&mut self, key: &str, press: u64) -> bool {
		match &mut self.session {
			Some(held) if held.key == key && held.press == press && !held.long => {
				held.long = true;
				true
			}
			_ => false, // let go, or another key pressed, meanwhile
		}
	}

	pub fn session_up(&mut self, key: &str) -> Release {
		match self.session.take().filter(|h| h.key == key) {
			Some(Held { long: true, .. }) => Release::Long,
			Some(_) => Release::Short,
			None => Release::Stray,
		}
	}

	/// Desktop Agents key `key` of `device` went down, in place of any other
	/// press of one there. Returns the press, for `agents_held`.
	pub fn agents_down(&mut self, device: &str, key: &str) -> u64 {
		let press = self.next();
		self.agents.insert(device.to_owned(), Held { key: key.to_owned(), session: None, press, long: false });
		press
	}

	/// `LONG_PRESS` after Desktop Agents key `key` of `device` went down:
	/// whether it is still that press, now a hold.
	pub fn agents_held(&mut self, device: &str, key: &str, press: u64) -> bool {
		match self.agents.get_mut(device) {
			Some(held) if held.key == key && held.press == press && !held.long => {
				held.long = true;
				true
			}
			_ => false, // let go, or another key pressed there, meanwhile
		}
	}

	/// The profile left `device`: a press of a Desktop Agents key there turns
	/// into no hold.
	pub fn agents_cancel(&mut self, device: &str) {
		self.agents.remove(device);
	}

	/// Desktop Agents key `key` of `device` went up. The press of another key
	/// there is left as it is.
	pub fn agents_up(&mut self, device: &str, key: &str) -> Release {
		if self.agents.get(device).is_none_or(|h| h.key != key) {
			return Release::Stray;
		}
		match self.agents.remove(device) {
			Some(Held { long: true, .. }) => Release::Long,
			_ => Release::Short,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_screen_closes_after_a_while_without_a_press() {
		let start = Instant::now();
		let mut screen = Screen::Settings { touched: start };
		assert!(screen.settings_open(start + IDLE));
		screen.touch(start + IDLE);
		assert!(screen.settings_open(start + IDLE * 2));
		assert!(!screen.settings_open(start + IDLE * 2 + Duration::from_millis(1)));
		assert_eq!(screen, Screen::Keys);
		screen.touch(start); // nothing open: nothing to keep open
		assert_eq!(screen, Screen::Keys);
	}

	#[test]
	fn the_detail_screen_is_on_one_device_only() {
		let now = Instant::now();
		let mut screen = Screen::Detail { device: "A".to_owned(), session: "s".to_owned(), touched: now };
		assert!(screen.detail_on("A", now) && !screen.detail_on("B", now));
		assert!(!screen.settings_open(now));
		assert_eq!(screen.detail(now), Some(("A".to_owned(), "s".to_owned())));
		assert_eq!(screen.detail(now + IDLE * 2), None);
	}

	#[test]
	fn desktop_agents_presses_are_each_devices_own() {
		let mut presses = Presses::default();
		// a hold on A, while keys of B and an AI Session key come and go
		let a = presses.agents_down("A", "k");
		let b = presses.agents_down("B", "k");
		presses.session_down("s", None);
		assert_eq!(presses.agents_up("B", "k"), Release::Short);
		assert!(presses.agents_held("A", "k", a));
		assert!(!presses.agents_held("B", "k", b));
		assert_eq!(presses.agents_up("A", "k"), Release::Long);
		assert_eq!(presses.session_up("s"), Release::Short);
		// another key of A pressed meanwhile: the first is no hold, and its
		// release leaves the second's press alone
		let first = presses.agents_down("A", "k");
		presses.agents_down("A", "j");
		assert!(!presses.agents_held("A", "k", first));
		assert_eq!(presses.agents_up("A", "k"), Release::Stray);
		assert_eq!(presses.agents_up("A", "j"), Release::Short);
		assert_eq!(presses.agents_up("A", "j"), Release::Stray);
		// the profile left A during a press: no hold, and B's press stays
		let a = presses.agents_down("A", "k");
		let b = presses.agents_down("B", "k");
		presses.agents_cancel("A");
		assert!(!presses.agents_held("A", "k", a));
		assert_eq!(presses.agents_up("A", "k"), Release::Stray);
		assert!(presses.agents_held("B", "k", b));
	}

	#[test]
	fn holding_both_keys_keeps_the_settings_screen() {
		// the summary key held first, a session key a moment later
		let start = Instant::now();
		let mut presses = Presses::default();
		let mut screen = Screen::Keys;
		let summary = presses.summary_down();
		let session = presses.session_down("k1", None);
		// the summary key's timer runs out first
		assert!(presses.summary_held(summary));
		screen.open_settings(start + LONG_PRESS);
		// then the session key's: it is still held, but settings stay open
		assert!(presses.session_held("k1", session));
		assert!(!screen.open_detail("A", "s", start + LONG_PRESS + Duration::from_millis(100)));
		assert!(screen.settings_open(start + LONG_PRESS + Duration::from_millis(100)));
		// both let go: neither release is a press
		assert_eq!(presses.summary_up(), Release::Long);
		assert_eq!(presses.session_up("k1"), Release::Long);

		// the other way round, settings take over from the detail screen
		let mut screen = Screen::Keys;
		assert!(screen.open_detail("A", "s", start));
		screen.open_settings(start);
		assert!(screen.settings_open(start) && screen.detail(start).is_none());
		// and once settings have closed by themselves, a detail screen opens
		assert!(screen.open_detail("A", "s", start + IDLE * 2));
	}

	#[test]
	fn a_quick_press_is_a_press_and_a_hold_is_not() {
		let mut presses = Presses::default();
		presses.summary_down();
		assert_eq!(presses.summary_up(), Release::Short);

		let press = presses.summary_down();
		assert!(presses.summary_held(press));
		assert_eq!(presses.summary_up(), Release::Long);

		// the timer of an earlier press does not make a later one a hold
		let early = presses.summary_down();
		assert_eq!(presses.summary_up(), Release::Short);
		presses.summary_down();
		assert!(!presses.summary_held(early));
		assert_eq!(presses.summary_up(), Release::Short);
	}

	#[test]
	fn a_session_key_hold_is_that_key_and_that_press_only() {
		let mut presses = Presses::default();
		let press = presses.session_down("k1", None);
		assert!(!presses.session_held("k2", press));
		assert!(presses.session_held("k1", press));
		assert!(!presses.session_held("k1", press)); // once
		assert_eq!(presses.session_up("k1"), Release::Long);

		let press = presses.session_down("k1", None);
		presses.session_down("k2", None); // another key went down meanwhile
		assert!(!presses.session_held("k1", press));
		assert_eq!(presses.session_up("k1"), Release::Stray);
		assert_eq!(presses.session_up("k2"), Release::Stray); // the release of k1 ended it

		presses.session_down("k3", None);
		assert_eq!(presses.session_up("k3"), Release::Short);
		assert_eq!(presses.session_up("k3"), Release::Stray);
	}

	#[test]
	fn a_press_is_about_the_session_its_key_showed_when_it_went_down() {
		let mut presses = Presses::default();
		presses.session_down("k1", Some("a".to_owned()));
		assert_eq!((presses.session_on("k1").as_deref(), presses.session_on("k2")), (Some("a"), None));
		// an empty slot, whatever comes to it while it is held
		presses.session_down("k1", None);
		assert_eq!(presses.session_on("k1"), None);
		presses.session_up("k1");
		assert_eq!(presses.session_on("k1"), None);
	}
}
