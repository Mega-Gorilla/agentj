//! What every key needs, whichever part it belongs to: sending images without
//! repeating them, finding keys in reading order, and redrawing.
//!
//! The two parts draw their own keys (`desktops::keys`, `agents::keys`);
//! this module only calls them, and is the one place that knows both.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use openaction::*;
use tokio::sync::Mutex;

/// Last image sent to each key, so unchanged keys are not redrawn.
static SENT: LazyLock<Mutex<HashMap<InstanceId, String>>> = LazyLock::new(Default::default);
/// One redraw at a time.
static REDRAW: Mutex<()> = Mutex::const_new(());

/// Visible keys of one action in reading order, grouped by device.
pub async fn ordered(action: ActionUuid) -> Vec<Arc<Instance>> {
	let mut keys: Vec<_> = visible_instances(action).await.into_iter().filter(|i| i.coordinates.is_some()).collect();
	keys.sort_by_key(|i| {
		let c = i.coordinates.expect("filtered above");
		(i.device_id.clone(), c.row, c.column)
	});
	keys
}

/// Send `svg` to the key, unless it already shows it.
pub async fn send(instance: &Instance, svg: String) {
	let url = crate::render::data_url(&svg);
	{
		let mut sent = SENT.lock().await;
		if sent.get(&instance.instance_id) == Some(&url) {
			return;
		}
		sent.insert(instance.instance_id.clone(), url.clone());
	}
	if let Err(e) = instance.set_image(Some(url), None).await {
		log::warn!("set_image failed for {}: {e}", instance.instance_id);
	}
}

/// The key went away: whatever it showed is no longer known.
pub async fn forget(instance: &Instance) {
	SENT.lock().await.remove(&instance.instance_id);
}

/// A key and where it is, for the log.
pub fn describe(instance: &Instance) -> String {
	match instance.coordinates {
		Some(c) => format!("{} at row {} col {}", instance.instance_id, c.row, c.column),
		None => format!("{} (no position)", instance.instance_id),
	}
}

/// Counts keys appearing, so that only the last of a burst resends.
static APPEARED: AtomicU64 = AtomicU64::new(0);
/// How long after the last key appeared the images are sent again.
const SETTLE: Duration = Duration::from_millis(700);

/// A key appeared: draw, and once the burst of appearing keys (a profile
/// switch) has settled, send every image once more.
///
/// OpenDeck holds its locks for the whole switch and applies queued images
/// afterwards, drawing each key asynchronously in its window process. Images
/// that reach one key in quick succession (what OpenDeck had stored, then
/// ours) can be drawn in the wrong order, leaving the old one on the device
/// while `SENT` says the new one was sent.
pub async fn appeared() {
	let burst = APPEARED.fetch_add(1, Ordering::Relaxed) + 1;
	tokio::spawn(async move {
		tokio::time::sleep(SETTLE).await;
		if APPEARED.load(Ordering::Relaxed) == burst {
			log::info!("keys appeared: sending all images again");
			redraw(true).await;
		}
	});
	redraw_all().await;
}

/// An action whose keys do nothing special when they come and go: they are
/// drawn when they appear (`appeared`) and forgotten when they go (`forget`).
/// Takes the impl's body; generic parameters, if any, go in brackets first:
///
/// ```ignore
/// key_action!(InfoAction { const UUID: ActionUuid = INFO; ... });
/// key_action!([const NEXT: bool] StepAction<NEXT> { ... });
/// ```
macro_rules! key_action {
	([$($generics:tt)*] $action:ty { $($body:tt)* }) => {
		#[openaction::async_trait]
		impl<$($generics)*> openaction::Action for $action {
			async fn will_appear(&self, _: &openaction::Instance, _: &Self::Settings) -> openaction::OpenActionResult<()> {
				$crate::deck::appeared().await;
				Ok(())
			}

			async fn will_disappear(&self, instance: &openaction::Instance, _: &Self::Settings) -> openaction::OpenActionResult<()> {
				$crate::deck::forget(instance).await;
				Ok(())
			}

			$($body)*
		}
	};
	($action:ty { $($body:tt)* }) => {
		$crate::deck::key_action!([] $action { $($body)* });
	};
}
pub(crate) use key_action;

/// A Desktop Agents key was pressed: go to the session on desktop `desktop`
/// that most needs the user. Here, like the list below, so that the desktop
/// part, which knows nothing of sessions, need not call the agent part.
pub fn go_to_agents_on(desktop: usize) {
	crate::agents::keys::go_to_agents_on(desktop);
}

// The list a held Desktop Agents key opens over a device's Desktops keys
// (`agents::keys::list`). A device's keys for it are its Desktop keys, then
// its Desktop Agents keys; `position` counts in that order.
pub use crate::agents::keys::{Hold, KeyUp, LONG_PRESS, Release};

pub fn desktop_agents_down(device: &str, key: &str) -> u64 {
	crate::agents::keys::desktop_agents_down(device, key)
}

/// `LONG_PRESS` after a Desktop Agents key went down over the desktop with
/// GUID `desktop`: if still that press, open the list of that desktop.
pub fn hold_desktop_agents(device: &str, key: &str, press: u64, desktop: Option<&str>) -> Hold {
	let hold = crate::agents::keys::hold_desktop_agents(device, key, press, desktop);
	if hold == Hold::Opened {
		redraw_when_list_idle();
	}
	hold
}

pub fn desktop_agents_up(device: &str, key: &str) -> Release {
	crate::agents::keys::desktop_agents_up(device, key)
}

/// The Desktops profile left `device`: its list closes.
pub fn leave_list(device: &str) {
	crate::agents::keys::leave_list(device);
}

/// Key `key` of `device` went down (at `position` among its keys for a list,
/// if one of those): whether on an open list, and so the list's press. That
/// keeps the list open for another `IDLE`.
pub fn list_key_down(device: &str, key: &str, position: Option<usize>) -> bool {
	let on_list = crate::agents::keys::list_key_down(device, key, position);
	if on_list {
		redraw_when_list_idle();
	}
	on_list
}

pub fn list_key_up(device: &str, key: &str) -> KeyUp {
	crate::agents::keys::list_key_up(device, key)
}

/// A key of the list on `device` showing `session` was pressed.
pub fn press_list(device: &str, session: &str) {
	crate::agents::keys::press_list(device, session);
}

pub fn turn_list(device: &str, next: bool) {
	crate::agents::keys::turn_list(device, next);
}

/// A list closes on a redraw `IDLE` after its last press: have one then, so
/// that it leaves the keys as it closes, not up to a periodic redraw later.
fn redraw_when_list_idle() {
	tokio::spawn(async {
		tokio::time::sleep(crate::agents::keys::IDLE + std::time::Duration::from_millis(100)).await;
		redraw_all().await;
	});
}

pub async fn redraw_all() {
	redraw(false).await;
}

/// Draw every visible key. `resend` sends images even where nothing changed.
pub async fn redraw(resend: bool) {
	let _guard = REDRAW.lock().await;
	if resend {
		SENT.lock().await.clear();
	}
	// Demo mode is read once: every key of this redraw goes by the same
	// answer, and in demo mode nothing is drawn from real names.
	let demo = crate::demo::on();
	let real = crate::desktops::get().snapshot();
	let snap = if demo { crate::demo::snapshot(&real) } else { real };
	let shown = crate::agents::keys::shown(&snap, demo);
	let occupants = crate::agents::keys::occupants(&shown, snap.count());
	let (lists, settling) = crate::agents::keys::lists(&snap, &shown, &crate::desktops::keys::list_sizes().await);
	crate::desktops::keys::draw(&snap, &occupants, &lists).await;
	crate::agents::keys::draw(&snap, &shown).await;
	// every key drawn: a list's keys mean what this redraw drew on them
	crate::agents::keys::lists_drawn(&settling);
}
