//! The AI keys:
//! - AI Session (slot): one running session per key, coloured by state.
//!   Press to go to that session's desktop, or when that is not known ("?"),
//!   for its detail screen. A key whose settings say
//!   `"tool": "claude"` or `"codex"` shows only that tool's sessions; keys
//!   without one list sessions of tools that have no row. Keys for a tool
//!   make columns, one desktop per column, Claude above Codex. Hold it for
//!   its session's detail screen.
//! - AI Page Previous / Next: when the columns do not fit, page through them.
//!   Orange when a session on a page that way needs the user.
//! - AI Refresh: re-read names and windows now, remove sessions that look
//!   closed, and send every image again.
//! - AI Summary: how many need you / have answered / are working. Press to
//!   go to the session that needs you most; press again to go to the next.
//!   Hold it for its settings screen.
//!
//! It also draws the list a held Desktop Agents key opens over the Desktops
//! profile's keys (`list`): the sessions on one desktop, a key each.
//!
//! The parts: `actions` (what the keys do), `face` (what they show),
//! `screen` (the screens over the session keys, and holding a key), `detail`
//! (the detail screen), `list`, `demo` and `preview`. This file holds their
//! state.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use openaction::{ActionUuid, Instance, InstanceId, visible_instances};

use self::face::{Faces, Overlay, Scene};
use self::list::{Drawn, Lists};
use self::screen::{DetailPress, Face, Presses, Screen, Showing};
use super::layout::{DevicePage, option_keys};
use super::{Placed, Tool, View, prefs};
use crate::clock::now_ms;
use crate::deck::{ordered, send};
use crate::desktops::{self, ListFaces, Name, Occupants, Snapshot, Target};

mod actions;
mod demo;
mod detail;
mod face;
mod list;
mod occupancy;
mod preview;
mod screen;

pub use self::actions::register;
pub use self::list::{KeyUp, Settling};
pub use self::preview::{desktops_sample, list_sample, preview, refresh_sample};
pub use self::screen::{IDLE, LONG_PRESS, Release};

const AGENT: ActionUuid = "io.github.mega-gorilla.agentj.agent";
const AGENTS: ActionUuid = "io.github.mega-gorilla.agentj.agents";
const AGENT_PREV: ActionUuid = "io.github.mega-gorilla.agentj.agentprev";
const AGENT_NEXT: ActionUuid = "io.github.mega-gorilla.agentj.agentnext";
const AGENT_REFRESH: ActionUuid = "io.github.mega-gorilla.agentj.agentrefresh";

/// How long the refresh key shows what it did.
const SWEPT_SHOWN: Duration = Duration::from_secs(5);
/// Pressing the summary key again within this time goes on to the next stop.
const TOUR_KEEP: Duration = Duration::from_secs(10);

/// Where the summary key has been taking the user.
struct Tour {
	/// Desktops to visit, as they were at the last press (`layout::tour_stops`).
	stops: Vec<Option<usize>>,
	/// Index in `stops` of the one last gone to.
	at: usize,
	pressed: Instant,
}

/// Everything the AI keys keep between calls. Behind a plain mutex: never
/// held across an `.await`.
#[derive(Default)]
struct Keys {
	/// The tool each AI Session key is for, from its settings. openaction
	/// only hands settings to the callbacks, so they are kept here.
	lanes: HashMap<InstanceId, Option<Tool>>,
	/// The page of AI sessions each device shows.
	pages: HashMap<String, usize>,
	/// What each AI Session key shows, as last drawn.
	drawn: HashMap<InstanceId, Face>,
	/// Which screen each other AI key is part of, as last drawn.
	others: HashMap<InstanceId, Showing>,
	screen: Screen,
	presses: Presses,
	/// The lists held Desktop Agents keys have opened, by device.
	lists: Lists,
	tour: Option<Tour>,
	/// When the refresh key was last pressed and how many sessions it removed.
	swept: Option<(Instant, usize)>,
	/// The sessions of the last `agent_view` whose desktop is not known.
	unplaced: Vec<String>,
}

/// What letting go of an AI Session key comes to (`Keys::release_session`).
/// Sessions and desktops by index.
#[derive(Debug, PartialEq)]
enum Released {
	Nothing,
	/// The detail screen has opened about this session.
	Opened(usize),
	/// The open screen stays open for another `IDLE`, or has closed.
	Screen,
	/// Tick or clear the tool's checkbox.
	Toggle(Tool),
	/// Go to this session, on this desktop.
	Jump(usize, usize),
	/// Take the session off the deck.
	Hide(String),
}

/// The presses. One counts only on a key drawn for the screen that is open, and
/// only as long as that stays open. What a press is still about, and what it does to the screen,
/// are one step, under one lock: a profile that leaves the device meanwhile
/// (`leave_session`, `leave_summary`) comes before it, and the press comes to
/// nothing, or after it, and closes what it opened.
impl Keys {
	/// AI Session key `key` of `device` went down. Returns the press if it can
	/// become a hold, for `hold_session`.
	fn press_session(&mut self, device: &str, key: &str, now: Instant) -> Option<u64> {
		let on = self.screen.on(device, now);
		let face = self.drawn.get(key).filter(|face| face.showing() == on).cloned().unwrap_or(Face::Empty);
		let on_session = matches!(face, Face::Session { .. });
		let press = self.presses.session_down(device, key, face);
		on_session.then_some(press)
	}

	/// `screen::LONG_PRESS` after it: the session (index) it showed then, if it
	/// is still that press, now a hold, and whether its detail screen opened.
	fn hold_session(&mut self, device: &str, key: &str, press: u64, sessions: &[Placed], now: Instant) -> Option<(usize, bool)> {
		let Some(Face::Session { id, .. }) = self.presses.session_held(device, key, press) else { return None };
		let i = index_of(sessions, &id)?;
		Some((i, self.open_detail(device, &id, now)))
	}

	/// It went up: do to the screen what the key showed when it went down, and
	/// return the rest. Nothing if another screen has come since.
	fn release_session(&mut self, device: &str, key: &str, sessions: &[Placed], now: Instant) -> Released {
		let Some(face) = self.presses.session_up(device, key) else { return Released::Nothing };
		if self.screen.on(device, now) != face.showing() {
			return Released::Nothing;
		}
		match face {
			Face::Empty | Face::Settings(None) => Released::Nothing,
			Face::Settings(Some(tool)) => {
				self.screen.touch(now);
				Released::Toggle(tool)
			}
			Face::Session { id, placed } => match index_of(sessions, &id).map(|i| (i, sessions[i].1)) {
				Some((i, Some(desktop))) if placed => Released::Jump(i, desktop),
				// "?" when pressed (also if its place is known by now: Jump is
				// on the detail screen), or its desktop has gone since
				Some((i, _)) if self.open_detail(device, &id, now) => Released::Opened(i),
				_ => Released::Nothing,
			},
			Face::Detail { id, does } => {
				let at = index_of(sessions, &id).map(|i| (i, sessions[i].1));
				let (close, then) = match (does, at) {
					(Some(DetailPress::Jump), Some((i, Some(desktop)))) => (true, Released::Jump(i, desktop)),
					(Some(DetailPress::Jump), None) => (true, Released::Screen), // it has gone
					(Some(DetailPress::Hide), _) => (true, Released::Hide(id)),
					// its desktop has gone, or nothing for the key to do
					(Some(DetailPress::Jump), Some((_, None))) | (None, _) => (false, Released::Screen),
				};
				if close {
					self.screen = Screen::Keys;
				} else {
					self.screen.touch(now);
				}
				then
			}
		}
	}

	/// Open the detail screen about session `id` on `device`, closing a list
	/// open there: one screen at a time on a device. Returns whether it opened:
	/// not over the settings screen.
	fn open_detail(&mut self, device: &str, id: &str, now: Instant) -> bool {
		let opened = self.screen.open_detail(device, id, now);
		if opened {
			self.lists.close(device);
			self.presses.covered(Some(device));
		}
		opened
	}

	/// AI Session key `key` left `device`, most likely with its profile: a
	/// press of it comes to nothing, and a detail screen there closes, also
	/// where there is no summary key to leave with it.
	fn leave_session(&mut self, device: &str, key: &str, now: Instant) {
		self.lanes.remove(key);
		self.drawn.remove(key);
		self.presses.session_cancel(device, key);
		if self.screen.detail_on(device, now) {
			self.screen = Screen::Keys;
		}
	}

	/// The summary key `key` of `device` went down. Returns the press if it can
	/// become a hold: not where it is dark.
	fn press_summary(&mut self, device: &str, key: &str, now: Instant) -> Option<u64> {
		let showing = self.drawn_for(device, key, now)?;
		let dark = matches!(showing, Showing::Detail(_));
		let press = self.presses.summary_down(device, key, showing);
		(!dark).then_some(press)
	}

	/// `screen::LONG_PRESS` after it: whether it is still that press, now a
	/// hold, which has opened the settings screen.
	fn hold_summary(&mut self, device: &str, key: &str, press: u64, now: Instant) -> bool {
		let held = self.presses.summary_held(device, key, press);
		if held {
			self.screen.open_settings(now);
			self.presses.covered(None);
		}
		held
	}

	/// The screen the summary, page or refresh key `key` of `device` was last
	/// drawn for, if that is the one open there.
	fn drawn_for(&mut self, device: &str, key: &str, now: Instant) -> Option<Showing> {
		let on = self.screen.on(device, now);
		self.others.get(key).filter(|showing| **showing == on).cloned()
	}

	/// It went up after a short press: the screen it is part of, now as when it
	/// went down; none if that is no longer the same.
	fn release_summary(&mut self, device: &str, key: &str, now: Instant) -> Option<Showing> {
		self.presses.summary_up(device, key).filter(|then| *then == self.screen.on(device, now))
	}

	/// The summary key left `device`, most likely with its profile: a press of
	/// it comes to nothing, and the settings and detail screens close.
	fn leave_summary(&mut self, device: &str, key: &str) {
		self.others.remove(key);
		self.presses.summary_cancel(device, key);
		self.screen = Screen::Keys;
	}

	/// A page or refresh key went down.
	fn press_other(&mut self, device: &str, key: &str, now: Instant) {
		match self.drawn_for(device, key, now) {
			Some(showing) => self.presses.other_down(device, key, showing),
			None => _ = self.presses.other_up(key),
		}
	}

	/// It went up: the screen it is part of, now as when it went down; none if
	/// that is no longer the same.
	fn release_other(&mut self, device: &str, key: &str, now: Instant) -> Option<Showing> {
		self.presses.other_up(key).filter(|then| *then == self.screen.on(device, now))
	}
}

/// The session `id` (`View::id`) among `sessions`, unless it has gone.
fn index_of(sessions: &[Placed], id: &str) -> Option<usize> {
	sessions.iter().position(|(s, _)| s.id == id)
}

static KEYS: LazyLock<Mutex<Keys>> = LazyLock::new(Default::default);

fn keys() -> MutexGuard<'static, Keys> {
	KEYS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tool a key's settings name, if any.
fn lane_of(settings: &serde_json::Value) -> Option<Tool> {
	settings.get("tool").and_then(serde_json::Value::as_str).and_then(Tool::named)
}

/// The AI sessions to show, in display order (`in_order`).
fn agent_view(snap: &Snapshot) -> Vec<Placed> {
	agent_view_as(snap, crate::demo::on())
}

/// `agent_view`, the made-up sessions or the real ones as `demo` says: a
/// redraw decides once for all its keys (`deck::redraw`).
fn agent_view_as(snap: &Snapshot, demo: bool) -> Vec<Placed> {
	let sessions = if demo { demo::sessions(snap, now_ms()) } else { super::visible(&snap.ids) };
	let list = in_order(sessions, snap);

	// Say whose desktop is not known, once each time that changes.
	let unplaced: Vec<_> = list.iter().filter(|(_, i)| i.is_none()).map(|(s, _)| format!("{:?} {}", s.tool, s.label)).collect();
	let mut keys = keys();
	if keys.unplaced != unplaced {
		log::info!("desktop unknown, shown as \"?\": {unplaced:?}");
		keys.unplaced = unplaced;
	}
	list
}

/// `sessions`, each with its desktop index, in display order: by desktop,
/// then Claude before Codex, those there by a guess (`View::by_parent`) after
/// the others, then name. Sessions whose desktop is not known (or no longer
/// exists) come last: a key cannot take the user there, but still shows that
/// they are at work or waiting. They move to their desktop once a prompt or a
/// window tells where they are.
fn in_order(sessions: Vec<View>, snap: &Snapshot) -> Vec<Placed> {
	let mut list: Vec<Placed> = sessions
		.into_iter()
		.map(|s| {
			let index = snap.ids.iter().position(|x| Some(x) == s.desktop.as_ref());
			(s, index)
		})
		.collect();
	list.sort_by_cached_key(|(s, i)| (i.unwrap_or(usize::MAX), s.tool, s.by_parent.is_some(), s.label.clone()));
	list
}

/// The sessions one redraw shows (`agent_view`), read once so that the AI
/// keys and the desktop keys are drawn from the same list.
pub struct Shown(Vec<Placed>);

/// `Shown` for a redraw: the made-up sessions when `demo` is.
pub fn shown(snap: &Snapshot, demo: bool) -> Shown {
	Shown(agent_view_as(snap, demo))
}

/// How the agents on each desktop show on its Desktop and Desktop Agents
/// keys, by desktop index: `None` where no session is.
pub fn occupants(shown: &Shown, desktops: usize) -> Vec<Option<Occupants>> {
	occupants_of(&shown.0, desktops)
}

fn occupants_of(sessions: &[Placed], desktops: usize) -> Vec<Option<Occupants>> {
	occupancy::tally(sessions, desktops)
		.into_iter()
		.enumerate()
		.map(|(desktop, t)| {
			if t.is_empty() {
				return None;
			}
			// the same name twice (one project in Claude and in Codex) once
			let mut names: Vec<Name> = Vec::new();
			for i in occupancy::key_sessions(sessions, desktop) {
				let s = &sessions[i].0;
				let label = s.label.trim();
				if !label.is_empty() && !names.iter().any(|n| n.text == label) {
					names.push(Name { text: label.to_owned(), colour: super::render::name_colour(s.state, s.stale) });
				}
			}
			Some(Occupants {
				rows: vec![super::render::tool_row(Tool::Claude, &t.claude), super::render::tool_row(Tool::Codex, &t.codex)],
				attention: t.attention(),
				background: t.key_state().map(|(state, stale)| super::render::desktop_colour(state, stale)),
				names,
			})
		})
		.collect()
}

/// A Desktop Agents key was pressed: go to the session on desktop `desktop`
/// that most needs the user, and bring its window to the front. With nobody
/// there, just go to the desktop.
pub fn go_to_agents_on(desktop: usize) {
	let sessions = agent_view(&desktops::get().snapshot());
	match occupancy::most_pressing(&sessions, desktop) {
		Some(i) => {
			let view = &sessions[i].0;
			log::info!("desktop agents key: {:?} {} on desktop {}", view.tool, view.label, desktop + 1);
			jump_to(view, desktop);
		}
		None => desktops::get().switch(Target::Index(desktop)),
	}
}

/// Desktop Agents key `key` of `device` went down. Returns the press, for
/// `hold_desktop_agents`.
pub fn desktop_agents_down(device: &str, key: &str) -> u64 {
	keys().presses.agents_down(device, key)
}

/// What `LONG_PRESS` after a Desktop Agents key went down came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
	/// It is no longer that press: let go, another key pressed there, or the
	/// profile left.
	Not,
	/// A hold, and the list is open.
	Opened,
	/// A hold, but no list: the desktop has gone, or nobody is on it.
	Nothing,
}

/// `screen::LONG_PRESS` after Desktop Agents key `key` of `device` went down
/// as press `press`, over the desktop with GUID `desktop`: if it is still
/// that press, now a hold, open the list of the sessions there, closing a
/// detail screen open on that device. In one go, so that the profile leaving
/// the device (`leave_list`) comes before or after, never between.
pub fn hold_desktop_agents(device: &str, key: &str, press: u64, desktop: Option<&str>) -> Hold {
	let snap = desktops::get().snapshot();
	let sessions = agent_view(&snap);
	let mut keys = keys();
	if !keys.presses.agents_held(device, key, press) {
		return Hold::Not;
	}
	let now = Instant::now();
	if !desktop.is_some_and(|d| keys.lists.open(device, d, &snap, &sessions, now)) {
		return Hold::Nothing;
	}
	if keys.screen.detail_on(device, now) {
		keys.screen = Screen::Keys;
	}
	log::info!("desktop agents key held: list on {device}");
	Hold::Opened
}

/// A Desktop Agents key went up: a press, the end of a hold, or neither.
pub fn desktop_agents_up(device: &str, key: &str) -> Release {
	keys().presses.agents_up(device, key)
}

/// The list on `device` closes (Close).
pub fn close_list(device: &str) {
	keys().lists.close(device);
}

/// The Desktops profile left `device`: its list closes, and a Desktop Agents
/// key held there opens none.
pub fn leave_list(device: &str) {
	let mut keys = keys();
	keys.lists.leave(device);
	keys.presses.agents_cancel(device);
}

/// Key `key` of `device`'s Desktops profile, at `position` among its keys
/// for a list if one of those, went down: on an open list, the press is the
/// list's, and the list stays open for another `IDLE`. Returns whether it is.
pub fn list_key_down(device: &str, key: &str, position: Option<usize>) -> bool {
	keys().lists.key_down(device, key, position, Instant::now())
}

/// Key `key` of `device`'s Desktops profile went up: what that does.
pub fn list_key_up(device: &str, key: &str) -> KeyUp {
	keys().lists.key_up(device, key)
}

/// A key of the list on `device` showing session `session` was pressed: go
/// to that session and close the list, if it is still on the list's
/// desktop.
pub fn press_list(device: &str, session: &str) {
	let snap = desktops::get().snapshot();
	let sessions = agent_view(&snap);
	let mut keys = keys();
	let Some(i) = keys.lists.find(device, session, &snap, &sessions) else { return };
	keys.lists.close(device);
	drop(keys);
	let (view, Some(desktop)) = &sessions[i] else { return };
	log::info!("list: {:?} {} on desktop {}", view.tool, view.label, desktop + 1);
	jump_to(view, *desktop);
}

/// A page arrow on `device` was pressed while a list is open: turn the
/// list's page.
pub fn turn_list(device: &str, next: bool) {
	keys().lists.turn(device, next);
}

/// A redraw has drawn every key: what it drew of the lists is what their keys
/// show (`list::Lists::settle`). `settling` is from `lists`.
pub fn lists_drawn(settling: &Settling) {
	keys().lists.settle(settling);
}

/// What the open lists show, by device, for a redraw: `sizes` gives each
/// device's keys for a list (`desktops::keys::list_sizes`). Lists whose
/// desktop or sessions have all gone, or left alone for `IDLE`, close here.
/// With the devices whose keys this redraw changes: once it has drawn them,
/// pass that to `lists_drawn`.
pub fn lists(snap: &Snapshot, shown: &Shown, sizes: &HashMap<String, usize>) -> (HashMap<String, ListFaces>, Settling) {
	let sessions = shown.0.as_slice();
	let now = Instant::now();
	let mut keys = keys();
	let open = keys.lists.update(snap, sessions, now);
	let scene = Scene { sessions, snap, now: now_ms(), prefs: prefs::get(), swept: None };
	let faces = open
		.into_iter()
		.map(|(device, list)| {
			let size = sizes.get(&device).copied().unwrap_or(0);
			let pages = list.pages(size);
			let page = keys.lists.get(&device).map_or(0, |l| {
				l.page = l.page.min(pages - 1);
				l.page
			});
			let ids = list.page(page, size).into_iter().map(|pick| pick.map(|i| sessions[i].0.id.clone())).collect();
			keys.lists.draw(&device, Drawn { keys: ids, pages });
			let faces = face::list_faces(&scene, &list, page, size);
			(device, faces)
		})
		.collect();
	(faces, keys.lists.settling())
}

/// One device's AI Session keys and the page they show.
struct Device {
	/// Its AI Session keys, in reading order.
	slots: Vec<Arc<Instance>>,
	/// The tool of each.
	lanes: Vec<Option<Tool>>,
	page: DevicePage,
}

/// Every device with AI Session keys, by device id, laid out for `sessions`.
async fn devices(sessions: &[Placed]) -> HashMap<String, Device> {
	let slots = ordered(AGENT).await;
	let placed: Vec<_> = sessions.iter().map(|(s, desktop)| (s.tool, *desktop)).collect();
	let keys = keys();
	slots
		.chunk_by(|a, b| a.device_id == b.device_id)
		.map(|device| {
			let id = device[0].device_id.clone();
			let lanes: Vec<_> = device.iter().map(|i| keys.lanes.get(&i.instance_id).copied().flatten()).collect();
			let page = DevicePage::new(&lanes, &placed, keys.pages.get(&id).copied().unwrap_or(0));
			(id, Device { slots: device.to_vec(), lanes, page })
		})
		.collect()
}

/// Draw every visible AI key, from `snap` as the keys show it and the
/// sessions of this redraw (`deck::redraw`).
pub async fn draw(snap: &Snapshot, shown: &Shown) {
	let sessions = shown.0.as_slice();
	let devices = devices(sessions).await;
	let (settings, detail, swept, listed) = {
		let mut keys = keys();
		let now = Instant::now();
		let settings = keys.screen.settings_open(now);
		// A detail screen whose session has gone closes.
		let detail = keys.screen.detail(now).and_then(|(device, session)| match sessions.iter().position(|(s, _)| s.id == session) {
			Some(i) => Some((device, i)),
			None => {
				keys.screen = Screen::Keys;
				None
			}
		});
		let swept = keys.swept.filter(|(at, _)| at.elapsed() < SWEPT_SHOWN).map(|(_, removed)| removed);
		// devices showing a list: their refresh key (on the Desktops profile) closes it
		let listed: HashSet<String> = keys.lists.devices();
		(settings, detail, swept, listed)
	};
	let scene = Scene { sessions, snap, now: now_ms(), prefs: prefs::get(), swept };
	let overlay = |device: &str| match &detail {
		_ if settings => Overlay::Settings,
		Some((on, i)) if on == device => Overlay::Detail(*i),
		_ => Overlay::Sessions,
	};
	let mut others = Vec::new();
	for uuid in [AGENT_PREV, AGENT_NEXT, AGENT_REFRESH, AGENTS] {
		others.extend(visible_instances(uuid).await.into_iter().map(|key| (uuid, key)));
	}
	let ids: HashSet<&str> = devices.keys().map(String::as_str).chain(others.iter().map(|(_, k)| k.device_id.as_str())).collect();
	let faces: HashMap<&str, Faces> = ids
		.into_iter()
		.map(|id| {
			let faces = match devices.get(id) {
				Some(d) => face::faces(&scene, &d.lanes, Some(&d.page), overlay(id)),
				None => face::faces(&scene, &[], None, overlay(id)),
			};
			(id, faces)
		})
		.collect();

	for (id, device) in &devices {
		let options = option_keys(&device.lanes);
		let shows = |k: usize, pick: Option<usize>| match (overlay(id), pick) {
			(Overlay::Settings, _) => Face::Settings(options.iter().find(|(_, key)| *key == Some(k)).map(|(tool, _)| *tool)),
			(Overlay::Detail(i), _) => {
				let (s, desktop) = &sessions[i];
				Face::Detail { id: s.id.clone(), does: detail::press(k, *desktop) }
			}
			(Overlay::Sessions, Some(i)) => Face::Session { id: sessions[i].0.id.clone(), placed: sessions[i].1.is_some() },
			(Overlay::Sessions, None) => Face::Empty,
		};
		for (k, ((slot, svg), pick)) in device.slots.iter().zip(&faces[id.as_str()].sessions).zip(&device.page.picks).enumerate() {
			send(slot, svg.clone()).await;
			keys().drawn.insert(slot.instance_id.clone(), shows(k, *pick));
		}
	}
	let close = super::render::close_button("Close");
	for (uuid, key) in &others {
		let f = &faces[key.device_id.as_str()];
		let svg = match *uuid {
			AGENT_PREV => &f.prev,
			AGENT_NEXT => &f.next,
			AGENT_REFRESH if listed.contains(&key.device_id) => &close,
			AGENT_REFRESH => &f.refresh,
			_ => &f.summary,
		};
		send(key, svg.clone()).await;
		let showing = match overlay(&key.device_id) {
			Overlay::Sessions => Showing::Sessions,
			Overlay::Settings => Showing::Settings,
			Overlay::Detail(i) => Showing::Detail(sessions[i].0.id.clone()),
		};
		keys().others.insert(key.instance_id.clone(), showing);
	}
	keys().others.retain(|id, _| others.iter().any(|(_, key)| key.instance_id == *id));
}

/// Go to a session: switch to its desktop (index `desktop`), then, once that
/// desktop shows, bring the session's window to the front. (Windows brings
/// the window last used there to the front on a switch, which may be another.)
fn jump_to(view: &View, desktop: usize) {
	desktops::get().switch(Target::Index(desktop));
	let view = view.clone();
	tokio::spawn(async move {
		let mut shown = desktops::get().subscribe();
		let _ = tokio::time::timeout(Duration::from_millis(1500), shown.wait_for(|s| s.current == desktop)).await;
		// let Windows finish its own switch before taking the front from it
		tokio::time::sleep(Duration::from_millis(150)).await;
		let _ = tokio::task::spawn_blocking(move || super::windows::bring_forward(&view)).await;
	});
}

#[cfg(test)]
mod tests {
	use super::screen::IDLE;
	use super::*;

	/// The demo's sessions, all on a desktop, but for the first, on `desktop`.
	fn sample(desktop: Option<usize>) -> Vec<Placed> {
		let snap = Snapshot { names: vec![String::new(); 2], ids: vec!["D0".into(), "D1".into()], current: 0 };
		demo::sessions(&snap, 0).into_iter().enumerate().map(|(i, s)| (s, if i == 0 { desktop } else { Some(1) })).collect()
	}

	/// Draw key `key` of device "A" as `Face`, as `draw` does.
	fn shows(keys: &mut Keys, key: &str, face: Face) {
		keys.drawn.insert(key.to_owned(), face);
	}

	/// Draw the summary and refresh keys of device "A", as `draw` does.
	fn draw_others(keys: &mut Keys, now: Instant) {
		for key in ["sum", "refresh"] {
			let showing = keys.screen.on("A", now);
			keys.others.insert(key.to_owned(), showing);
		}
	}

	#[test]
	fn a_press_does_what_its_key_showed_when_it_went_down() {
		let now = Instant::now();
		let (lost, found) = (sample(None), sample(Some(0)));
		let id = lost[0].0.id.clone();
		let mut keys = Keys::default();
		// "?" when it went down, on a desktop when let go: its details, no jump
		shows(&mut keys, "k", Face::Session { id: id.clone(), placed: false });
		keys.press_session("A", "k", now);
		assert_eq!(keys.release_session("A", "k", &found, now), Released::Opened(0));
		// there too: Jump was dark when it went down
		let jump = 5;
		shows(&mut keys, "k", Face::Detail { id: id.clone(), does: detail::press(jump, lost[0].1) });
		keys.press_session("A", "k", now);
		assert_eq!(keys.release_session("A", "k", &found, now), Released::Screen);
		assert_eq!(keys.screen.on("A", now), Showing::Detail(id.clone())); // still open
		// pressed again once it is lit, it goes there
		shows(&mut keys, "k", Face::Detail { id: id.clone(), does: detail::press(jump, found[0].1) });
		keys.press_session("A", "k", now);
		assert_eq!(keys.release_session("A", "k", &found, now), Released::Jump(0, 0));
		assert_eq!(keys.screen.on("A", now), Showing::Sessions);
		// and so does the session's own key; one that has gone since does nothing
		shows(&mut keys, "k", Face::Session { id: id.clone(), placed: true });
		keys.press_session("A", "k", now);
		assert_eq!(keys.release_session("A", "k", &found, now), Released::Jump(0, 0));
		keys.press_session("A", "k", now);
		assert_eq!(keys.release_session("A", "k", &[], now), Released::Nothing);
	}

	#[test]
	fn a_press_of_a_screen_that_has_gone_is_none_of_the_one_there_now() {
		let now = Instant::now();
		let sessions = sample(Some(0));
		let id = sessions[0].0.id.clone();
		let mut keys = Keys::default();
		// a key of the sessions, held while the detail screen opens
		shows(&mut keys, "k", Face::Session { id: id.clone(), placed: true });
		keys.press_session("A", "k", now);
		assert!(keys.open_detail("A", &id, now));
		assert_eq!(keys.release_session("A", "k", &sessions, now), Released::Nothing);
		// Hide, held until the screen has closed by itself
		shows(&mut keys, "k", Face::Detail { id: id.clone(), does: Some(DetailPress::Hide) });
		keys.press_session("A", "k", now);
		assert_eq!(keys.release_session("A", "k", &sessions, now + IDLE * 2), Released::Nothing);
	}

	#[test]
	fn keys_dark_on_the_detail_screen_stay_so_until_let_go() {
		let now = Instant::now();
		for by_itself in [false, true] {
			let mut keys = Keys::default();
			assert!(keys.open_detail("A", "s", now));
			draw_others(&mut keys, now);
			assert_eq!(keys.press_summary("A", "sum", now), None); // nor does holding it do anything
			keys.press_other("A", "refresh", now);
			let later = if by_itself {
				now + IDLE * 2
			} else {
				keys.screen = Screen::Keys; // Close
				now
			};
			assert_eq!(keys.release_summary("A", "sum", later), None);
			assert_eq!(keys.release_other("A", "refresh", later), None);
			// pressed again as part of the sessions, they do what they do there
			draw_others(&mut keys, later);
			assert!(keys.press_summary("A", "sum", later).is_some());
			keys.press_other("A", "refresh", later);
			assert_eq!(keys.release_summary("A", "sum", later), Some(Showing::Sessions));
			assert_eq!(keys.release_other("A", "refresh", later), Some(Showing::Sessions));
		}
	}

	#[test]
	fn a_press_is_over_once_a_screen_has_opened_and_closed_again() {
		let now = Instant::now();
		let sessions = sample(Some(0));
		let id = sessions[0].0.id.clone();
		let mut keys = Keys::default();
		draw_others(&mut keys, now);
		// the refresh key of A and one of B held, while a session's details
		// open on A and are closed again
		let b = Showing::Sessions;
		keys.others.insert("b".to_owned(), b.clone());
		keys.press_other("A", "refresh", now);
		keys.press_other("B", "b", now);
		assert!(keys.press_summary("A", "sum", now).is_some());
		assert!(keys.open_detail("A", &id, now));
		// (a key still drawn for the sessions does nothing meanwhile)
		shows(&mut keys, "k", Face::Session { id: id.clone(), placed: true });
		assert_eq!((keys.press_session("A", "k", now), keys.press_summary("A", "sum", now)), (None, None));
		keys.screen = Screen::Keys;
		assert_eq!(keys.release_other("A", "refresh", now), None);
		assert_eq!(keys.release_summary("A", "sum", now), None);
		assert_eq!(keys.release_session("A", "k", &sessions, now), Released::Nothing);
		assert_eq!(keys.release_other("B", "b", now), Some(b)); // not its screen
		// the settings screen is on every device
		let held = keys.press_summary("A", "sum", now).unwrap();
		keys.press_other("B", "b", now);
		assert!(keys.hold_summary("A", "sum", held, now));
		keys.screen = Screen::Keys;
		assert_eq!((keys.release_other("B", "b", now), keys.release_summary("A", "sum", now)), (None, None));
	}

	#[test]
	fn a_profile_that_leaves_takes_its_presses_and_its_screens_with_it() {
		let now = Instant::now();
		let sessions = sample(Some(0));
		let id = sessions[0].0.id.clone();
		let mut keys = Keys::default();
		draw_others(&mut keys, now);
		let press = |keys: &mut Keys| {
			shows(keys, "k", Face::Session { id: id.clone(), placed: true });
			keys.press_session("A", "k", now).unwrap()
		};
		// it leaves before the hold: nothing opens
		let held = press(&mut keys);
		keys.leave_session("A", "k", now);
		assert_eq!(keys.hold_session("A", "k", held, &sessions, now), None);
		assert_eq!(keys.screen.on("A", now), Showing::Sessions);
		// the summary key leaves first, then the hold, then the session key
		let held = press(&mut keys);
		keys.leave_summary("A", "sum");
		assert_eq!(keys.hold_session("A", "k", held, &sessions, now), Some((0, true)));
		keys.leave_session("A", "k", now);
		assert_eq!(keys.screen.on("A", now), Showing::Sessions);
		// keys of another device leave its screen open
		let held = press(&mut keys);
		assert_eq!(keys.hold_session("A", "k", held, &sessions, now), Some((0, true)));
		keys.leave_session("B", "j", now);
		assert_eq!(keys.screen.on("A", now), Showing::Detail(id.clone()));
		// the summary key, held when it leaves, opens no settings
		draw_others(&mut keys, now + IDLE * 2);
		keys.screen = Screen::Keys;
		draw_others(&mut keys, now);
		let held = keys.press_summary("A", "sum", now).unwrap();
		keys.leave_summary("A", "sum");
		assert!(!keys.hold_summary("A", "sum", held, now));
		assert_eq!(keys.screen.on("A", now), Showing::Sessions);
	}

	#[test]
	fn sessions_go_by_desktop_and_those_with_none_known_come_last() {
		let snap = Snapshot { names: vec![String::new(); 2], ids: vec!["D0".into(), "D1".into()], current: 0 };
		let sample = demo::sessions(&snap, 0).remove(0);
		let view = |label: &str, desktop: Option<&str>, by_parent: Option<&str>| View {
			label: label.to_owned(),
			desktop: desktop.map(str::to_owned),
			by_parent: by_parent.map(str::to_owned),
			..sample.clone()
		};
		let mut sessions = vec![
			view("lost", None, None),
			view("closed", Some("D9"), None), // its desktop is no more
			view("a child", Some("D1"), Some("parent")),
			view("parent", Some("D1"), None),
			view("first", Some("D0"), None),
		];
		let order = |sessions: &[View]| -> Vec<(String, Option<usize>)> {
			in_order(sessions.to_vec(), &snap).into_iter().map(|(s, i)| (s.label, i)).collect()
		};
		let expect = |list: &[(&str, Option<usize>)]| -> Vec<_> { list.iter().map(|&(l, i)| (l.to_owned(), i)).collect() };
		assert_eq!(
			order(&sessions),
			expect(&[("first", Some(0)), ("parent", Some(1)), ("a child", Some(1)), ("closed", None), ("lost", None)])
		);
		// once its desktop is known it goes there
		sessions[0].desktop = Some("D0".to_owned());
		assert_eq!(order(&sessions)[..2], expect(&[("first", Some(0)), ("lost", Some(0))]));
	}
}
