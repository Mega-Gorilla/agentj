//! The desktop keys:
//! - Desktop (slot): a device's Desktop keys, in reading order (row, then
//!   column), show a page of desktops, as many as there are keys, each in the
//!   colour of the agents on it (`Occupants::background`) and under the
//!   names of its sessions, up to three, each in its state's colour
//!   (`Occupants::names`); without agents, under the desktop's own name.
//!   Press to switch to
//!   that desktop. Keys beyond the last desktop go dark, so the
//!   keys follow desktops being added or removed.
//! - Desktop Agents: the k-th of them shows the sessions on the desktop of the
//!   k-th Desktop key, a tile each (drawn from what the agent part hands
//!   over, `Occupants`). Press to go to the one that most needs the user.
//! - Desktop Page Previous / Next: turn the page. Dark where there is no page
//!   that way; orange when a desktop that way has a session waiting for the
//!   user. Switching desktops in Windows turns to the page that shows it.
//! - Desktop Info: "current / total" and the current name. Press to re-read,
//!   and to go back to the page of the current desktop.
//! - Previous / Next desktop.
//!
//! Holding a Desktop Agents key opens the list of the sessions on its desktop
//! over that device's Desktop and Desktop Agents keys (drawn by the agent
//! part, `ListFaces`). Meanwhile Desktop Info shows that desktop, the page
//! arrows turn the list's pages, AI Refresh closes it, and no key does what it
//! usually does: a press on a session goes to it and closes the list.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use openaction::*;

use super::paging::Page;
use super::{ListFaces, Occupants, Snapshot, Target, get, render};
use crate::deck::{self, Hold, KeyUp, Release, appeared, describe, forget, key_action, ordered, redraw_all, send};

const SLOT: ActionUuid = "io.github.mega-gorilla.agentj.slot";
const AGENTS: ActionUuid = "io.github.mega-gorilla.agentj.slotagents";
const INFO: ActionUuid = "io.github.mega-gorilla.agentj.info";
const PREV: ActionUuid = "io.github.mega-gorilla.agentj.prev";
const NEXT: ActionUuid = "io.github.mega-gorilla.agentj.next";
const PAGE_PREV: ActionUuid = "io.github.mega-gorilla.agentj.deskpageprev";
const PAGE_NEXT: ActionUuid = "io.github.mega-gorilla.agentj.deskpagenext";

pub async fn register() {
	register_action(SlotAction).await;
	register_action(AgentsAction).await;
	register_action(InfoAction).await;
	register_action(StepAction::<false>).await;
	register_action(StepAction::<true>).await;
	register_action(PageAction::<false>).await;
	register_action(PageAction::<true>).await;
}

/// The page of desktops each device shows. Behind a plain mutex: never held
/// across an `.await`.
#[derive(Default)]
struct Paging {
	/// Pages turned by hand, by device. A device not here shows the page of
	/// the current desktop.
	turned: HashMap<String, usize>,
	/// The current desktop (index and GUID) when the pages were last drawn.
	followed: Option<(usize, Option<String>)>,
}

impl Paging {
	/// Windows went to another desktop: every device turns to its page. By
	/// GUID as well as index: closing a desktop before the current one moves
	/// the next desktop to the same index.
	fn follow(&mut self, snap: &Snapshot) {
		let now = (snap.current, snap.ids.get(snap.current).cloned());
		if self.followed.as_ref() != Some(&now) {
			self.turned.clear();
			self.followed = Some(now);
		}
	}
}

static PAGING: LazyLock<Mutex<Paging>> = LazyLock::new(Default::default);

fn paging() -> std::sync::MutexGuard<'static, Paging> {
	PAGING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Every device's Desktop keys and Desktop Agents keys, in reading order,
/// and whether it has a key that turns their page.
#[derive(Default)]
struct DeviceKeys {
	slots: Vec<Arc<Instance>>,
	agents: Vec<Arc<Instance>>,
	paged: bool,
}

impl DeviceKeys {
	/// Desktops on a page: one per Desktop key, or failing those, per Desktop
	/// Agents key.
	fn page_size(&self) -> usize {
		if self.slots.is_empty() { self.agents.len() } else { self.slots.len() }
	}

	/// Keys for a list of sessions: the Desktop keys, then the Desktop Agents
	/// keys.
	fn list_keys(&self) -> impl Iterator<Item = &Arc<Instance>> {
		self.slots.iter().chain(&self.agents)
	}
}

/// How many keys each device has for a list of sessions (`DeviceKeys::list_keys`).
pub async fn list_sizes() -> HashMap<String, usize> {
	device_keys().await.into_iter().map(|(id, keys)| (id, keys.slots.len() + keys.agents.len())).collect()
}

/// The position of `instance` among its device's keys for a list.
async fn list_place(instance: &Instance) -> Option<usize> {
	let devices = device_keys().await;
	devices.get(&instance.device_id)?.list_keys().position(|s| s.instance_id == instance.instance_id)
}

async fn device_keys() -> HashMap<String, DeviceKeys> {
	let mut devices: HashMap<String, DeviceKeys> = HashMap::new();
	for slot in ordered(SLOT).await {
		devices.entry(slot.device_id.clone()).or_default().slots.push(slot);
	}
	for key in ordered(AGENTS).await {
		devices.entry(key.device_id.clone()).or_default().agents.push(key);
	}
	for uuid in [PAGE_PREV, PAGE_NEXT] {
		for key in visible_instances(uuid).await {
			devices.entry(key.device_id.clone()).or_default().paged = true;
		}
	}
	devices
}

/// The page `device` shows (`Page::shown`).
fn page_on(device: &str, keys: &DeviceKeys, snap: &Snapshot) -> Page {
	let turned = paging().turned.get(device).copied();
	Page::shown(keys.page_size(), snap.count(), snap.current, turned, keys.paged)
}

/// The page shown on `instance`'s device, and the position of `instance`
/// among that device's keys of action `uuid`.
async fn place(instance: &Instance, uuid: ActionUuid, snap: &Snapshot) -> (Page, Option<usize>) {
	let devices = device_keys().await;
	let Some(keys) = devices.get(&instance.device_id) else { return (Page::new(0, snap.count(), 0), None) };
	let own = if uuid == SLOT { &keys.slots } else { &keys.agents };
	let k = own.iter().position(|s| s.instance_id == instance.instance_id);
	(page_on(&instance.device_id, keys, snap), k)
}

fn neighbour(snap: &Snapshot, next: bool) -> Option<(usize, &str)> {
	let index = if next { snap.current.checked_add(1)? } else { snap.current.checked_sub(1)? };
	snap.names.get(index).map(|n| (index, n.as_str()))
}

/// A desktop key: the desktop at `index`, under the name and in the colour of
/// the agents on it (or its own name when nobody is there), or dark if there
/// is no such desktop.
fn slot_face(snap: &Snapshot, index: usize, occupants: &[Option<Occupants>]) -> String {
	let Some(desktop_name) = snap.names.get(index) else { return crate::render::empty() };
	// With agents there, their name and colour; without, the desktop's name.
	match occupants.get(index).and_then(Option::as_ref) {
		Some(o) => {
			let names: Vec<(&str, &str)> = o.names.iter().map(|n| (n.text.as_str(), n.colour)).collect();
			render::slot(index, &names, index == snap.current, o.background)
		}
		None => render::slot(index, &[(desktop_name.as_str(), render::DESKTOP_NAME)], index == snap.current, None),
	}
}

/// A Desktop Agents key: the agents on desktop `index`, or dark if there is
/// no such desktop.
fn agents_face(snap: &Snapshot, index: usize, occupants: &[Option<Occupants>]) -> String {
	if index < snap.count() { render::agents(occupants.get(index).and_then(Option::as_ref)) } else { crate::render::empty() }
}

fn page_arrow(next: bool, page: &Page, occupants: &[Option<Occupants>]) -> String {
	let attention: Vec<bool> = occupants.iter().map(|o| o.as_ref().is_some_and(|o| o.attention)).collect();
	let target = if page.size == 0 { None } else { page.step(next).map(|to| (to, page.pages)) };
	crate::render::page_arrow(next, target, page.attention_toward(next, &attention))
}

/// Draw every visible desktop key from `snap` as the keys show it (in demo
/// mode, under made-up names: `deck::redraw`). `occupants` are the agents on
/// each desktop, by index (`agents::keys::occupants`).
pub async fn draw(snap: &Snapshot, occupants: &[Option<Occupants>], lists: &HashMap<String, ListFaces>) {
	paging().follow(snap);
	let devices = device_keys().await;
	let mut pages: HashMap<&str, Page> = HashMap::new();
	for (id, keys) in &devices {
		if let Some(list) = lists.get(id) {
			for (k, key) in keys.list_keys().enumerate() {
				send(key, list.keys.get(k).cloned().unwrap_or_else(crate::render::empty)).await;
			}
			continue;
		}
		let page = page_on(id, keys, snap);
		pages.insert(id, page);
		for (k, slot) in keys.slots.iter().enumerate() {
			send(slot, slot_face(snap, page.desktop(k), occupants)).await;
		}
		for (k, key) in keys.agents.iter().enumerate() {
			send(key, agents_face(snap, page.desktop(k), occupants)).await;
		}
	}

	let current = snap.names.get(snap.current).map(|n| (snap.current, n.as_str()));
	for key in visible_instances(INFO).await {
		let face = lists.get(&key.device_id).map_or_else(|| render::info(current, snap.count()), |l| l.info.clone());
		send(&key, face).await;
	}
	for (uuid, next) in [(PREV, false), (NEXT, true)] {
		for key in visible_instances(uuid).await {
			// nothing to do while a list is open
			let face = if lists.contains_key(&key.device_id) { crate::render::empty() } else { render::arrow(next, neighbour(snap, next)) };
			send(&key, face).await;
		}
	}
	for (uuid, next) in [(PAGE_PREV, false), (PAGE_NEXT, true)] {
		for key in visible_instances(uuid).await {
			if let Some(list) = lists.get(&key.device_id) {
				send(&key, if next { list.next.clone() } else { list.prev.clone() }).await;
				continue;
			}
			// a device with arrows but no Desktop key: nowhere to turn to
			let page = pages.get(key.device_id.as_str()).copied().unwrap_or(Page::new(0, snap.count(), 0));
			send(&key, page_arrow(next, &page, occupants)).await;
		}
	}
}

/// The suggested 3x5 layout (`layout/Default.json`) showing page `page`, for
/// `--selftest`: five Desktop keys, the five Desktop Agents keys under them,
/// then the switch to the AI profile (not ours), info, page ◀, AI Refresh and
/// page ▶, ◀ ▶ where the AI profile has them. AI Refresh is the agent part's
/// key: left empty here for the caller to fill in.
pub fn preview(snap: &Snapshot, occupants: &[Option<Occupants>], page: usize) -> Vec<String> {
	let page = Page::new(5, snap.count(), page);
	let current = snap.names.get(snap.current).map(|n| (snap.current, n.as_str()));
	let mut keys: Vec<String> = (0..5).map(|k| slot_face(snap, page.desktop(k), occupants)).collect();
	keys.extend((0..5).map(|k| agents_face(snap, page.desktop(k), occupants)));
	keys.push(crate::render::empty());
	keys.push(render::info(current, snap.count()));
	keys.push(page_arrow(false, &page, occupants));
	keys.push(crate::render::empty());
	keys.push(page_arrow(true, &page, occupants));
	keys
}

struct SlotAction;
#[async_trait]
impl Action for SlotAction {
	const UUID: ActionUuid = SLOT;
	type Settings = serde_json::Value;

	async fn will_appear(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		log::info!("slot appeared: {}", describe(instance));
		appeared().await;
		Ok(())
	}

	/// No redraw here. On a profile switch the slots go one by one, and
	/// renumbering the rest each time would send every one of them a "1"
	/// just before it goes, to be drawn over the right image on the way
	/// back. A slot really removed is picked up by the periodic redraw.
	async fn will_disappear(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		forget(instance).await;
		// leaving the profile closes the list
		deck::leave_list(&instance.device_id);
		Ok(())
	}

	async fn key_down(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		deck::list_key_down(&instance.device_id, &instance.instance_id, list_place(instance).await);
		Ok(())
	}

	async fn key_up(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		match deck::list_key_up(&instance.device_id, &instance.instance_id) {
			KeyUp::List(session) => return press_list(instance, session).await,
			KeyUp::Nothing => return Ok(()),
			KeyUp::Usual => {}
		}
		let snap = get().snapshot();
		match place(instance, SLOT, &snap).await {
			(page, Some(k)) if page.desktop(k) < snap.count() => get().switch(Target::Index(page.desktop(k))),
			_ => instance.show_alert().await?,
		}
		Ok(())
	}
}

/// A press of `instance`, one of its device's keys for a list, on the list
/// open there, its key showing `session` as it went down (`deck::press_list`).
/// A dark key does nothing.
async fn press_list(instance: &Instance, session: Option<String>) -> OpenActionResult<()> {
	if let Some(session) = session {
		deck::press_list(&instance.device_id, &session);
		redraw_all().await;
	}
	Ok(())
}

/// The sessions on the desktop of the Desktop key above. Like the Desktop
/// keys, not redrawn as they go. Hold it for the list of those sessions.
struct AgentsAction;
#[async_trait]
impl Action for AgentsAction {
	const UUID: ActionUuid = AGENTS;
	type Settings = serde_json::Value;

	async fn will_appear(&self, _: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		appeared().await;
		Ok(())
	}

	async fn will_disappear(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		forget(instance).await;
		deck::leave_list(&instance.device_id);
		Ok(())
	}

	/// Held long enough, the key opens the list of the sessions on the
	/// desktop it showed as it went down (without waiting for the release):
	/// kept by GUID, as the page may turn during the hold. On an open list,
	/// the key is the list's.
	async fn key_down(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		let (device, key) = (instance.device_id.clone(), instance.instance_id.clone());
		if deck::list_key_down(&device, &key, list_place(instance).await) {
			return Ok(());
		}
		let snap = get().snapshot();
		let desktop = match place(instance, AGENTS, &snap).await {
			(page, Some(k)) => snap.ids.get(page.desktop(k)).cloned(),
			_ => None,
		};
		let press = deck::desktop_agents_down(&device, &key);
		tokio::spawn(async move {
			tokio::time::sleep(deck::LONG_PRESS).await;
			match deck::hold_desktop_agents(&device, &key, press, desktop.as_deref()) {
				Hold::Not => return,
				Hold::Opened => {
					redraw_all().await;
					return;
				}
				Hold::Nothing => {}
			}
			log::info!("desktop agents key held: no list (no desktop there any more, or nobody on it)");
			let devices = device_keys().await;
			if let Some(instance) = devices.get(&device).and_then(|keys| keys.agents.iter().find(|a| a.instance_id == key)) {
				let _ = instance.show_alert().await;
			}
		});
		Ok(())
	}

	/// A short press: go to the session that most needs the user. The end of
	/// a hold does nothing; on an open list, the key is the list's.
	async fn key_up(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		let release = deck::desktop_agents_up(&instance.device_id, &instance.instance_id);
		match deck::list_key_up(&instance.device_id, &instance.instance_id) {
			KeyUp::List(session) => return press_list(instance, session).await,
			KeyUp::Nothing => return Ok(()),
			KeyUp::Usual if release != Release::Short => return Ok(()),
			KeyUp::Usual => {}
		}
		let snap = get().snapshot();
		match place(instance, AGENTS, &snap).await {
			(page, Some(k)) if page.desktop(k) < snap.count() => crate::deck::go_to_agents_on(page.desktop(k)),
			_ => instance.show_alert().await?,
		}
		Ok(())
	}
}

struct InfoAction;
key_action!(InfoAction {
	const UUID: ActionUuid = INFO;
	type Settings = serde_json::Value;

	/// With a list open, it shows the listed desktop, and a press keeps the
	/// list open for another while.
	async fn key_down(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		deck::list_key_down(&instance.device_id, &instance.instance_id, None);
		Ok(())
	}

	/// Re-read the desktops, and turn back to the page of the current one.
	async fn key_up(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		if deck::list_key_up(&instance.device_id, &instance.instance_id) != KeyUp::Usual {
			return Ok(());
		}
		get().refresh();
		paging().turned.remove(&instance.device_id);
		redraw_all().await;
		instance.show_ok().await
	}
});

struct StepAction<const NEXT_DIR: bool>;
key_action!([const NEXT_DIR: bool] StepAction<NEXT_DIR> {
	const UUID: ActionUuid = if NEXT_DIR { NEXT } else { PREV };
	type Settings = serde_json::Value;

	/// Dark while a list is open, and does nothing.
	async fn key_down(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		deck::list_key_down(&instance.device_id, &instance.instance_id, None);
		Ok(())
	}

	async fn key_up(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		if deck::list_key_up(&instance.device_id, &instance.instance_id) != KeyUp::Usual {
			return Ok(());
		}
		get().switch(if NEXT_DIR { Target::Next } else { Target::Prev });
		Ok(())
	}
});

/// Previous / next page of desktops. Windows stays on its desktop.
struct PageAction<const NEXT_DIR: bool>;
key_action!([const NEXT_DIR: bool] PageAction<NEXT_DIR> {
	const UUID: ActionUuid = if NEXT_DIR { PAGE_NEXT } else { PAGE_PREV };
	type Settings = serde_json::Value;

	/// With a list open, the list's page.
	async fn key_down(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		deck::list_key_down(&instance.device_id, &instance.instance_id, None);
		Ok(())
	}

	async fn key_up(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		match deck::list_key_up(&instance.device_id, &instance.instance_id) {
			KeyUp::List(_) => {
				deck::turn_list(&instance.device_id, NEXT_DIR);
				redraw_all().await;
				return Ok(());
			}
			KeyUp::Nothing => return Ok(()),
			KeyUp::Usual => {}
		}
		let snap = get().snapshot();
		let devices = device_keys().await;
		let Some(keys) = devices.get(&instance.device_id) else { return Ok(()) };
		let page = page_on(&instance.device_id, keys, &snap);
		if keys.page_size() > 0
			&& let Some(to) = page.step(NEXT_DIR)
		{
			log::info!("desktop page {} / {}", to + 1, page.pages);
			paging().turned.insert(instance.device_id.clone(), to);
			redraw_all().await;
		}
		Ok(())
	}
});

#[cfg(test)]
mod tests {
	use super::*;

	fn snap(ids: &[&str], current: usize) -> Snapshot {
		Snapshot { names: ids.iter().map(|_| String::new()).collect(), ids: ids.iter().map(|i| (*i).to_owned()).collect(), current }
	}

	#[test]
	fn a_page_turned_by_hand_stays_until_windows_goes_to_another_desktop() {
		let mut paging = Paging::default();
		let seven = snap(&["A", "B", "C", "D", "E", "F", "G"], 0);
		paging.follow(&seven);
		paging.turned.insert("deck".to_owned(), 1);
		// redrawn on the same desktop: the page stays
		paging.follow(&seven);
		assert_eq!(paging.turned.get("deck"), Some(&1));
		// the first desktop closed: B is now first and current, at the same
		// index, and the page follows it
		paging.follow(&snap(&["B", "C", "D", "E", "F", "G"], 0));
		assert!(paging.turned.is_empty());
	}
}
