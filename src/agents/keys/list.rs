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
//! A press goes by what the keys show as it goes down (`key_down`): the
//! list it began on, and the session its key showed then (`Drawn`), not one
//! that came along since. Its release (`key_up`) is the list's only while
//! that same list is open, and picks that session only while it is still on
//! the list's desktop. A press that began before the list opened does
//! nothing on it.
//!
//! While a device's keys change what they mean, from the list closing (or
//! not drawn yet) to its keys drawn back, or to a page of other sessions
//! drawn, a press there does nothing: some keys show the old, some the new.
//! A list closes in the state at once, but its keys are only taken as drawn
//! at the end of the redraw that draws them (`settle`).

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use super::occupancy::pressing_order;
use super::screen::IDLE;
use crate::agents::Placed;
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
	/// Which opening of a list this is: a press that began on another does
	/// nothing on it.
	id: u64,
	/// What its keys show; `None` until first drawn.
	drawn: Option<Drawn>,
	/// What a redraw under way draws on them, if that is something else.
	drawing: Option<Drawn>,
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyUp {
	/// It went down on the list still open: the list's press, with the
	/// session its key showed then (`None` for a dark key, or a key that
	/// shows no session).
	List(Option<String>),
	/// Nothing: it went down on a list that has closed since, while the keys
	/// were changing, or before the list now open opened (the hold that
	/// opened it, for one).
	Nothing,
	/// What the key does with no list.
	Usual,
}

/// A key held down on a device's list.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Press {
	/// The list it went down on; `None` while the keys were changing.
	list: Option<u64>,
	/// The session its key showed.
	session: Option<String>,
}

/// The devices whose keys are changing what they mean, with the redraw that
/// is to settle them (`Lists::settle`).
#[derive(Debug, Default, PartialEq)]
pub struct Settling(Vec<(String, u64)>);

/// The open lists, by device, and the keys that went down on them.
#[derive(Debug, Default)]
pub struct Lists {
	open: HashMap<String, List>,
	/// The keys held down that went down on a list (or while its keys were
	/// changing), by (device, key).
	pressed: HashMap<(String, String), Press>,
	/// The devices whose keys are changing what they mean, each with a mark,
	/// until a redraw that began after that has drawn them.
	settling: HashMap<String, u64>,
	/// For the ids of lists and the marks of `settling`.
	count: u64,
}

impl Lists {
	fn next(&mut self) -> u64 {
		self.count += 1;
		self.count
	}

	/// Mark the keys of `device` as changing what they mean.
	fn unsettle(&mut self, device: &str) {
		let mark = self.next();
		self.settling.insert(device.to_owned(), mark);
	}

	/// Open the list of the sessions on the desktop with GUID `desktop` on
	/// `device`, in place of any list open there. Returns false, opening
	/// nothing, when that desktop has gone or no session is on it.
	pub fn open(&mut self, device: &str, desktop: &str, snap: &Snapshot, sessions: &[Placed], now: Instant) -> bool {
		let Some(index) = snap.ids.iter().position(|id| id == desktop) else { return false };
		let order: Vec<String> = pressing_order(sessions, index).into_iter().map(|i| sessions[i].0.id.clone()).collect();
		if order.is_empty() {
			return false;
		}
		let id = self.next();
		let list = List { desktop: desktop.to_owned(), order, page: 0, touched: now, id, drawn: None, drawing: None };
		self.open.insert(device.to_owned(), list);
		true
	}

	/// The devices with a list open.
	pub fn devices(&self) -> HashSet<String> {
		self.open.keys().cloned().collect()
	}

	pub fn close(&mut self, device: &str) {
		if self.open.remove(device).is_some() {
			self.unsettle(device);
		}
	}

	/// The profile left `device`: its list closes, and its keys held down
	/// will not come up on it.
	pub fn leave(&mut self, device: &str) {
		self.close(device);
		self.pressed.retain(|(d, _), _| d != device);
	}

	/// Whether a list is open on `device`: one that has run out of time is
	/// until the redraw that takes it off the keys (`update`).
	#[cfg(test)]
	pub fn is_open(&self, device: &str) -> bool {
		self.open.contains_key(device)
	}

	pub fn get(&mut self, device: &str) -> Option<&mut List> {
		self.open.get_mut(device)
	}

	/// Key `key` of `device`, at `position` among its keys for a list if it
	/// is one of those, went down. On an open list, it stays open for another
	/// `IDLE`, and the press is the list's (or nothing, while the keys are
	/// changing): returns true. False for a key to do what it usually does.
	pub fn key_down(&mut self, device: &str, key: &str, position: Option<usize>, now: Instant) -> bool {
		let changing = self.settling.contains_key(device);
		let press = match self.open.get_mut(device) {
			Some(list) => {
				list.touched = now;
				match &list.drawn {
					Some(drawn) if !changing => {
						let session = position.and_then(|k| drawn.keys.get(k).cloned().flatten());
						Press { list: Some(list.id), session }
					}
					_ => Press { list: None, session: None },
				}
			}
			None if changing => Press { list: None, session: None },
			None => return false,
		};
		self.pressed.insert((device.to_owned(), key.to_owned()), press);
		true
	}

	/// Key `key` of `device` went up: what that does.
	pub fn key_up(&mut self, device: &str, key: &str) -> KeyUp {
		let open = self.open.get(device).map(|l| l.id);
		match self.pressed.remove(&(device.to_owned(), key.to_owned())) {
			Some(Press { list: Some(id), session }) if open == Some(id) => KeyUp::List(session),
			Some(_) => KeyUp::Nothing,
			None if open.is_some() || self.settling.contains_key(device) => KeyUp::Nothing,
			None => KeyUp::Usual,
		}
	}

	/// The session `session` of the list on `device`, as an index into
	/// `sessions`: `None` once it has left the list's desktop.
	pub fn find(&self, device: &str, session: &str, snap: &Snapshot, sessions: &[Placed]) -> Option<usize> {
		let list = self.open.get(device)?;
		let here = |desktop: Option<usize>| desktop.and_then(|d| snap.ids.get(d)) == Some(&list.desktop);
		sessions.iter().position(|(s, desktop)| s.id == session && here(*desktop))
	}

	/// Turn the page of the list on `device`, within the pages drawn.
	pub fn turn(&mut self, device: &str, next: bool) {
		let Some(list) = self.open.get_mut(device) else { return };
		let pages = list.drawn.as_ref().map_or(1, |d| d.pages.max(1));
		let page = list.page.min(pages - 1);
		list.page = if next { (page + 1).min(pages - 1) } else { page.saturating_sub(1) };
	}

	/// For a redraw: bring every list up to date with `sessions`, closing
	/// those whose desktop or sessions have all gone and those left alone for
	/// `IDLE`, and give what each shows, by device.
	pub fn update(&mut self, snap: &Snapshot, sessions: &[Placed], now: Instant) -> HashMap<String, Shown> {
		let mut out = HashMap::new();
		let mut closed = Vec::new();
		self.open.retain(|device, list| {
			let shown = if now.saturating_duration_since(list.touched) <= IDLE { list.follow(snap, sessions) } else { None };
			match shown {
				Some(shown) => {
					out.insert(device.clone(), shown);
					true
				}
				None => {
					closed.push(device.clone());
					false
				}
			}
		});
		for device in closed {
			self.unsettle(&device);
		}
		out
	}

	/// A redraw draws `drawn` on the keys of the list on `device`. If that
	/// is not what they show, they are changing until it ends (`settle`).
	pub fn draw(&mut self, device: &str, drawn: Drawn) {
		let Some(list) = self.open.get_mut(device) else { return };
		if list.drawn.as_ref() == Some(&drawn) {
			list.drawing = None;
			return;
		}
		list.drawing = Some(drawn);
		self.unsettle(device);
	}

	/// The devices whose keys a redraw, about to draw them, will settle.
	pub fn settling(&self) -> Settling {
		Settling(self.settling.iter().map(|(device, mark)| (device.clone(), *mark)).collect())
	}

	/// The redraw that took `settling` has drawn every key: what it drew is
	/// what they show. A device changing again since is left to the next.
	pub fn settle(&mut self, settling: &Settling) {
		for (device, mark) in &settling.0 {
			if self.settling.get(device) != Some(mark) {
				continue;
			}
			self.settling.remove(device);
			if let Some(list) = self.open.get_mut(device)
				&& let Some(drawn) = list.drawing.take()
			{
				list.drawn = Some(drawn);
			}
		}
	}
}

impl List {
	/// Keep up with `sessions`: a newcomer to the desktop goes after the last.
	/// `None` when the desktop has gone, or nobody is left on it.
	fn follow(&mut self, snap: &Snapshot, sessions: &[Placed]) -> Option<Shown> {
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
	use crate::agents::{Detail, State, Tool, View};

	fn session(id: &str, state: State, desktop: usize) -> Placed {
		let view = View {
			id: id.to_owned(),
			tool: Tool::Claude,
			label: id.to_owned(),
			state,
			stale: false,
			since: 0,
			desktop: None,
			by_parent: None,
			title: None,
			window: None,
			window_from: Default::default(),
			detail: Detail::default(),
		};
		(view, Some(desktop))
	}

	fn snap(ids: &[&str]) -> Snapshot {
		Snapshot { names: vec![String::new(); ids.len()], ids: ids.iter().map(|s| (*s).to_owned()).collect(), current: 0 }
	}

	fn ids<'a>(sessions: &'a [Placed], shown: &Shown) -> Vec<Option<&'a str>> {
		shown.picks.iter().map(|p| p.map(|i| sessions[i].0.id.as_str())).collect()
	}

	/// What `keys` sessions (by id, "" for a dark key) on a page of `pages`.
	fn drawn(keys: &[&str], pages: usize) -> Drawn {
		Drawn { keys: keys.iter().map(|k| (!k.is_empty()).then(|| (*k).to_owned())).collect(), pages }
	}

	/// A whole redraw of the list on `device` showing `drawn`.
	fn redraw(lists: &mut Lists, device: &str, drawn: Drawn) {
		lists.draw(device, drawn);
		let settling = lists.settling();
		lists.settle(&settling);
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
	fn a_press_picks_the_session_its_key_showed_as_it_went_down() {
		let now = Instant::now();
		let snap = snap(&["D0", "D1"]);
		let mut sessions = vec![session("a", State::Working, 0), session("b", State::Working, 0)];
		let mut lists = Lists::default();
		lists.open("deck", "D0", &snap, &sessions, now);
		redraw(&mut lists, "deck", drawn(&["a", "b", ""], 1));
		// "c" arrives and is drawn on the dark key while it is held: the
		// release still picks nothing
		assert!(lists.key_down("deck", "k2", Some(2), now));
		sessions.push(session("c", State::Permission, 0));
		redraw(&mut lists, "deck", drawn(&["a", "b", "c"], 1));
		assert_eq!(lists.key_up("deck", "k2"), KeyUp::List(None));
		// the page turned (by another finger) while a key is held: it picks
		// the session it showed
		assert!(lists.key_down("deck", "k0", Some(0), now));
		redraw(&mut lists, "deck", drawn(&["x", "", ""], 2));
		assert_eq!(lists.key_up("deck", "k0"), KeyUp::List(Some("a".into())));
		// that session must still be on the list's desktop
		assert_eq!(lists.find("deck", "a", &snap, &sessions), Some(0));
		sessions[0].1 = Some(1);
		assert_eq!(lists.find("deck", "a", &snap, &sessions), None);
		sessions.remove(0);
		assert_eq!(lists.find("deck", "a", &snap, &sessions), None);
		// a key that is no list key shows no session
		assert!(lists.key_down("deck", "info", None, now));
		assert_eq!(lists.key_up("deck", "info"), KeyUp::List(None));
	}

	#[test]
	fn a_press_while_the_keys_are_changing_does_nothing() {
		let now = Instant::now();
		let snap = snap(&["D0"]);
		let sessions = vec![session("a", State::Working, 0)];
		let mut lists = Lists::default();
		// opened, not drawn yet
		lists.open("deck", "D0", &snap, &sessions, now);
		assert!(lists.key_down("deck", "k", Some(0), now));
		assert_eq!(lists.key_up("deck", "k"), KeyUp::Nothing);
		// a redraw draws it: until that redraw ends, a press does nothing
		lists.draw("deck", drawn(&["a"], 1));
		let settling = lists.settling();
		assert!(lists.key_down("deck", "k", Some(0), now));
		assert_eq!(lists.key_up("deck", "k"), KeyUp::Nothing);
		lists.settle(&settling);
		assert!(lists.key_down("deck", "k", Some(0), now));
		assert_eq!(lists.key_up("deck", "k"), KeyUp::List(Some("a".into())));
		// the same drawn again changes nothing
		lists.draw("deck", drawn(&["a"], 1));
		assert_eq!(lists.settling(), Settling::default());
		// it closes (run out of time, say) as a redraw begins: until that
		// redraw has drawn the keys back, Close (or any key) does nothing
		assert!(lists.update(&snap, &sessions, now + IDLE * 2).is_empty());
		let settling = lists.settling();
		assert!(lists.key_down("deck", "close", None, now));
		assert_eq!(lists.key_up("deck", "close"), KeyUp::Nothing);
		lists.settle(&settling);
		assert!(!lists.key_down("deck", "close", None, now));
		assert_eq!(lists.key_up("deck", "close"), KeyUp::Usual);
		// a key that went down in that while, and came up once the keys were
		// drawn back, does nothing either
		lists.open("deck", "D0", &snap, &sessions, now);
		redraw(&mut lists, "deck", drawn(&["a"], 1));
		assert!(lists.update(&snap, &sessions, now + IDLE * 2).is_empty());
		let settling = lists.settling();
		assert!(lists.key_down("deck", "close", None, now));
		lists.settle(&settling);
		assert_eq!(lists.key_up("deck", "close"), KeyUp::Nothing);
	}

	#[test]
	fn a_redraw_settles_only_what_changed_before_it_began() {
		let now = Instant::now();
		let snap = snap(&["D0"]);
		let sessions = vec![session("a", State::Working, 0)];
		let mut lists = Lists::default();
		lists.open("deck", "D0", &snap, &sessions, now);
		redraw(&mut lists, "deck", drawn(&["a"], 1));
		// a redraw begins, and the list is closed (Close) while it draws
		let settling = lists.settling();
		lists.close("deck");
		lists.settle(&settling);
		assert!(lists.key_down("deck", "k", Some(0), now));
		assert_eq!(lists.key_up("deck", "k"), KeyUp::Nothing);
		// the next redraw settles it
		let settling = lists.settling();
		lists.settle(&settling);
		assert_eq!(lists.key_up("deck", "k"), KeyUp::Usual);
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
		assert!(lists.key_down("deck", "k", None, start + IDLE));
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
		assert!(!lists.key_down("deck", "k", Some(0), now));
		assert_eq!(lists.key_up("deck", "k"), KeyUp::Usual);
		// the hold that opens the list: its release does nothing
		assert!(!lists.key_down("deck", "hold", Some(5), now));
		lists.open("deck", "D0", &snap, &sessions, now);
		redraw(&mut lists, "deck", drawn(&["a"], 1));
		assert_eq!(lists.key_up("deck", "hold"), KeyUp::Nothing);
		// a press on the list
		assert!(lists.key_down("deck", "k", Some(0), now));
		assert_eq!(lists.key_up("deck", "k"), KeyUp::List(Some("a".into())));
		// a press on the list that closes before the release
		assert!(lists.key_down("deck", "k", Some(0), now));
		lists.close("deck");
		assert_eq!(lists.key_up("deck", "k"), KeyUp::Nothing);
		// a press on a list closed and opened again before the release
		lists.open("deck", "D0", &snap, &sessions, now);
		redraw(&mut lists, "deck", drawn(&["a"], 1));
		assert!(lists.key_down("deck", "k", Some(0), now));
		lists.open("deck", "D0", &snap, &sessions, now);
		redraw(&mut lists, "deck", drawn(&["a"], 1));
		assert_eq!(lists.key_up("deck", "k"), KeyUp::Nothing);
	}

	#[test]
	fn each_device_has_its_own_list() {
		let now = Instant::now();
		let snap = snap(&["D0", "D1"]);
		let sessions = vec![session("a", State::Working, 0), session("b", State::Working, 1)];
		let mut lists = Lists::default();
		lists.open("A", "D0", &snap, &sessions, now);
		lists.open("B", "D1", &snap, &sessions, now);
		redraw(&mut lists, "A", drawn(&["a"], 1));
		redraw(&mut lists, "B", drawn(&["b"], 1));
		assert!(lists.key_down("A", "k", Some(0), now) && lists.key_down("B", "k", Some(0), now));
		lists.leave("A");
		assert!(!lists.is_open("A") && lists.is_open("B"));
		assert_eq!(lists.key_up("A", "k"), KeyUp::Nothing); // A's keys still changing
		assert_eq!(lists.key_up("B", "k"), KeyUp::List(Some("b".into())));
		// a key on a device without a list is its usual self
		assert!(!lists.key_down("C", "k", None, now));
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
		redraw(&mut lists, "deck", drawn(&["a"], 2));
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
