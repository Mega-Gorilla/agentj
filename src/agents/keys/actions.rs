//! What the AI keys do when pressed.

use std::time::Instant;

use openaction::*;

use super::detail::{DetailKey, detail_key};
use super::list::KeyUp;
use super::screen::{Face, LONG_PRESS, Release, Screen};
use super::{
	AGENT, AGENT_NEXT, AGENT_PREV, AGENT_REFRESH, AGENTS, SWEPT_SHOWN, TOUR_KEEP, Tour, agent_view, devices, jump_to, keys, lane_of,
};
use crate::agents::layout::{option_keys, page_to_show, tour_session, tour_step, tour_stops};
use crate::agents::{Placed, Tool, prefs};
use crate::deck::{appeared, describe, forget, key_action, redraw, redraw_all};
use crate::desktops;

pub async fn register() {
	register_action(AgentAction).await;
	register_action(AgentsSummaryAction).await;
	register_action(PageAction::<false>).await;
	register_action(PageAction::<true>).await;
	register_action(RefreshAction).await;
}

/// Whether the detail screen is open on `instance`'s device.
fn in_detail_screen(instance: &Instance) -> bool {
	keys().screen.detail_on(&instance.device_id, Instant::now())
}

fn settings_open() -> bool {
	keys().screen.settings_open(Instant::now())
}

/// The session `id` (`View::id`), unless it has gone.
fn session<'a>(sessions: &'a [Placed], id: &str) -> Option<&'a Placed> {
	sessions.iter().find(|(s, _)| s.id == id)
}

/// The tool whose checkbox AI Session key `instance` holds on the settings
/// screen, if any.
async fn option_on(instance: &Instance) -> Option<Tool> {
	let devices = devices(&[]).await;
	let device = devices.get(&instance.device_id)?;
	let k = device.key_index(&instance.instance_id)?;
	option_keys(&device.lanes).into_iter().find(|(_, key)| *key == Some(k)).map(|(tool, _)| tool)
}

/// A press on the detail screen's key `instance`, about session `id`.
async fn press_detail(instance: &Instance, id: &str) {
	let snap = desktops::get().snapshot();
	let sessions = agent_view(&snap);
	let k = devices(&sessions).await.get(&instance.device_id).and_then(|d| d.key_index(&instance.instance_id));
	let close = match k.and_then(detail_key) {
		Some(DetailKey::Jump) => {
			match session(&sessions, id) {
				Some((view, Some(desktop))) => {
					jump_to(view, *desktop);
					true
				}
				Some((_, None)) => false, // dark: nowhere to go
				None => true,
			}
		}
		Some(DetailKey::Hide) => {
			crate::agents::hide(id);
			true
		}
		_ => false,
	};
	{
		let mut keys = keys();
		if close {
			keys.screen = Screen::Keys;
		} else {
			keys.screen.touch(Instant::now());
		}
	}
	redraw_all().await;
}

/// Open the detail screen about session `id` on `device`, closing a list open
/// there: one screen at a time on a device. Returns whether it opened: not
/// over the settings screen. Under one lock, as the summary key, held
/// meanwhile, may have opened that.
fn open_detail(device: &str, id: &str) -> bool {
	let mut keys = keys();
	let opened = keys.screen.open_detail(device, id, Instant::now());
	if opened {
		keys.lists.close(device);
	}
	opened
}

struct AgentAction;
#[async_trait]
impl Action for AgentAction {
	const UUID: ActionUuid = AGENT;
	type Settings = serde_json::Value;

	async fn will_appear(&self, instance: &Instance, settings: &Self::Settings) -> OpenActionResult<()> {
		let lane = lane_of(settings);
		log::info!("agent slot appeared: {} for {lane:?}", describe(instance));
		keys().lanes.insert(instance.instance_id.clone(), lane);
		appeared().await;
		Ok(())
	}

	async fn did_receive_settings(&self, instance: &Instance, settings: &Self::Settings) -> OpenActionResult<()> {
		let lane = lane_of(settings);
		log::info!("agent slot settings changed: {} now for {lane:?}", describe(instance));
		keys().lanes.insert(instance.instance_id.clone(), lane);
		redraw_all().await;
		Ok(())
	}

	async fn will_disappear(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		{
			let mut keys = keys();
			keys.lanes.remove(&instance.instance_id);
			keys.drawn.remove(&instance.instance_id);
			keys.presses.session_cancel(&instance.device_id, &instance.instance_id);
		}
		forget(instance).await;
		Ok(())
	}

	/// Held long enough on a session, the key opens its detail screen
	/// (without waiting for the release); on a screen drawn over the sessions,
	/// or an empty slot, holding does nothing more. The press, long or short,
	/// is about what the key shows now: that may change before it is let go.
	async fn key_down(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		let (device, key) = (instance.device_id.clone(), instance.instance_id.clone());
		let press = {
			let mut keys = keys();
			let face = keys.drawn.get(&key).cloned().unwrap_or(Face::Empty);
			let on_session = matches!(face, Face::Session { .. });
			let press = keys.presses.session_down(&device, &key, face);
			if !on_session {
				return Ok(());
			}
			press
		};
		tokio::spawn(async move {
			tokio::time::sleep(LONG_PRESS).await;
			let Some(Face::Session { id, .. }) = keys().presses.session_held(&device, &key, press) else { return };
			let sessions = agent_view(&desktops::get().snapshot());
			let Some((view, _)) = session(&sessions, &id) else { return };
			if !open_detail(&device, &view.id) {
				log::info!("{:?} {}: key held, but the settings screen is open", view.tool, view.label);
				return;
			}
			log::info!("{:?} {}: key held, detail screen", view.tool, view.label);
			redraw_all().await;
		});
		Ok(())
	}

	/// A short press: go to the desktop the session is on, or if the key said
	/// that it is not known, open its detail screen, which says which session
	/// it is; an empty slot does nothing. In the settings screen, tick or clear
	/// the key's checkbox; in the detail screen, do what the key there says.
	async fn key_up(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		let face = {
			let mut keys = keys();
			let Some(face) = keys.presses.session_up(&instance.device_id, &instance.instance_id) else { return Ok(()) };
			if !keys.screen.still_shows(&instance.device_id, &face, Instant::now()) {
				return Ok(()); // a screen has opened or closed since it went down
			}
			face
		};
		match face {
			Face::Empty => {}
			Face::Settings => {
				if let Some(tool) = option_on(instance).await {
					let prefs = prefs::toggle_jump(tool);
					log::info!("summary key now goes to: Claude {}, Codex {}", prefs.jump_claude, prefs.jump_codex);
					keys().screen.touch(Instant::now());
					redraw_all().await;
				}
			}
			Face::Detail(id) => press_detail(instance, &id).await,
			Face::Session { id, placed } => {
				let sessions = agent_view(&desktops::get().snapshot());
				match session(&sessions, &id) {
					Some((view, Some(desktop))) if placed => jump_to(view, *desktop),
					// "?" when pressed (also if its place is known by now: Jump
					// is on the detail screen), or its desktop has gone since
					Some((view, _)) if open_detail(&instance.device_id, &id) => {
						log::info!("{:?} {}: desktop unknown, detail screen", view.tool, view.label);
						redraw_all().await;
					}
					_ => {}
				}
			}
		}
		Ok(())
	}
}

/// Previous / next page of AI sessions, for when they do not fit on one.
struct PageAction<const NEXT_DIR: bool>;
key_action!([const NEXT_DIR: bool] PageAction<NEXT_DIR> {
	const UUID: ActionUuid = if NEXT_DIR { AGENT_NEXT } else { AGENT_PREV };
	type Settings = serde_json::Value;

	/// Turn the page; with the detail screen open, the next key closes it and
	/// the previous key is dark.
	async fn key_up(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		if in_detail_screen(instance) {
			if NEXT_DIR {
				keys().screen = Screen::Keys;
				redraw_all().await;
			}
			return Ok(());
		}
		let sessions = agent_view(&desktops::get().snapshot());
		let devices = devices(&sessions).await;
		let Some(page) = devices.get(&instance.device_id).map(|d| &d.page) else { return Ok(()) };
		if let Some(to) = page.step(NEXT_DIR) {
			log::info!("AI page {} / {}", to + 1, page.pages);
			keys().pages.insert(instance.device_id.clone(), to);
			redraw_all().await;
		}
		Ok(())
	}
});

/// Re-read everything now and clear away sessions that look closed.
struct RefreshAction;
key_action!(RefreshAction {
	const UUID: ActionUuid = AGENT_REFRESH;
	type Settings = serde_json::Value;

	/// On a device showing a held Desktop Agents key's list, it is Close.
	async fn key_down(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		crate::deck::list_key_down(&instance.device_id, &instance.instance_id, None);
		Ok(())
	}

	async fn key_up(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		match super::list_key_up(&instance.device_id, &instance.instance_id) {
			KeyUp::List(_) => {
				super::close_list(&instance.device_id);
				redraw_all().await;
				return Ok(());
			}
			KeyUp::Nothing => return Ok(()),
			KeyUp::Usual => {}
		}
		if in_detail_screen(instance) {
			return Ok(()); // dark while the detail screen is open
		}
		desktops::get().refresh();
		let removed = crate::agents::sweep().await;
		log::info!("refresh: {removed} closed session(s) removed");
		keys().swept = Some((Instant::now(), removed));
		redraw(true).await;
		// Put the key's own face back once the result has been shown.
		tokio::spawn(async {
			tokio::time::sleep(SWEPT_SHOWN).await;
			redraw_all().await;
		});
		Ok(())
	}
});

struct AgentsSummaryAction;
#[async_trait]
impl Action for AgentsSummaryAction {
	const UUID: ActionUuid = AGENTS;
	type Settings = serde_json::Value;

	async fn will_appear(&self, _: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		appeared().await;
		Ok(())
	}

	async fn will_disappear(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		forget(instance).await;
		// leaving the profile closes the settings and detail screens
		keys().screen = Screen::Keys;
		Ok(())
	}

	/// Held long enough, the key opens its settings screen (without waiting
	/// for the release). Not while the detail screen is open: then it is dark.
	async fn key_down(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		let press = keys().presses.summary_down();
		if in_detail_screen(instance) {
			return Ok(());
		}
		tokio::spawn(async move {
			tokio::time::sleep(LONG_PRESS).await;
			{
				let mut keys = keys();
				if !keys.presses.summary_held(press) {
					return;
				}
				keys.screen.open_settings(Instant::now());
			}
			log::info!("summary key held: settings screen");
			redraw_all().await;
		});
		Ok(())
	}

	/// A short press. Go to the session that most needs the user; pressed
	/// again soon after, to the next one, and round again after the last. At
	/// those whose desktop is not known, only the page of keys turns to them.
	/// With the settings screen open, close it.
	async fn key_up(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		if keys().presses.summary_up() != Release::Short {
			return Ok(()); // the end of a long press
		}
		if settings_open() {
			keys().screen = Screen::Keys;
			redraw_all().await;
			return Ok(());
		}
		if in_detail_screen(instance) {
			return Ok(()); // dark while the detail screen is open
		}
		let sessions = agent_view(&desktops::get().snapshot());
		let prefs = prefs::get();
		let stops = tour_stops(&sessions, prefs);
		let step = {
			let mut keys = keys();
			if stops.is_empty() {
				keys.tour = None;
				None
			} else {
				let last = keys.tour.as_ref().filter(|t| t.pressed.elapsed() < TOUR_KEEP).map(|t| (t.stops.as_slice(), t.at));
				let at = tour_step(last, &stops);
				keys.tour = Some(Tour { stops: stops.clone(), at, pressed: Instant::now() });
				Some((at, stops[at]))
			}
		};
		let Some((at, desktop)) = step else {
			// nothing is waiting for the user: say so instead of an error mark
			return instance.show_ok().await;
		};
		// the session that made it a stop: its window, and its key's page
		let Some(target) = tour_session(&sessions, prefs, desktop) else { return Ok(()) };
		match desktop {
			Some(desktop) => {
				log::info!("summary key: stop {} of {}, desktop {}", at + 1, stops.len(), desktop + 1);
				jump_to(&sessions[target].0, desktop);
			}
			None => log::info!("summary key: stop {} of {}, desktop unknown", at + 1, stops.len()),
		}

		// Turn the deck to the page that shows that session, or its desktop.
		let devices = devices(&sessions).await;
		if let Some(page) = devices.get(&instance.device_id).map(|d| &d.page)
			&& let Some(to) = page_to_show(target, &sessions, &page.page_of)
			&& to != page.page
		{
			log::info!("AI page {} / {} (following the summary key)", to + 1, page.pages);
			keys().pages.insert(instance.device_id.clone(), to);
			redraw_all().await;
		}
		Ok(())
	}
}
