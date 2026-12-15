//! The agent part: AI agent sessions (Claude Code, Codex), as reported by
//! their hooks, and the keys that show them and jump to them (`keys`). It
//! uses the desktop part only through `desktops::get()`.
//!
//! Hooks run `agentj-hook.exe`, which posts a trimmed event to a small HTTP
//! listener on 127.0.0.1 (`listener`, `agentj::protocol`). The [`Tracker`]
//! turns the events into session states; it does no I/O, so its rules are
//! unit tested. Hooks run in the background and are not delivered in order,
//! so every rule goes by the time taken in the hook (`ts`), not by arrival.
//!
//! Approval requests are tracked per tool call (`session`): a request stays
//! open until that call finishes or the turn ends, whatever other calls do
//! meanwhile. Neither agent reports "approved". With Codex automatic review
//! the request goes to a reviewer, not the user, and nothing in the hook says
//! which, so the config file decides how it is shown (see
//! [`State::Reviewing`]).
//!
//! Names come from the agents' own files (`names`), and the virtual desktop
//! from either the Claude window whose title is the session name, or the
//! window that was in front when the user sent a prompt (`front`). A Codex
//! thread with neither borrows the desktop of the Claude session with the
//! same name. An ended session is kept for a while, unseen, so that a resumed
//! one still has its name and desktop.
//!
//! This file holds the shared state and what the rest of the plugin calls.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use tokio::sync::watch;

mod event;
pub mod front;
pub mod hooks;
pub mod keys;
mod layout;
mod listener;
mod model;
mod names;
mod prefs;
mod render;
mod session;
mod store;
mod tracker;
pub mod windows;

use self::event::{Event, Hook};
pub use self::listener::serve;
pub use self::model::{Detail, State, Tool, View};
use self::tracker::{Pending, Tracker};
use crate::clock::now_ms;

/// Per tool: how long before its hook a prompt was sent, roughly, and how far
/// back from the hook to look at all for the window it was typed into. Codex
/// runs the hook 1.5 to 2 s after the prompt is sent.
fn prompt_timing_ms(tool: Tool) -> (u64, u64) {
	match tool {
		Tool::Claude => (0, 1_500),
		Tool::Codex => (1_800, 5_000),
	}
}

static TRACKER: LazyLock<Mutex<Tracker>> = LazyLock::new(|| Mutex::new(Tracker { sessions: store::load(now_ms()) }));
static CHANGED: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::channel(0).0);
/// Whether Codex sends approval requests to its automatic reviewer.
static CODEX_AUTO_REVIEW: LazyLock<AtomicBool> = LazyLock::new(|| AtomicBool::new(names::codex_auto_review()));

fn tracker() -> std::sync::MutexGuard<'static, Tracker> {
	TRACKER.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn auto_review() -> bool {
	CODEX_AUTO_REVIEW.load(Ordering::Relaxed)
}

/// Told whenever the sessions may have changed.
pub fn subscribe() -> watch::Receiver<u64> {
	CHANGED.subscribe()
}

/// What changed the sessions while the saved ones could not be read.
static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());

fn pending() -> std::sync::MutexGuard<'static, Vec<Pending>> {
	PENDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Keep `change`, made under the tracker's lock, if the saved sessions could
/// not be read so far.
fn keep_if_unread(change: impl FnOnce() -> Pending) {
	if store::unread() {
		pending().push(change());
	}
}

/// If the sessions saved earlier can be read at last, start again from them
/// and do again what happened meanwhile. Returns whether they were read.
fn recover(tracker: &mut Tracker) -> bool {
	let Some(saved) = store::recover(now_ms()) else { return false };
	let pending = std::mem::take(&mut *pending());
	log::info!("the saved sessions could be read at last: {} of them, and {} changes since", saved.len(), pending.len());
	tracker.replay(saved, pending, auto_review());
	true
}

fn changed() {
	{
		let mut tracker = tracker();
		recover(&mut tracker);
		store::save(&tracker.sessions);
	}
	CHANGED.send_modify(|v| *v = v.wrapping_add(1));
}

/// Sessions to show on the deck.
pub fn visible() -> Vec<View> {
	tracker().views(now_ms(), auto_review())
}

/// Take the session `id` (`View::id`) off the deck until its next event.
/// Returns whether there was such a session.
pub fn hide(id: &str) -> bool {
	let hidden = {
		let mut tracker = tracker();
		let at = now_ms();
		keep_if_unread(|| Pending::Hide { id: id.to_owned(), at });
		tracker.hide(id, at)
	};
	match &hidden {
		Some(label) => {
			log::info!("{label}: hidden by hand, back with its next event");
			changed();
		}
		None => log::info!("hide: no live session {id:?}"),
	}
	hidden.is_some()
}

/// A hook event has come in (`listener`).
fn on_event(tool: Tool, mut event: Event) {
	if event.ts == 0 {
		event.ts = now_ms();
	}
	// For a prompt: the windows it may have been typed into, likeliest first.
	let recent = if event.hook == Hook::UserPromptSubmit {
		let (delay, within) = prompt_timing_ms(tool);
		let recent = front::around(event.ts.saturating_sub(delay), event.ts.saturating_sub(within));
		let seen: Vec<_> = recent.iter().map(|w| (w.process.as_str(), w.title.as_str())).collect();
		log::info!("{tool:?} prompt, in front around then (likeliest first): {seen:?}");
		recent
	} else {
		Vec::new()
	};
	let any = {
		let mut tracker = tracker();
		keep_if_unread(|| Pending::Event { tool, event: Box::new(event.clone()), recent: recent.clone() });
		tracker.apply(tool, event, &recent, auto_review())
	};
	if any {
		changed();
	}
}

/// The refresh key: re-read names and windows now, put Codex sessions on the
/// desktop of the ChatGPT window showing them, then remove the sessions that
/// look closed (see `Tracker::sweep`). Returns how many went.
pub async fn sweep() -> usize {
	tracker().names_due_now();
	maintain().await;
	let windows =
		tokio::task::spawn_blocking(|| (windows::app_windows(Tool::Claude), windows::app_windows(Tool::Codex), windows::chatgpt_threads()))
			.await;
	let Ok((claude, codex, threads)) = windows else { return 0 };
	let shown: Vec<_> = threads.iter().map(|w| w.title.as_str()).collect();
	log::info!("refresh: ChatGPT windows show {shown:?}");
	// No thread read from windows that are there: reading failed, so what
	// the windows show is not known.
	let threads_known = codex.is_empty() || !threads.is_empty();
	let (placed, gone) = {
		let mut tracker = tracker();
		let placed = tracker.place_by_names(Tool::Codex, &threads);
		(placed, tracker.sweep(now_ms(), auto_review(), &claude, &codex, threads_known.then_some(threads.as_slice())))
	};
	for label in &gone {
		log::info!("{label}: looks closed, removed");
	}
	if placed || !gone.is_empty() {
		changed();
	}
	gone.len()
}

/// Periodic work: refresh names, place Claude sessions by their window, drop
/// old sessions. Blocking file and window calls run off the async threads.
pub async fn maintain() {
	let now = now_ms();
	let (removed, (claude_due, codex_due)) = {
		let mut tracker = tracker();
		(tracker.prune(now), tracker.names_due(now))
	};

	let found = tokio::task::spawn_blocking(move || {
		let titles: Vec<_> =
			claude_due.into_iter().map(|(key, path, offset)| (key, names::claude_title(std::path::Path::new(&path), offset))).collect();
		let codex = codex_due.then(|| (names::codex_names(), names::codex_auto_review()));
		(titles, codex, windows::app_windows(Tool::Claude))
	})
	.await;
	let Ok((titles, codex, windows)) = found else { return };

	let mut any = removed;
	{
		let mut tracker = tracker();
		for (key, (title, offset)) in titles {
			any |= tracker.claude_title_read(&key, title, offset, now);
		}
		if let Some((names, auto_review)) = codex {
			if CODEX_AUTO_REVIEW.swap(auto_review, Ordering::Relaxed) != auto_review {
				log::info!("Codex automatic review: {auto_review}");
				any = true;
			}
			any |= tracker.codex_names_read(&names, now);
		}
		any |= tracker.place_by_windows(&windows);
	}
	// sessions saved earlier, which could not be read so far, may be read now
	if recover(&mut tracker()) || any {
		changed();
	}
}
