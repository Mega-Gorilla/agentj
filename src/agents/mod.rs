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
//! which: the thread's transcript does, and failing that the config file (see
//! `Session::ask_state`).
//!
//! Names come from the agents' own files (`names`), and the virtual desktop
//! from either the Claude window whose title is the session name, or the
//! window that was in front when the user sent a prompt (`front`). A Codex
//! thread with neither borrows the desktop of the Claude session with the
//! same name, and a Claude session that another one started, that of the one
//! that did, shown as a guess. An ended session is kept for a while, unseen,
//! so that a resumed one still has its name and desktop.
//!
//! This file holds the shared state and what the rest of the plugin calls.

use std::collections::HashMap;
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
pub use self::model::{Detail, Placed, State, Tool, View};
use self::session::Session;
use self::tracker::{PromptDue, Tracker, TurnDue};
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
/// Whether Codex's config file sends approval requests to its automatic
/// reviewer (a turn can differ: `Ask::reviewer`).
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

/// Before the first session comes, the sessions saved last time, if they
/// could not be read at the start and can be now. Returns whether they were.
fn read_late(tracker: &mut Tracker) -> bool {
	read_late_from(tracker, saved_now)
}

/// The sessions saved last time, if they can be read now (`store::read_late`).
fn saved_now(has_sessions: bool) -> Option<HashMap<String, Session>> {
	store::read_late(now_ms(), has_sessions)
}

/// `read_late`, with the sessions saved last time from `read` (given whether
/// the tracker has sessions).
fn read_late_from(tracker: &mut Tracker, read: impl FnOnce(bool) -> Option<HashMap<String, Session>>) -> bool {
	let Some(saved) = read(!tracker.sessions.is_empty()) else { return false };
	tracker.sessions = saved;
	true
}

/// The start of the refresh key, under the tracker's lock: the sessions saved
/// last time are read if they can be (`read_late_from`), and then whether the
/// key judges which sessions look closed this time. It does not when there is
/// no session: then the saved ones may still be read while it waits for
/// windows, and would be judged with names and places not read yet. When
/// there is one, they never are (see `store::read_late`).
fn refresh_starts(tracker: &mut Tracker, read: impl FnOnce(bool) -> Option<HashMap<String, Session>>) -> RefreshStart {
	let read = read_late_from(tracker, read);
	RefreshStart { read, judges: !tracker.sessions.is_empty() }
}

#[derive(Debug, PartialEq)]
struct RefreshStart {
	/// The sessions saved last time were read.
	read: bool,
	/// The sessions that look closed are judged this time.
	judges: bool,
}

fn changed() {
	store::save(&tracker().sessions);
	CHANGED.send_modify(|v| *v = v.wrapping_add(1));
}

/// Sessions to show on the deck. `desktops` are the GUIDs of the desktops
/// there are now.
pub fn visible(desktops: &[String]) -> Vec<View> {
	tracker().views(now_ms(), auto_review(), desktops)
}

/// Take the session `id` (`View::id`) off the deck until its next event.
/// Returns whether there was such a session.
pub fn hide(id: &str) -> bool {
	let hidden = tracker().hide(id, now_ms());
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
	let asks = tool == Tool::Codex && event.hook == Hook::PermissionRequest;
	let desktops = crate::desktops::get().snapshot().ids;
	let prompted = (event.hook == Hook::UserPromptSubmit).then(|| event.session_id.clone());
	let (any, prompt) = {
		let mut tracker = tracker();
		let read = read_late(&mut tracker);
		let any = tracker.apply(tool, event, &recent, &desktops, auto_review()) || read;
		(any, prompted.and_then(|id| tracker.prompt_due(tool, &id)))
	};
	if any {
		changed();
	}
	if let Some(prompt) = prompt {
		tokio::spawn(read_prompt(prompt));
	}
	if asks {
		tokio::spawn(read_reviewers());
	}
}

/// How long to wait before each look at the transcript for who sent a prompt:
/// its line is there about 0.1 s after the hook ran.
const PROMPT_READS_MS: [u64; 4] = [200, 800, 2_000, 5_000];

/// Read who sent a prompt of a Claude session, which goes by it if the user did
/// (`Tracker::prompt_read`).
async fn read_prompt(due: PromptDue) {
	let mut by_user = None;
	for wait in PROMPT_READS_MS {
		tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
		let (path, prompt) = (due.path.clone(), due.prompt.clone());
		let read = tokio::task::spawn_blocking(move || names::claude_prompt(std::path::Path::new(&path), &prompt)).await;
		by_user = read.ok().flatten();
		if by_user.is_some() {
			break;
		}
	}
	let desktops = crate::desktops::get().snapshot().ids;
	if tracker().prompt_read(&due, by_user, &desktops) {
		changed();
	}
}

/// Read who reviews the open Codex approval requests of which that is not
/// known (`Tracker::reviewers_due`).
async fn read_reviewers() {
	let due = tracker().reviewers_due(now_ms());
	if due.is_empty() {
		return;
	}
	let read = tokio::task::spawn_blocking(move || {
		let read = |turn: &TurnDue| names::codex_reviewer(std::path::Path::new(&turn.path), &turn.turn);
		due.into_iter().map(|turn| (read(&turn), turn)).collect::<Vec<_>>()
	});
	let Ok(read) = read.await else { return };
	let any = {
		let mut tracker = tracker();
		read.into_iter().fold(false, |any, (reviewer, turn)| tracker.codex_reviewer_read(&turn, reviewer, now_ms()) || any)
	};
	if any {
		changed();
	}
}

/// The refresh key: re-read names and windows now, put Codex sessions on the
/// desktop of the ChatGPT window showing them, then remove the sessions that
/// look closed (see `Tracker::sweep`). Returns how many went.
pub async fn sweep() -> usize {
	// sessions read only now get their names and places read first, too
	let start = {
		let mut tracker = tracker();
		let start = refresh_starts(&mut tracker, saved_now);
		tracker.names_due_now();
		start
	};
	maintain().await;
	if !start.judges {
		log::info!("refresh: no session yet, none judged this time");
		if start.read {
			changed();
		}
		return 0;
	}
	let windows =
		tokio::task::spawn_blocking(|| (windows::app_windows(Tool::Claude), windows::app_windows(Tool::Codex), windows::chatgpt_threads()))
			.await;
	let Ok((claude, codex, threads)) = windows else { return 0 };
	let shown: Vec<_> = threads.iter().map(|w| w.title.as_str()).collect();
	log::info!("refresh: ChatGPT windows show {shown:?}");
	// No thread read from windows that are there: reading failed, so what
	// the windows show is not known.
	let threads_known = codex.is_empty() || !threads.is_empty();
	let desktops = crate::desktops::get().snapshot().ids;
	let (placed, gone) = {
		let mut tracker = tracker();
		let placed = tracker.place_by_names(Tool::Codex, &threads, &desktops);
		(placed, tracker.sweep(now_ms(), auto_review(), &desktops, &claude, &codex, threads_known.then_some(threads.as_slice())))
	};
	for label in &gone {
		log::info!("{label}: looks closed, removed");
	}
	if start.read || placed || !gone.is_empty() {
		changed();
	}
	gone.len()
}

/// Periodic work: refresh names, place Claude sessions by their window, drop
/// old sessions. Blocking file and window calls run off the async threads.
pub async fn maintain() {
	let now = now_ms();
	// a file that could not be read at the start may be read now, before
	// anything else, so that its sessions get their names and places read
	let (read, removed, due) = {
		let mut tracker = tracker();
		let read = read_late(&mut tracker);
		(read, tracker.prune(now), tracker.names_due(now))
	};

	read_reviewers().await;

	let found = tokio::task::spawn_blocking(move || {
		let transcripts: Vec<_> = due
			.claude
			.into_iter()
			.map(|d| {
				let read = names::claude_transcript(std::path::Path::new(&d.path), &d.id, d.offset);
				(d.key, d.path, read)
			})
			.collect();
		let codex = due.codex.then(|| (names::codex_names(), names::codex_auto_review()));
		(transcripts, codex, windows::app_windows(Tool::Claude))
	})
	.await;
	let Ok((transcripts, codex, windows)) = found else { return };

	let desktops = crate::desktops::get().snapshot().ids;
	let mut any = read || removed;
	{
		let mut tracker = tracker();
		for (key, path, read) in transcripts {
			any |= tracker.claude_read(&key, &path, read, now);
		}
		if let Some((names, auto_review)) = codex {
			if CODEX_AUTO_REVIEW.swap(auto_review, Ordering::Relaxed) != auto_review {
				log::info!("Codex automatic review: {auto_review}");
				any = true;
			}
			any |= tracker.codex_names_read(&names, now);
		}
		any |= tracker.place_by_names(Tool::Claude, &windows, &desktops);
	}
	if any {
		changed();
	} else {
		// a save that did not happen (the file held, say) is done again
		store::save_if_due(&tracker().sessions);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn saved() -> HashMap<String, Session> {
		let s = Session::new(Tool::Codex, "saved", 1);
		HashMap::from([(tracker::key(Tool::Codex, "saved"), s)])
	}

	#[test]
	fn the_refresh_key_does_not_judge_sessions_read_while_it_waits() {
		// nothing read at the start, and no session: not judged this time
		let mut t = Tracker::default();
		let start = refresh_starts(&mut t, |has_sessions| {
			assert!(!has_sessions);
			None
		});
		assert_eq!(start, RefreshStart { read: false, judges: false });
		// read by an event while the key waits for windows: still not judged
		assert!(read_late_from(&mut t, |_| Some(saved())));
		assert!(!start.judges);
	}

	#[test]
	fn the_refresh_key_judges_sessions_read_at_its_start() {
		let mut t = Tracker::default();
		let start = refresh_starts(&mut t, |_| Some(saved()));
		assert_eq!(start, RefreshStart { read: true, judges: true });
		assert_eq!(t.sessions.len(), 1);
	}

	#[test]
	fn the_refresh_key_does_not_judge_when_what_is_read_at_its_start_has_no_session() {
		// read, with no session in it (none saved, or all forgotten)
		let mut t = Tracker::default();
		let start = refresh_starts(&mut t, |_| Some(HashMap::new()));
		assert_eq!(start, RefreshStart { read: true, judges: false });
	}

	#[test]
	fn the_refresh_key_judges_when_there_are_sessions_and_nothing_is_read_after() {
		let mut t = Tracker { sessions: saved() };
		// with sessions, the store is told so and reads nothing (it never
		// reads again after that: see store's tests)
		let start = refresh_starts(&mut t, |has_sessions| {
			assert!(has_sessions);
			None
		});
		assert_eq!(start, RefreshStart { read: false, judges: true });
	}
}
