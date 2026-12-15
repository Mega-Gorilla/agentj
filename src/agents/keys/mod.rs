//! The AI keys:
//! - AI Session (slot): one running session per key, coloured by state.
//!   Press to go to that session's desktop. A key whose settings say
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
use self::list::Lists;
use self::screen::{Presses, Screen};
use super::layout::DevicePage;
use super::{Tool, View, prefs};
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
pub use self::preview::{desktops_sample, list_sample, preview, refresh_sample};
pub use self::screen::{LONG_PRESS, Release};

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
	/// Desktops to visit, as they were at the last press.
	stops: Vec<usize>,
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
	screen: Screen,
	presses: Presses,
	/// The lists held Desktop Agents keys have opened, by device.
	lists: Lists,
	tour: Option<Tour>,
	/// When the refresh key was last pressed and how many sessions it removed.
	swept: Option<(Instant, usize)>,
	/// Sessions last left out of `agent_view` for want of a desktop.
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

/// The AI sessions to show, each with its desktop index, in display order:
/// by desktop, then Claude before Codex, then name.
///
/// A session whose desktop is not known (or no longer exists) is left out:
/// its key could not take the user anywhere. It shows up once a prompt or a
/// window tells where it is.
fn agent_view(snap: &Snapshot) -> Vec<(View, usize)> {
	agent_view_as(snap, crate::demo::on())
}

/// `agent_view`, the made-up sessions or the real ones as `demo` says: a
/// redraw decides once for all its keys (`deck::redraw`).
fn agent_view_as(snap: &Snapshot, demo: bool) -> Vec<(View, usize)> {
	let sessions = if demo { demo::sessions(snap, now_ms()) } else { super::visible() };
	let mut unplaced = Vec::new();
	let mut list: Vec<_> = sessions
		.into_iter()
		.filter_map(|s| match snap.ids.iter().position(|x| Some(x) == s.desktop.as_ref()) {
			Some(index) => Some((s, index)),
			None => {
				unplaced.push(format!("{:?} {}", s.tool, s.label));
				None
			}
		})
		.collect();
	list.sort_by_cached_key(|(s, i)| (*i, s.tool, s.label.clone()));

	// Say which sessions are left out, once each time that changes.
	unplaced.sort();
	let mut keys = keys();
	if keys.unplaced != unplaced {
		log::info!("not shown, desktop unknown: {unplaced:?}");
		keys.unplaced = unplaced;
	}
	list
}

/// The sessions one redraw shows (`agent_view`), read once so that the AI
/// keys and the desktop keys are drawn from the same list.
pub struct Shown(Vec<(View, usize)>);

/// `Shown` for a redraw: the made-up sessions when `demo` is.
pub fn shown(snap: &Snapshot, demo: bool) -> Shown {
	Shown(agent_view_as(snap, demo))
}

/// How the agents on each desktop show on its Desktop and Desktop Agents
/// keys, by desktop index: `None` where no session is.
pub fn occupants(shown: &Shown, desktops: usize) -> Vec<Option<Occupants>> {
	occupants_of(&shown.0, desktops)
}

fn occupants_of(sessions: &[(View, usize)], desktops: usize) -> Vec<Option<Occupants>> {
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
			let (view, _) = &sessions[i];
			log::info!("desktop agents key: {:?} {} on desktop {}", view.tool, view.label, desktop + 1);
			jump_to(view, desktop);
		}
		None => desktops::get().switch(Target::Index(desktop)),
	}
}

/// A Desktop Agents key went down (`key`, its instance). Returns the press,
/// for `desktop_agents_held`.
pub fn desktop_agents_down(key: &str) -> u64 {
	keys().presses.session_down(key)
}

/// `screen::LONG_PRESS` after a Desktop Agents key went down: whether it is
/// still that press, now a hold.
pub fn desktop_agents_held(key: &str, press: u64) -> bool {
	keys().presses.session_held(key, press)
}

/// A Desktop Agents key went up: a press, the end of a hold, or neither.
pub fn desktop_agents_up(key: &str) -> Release {
	keys().presses.session_up(key)
}

/// A Desktop Agents key was held: open the list of the sessions on desktop
/// `desktop` on `device`, closing a detail screen open there. Returns false,
/// opening nothing, when nobody is on that desktop.
pub fn open_list(device: &str, desktop: usize) -> bool {
	let snap = desktops::get().snapshot();
	let sessions = agent_view(&snap);
	let mut keys = keys();
	let now = Instant::now();
	if !keys.lists.open(device, desktop, &snap, &sessions, now) {
		return false;
	}
	if keys.screen.detail_on(device, now) {
		keys.screen = Screen::Keys;
	}
	log::info!("desktop agents key held: list of desktop {} on {device}", desktop + 1);
	true
}

/// Whether a list is open on `device`: then its Desktops keys are the list's.
pub fn list_open(device: &str) -> bool {
	keys().lists.is_open(device, Instant::now())
}

pub fn close_list(device: &str) {
	keys().lists.close(device);
}

/// The key at `position` of the list on `device`, which has `size` keys for
/// it, was pressed: go to that session and close the list. A key whose
/// session has left does nothing but keep the list open. Returns false when
/// no list is open there.
pub fn press_list(device: &str, size: usize, position: usize) -> bool {
	let snap = desktops::get().snapshot();
	let sessions = agent_view(&snap);
	let now = Instant::now();
	let mut keys = keys();
	let Some(shown) = keys.lists.update(&snap, &sessions, now).remove(device) else { return false };
	let page = keys.lists.get(device, now).map_or(0, |l| l.page.min(shown.pages(size) - 1));
	match shown.page(page, size).get(position).copied().flatten() {
		Some(i) => {
			keys.lists.close(device);
			drop(keys);
			let (view, desktop) = &sessions[i];
			log::info!("list: {:?} {} on desktop {}", view.tool, view.label, desktop + 1);
			jump_to(view, *desktop);
		}
		None => keys.lists.touch(device, now),
	}
	true
}

/// A page arrow on `device`, which has `size` keys for the list, was pressed
/// while a list is open: turn the list's page. Returns false when no list is
/// open there.
pub fn turn_list(device: &str, size: usize, next: bool) -> bool {
	let snap = desktops::get().snapshot();
	let sessions = agent_view(&snap);
	let now = Instant::now();
	let mut keys = keys();
	let Some(shown) = keys.lists.update(&snap, &sessions, now).remove(device) else { return false };
	keys.lists.touch(device, now);
	if let Some(list) = keys.lists.get(device, now) {
		let pages = shown.pages(size);
		let page = list.page.min(pages - 1);
		list.page = if next { (page + 1).min(pages - 1) } else { page.saturating_sub(1) };
	}
	true
}

/// A press on the open list that does not pick a session (Desktop Info): it
/// stays open for another `screen::IDLE`.
pub fn touch_list(device: &str) {
	keys().lists.touch(device, Instant::now());
}

/// What the open lists show, by device, for a redraw: `sizes` gives each
/// device's keys for a list (`desktops::keys::list_sizes`). Lists whose
/// desktop or sessions have all gone close here.
pub fn lists(snap: &Snapshot, shown: &Shown, sizes: &HashMap<String, usize>) -> HashMap<String, ListFaces> {
	let sessions = shown.0.as_slice();
	let now = Instant::now();
	let mut keys = keys();
	let open = keys.lists.update(snap, sessions, now);
	let scene = Scene { sessions, snap, now: now_ms(), prefs: prefs::get(), swept: None };
	open.into_iter()
		.map(|(device, list)| {
			let size = sizes.get(&device).copied().unwrap_or(0);
			let page = match keys.lists.get(&device, now) {
				Some(l) => {
					l.page = l.page.min(list.pages(size) - 1);
					l.page
				}
				None => 0,
			};
			let faces = face::list_faces(&scene, &list, page, size);
			(device, faces)
		})
		.collect()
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
async fn devices(sessions: &[(View, usize)]) -> HashMap<String, Device> {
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
		let listed: HashSet<String> = keys.lists.devices(now);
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
		for (slot, svg) in device.slots.iter().zip(&faces[id.as_str()].sessions) {
			send(slot, svg.clone()).await;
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
