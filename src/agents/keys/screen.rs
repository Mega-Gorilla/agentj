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

/// What an AI Session key shows. A press is about what its key showed when it
/// went down, whatever comes there before it is let go.
#[derive(Clone, Debug, PartialEq)]
pub enum Face {
	/// No session.
	Empty,
	/// A session (`View::id`). `placed`: on a desktop, known or guessed; not
	/// when its desktop number is just "?".
	Session { id: String, placed: bool },
	/// A key of the settings screen.
	Settings,
	/// A key of the detail screen about a session (`View::id`).
	Detail(String),
}

impl Screen {
	/// Whether a key of `device` that showed `face` is still a key of the
	/// same screen: if not, a press that began there is not one of what is
	/// there now.
	pub fn still_shows(&mut self, device: &str, face: &Face, now: Instant) -> bool {
		match face {
			Face::Empty | Face::Session { .. } => !self.settings_open(now) && !self.detail_on(device, now),
			Face::Settings => self.settings_open(now),
			Face::Detail(id) => self.detail(now).is_some_and(|(on, session)| on == device && session == *id),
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

/// A key held down.
#[derive(Debug)]
struct Held<T> {
	key: String,
	/// What the press is about.
	about: T,
	press: u64,
	/// It has turned into a hold.
	long: bool,
}

/// The key of one kind held on each device, by device: one device's presses
/// never end or take over another's. On one device the latest press counts.
#[derive(Debug)]
struct HeldKeys<T>(HashMap<String, Held<T>>);

impl<T> Default for HeldKeys<T> {
	fn default() -> Self {
		HeldKeys(HashMap::new())
	}
}

impl<T> HeldKeys<T> {
	fn down(&mut self, device: &str, key: &str, about: T, press: u64) {
		self.0.insert(device.to_owned(), Held { key: key.to_owned(), about, press, long: false });
	}

	/// `LONG_PRESS` after key `key` of `device` went down as `press`: what the
	/// press is about, if it is still that press, now a hold.
	fn hold(&mut self, device: &str, key: &str, press: u64) -> Option<&T> {
		// not if let go, or another key pressed there, meanwhile
		let held = self.0.get_mut(device).filter(|h| h.key == key && h.press == press && !h.long)?;
		held.long = true;
		Some(&held.about)
	}

	/// Key `key` of `device` went up, or has gone: its press is over. That of
	/// another key there is left as it is.
	fn up(&mut self, device: &str, key: &str) -> Option<Held<T>> {
		self.0.get(device).filter(|h| h.key == key)?;
		self.0.remove(device)
	}
}

/// The presses of the keys that can be held: the summary key, the session
/// keys, and the Desktop Agents keys. Each press is numbered, so that the
/// timer of a press that has ended does not turn a later press into a hold.
#[derive(Debug, Default)]
pub struct Presses {
	count: u64,
	summary: Option<u64>,
	sessions: HeldKeys<Face>,
	agents: HeldKeys<()>,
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

	/// AI Session key `key` of `device` went down, showing `face`, in place of
	/// any other press of one there. Returns the press, for `session_held`.
	pub fn session_down(&mut self, device: &str, key: &str, face: Face) -> u64 {
		let press = self.next();
		self.sessions.down(device, key, face, press);
		press
	}

	/// `LONG_PRESS` after AI Session key `key` of `device` went down: what it
	/// showed then, if it is still that press, now a hold.
	pub fn session_held(&mut self, device: &str, key: &str, press: u64) -> Option<Face> {
		self.sessions.hold(device, key, press).cloned()
	}

	/// AI Session key `key` of `device` went up: what it showed when it went
	/// down, if that was a press; none at the end of a hold, or of a press
	/// that no longer counts.
	pub fn session_up(&mut self, device: &str, key: &str) -> Option<Face> {
		self.sessions.up(device, key).filter(|h| !h.long).map(|h| h.about)
	}

	/// AI Session key `key` left `device`, with its profile: a press of it
	/// there comes to nothing.
	pub fn session_cancel(&mut self, device: &str, key: &str) {
		self.sessions.up(device, key);
	}

	/// Desktop Agents key `key` of `device` went down, in place of any other
	/// press of one there. Returns the press, for `agents_held`.
	pub fn agents_down(&mut self, device: &str, key: &str) -> u64 {
		let press = self.next();
		self.agents.down(device, key, (), press);
		press
	}

	/// `LONG_PRESS` after Desktop Agents key `key` of `device` went down:
	/// whether it is still that press, now a hold.
	pub fn agents_held(&mut self, device: &str, key: &str, press: u64) -> bool {
		self.agents.hold(device, key, press).is_some()
	}

	/// The profile left `device`: a press of a Desktop Agents key there turns
	/// into no hold.
	pub fn agents_cancel(&mut self, device: &str) {
		self.agents.0.remove(device);
	}

	/// Desktop Agents key `key` of `device` went up.
	pub fn agents_up(&mut self, device: &str, key: &str) -> Release {
		match self.agents.up(device, key) {
			Some(Held { long: true, .. }) => Release::Long,
			Some(_) => Release::Short,
			None => Release::Stray,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A key showing session `id`, on a desktop.
	fn on(id: &str) -> Face {
		Face::Session { id: id.to_owned(), placed: true }
	}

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
		presses.session_down("A", "s", Face::Empty);
		assert_eq!(presses.agents_up("B", "k"), Release::Short);
		assert!(presses.agents_held("A", "k", a));
		assert!(!presses.agents_held("B", "k", b));
		assert_eq!(presses.agents_up("A", "k"), Release::Long);
		assert_eq!(presses.session_up("A", "s"), Some(Face::Empty));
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
		let session = presses.session_down("A", "k1", on("s"));
		// the summary key's timer runs out first
		assert!(presses.summary_held(summary));
		screen.open_settings(start + LONG_PRESS);
		// then the session key's: it is still held, but settings stay open
		assert_eq!(presses.session_held("A", "k1", session), Some(on("s")));
		assert!(!screen.open_detail("A", "s", start + LONG_PRESS + Duration::from_millis(100)));
		assert!(screen.settings_open(start + LONG_PRESS + Duration::from_millis(100)));
		// both let go: neither release is a press
		assert_eq!(presses.summary_up(), Release::Long);
		assert_eq!(presses.session_up("A", "k1"), None);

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
		let press = presses.session_down("A", "k1", on("a"));
		assert_eq!(presses.session_held("A", "k2", press), None);
		assert_eq!(presses.session_held("B", "k1", press), None);
		assert_eq!(presses.session_held("A", "k1", press), Some(on("a")));
		assert_eq!(presses.session_held("A", "k1", press), None); // once
		assert_eq!(presses.session_up("A", "k1"), None); // the end of a hold

		// another key went down meanwhile: only that one's press counts
		let press = presses.session_down("A", "k1", on("a"));
		presses.session_down("A", "k2", on("b"));
		assert_eq!(presses.session_held("A", "k1", press), None);
		assert_eq!(presses.session_up("A", "k1"), None);
		assert_eq!(presses.session_up("A", "k2"), Some(on("b")));
		assert_eq!(presses.session_up("A", "k2"), None);
	}

	#[test]
	fn a_press_is_about_what_its_key_showed_when_it_went_down() {
		let now = Instant::now();
		let (mut presses, mut screen) = (Presses::default(), Screen::default());
		// a key of the sessions held down, while a press of another opens the
		// detail screen: let go, it is not a press of the key there now
		presses.session_down("A", "hide", on("a"));
		let lost = Face::Session { id: "b".to_owned(), placed: false };
		presses.session_down("A", "k", lost.clone());
		assert_eq!(presses.session_up("A", "k"), Some(lost));
		assert!(screen.open_detail("A", "b", now));
		assert_eq!(presses.session_up("A", "hide"), None);
		// nor when it is the latest press, and something else opened the screen
		assert!(!screen.still_shows("A", &on("a"), now) && !screen.still_shows("A", &Face::Empty, now));
		assert!(screen.still_shows("B", &on("a"), now)); // the other device's keys are as they were
		// a key of the detail screen is one while that screen is there
		let detail = Face::Detail("b".to_owned());
		assert!(screen.still_shows("A", &detail, now) && !screen.still_shows("B", &detail, now));
		assert!(!screen.still_shows("A", &Face::Detail("a".to_owned()), now));
		assert!(!screen.still_shows("A", &detail, now + IDLE * 2));
		// and one of the settings screen while that is
		assert!(!screen.still_shows("A", &Face::Settings, now));
		screen.open_settings(now);
		assert!(screen.still_shows("A", &Face::Settings, now) && !screen.still_shows("B", &on("a"), now));
	}

	#[test]
	fn a_press_of_a_key_that_leaves_with_its_profile_comes_to_nothing() {
		let mut presses = Presses::default();
		let press = presses.session_down("A", "k1", on("a"));
		presses.session_cancel("A", "k2"); // another key leaves
		presses.session_cancel("B", "k1");
		presses.session_cancel("A", "k1");
		assert_eq!(presses.session_held("A", "k1", press), None);
		assert_eq!(presses.session_up("A", "k1"), None);
		let press = presses.session_down("A", "k1", on("a"));
		presses.session_cancel("A", "k2");
		assert_eq!(presses.session_held("A", "k1", press), Some(on("a")));
	}
}
