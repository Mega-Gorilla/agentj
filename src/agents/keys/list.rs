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

use std::collections::HashMap;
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

/// The open lists, by device.
#[derive(Debug, Default)]
pub struct Lists(HashMap<String, List>);

impl Lists {
	/// Open the list of the sessions on desktop `desktop` (an index into
	/// `snap`) on `device`, in place of any list open there. Returns false,
	/// opening nothing, when no session is there.
	pub fn open(&mut self, device: &str, desktop: usize, snap: &Snapshot, sessions: &[(View, usize)], now: Instant) -> bool {
		let Some(guid) = snap.ids.get(desktop) else { return false };
		let order: Vec<String> = pressing_order(sessions, desktop).into_iter().map(|i| sessions[i].0.id.clone()).collect();
		if order.is_empty() {
			return false;
		}
		self.0.insert(device.to_owned(), List { desktop: guid.clone(), order, page: 0, touched: now });
		true
	}

	/// The devices with a list open at `now`.
	pub fn devices(&mut self, now: Instant) -> std::collections::HashSet<String> {
		self.0.retain(|_, l| now.saturating_duration_since(l.touched) <= IDLE);
		self.0.keys().cloned().collect()
	}

	pub fn close(&mut self, device: &str) {
		self.0.remove(device);
	}

	/// Whether a list is open on `device` at `now`.
	pub fn is_open(&mut self, device: &str, now: Instant) -> bool {
		self.get(device, now).is_some()
	}

	/// The list open on `device` at `now`: one left alone too long has closed.
	pub fn get(&mut self, device: &str, now: Instant) -> Option<&mut List> {
		if self.0.get(device).is_some_and(|l| now.saturating_duration_since(l.touched) > IDLE) {
			self.0.remove(device);
		}
		self.0.get_mut(device)
	}

	/// A press on the list on `device`: it stays open for another `IDLE`.
	pub fn touch(&mut self, device: &str, now: Instant) {
		if let Some(list) = self.get(device, now) {
			list.touched = now;
		}
	}

	/// Bring every list up to date with `sessions`, closing those whose
	/// desktop or sessions have all gone, and give what each shows, by device.
	pub fn update(&mut self, snap: &Snapshot, sessions: &[(View, usize)], now: Instant) -> HashMap<String, Shown> {
		let devices: Vec<String> = self.0.keys().cloned().collect();
		let mut out = HashMap::new();
		for device in devices {
			let Some(list) = self.get(&device, now) else { continue };
			match list.follow(snap, sessions) {
				Some(shown) => {
					out.insert(device, shown);
				}
				None => self.close(&device),
			}
		}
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
		let snap = snap(&["D0", "D1"]);
		let sessions = vec![session("a", State::Working, 1), session("b", State::Permission, 1), session("c", State::Done, 0)];
		let mut lists = Lists::default();
		assert!(lists.open("deck", 1, &snap, &sessions, now));
		let shown = lists.update(&snap, &sessions, now).remove("deck").unwrap();
		assert_eq!(shown.desktop, 1);
		assert_eq!(ids(&sessions, &shown), vec![Some("b"), Some("a")]);
		// nobody on a desktop: nothing opens
		assert!(!lists.open("other", 2, &snap, &sessions, now));
		assert!(!lists.open("other", 5, &snap, &sessions, now));
		assert!(!lists.is_open("other", now));
	}

	#[test]
	fn keys_keep_their_sessions_while_the_list_is_open() {
		let now = Instant::now();
		let snap = snap(&["D0"]);
		let mut sessions = vec![session("a", State::Working, 0), session("b", State::Done, 0)];
		let mut lists = Lists::default();
		lists.open("deck", 0, &snap, &sessions, now);
		// "a" comes to need the user, "c" arrives, "b" leaves
		sessions[0].0.state = State::Permission;
		sessions[1] = session("c", State::Input, 0);
		let shown = lists.update(&snap, &sessions, now).remove("deck").unwrap();
		assert_eq!(ids(&sessions, &shown), vec![None, Some("a"), Some("c")]);
		// opened again, it is sorted anew and the one that left is gone
		lists.open("deck", 0, &snap, &sessions, now);
		let shown = lists.update(&snap, &sessions, now).remove("deck").unwrap();
		assert_eq!(ids(&sessions, &shown), vec![Some("a"), Some("c")]);
	}

	#[test]
	fn a_list_closes_when_its_desktop_or_its_sessions_are_gone() {
		let now = Instant::now();
		let sessions = vec![session("a", State::Working, 1)];
		let mut lists = Lists::default();
		lists.open("deck", 1, &snap(&["D0", "D1"]), &sessions, now);
		// D0 closed: D1 is now the first desktop, and the list follows it
		let moved = vec![session("a", State::Working, 0)];
		assert_eq!(lists.update(&snap(&["D1"]), &moved, now)["deck"].desktop, 0);
		// D1 closed too
		assert!(lists.update(&snap(&["D2"]), &[], now).is_empty());
		assert!(!lists.is_open("deck", now));

		lists.open("deck", 0, &snap(&["D1"]), &moved, now);
		assert!(lists.update(&snap(&["D1"]), &[], now).is_empty());
		assert!(!lists.is_open("deck", now));
	}

	#[test]
	fn a_list_closes_after_a_while_without_a_press() {
		let start = Instant::now();
		let snap = snap(&["D0"]);
		let sessions = vec![session("a", State::Working, 0)];
		let mut lists = Lists::default();
		lists.open("deck", 0, &snap, &sessions, start);
		lists.touch("deck", start + IDLE);
		assert!(lists.is_open("deck", start + IDLE * 2));
		assert!(!lists.is_open("deck", start + IDLE * 2 + Duration::from_millis(1)));
	}

	#[test]
	fn each_device_has_its_own_list() {
		let now = Instant::now();
		let snap = snap(&["D0", "D1"]);
		let sessions = vec![session("a", State::Working, 0), session("b", State::Working, 1)];
		let mut lists = Lists::default();
		lists.open("A", 0, &snap, &sessions, now);
		lists.open("B", 1, &snap, &sessions, now);
		lists.close("A");
		assert!(!lists.is_open("A", now) && lists.is_open("B", now));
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
