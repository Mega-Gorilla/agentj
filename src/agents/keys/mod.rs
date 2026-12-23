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
use self::screen::{Face, Presses, Screen};
use super::layout::DevicePage;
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

impl Device {
	/// The position of the key `instance_id` among the device's AI Session keys.
	fn key_index(&self, instance_id: &str) -> Option<usize> {
		self.slots.iter().position(|s| s.instance_id == instance_id)
	}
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
		let shows = |pick: Option<usize>| match (overlay(id), pick) {
			(Overlay::Settings, _) => Face::Settings,
			(Overlay::Detail(i), _) => Face::Detail(sessions[i].0.id.clone()),
			(Overlay::Sessions, Some(i)) => Face::Session { id: sessions[i].0.id.clone(), placed: sessions[i].1.is_some() },
			(Overlay::Sessions, None) => Face::Empty,
		};
		for ((slot, svg), pick) in device.slots.iter().zip(&faces[id.as_str()].sessions).zip(&device.page.picks) {
			send(slot, svg.clone()).await;
			keys().drawn.insert(slot.instance_id.clone(), shows(*pick));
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
	}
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
	use super::*;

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
