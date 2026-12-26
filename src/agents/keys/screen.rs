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

use crate::agents::Tool;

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

	/// Which screen the AI keys of `device` are part of.
	pub fn on(&mut self, device: &str, now: Instant) -> Showing {
		match self.at(now) {
			Screen::Settings { .. } => Showing::Settings,
			Screen::Detail { device: on, session, .. } if on == device => Showing::Detail(session.clone()),
			_ => Showing::Sessions,
		}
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

/// Which screen the AI keys of one device are part of (`Screen::on`).
#[derive(Clone, Debug, PartialEq)]
pub enum Showing {
	/// The sessions, as usual.
	Sessions,
	Settings,
	/// The detail screen about a session (`View::id`).
	Detail(String),
}

/// What a press of an AI Session key does, as the key showed when it was
/// drawn. A press does what its key showed when it went down, whatever has
/// become of the session or the key before it is let go: a key that was dark
/// does nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum Face {
	/// No session: nothing.
	Empty,
	/// A session (`View::id`). `placed`: on a desktop, known or guessed; not
	/// when its desktop number is just "?".
	Session { id: String, placed: bool },
	/// A key of the settings screen, with the checkbox of that tool, if any.
	Settings(Option<Tool>),
	/// A key of the detail screen about a session (`View::id`), and what it
	/// does, if anything.
	Detail { id: String, does: Option<DetailPress> },
}

/// What a lit key of the detail screen does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DetailPress {
	Jump,
	Hide,
}

impl Face {
	/// The screen it is part of.
	pub fn showing(&self) -> Showing {
		match self {
			Face::Empty | Face::Session { .. } => Showing::Sessions,
			Face::Settings(_) => Showing::Settings,
			Face::Detail { id, .. } => Showing::Detail(id.clone()),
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

/// The presses of the AI keys and the Desktop Agents keys. The summary key, the
/// session keys and the Desktop Agents keys can be held; each press of one is numbered, so that the
/// timer of a press that has ended does not turn a later press into a hold.
#[derive(Debug, Default)]
pub struct Presses {
	count: u64,
	summary: HeldKeys<Showing>,
	sessions: HeldKeys<Face>,
	agents: HeldKeys<()>,
	/// The other AI keys held down: the device of each, and the screen it was
	/// part of then.
	others: HashMap<String, (String, Showing)>,
}

impl Presses {
	fn next(&mut self) -> u64 {
		self.count += 1;
		self.count
	}

	/// The summary key `key` of `device` went down, as part of screen
	/// `showing`. Returns the press, for `summary_held`.
	pub fn summary_down(&mut self, device: &str, key: &str, showing: Showing) -> u64 {
		let press = self.next();
		self.summary.down(device, key, showing, press);
		press
	}

	/// `LONG_PRESS` after the summary key went down: whether it is still that
	/// press, now a hold.
	pub fn summary_held(&mut self, device: &str, key: &str, press: u64) -> bool {
		self.summary.hold(device, key, press).is_some()
	}

	/// The summary key went up: the screen it was part of when it went down,
	/// if that was a press; none at the end of a hold.
	pub fn summary_up(&mut self, device: &str, key: &str) -> Option<Showing> {
		self.summary.up(device, key).filter(|h| !h.long).map(|h| h.about)
	}

	/// The summary key left `device`, with its profile: a press of it there
	/// comes to nothing.
	pub fn summary_cancel(&mut self, device: &str, key: &str) {
		self.summary.up(device, key);
	}

	/// Another AI key of `device` went down, as part of screen `showing`.
	pub fn other_down(&mut self, device: &str, key: &str, showing: Showing) {
		self.others.insert(key.to_owned(), (device.to_owned(), showing));
	}

	/// That key went up: the screen it was part of when it went down.
	pub fn other_up(&mut self, key: &str) -> Option<Showing> {
		self.others.remove(key).map(|(_, showing)| showing)
	}

	/// A screen has opened over the AI keys of `device` (`None`: of every
	/// device): the presses of those under way are none of it, nor of what is
	/// there once it has closed again.
	pub fn covered(&mut self, device: Option<&str>) {
		let uncovered = |on: &str| device.is_some_and(|d| d != on);
		self.summary.0.retain(|on, _| uncovered(on));
		self.sessions.0.retain(|on, _| uncovered(on));
		self.others.retain(|_, (on, _)| uncovered(on));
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
		let summary = presses.summary_down("A", "sum", Showing::Sessions);
		let session = presses.session_down("A", "k1", on("s"));
		// the summary key's timer runs out first
		assert!(presses.summary_held("A", "sum", summary));
		screen.open_settings(start + LONG_PRESS);
		// then the session key's: it is still held, but settings stay open
		assert_eq!(presses.session_held("A", "k1", session), Some(on("s")));
		assert!(!screen.open_detail("A", "s", start + LONG_PRESS + Duration::from_millis(100)));
		assert!(screen.settings_open(start + LONG_PRESS + Duration::from_millis(100)));
		// both let go: neither release is a press
		assert_eq!(presses.summary_up("A", "sum"), None);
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
		let down = |presses: &mut Presses| presses.summary_down("A", "k", Showing::Sessions);
		down(&mut presses);
		assert_eq!(presses.summary_up("A", "k"), Some(Showing::Sessions));

		let press = down(&mut presses);
		assert!(presses.summary_held("A", "k", press));
		assert_eq!(presses.summary_up("A", "k"), None);

		// the timer of an earlier press does not make a later one a hold
		let early = down(&mut presses);
		assert!(presses.summary_up("A", "k").is_some());
		down(&mut presses);
		assert!(!presses.summary_held("A", "k", early));
		assert!(presses.summary_up("A", "k").is_some());

		// it leaves with its profile while held
		let press = down(&mut presses);
		presses.summary_cancel("A", "k");
		assert!(!presses.summary_held("A", "k", press));
		assert_eq!(presses.summary_up("A", "k"), None);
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
	fn each_devices_keys_are_part_of_the_screen_open_there() {
		let now = Instant::now();
		let mut screen = Screen::default();
		assert_eq!(screen.on("A", now), Showing::Sessions);
		assert!(screen.open_detail("A", "b", now));
		assert_eq!(screen.on("A", now), Showing::Detail("b".to_owned()));
		assert_eq!(screen.on("B", now), Showing::Sessions); // the other device's keys are as they were
		assert_eq!(screen.on("A", now + IDLE * 2), Showing::Sessions);
		screen.open_settings(now);
		assert_eq!((screen.on("A", now), screen.on("B", now)), (Showing::Settings, Showing::Settings));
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
