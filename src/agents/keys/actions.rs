//! What the AI keys do when pressed.

use std::time::Instant;

use openaction::*;

use super::list::KeyUp;
use super::screen::{LONG_PRESS, Screen, Showing};
use super::{
	AGENT, AGENT_NEXT, AGENT_PREV, AGENT_REFRESH, AGENTS, Released, SWEPT_SHOWN, TOUR_KEEP, Tour, agent_view, devices, jump_to, keys,
	lane_of,
};
use crate::agents::layout::{page_to_show, tour_session, tour_step, tour_stops};
use crate::agents::prefs;
use crate::deck::{appeared, describe, forget, key_action, redraw, redraw_all};
use crate::desktops;

pub async fn register() {
	register_action(AgentAction).await;
	register_action(AgentsSummaryAction).await;
	register_action(PageAction::<false>).await;
	register_action(PageAction::<true>).await;
	register_action(RefreshAction).await;
}

/// A page or refresh key went up: the screen it is part of, now as when it
/// went down (`Keys::release_other`).
fn release_other(instance: &Instance) -> Option<Showing> {
	keys().release_other(&instance.device_id, &instance.instance_id, Instant::now())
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
		keys().leave_session(&instance.device_id, &instance.instance_id, Instant::now());
		forget(instance).await;
		Ok(())
	}

	/// Held long enough on a session, the key opens its detail screen
	/// (without waiting for the release); on a screen drawn over the sessions,
	/// or an empty slot, holding does nothing more. The press, long or short,
	/// is about what the key shows now: that may change before it is let go.
	async fn key_down(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		let (device, key) = (instance.device_id.clone(), instance.instance_id.clone());
		let Some(press) = keys().press_session(&device, &key, Instant::now()) else { return Ok(()) };
		tokio::spawn(async move {
			tokio::time::sleep(LONG_PRESS).await;
			let sessions = agent_view(&desktops::get().snapshot());
			let held = keys().hold_session(&device, &key, press, &sessions, Instant::now());
			let Some((i, opened)) = held else { return };
			let view = &sessions[i].0;
			if !opened {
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
		let sessions = agent_view(&desktops::get().snapshot());
		let released = keys().release_session(&instance.device_id, &instance.instance_id, &sessions, Instant::now());
		match released {
			Released::Nothing => return Ok(()),
			Released::Screen => {}
			Released::Opened(i) => {
				let view = &sessions[i].0;
				log::info!("{:?} {}: desktop unknown, detail screen", view.tool, view.label);
			}
			Released::Toggle(tool) => {
				let prefs = prefs::toggle_jump(tool);
				log::info!("summary key now goes to: Claude {}, Codex {}", prefs.jump_claude, prefs.jump_codex);
			}
			Released::Jump(i, desktop) => jump_to(&sessions[i].0, desktop),
			Released::Hide(id) => _ = crate::agents::hide(&id),
		}
		redraw_all().await;
		Ok(())
	}
}

/// Previous / next page of AI sessions, for when they do not fit on one.
struct PageAction<const NEXT_DIR: bool>;
key_action!([const NEXT_DIR: bool] PageAction<NEXT_DIR> {
	const UUID: ActionUuid = if NEXT_DIR { AGENT_NEXT } else { AGENT_PREV };
	type Settings = serde_json::Value;

	async fn key_down(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		keys().press_other(&instance.device_id, &instance.instance_id, Instant::now());
		Ok(())
	}

	/// Turn the page; with the detail screen open, the next key closes it and
	/// the previous key is dark.
	async fn key_up(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		match release_other(instance) {
			None => return Ok(()),
			Some(Showing::Detail(_)) => {
				if NEXT_DIR {
					keys().screen = Screen::Keys;
					redraw_all().await;
				}
				return Ok(());
			}
			Some(Showing::Sessions | Showing::Settings) => {}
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
		keys().press_other(&instance.device_id, &instance.instance_id, Instant::now());
		Ok(())
	}

	async fn key_up(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		let showing = release_other(instance);
		match super::list_key_up(&instance.device_id, &instance.instance_id) {
			KeyUp::List(_) => {
				super::close_list(&instance.device_id);
				redraw_all().await;
				return Ok(());
			}
			KeyUp::Nothing => return Ok(()),
			KeyUp::Usual => {}
		}
		if !matches!(showing, Some(Showing::Sessions | Showing::Settings)) {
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
		keys().leave_summary(&instance.device_id, &instance.instance_id);
		forget(instance).await;
		Ok(())
	}

	/// Held long enough, the key opens its settings screen (without waiting
	/// for the release). Not while the detail screen is open: then it is dark.
	async fn key_down(&self, instance: &Instance, _: &Self::Settings) -> OpenActionResult<()> {
		let (device, key) = (instance.device_id.clone(), instance.instance_id.clone());
		let Some(press) = keys().press_summary(&device, &key, Instant::now()) else { return Ok(()) };
		tokio::spawn(async move {
			tokio::time::sleep(LONG_PRESS).await;
			if !keys().hold_summary(&device, &key, press, Instant::now()) {
				return;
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
		let showing = keys().release_summary(&instance.device_id, &instance.instance_id, Instant::now());
		match showing {
			// the end of a long press, or dark: the detail screen is open, or
			// was when it went down
			None | Some(Showing::Detail(_)) => return Ok(()),
			Some(Showing::Settings) => {
				keys().screen = Screen::Keys;
				redraw_all().await;
				return Ok(());
			}
			Some(Showing::Sessions) => {}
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
