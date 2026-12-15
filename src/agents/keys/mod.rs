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
//! The parts: `actions` (what the keys do), `face` (what they show),
//! `screen` (the screens over the session keys, and holding a key), `detail`
//! (the detail screen), `demo` and `preview`. This file holds their state.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use openaction::{ActionUuid, Instance, InstanceId, visible_instances};

use self::face::{Faces, Overlay, Scene};
use self::screen::{Presses, Screen};
use super::layout::DevicePage;
use super::{Tool, View, prefs};
use crate::clock::now_ms;
use crate::deck::{ordered, send};
use crate::desktops::{self, Name, Occupants, Snapshot, Target};

mod actions;
mod demo;
mod detail;
mod face;
mod occupancy;
mod preview;
mod screen;

pub use self::actions::register;
pub use self::preview::{desktops_sample, preview, refresh_sample};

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
	let (settings, detail, swept) = {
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
		(settings, detail, swept)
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
	for (uuid, key) in &others {
		let f = &faces[key.device_id.as_str()];
		let svg = match *uuid {
			AGENT_PREV => &f.prev,
			AGENT_NEXT => &f.next,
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
