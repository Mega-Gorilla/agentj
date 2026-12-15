//! The list a held Desktop Agents key opens: the sessions on that key's
//! desktop, one per key, over the Desktops profile's keys of that device.
//! State and rules only, no keys: unit tested.
//!
//! The list is put in order once, when it opens (`occupancy::pressing_order`,
//! so its first is where a press of the key goes), and then keeps every
//! session on its key while it is open: a key under the user's finger never
//! turns into another session. A session that comes along goes after the
//! last; one that leaves leaves its key dark. Opening it again sorts it anew.
//!
//! Each device has its own list. The desktop is kept by GUID and the sessions
//! by id, so that desktops and sessions coming and going never point a key at
//! another one. A list closes when its desktop goes, when no session is left
//! on it, and after `screen::IDLE` without a press.
//!
//! A press goes by what the keys show. A key picks the session it was last
//! drawn with (`Drawn`), not one that came along since; and a list closes on
//! a redraw only (`update`), so that it leaves the keys as it closes. What a
//! release does is settled when its key goes down (`key_down`, `key_up`): a
//! press that began on the list is the list's, or nothing once the list has
//! closed; one that began before the list opened does nothing on it.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use super::occupancy::pressing_order;
use super::screen::IDLE;
use crate::agents::View;
use crate::desktops::Snapshot;

/// One device's open list.
#[derive(Clone, Debug, PartialEq)]
pub struct List {
	/// The GUID of the desktop it lists.
	pub desktop: String,
	/// The ids of its sessions, in the order of their keys.
	pub order: Vec<String>,
	/// The page shown, from 0.
	pub page: usize,
	touched: Instant,
	/// What its keys showed when last drawn; `None` until then.
	drawn: Option<Drawn>,
}

/// What the keys of a list showed when last drawn: the session on each key of
/// the page shown (`None` for a dark key), and how many pages there were.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
	pub keys: Vec<Option<String>>,
	pub pages: usize,
}

/// What a list shows now: its desktop's index, and each of its sessions as an
/// index into the sessions shown (`None` for one that has left).
#[derive(Debug, PartialEq)]
pub struct Shown {
	pub desktop: usize,
	pub picks: Vec<Option<usize>>,
}

impl Shown {
	/// How many pages of `size` keys the list takes; at least 1.
	pub fn pages(&self, size: usize) -> usize {
		if size == 0 { 1 } else { self.picks.len().div_ceil(size).max(1) }
	}

	/// The sessions on page `page` of `size` keys, a key each.
	pub fn page(&self, page: usize, size: usize) -> Vec<Option<usize>> {
		(0..size).map(|k| self.picks.get(page * size + k).copied().flatten()).collect()
	}

	/// Whether a session on a page that way of `page` waits for the user.
	pub fn attention_toward(&self, page: usize, size: usize, next: bool, needs_user: impl Fn(usize) -> bool) -> bool {
		if size == 0 {
			return false;
		}
		self.picks.iter().enumerate().any(|(at, pick)| {
			let on = at / size;
			pick.is_some_and(&needs_user) && if next { on > page } else { on < page }
		})
	}
}

/// What the release of a key of a device's Desktops profile does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyUp {
	/// It went down on the open list: the list's press.
	List,
	/// Nothing: it went down on a list that has closed since, or before the
	/// list now open opened (the hold that opened it, for one).
	Nothing,
	/// What the key does with no list.
	Usual,
}

/// What a key of an open list picks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
	/// The session it shows, as an index into the sessions given.
	Session(usize),
	/// Nothing: a dark key, or one whose session has left since it was drawn.
	Dark,
	/// No list is open there.
	Closed,
}

/// The open lists, by device, and the keys that went down on them.
#[derive(Debug, Default)]
pub struct Lists {
	open: HashMap<String, List>,
	/// (device, key) of each key held down that went down on an open list.
	pressed: HashSet<(String, String)>,
}

impl Lists {
	/// Open the list of the sessions on the desktop with GUID `desktop` on
	/// `device`, in place of any list open there. Returns false, opening
	/// nothing, when that desktop has gone or no session is on it.
	pub fn open(&mut self, device: &str, desktop: &str, snap: &Snapshot, sessions: &[(View, usize)], now: Instant) -> bool {
		let Some(index) = snap.ids.iter().position(|id| id == desktop) else { return false };
		let order: Vec<String> = pressing_order(sessions, index).into_iter().map(|i| sessions[i].0.id.clone()).collect();
		if order.is_empty() {
			return false;
		}
		let list = List { desktop: desktop.to_owned(), order, page: 0, touched: now, drawn: None };
		self.open.insert(device.to_owned(), list);
		true
	}

	/// The devices with a list open.
	pub fn devices(&self) -> HashSet<String> {
		self.open.keys().cloned().collect()
	}

	pub fn close(&mut self, device: &str) {
		self.open.remove(device);
	}

	/// The profile left `device`: its list closes, and its keys held down
	/// will not come up on it.
	pub fn leave(&mut self, device: &str) {
		self.close(device);
		self.pressed.retain(|(d, _)| d != device);
	}

	/// Whether a list is open on `device`: one that has run out of time is
	/// until the redraw that takes it off the keys (`update`).
	pub fn is_open(&self, device: &str) -> bool {
		self.open.contains_key(device)
	}

	pub fn get(&mut self, device: &str) -> Option<&mut List> {
		self.open.get_mut(device)
	}

	/// Key `key` of `device` went down. On an open list, it stays open for
	/// another `IDLE` and the press is the list's: returns true.
	pub fn key_down(&mut self, device: &str, key: &str, now: Instant) -> bool {
		let Some(list) = self.open.get_mut(device) else { return false };
		list.touched = now;
		self.pressed.insert((device.to_owned(), key.to_owned()));
		true
	}

	/// Key `key` of `device` went up: what that does.
	pub fn key_up(&mut self, device: &str, key: &str) -> KeyUp {
		let on_list = self.pressed.remove(&(device.to_owned(), key.to_owned()));
		match (on_list, self.is_open(device)) {
			(true, true) => KeyUp::List,
			(true, false) | (false, true) => KeyUp::Nothing,
			(false, false) => KeyUp::Usual,
		}
	}

	/// The keys of the list on `device` were drawn showing `drawn`.
	pub fn drawn(&mut self, device: &str, drawn: Drawn) {
		if let Some(list) = self.open.get_mut(device) {
			list.drawn = Some(drawn);
		}
	}

	/// What key `position` of the list on `device` picks, as last drawn: its
	/// session if that is still on the list's desktop in `sessions`.
	pub fn pick(&self, device: &str, position: usize, snap: &Snapshot, sessions: &[(View, usize)]) -> Pick {
		let Some(list) = self.open.get(device) else { return Pick::Closed };
		let Some(id) = list.drawn.as_ref().and_then(|d| d.keys.get(position).cloned().flatten()) else { return Pick::Dark };
		let here = |desktop: usize| snap.ids.get(desktop) == Some(&list.desktop);
		match sessions.iter().position(|(s, desktop)| s.id == id && here(*desktop)) {
			Some(i) => Pick::Session(i),
			None => Pick::Dark,
		}
	}

	/// Turn the page of the list on `device`, within the pages last drawn.
	pub fn turn(&mut self, device: &str, next: bool) {
		let Some(list) = self.open.get_mut(device) else { return };
		let pages = list.drawn.as_ref().map_or(1, |d| d.pages.max(1));
		let page = list.page.min(pages - 1);
		list.page = if next { (page + 1).min(pages - 1) } else { page.saturating_sub(1) };
	}

	/// For a redraw: bring every list up to date with `sessions`, closing
	/// those whose desktop or sessions have all gone and those left alone for
	/// `IDLE`, and give what each shows, by device.
	pub fn update(&mut self, snap: &Snapshot, sessions: &[(View, usize)], now: Instant) -> HashMap<String, Shown> {
		self.open.retain(|_, l| now.saturating_duration_since(l.touched) <= IDLE);
		let mut out = HashMap::new();
		self.open.retain(|device, list| match list.follow(snap, sessions) {
			Some(shown) => {
				out.insert(device.clone(), shown);
				true
			}
			None => false,
		});
		out
	}
}

impl List {
	/// Keep up with `sessions`: a newcomer to the desktop goes after the last.
	/// `None` when the desktop has gone, or nobody is left on it.
	fn follow(&mut self, snap: &Snapshot, sessions: &[(View, usize)]) -> Option<Shown> {
		let desktop = snap.ids.iter().position(|id| *id == self.desktop)?;
		let here = pressing_order(sessions, desktop);
		if here.is_empty() {
			return None;
		}
		for &i in &here {
			let id = &sessions[i].0.id;
			if !self.order.contains(id) {
				self.order.push(id.clone());
			}
		}
		let picks = self.order.iter().map(|id| here.iter().copied().find(|&i| sessions[i].0.id == *id)).collect();
		Some(Shown { desktop, picks })
	}
}

#[cfg(test)]
mod tests {
	use std::time::Duration;

	use super::*;
	use crate::agents::{Detail, State, Tool};

	fn session(id: &str, state: State, desktop: usize) -> (View, usize) {
		let view = View {
			id: id.to_owned(),
			tool: Tool::Claude,
			label: id.to_owned(),
			state,
			stale: false,
			since: 0,
			desktop: None,
			window: None,
			detail: Detail::default(),
		};
		(view, desktop)
	}

	fn snap(ids: &[&str]) -> Snapshot {
		Snapshot { names: vec![String::new(); ids.len()], ids: ids.iter().map(|s| (*s).to_owned()).collect(), current: 0 }
	}

	fn ids<'a>(sessions: &'a [(View, usize)], shown: &Shown) -> Vec<Option<&'a str>> {
		shown.picks.iter().map(|p| p.map(|i| sessions[i].0.id.as_str())).collect()
	}

	#[test]
	fn a_list_holds_the_sessions_of_one_desktop_the_most_pressing_first() {
		let now = Instant::now();
		let snap = snap(&["D0", "D1", "D2"]);
		let sessions = vec![session("a", State::Working, 1), session("b", State::Permission, 1), session("c", State::Done, 0)];
		let mut lists = Lists::default();
		assert!(lists.open("deck", "D1", &snap, &sessions, now));
		let shown = lists.update(&snap, &sessions, now).remove("deck").unwrap();
		assert_eq!(shown.desktop, 1);
		assert_eq!(ids(&sessions, &shown), vec![Some("b"), Some("a")]);
		// nobody on a desktop, or a desktop gone: nothing opens
		assert!(!lists.open("other", "D2", &snap, &sessions, now));
		assert!(!lists.open("other", "D9", &snap, &sessions, now));
		assert!(!lists.is_open("other"));
	}

	#[test]
	fn a_list_opens_on_its_desktop_wherever_that_has_gone() {
		// the key went down on D1's key; by the end of the hold D0 has closed
		let now = Instant::now();
		let sessions = vec![session("a", State::Working, 0), session("b", State::Working, 1)];
		let mut lists = Lists::default();
		assert!(lists.open("deck", "D1", &snap(&["D1", "D2"]), &sessions, now));
		assert_eq!(lists.update(&snap(&["D1", "D2"]), &sessions, now)["deck"].desktop, 0);
	}

	#[test]
	fn keys_keep_their_sessions_while_the_list_is_open() {
		let now = Instant::now();
		let snap = snap(&["D0"]);
		let mut sessions = vec![session("a", State::Working, 0), session("b", State::Done, 0)];
		let mut lists = Lists::default();
		lists.open("deck", "D0", &snap, &sessions, now);
		// "a" comes to need the user, "c" arrives, "b" leaves
		sessions[0].0.state = State::Permission;
		sessions[1] = session("c", State::Input, 0);
		let shown = lists.update(&snap, &sessions, now).remove("deck").unwrap();
		assert_eq!(ids(&sessions, &shown), vec![None, Some("a"), Some("c")]);
		// opened again, it is sorted anew and the one that left is gone
		lists.open("deck", "D0", &snap, &sessions, now);
		let shown = lists.update(&snap, &sessions, now).remove("deck").unwrap();
		assert_eq!(ids(&sessions, &shown), vec![Some("a"), Some("c")]);
	}

	#[test]
	fn a_key_picks_the_session_it_was_drawn_with() {
		let now = Instant::now();
		let snap = snap(&["D0", "D1"]);
		let mut sessions = vec![session("a", State::Working, 0), session("b", State::Working, 0)];
		let mut lists = Lists::default();
		assert_eq!(lists.pick("deck", 0, &snap, &sessions), Pick::Closed);
		lists.open("deck", "D0", &snap, &sessions, now);
		// not drawn yet: every key is dark
		assert_eq!(lists.pick("deck", 0, &snap, &sessions), Pick::Dark);
		lists.drawn("deck", Drawn { keys: vec![Some("a".into()), Some("b".into()), None], pages: 1 });
		// "c" arrives after the draw: the dark key under it does not pick it
		sessions.insert(0, session("c", State::Permission, 0));
		assert_eq!(lists.pick("deck", 0, &snap, &sessions), Pick::Session(1));
		assert_eq!(lists.pick("deck", 2, &snap, &sessions), Pick::Dark);
		// "b" leaves, or moves to another desktop: its key picks nothing
		sessions[2].1 = 1;
		assert_eq!(lists.pick("deck", 1, &snap, &sessions), Pick::Dark);
		sessions.remove(2);
		assert_eq!(lists.pick("deck", 1, &snap, &sessions), Pick::Dark);
	}

	#[test]
	fn a_list_closes_when_its_desktop_or_its_sessions_are_gone() {
		let now = Instant::now();
		let sessions = vec![session("a", State::Working, 1)];
		let mut lists = Lists::default();
		lists.open("deck", "D1", &snap(&["D0", "D1"]), &sessions, now);
		// D0 closed: D1 is now the first desktop, and the list follows it
		let moved = vec![session("a", State::Working, 0)];
		assert_eq!(lists.update(&snap(&["D1"]), &moved, now)["deck"].desktop, 0);
		// D1 closed too
		assert!(lists.update(&snap(&["D2"]), &[], now).is_empty());
		assert!(!lists.is_open("deck"));

		lists.open("deck", "D1", &snap(&["D1"]), &moved, now);
		assert!(lists.update(&snap(&["D1"]), &[], now).is_empty());
		assert!(!lists.is_open("deck"));
	}

	#[test]
	fn a_list_closes_after_a_while_without_a_press_on_a_redraw() {
		let start = Instant::now();
		let snap = snap(&["D0"]);
		let sessions = vec![session("a", State::Working, 0)];
		let mut lists = Lists::default();
		lists.open("deck", "D0", &snap, &sessions, start);
		assert!(lists.key_down("deck", "k", start + IDLE));
		assert!(lists.update(&snap, &sessions, start + IDLE * 2).contains_key("deck"));
		// out of time: still open, as the keys still show it, until a redraw
		assert!(lists.is_open("deck"));
		assert!(lists.update(&snap, &sessions, start + IDLE * 2 + Duration::from_millis(1)).is_empty());
		assert!(!lists.is_open("deck"));
	}

	#[test]
	fn a_release_does_what_its_press_began_as() {
		let now = Instant::now();
		let snap = snap(&["D0"]);
		let sessions = vec![session("a", State::Working, 0)];
		let mut lists = Lists::default();
		// no list
		assert!(!lists.key_down("deck", "k", now));
		assert_eq!(lists.key_up("deck", "k"), KeyUp::Usual);
		// the hold that opens the list: its release does nothing
		assert!(!lists.key_down("deck", "hold", now));
		lists.open("deck", "D0", &snap, &sessions, now);
		assert_eq!(lists.key_up("deck", "hold"), KeyUp::Nothing);
		// a press on the list
		assert!(lists.key_down("deck", "k", now));
		assert_eq!(lists.key_up("deck", "k"), KeyUp::List);
		// a press on the list that closes before the release
		assert!(lists.key_down("deck", "k", now));
		lists.close("deck");
		assert_eq!(lists.key_up("deck", "k"), KeyUp::Nothing);
		assert_eq!(lists.key_up("deck", "k"), KeyUp::Usual);
	}

	#[test]
	fn each_device_has_its_own_list() {
		let now = Instant::now();
		let snap = snap(&["D0", "D1"]);
		let sessions = vec![session("a", State::Working, 0), session("b", State::Working, 1)];
		let mut lists = Lists::default();
		lists.open("A", "D0", &snap, &sessions, now);
		lists.open("B", "D1", &snap, &sessions, now);
		assert!(lists.key_down("A", "k", now) && lists.key_down("B", "k", now));
		lists.leave("A");
		assert!(!lists.is_open("A") && lists.is_open("B"));
		assert_eq!(lists.key_up("A", "k"), KeyUp::Usual);
		assert_eq!(lists.key_up("B", "k"), KeyUp::List);
		// a key on a device without a list is its usual self
		assert!(!lists.key_down("C", "k", now));
		assert_eq!(lists.key_up("C", "k"), KeyUp::Usual);
	}

	#[test]
	fn pages_turn_within_those_drawn() {
		let now = Instant::now();
		let snap = snap(&["D0"]);
		let sessions = vec![session("a", State::Working, 0)];
		let mut lists = Lists::default();
		lists.open("deck", "D0", &snap, &sessions, now);
		lists.turn("deck", true); // nothing drawn yet: one page
		assert_eq!(lists.get("deck").unwrap().page, 0);
		lists.drawn("deck", Drawn { keys: vec![Some("a".into())], pages: 2 });
		lists.turn("deck", true);
		lists.turn("deck", true);
		assert_eq!(lists.get("deck").unwrap().page, 1);
		lists.turn("deck", false);
		lists.turn("deck", false);
		assert_eq!(lists.get("deck").unwrap().page, 0);
	}

	#[test]
	fn more_sessions_than_keys_take_pages() {
		let shown = Shown { desktop: 0, picks: (0..12).map(Some).collect() };
		assert_eq!(shown.pages(10), 2);
		assert_eq!(shown.page(1, 10), vec![Some(10), Some(11), None, None, None, None, None, None, None, None]);
		assert_eq!(Shown { desktop: 0, picks: vec![Some(0)] }.pages(10), 1);
		// the one waiting for the user is on page 2
		let needs = |i: usize| i == 11;
		assert!(shown.attention_toward(0, 10, true, needs) && !shown.attention_toward(0, 10, false, needs));
		assert!(!shown.attention_toward(1, 10, true, needs));
	}
}
