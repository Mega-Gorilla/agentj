//! The tracker's rules, one behaviour per test.

use super::*;
use crate::agents::event::BackgroundTask;
use crate::agents::session::{FORGET_MS, REVIEW_OVERDUE_MS, STALE_MS};

const S: &str = "s";

fn ev(name: &str, ts: u64) -> Event {
	Event { hook: Hook::from(name.to_owned()), session_id: S.to_owned(), ts, ..Default::default() }
}

/// PreToolUse / PostToolUse of call `id` whose input hashes to `call`.
fn tool(name: &str, ts: u64, id: &str, call: u64) -> Event {
	Event { tool_use_id: Some(id.to_owned()), call: Some(call), ..ev(name, ts) }
}

fn ask(ts: u64, call: u64) -> Event {
	Event { call: Some(call), ..ev("PermissionRequest", ts) }
}

fn feed(tracker: &mut Tracker, tool: Tool, auto_review: bool, events: Vec<Event>) {
	for event in events {
		tracker.apply(tool, event, &[], auto_review);
	}
}

/// Sessions that are not ended.
fn live(tracker: &Tracker) -> usize {
	tracker.sessions.values().filter(|s| s.ended.is_none()).count()
}

fn state(tracker: &Tracker, tool: Tool, now: u64, auto_review: bool) -> State {
	tracker.sessions[&key(tool, S)].shown(now, auto_review).0
}

fn window(title: &str, desktop: &str) -> WindowInfo {
	WindowInfo { process: "claude".to_owned(), title: title.to_owned(), desktop: Some(desktop.to_owned()), hwnd: 0 }
}

fn named(tool: Tool, id: &str, name: &str, desktop: Option<&str>) -> Session {
	Session { name: Some(name.to_owned()), desktop: desktop.map(str::to_owned), ..Session::new(tool, id, 0) }
}

fn tracker(list: Vec<Session>) -> Tracker {
	Tracker { sessions: list.into_iter().map(|s| (key(s.tool, &s.id), s)).collect() }
}

// ---- approvals

#[test]
fn another_calls_finish_does_not_clear_a_pending_approval() {
	let mut t = Tracker::default();
	feed(
		&mut t,
		Tool::Claude,
		false,
		vec![tool("PreToolUse", 10, "a", 1), tool("PreToolUse", 11, "b", 2), ask(12, 1), tool("PostToolUse", 20, "b", 2)],
	);
	assert_eq!(state(&t, Tool::Claude, 21, false), State::Permission);
	feed(&mut t, Tool::Claude, false, vec![tool("PostToolUse", 30, "a", 1)]);
	assert_eq!(state(&t, Tool::Claude, 31, false), State::Working);
}

#[test]
fn a_request_arriving_after_its_call_finished_is_not_pending() {
	let mut t = Tracker::default();
	feed(&mut t, Tool::Claude, false, vec![tool("PreToolUse", 10, "a", 1), tool("PostToolUse", 20, "a", 1), ask(12, 1)]);
	assert_eq!(state(&t, Tool::Claude, 21, false), State::Working);
	// the same command again later does ask
	feed(&mut t, Tool::Claude, false, vec![tool("PreToolUse", 30, "b", 1), ask(31, 1)]);
	assert_eq!(state(&t, Tool::Claude, 32, false), State::Permission);
}

#[test]
fn the_end_of_the_turn_or_batch_settles_requests() {
	for end in ["Stop", "PostToolBatch", "UserPromptSubmit", "Interrupt"] {
		let mut t = Tracker::default();
		feed(&mut t, Tool::Claude, false, vec![tool("PreToolUse", 10, "a", 1), ask(11, 1), ev(end, 20)]);
		assert!(!state(&t, Tool::Claude, 21, false).needs_user(), "{end}");
	}
	// but not one that ended before the request was made
	let mut t = Tracker::default();
	feed(&mut t, Tool::Claude, false, vec![tool("PreToolUse", 10, "a", 1), ask(11, 1), ev("Stop", 5)]);
	assert_eq!(state(&t, Tool::Claude, 21, false), State::Permission);
}

#[test]
fn a_request_matching_no_call_stays_until_the_turn_ends() {
	let mut t = Tracker::default();
	// the request's hash differs from its call's
	feed(&mut t, Tool::Codex, false, vec![tool("PreToolUse", 10, "a", 1), tool("PreToolUse", 10, "b", 2), ask(11, 9)]);
	feed(&mut t, Tool::Codex, false, vec![tool("PostToolUse", 20, "b", 2), tool("PostToolUse", 30, "a", 1)]);
	assert_eq!(state(&t, Tool::Codex, 31, false), State::Permission);
	feed(&mut t, Tool::Codex, false, vec![ev("Stop", 40)]);
	assert_eq!(state(&t, Tool::Codex, 41, false), State::Done);
}

#[test]
fn a_request_from_before_the_turn_ended_arriving_late_is_not_pending() {
	let mut t = Tracker::default();
	feed(&mut t, Tool::Claude, false, vec![tool("PreToolUse", 10, "a", 1), ev("Interrupt", 30), ask(20, 1)]);
	assert!(!state(&t, Tool::Claude, 31, false).needs_user());
	// nor a reminder from then
	let reminder = Event { notification_type: Some("permission_prompt".to_owned()), ..ev("Notification", 25) };
	feed(&mut t, Tool::Claude, false, vec![reminder]);
	assert!(!state(&t, Tool::Claude, 31, false).needs_user());
}

#[test]
fn a_request_whose_call_start_arrives_late_stays_pending() {
	// a's PreToolUse is delayed; b finishes meanwhile
	let mut t = Tracker::default();
	feed(&mut t, Tool::Claude, false, vec![tool("PreToolUse", 11, "b", 2), ask(12, 1), tool("PostToolUse", 20, "b", 2)]);
	assert_eq!(state(&t, Tool::Claude, 21, false), State::Permission);
	feed(&mut t, Tool::Claude, false, vec![tool("PreToolUse", 10, "a", 1)]);
	assert_eq!(state(&t, Tool::Claude, 22, false), State::Permission);
	feed(&mut t, Tool::Claude, false, vec![tool("PostToolUse", 30, "a", 1)]);
	assert_eq!(state(&t, Tool::Claude, 31, false), State::Working);
}

#[test]
fn claude_reminder_is_settled_by_the_end_of_the_batch_only() {
	// a reminder stands in for a request of unknown call: another call
	// finishing does not answer it
	let mut t = Tracker::default();
	let reminder = Event { notification_type: Some("permission_prompt".to_owned()), ..ev("Notification", 17) };
	feed(&mut t, Tool::Claude, false, vec![tool("PreToolUse", 10, "a", 1), tool("PreToolUse", 10, "b", 2), reminder]);
	feed(&mut t, Tool::Claude, false, vec![tool("PostToolUse", 20, "b", 2)]);
	assert_eq!(state(&t, Tool::Claude, 21, false), State::Permission);
	feed(&mut t, Tool::Claude, false, vec![ev("PostToolBatch", 30)]);
	assert_eq!(state(&t, Tool::Claude, 31, false), State::Working);
}

#[test]
fn claude_reminder_counts_once() {
	let mut t = Tracker::default();
	let reminder = |ts| Event { notification_type: Some("permission_prompt".to_owned()), ..ev("Notification", ts) };
	feed(&mut t, Tool::Claude, false, vec![tool("PreToolUse", 10, "a", 1), ask(11, 1), reminder(17)]);
	feed(&mut t, Tool::Claude, false, vec![tool("PostToolUse", 20, "a", 1)]);
	assert_eq!(state(&t, Tool::Claude, 21, false), State::Working);
	// and stands in for a request that was never received
	feed(&mut t, Tool::Claude, false, vec![tool("PreToolUse", 30, "b", 2), reminder(37)]);
	assert_eq!(state(&t, Tool::Claude, 38, false), State::Permission);
}

#[test]
fn codex_automatic_review_is_not_waiting_for_the_user() {
	let mut t = Tracker::default();
	feed(&mut t, Tool::Codex, true, vec![tool("PreToolUse", 1_000, "a", 1), ask(1_001, 1)]);
	assert_eq!(state(&t, Tool::Codex, 4_000, true), State::Reviewing);
	assert!(!State::Reviewing.needs_user());
	// far longer than a review takes: maybe the user is being asked after all
	assert_eq!(state(&t, Tool::Codex, 1_001 + REVIEW_OVERDUE_MS, true), State::Permission);
	// without automatic review it is the user's from the start
	assert_eq!(state(&t, Tool::Codex, 4_000, false), State::Permission);
}

#[test]
fn codex_rejected_request_goes_when_the_next_batch_starts() {
	// A rejection sends no event; a call of the next batch shows the model got its answer.
	let mut t = Tracker::default();
	feed(&mut t, Tool::Codex, true, vec![tool("PreToolUse", 1_000, "a", 1), ask(1_001, 1), tool("PreToolUse", 9_000, "b", 2)]);
	assert_eq!(state(&t, Tool::Codex, 9_001, true), State::Working);
	// its request arriving after that is late, not pending
	feed(&mut t, Tool::Codex, true, vec![tool("PreToolUse", 20_000, "c", 3), tool("PreToolUse", 30_000, "d", 4), ask(20_001, 3)]);
	assert_eq!(state(&t, Tool::Codex, 30_001, true), State::Working);
}

#[test]
fn codex_calls_of_the_same_batch_do_not_settle_each_other() {
	let mut t = Tracker::default();
	feed(&mut t, Tool::Codex, true, vec![tool("PreToolUse", 1_000, "a", 1), ask(1_001, 1), tool("PreToolUse", 1_200, "b", 2)]);
	assert_eq!(state(&t, Tool::Codex, 4_000, true), State::Reviewing);
	// and it still turns into waiting for the user when the review takes too long
	assert_eq!(state(&t, Tool::Codex, 1_001 + REVIEW_OVERDUE_MS, true), State::Permission);
}

// ---- session end

#[test]
fn late_events_do_not_bring_an_ended_session_back() {
	let mut t = Tracker::default();
	feed(&mut t, Tool::Claude, false, vec![ev("UserPromptSubmit", 10), ev("SessionEnd", 30), tool("PostToolUse", 20, "a", 1)]);
	assert_eq!(live(&t), 0);
	assert!(t.views(31, false).is_empty());
	// a later event is the session being resumed
	feed(&mut t, Tool::Claude, false, vec![ev("UserPromptSubmit", 40)]);
	assert_eq!(state(&t, Tool::Claude, 41, false), State::Working);
	assert_eq!(live(&t), 1);
}

#[test]
fn a_resumed_session_still_knows_its_name_and_desktop() {
	let mut t = tracker(vec![named(Tool::Codex, S, "Beta01", Some("D5"))]);
	feed(&mut t, Tool::Codex, false, vec![ev("UserPromptSubmit", 10), ev("SessionEnd", 20)]);
	assert!(t.views(21, false).is_empty());
	// e.g. the app was restarted; no prompt has been typed yet
	feed(&mut t, Tool::Codex, false, vec![ev("SessionStart", 30)]);
	let views = t.views(31, false);
	assert_eq!((views[0].label.as_str(), views[0].desktop.as_deref(), views[0].state), ("Beta01", Some("D5"), State::Idle));
}

#[test]
fn an_end_before_anything_else_still_drops_late_events() {
	let mut t = Tracker::default();
	feed(&mut t, Tool::Claude, false, vec![ev("SessionEnd", 30), ev("UserPromptSubmit", 20)]);
	assert_eq!(live(&t), 0);
}

#[test]
fn an_old_session_end_does_not_remove_a_resumed_session() {
	let mut t = Tracker::default();
	feed(&mut t, Tool::Claude, false, vec![ev("UserPromptSubmit", 10), ev("UserPromptSubmit", 40), ev("SessionEnd", 30)]);
	assert_eq!(state(&t, Tool::Claude, 41, false), State::Working);
}

#[test]
fn codex_subagent_events_are_ignored() {
	let mut t = Tracker::default();
	feed(&mut t, Tool::Codex, false, vec![ev("UserPromptSubmit", 10)]);
	let sub = Event { agent_type: Some("worker".to_owned()), ..ev("SessionEnd", 20) };
	assert!(!t.apply(Tool::Codex, sub, &[], false));
	assert_eq!(live(&t), 1);
}

// ---- desktops

#[test]
fn a_window_with_the_sessions_name_places_it() {
	let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", Some("D5"))]);
	assert!(t.place_by_windows(&[window("Alpha01", "D3"), window("Other", "D1")]));
	assert_eq!(t.sessions["Claude:a"].desktop.as_deref(), Some("D3"));
}

/// A ChatGPT window showing the Codex thread `thread`.
fn showing(thread: &str, desktop: &str) -> WindowInfo {
	WindowInfo { process: "ChatGPT".to_owned(), title: thread.to_owned(), desktop: Some(desktop.to_owned()), hwnd: 0 }
}

#[test]
fn the_chatgpt_window_showing_a_thread_places_it_over_a_terminal() {
	// Bluebird, put on desktop 5 by a terminal that was in front
	let mut t = Tracker::default();
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[terminal("me@server: ~", "D5")], false);
	t.sessions.get_mut(&key(Tool::Codex, S)).unwrap().name = Some("Bluebird".to_owned());
	assert!(t.place_by_names(Tool::Codex, &[showing("Bluebird", "D2"), showing("Alpha01", "D3")]));
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop.as_deref(), Some("D2"));
	// and only Codex sessions: a Claude session of that name stays
	let mut t = tracker(vec![named(Tool::Claude, "a", "Bluebird", Some("D9"))]);
	assert!(!t.place_by_names(Tool::Codex, &[showing("Bluebird", "D2")]));
	assert_eq!(t.sessions["Claude:a"].desktop.as_deref(), Some("D9"));
}

#[test]
fn same_named_windows_on_different_desktops_place_nothing() {
	let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", Some("D5")), named(Tool::Claude, "b", "Alpha01", None)]);
	assert!(!t.place_by_windows(&[window("Alpha01", "D3"), window("Alpha01", "D5")]));
	assert_eq!(t.sessions["Claude:a"].desktop.as_deref(), Some("D5"));
	assert_eq!(t.sessions["Claude:b"].desktop, None);
}

#[test]
fn the_one_untitled_window_goes_with_the_one_windowless_session() {
	let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", Some("D3")), named(Tool::Claude, "b", "Deck", Some("D5"))]);
	assert!(t.place_by_windows(&[window("Alpha01", "D3"), window(CLAUDE_APP_TITLE, "D1")]));
	assert_eq!(t.sessions["Claude:b"].desktop.as_deref(), Some("D1"));
	// two windowless sessions: no telling which the window is
	let mut t = tracker(vec![named(Tool::Claude, "a", "X", None), named(Tool::Claude, "b", "Y", None)]);
	assert!(!t.place_by_windows(&[window(CLAUDE_APP_TITLE, "D1")]));
}

#[test]
fn a_prompt_records_the_desktop_only_when_typed_there_now() {
	let prompt = |ts| ev("UserPromptSubmit", ts);
	let mut t = tracker(vec![named(Tool::Claude, "other", "Other", None)]);
	t.apply(Tool::Claude, prompt(10), &[window("Claude", "D1")], false);
	assert_eq!(t.sessions[&key(Tool::Claude, S)].desktop.as_deref(), Some("D1"));
	// delivered from the queue while the session is busy
	t.apply(Tool::Claude, prompt(20), &[window("Claude", "D2")], false);
	assert_eq!(t.sessions[&key(Tool::Claude, S)].desktop.as_deref(), Some("D1"));
	// another session's window is in front
	t.apply(Tool::Claude, ev("Stop", 30), &[], false);
	t.apply(Tool::Claude, prompt(40), &[window("Other", "D3")], false);
	assert_eq!(t.sessions[&key(Tool::Claude, S)].desktop.as_deref(), Some("D1"));
}

fn terminal(title: &str, desktop: &str) -> WindowInfo {
	WindowInfo { process: "WindowsTerminal".to_owned(), title: title.to_owned(), desktop: Some(desktop.to_owned()), hwnd: 0 }
}

#[test]
fn a_terminal_in_front_does_not_move_a_session_its_app_placed() {
	// Bluebird: placed from the ChatGPT window, then a prompt arrives while
	// an SSH terminal on another desktop is in front
	let mut t = Tracker::default();
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[chatgpt("D2")], false);
	t.apply(Tool::Codex, ev("Stop", 20), &[], false);
	t.apply(Tool::Codex, ev("UserPromptSubmit", 30), &[terminal("me@server: ~", "D5")], false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop.as_deref(), Some("D2"));
	// its app still moves it
	t.apply(Tool::Codex, ev("Stop", 40), &[], false);
	t.apply(Tool::Codex, ev("UserPromptSubmit", 50), &[chatgpt("D4")], false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop.as_deref(), Some("D4"));
	// a session only ever seen in a terminal (a CLI) follows the terminal
	let mut t = Tracker::default();
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[terminal("codex", "D3")], false);
	t.apply(Tool::Codex, ev("Stop", 20), &[], false);
	t.apply(Tool::Codex, ev("UserPromptSubmit", 30), &[terminal("codex", "D6")], false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop.as_deref(), Some("D6"));
}

#[test]
fn codex_prompt_sent_while_busy_is_placed_but_claude_one_is_not() {
	// Codex takes a prompt in at once; Claude Code holds it until it is free
	for (tool, front, expected) in [(Tool::Codex, chatgpt("D2"), Some("D2")), (Tool::Claude, window("Claude", "D2"), None)] {
		let mut t = Tracker::default();
		let busy = self::tool("PreToolUse", 10, "w", 7);
		feed(&mut t, tool, false, vec![busy]);
		t.apply(tool, ev("UserPromptSubmit", 20), &[front], false);
		assert_eq!(t.sessions[&key(tool, S)].desktop.as_deref(), expected, "{tool:?}");
	}
}

#[test]
fn a_prompt_is_placed_by_a_window_it_could_have_been_typed_into() {
	// Codex's hook came after the user had clicked the Claude window:
	// the ChatGPT window that was in front just before is the one.
	let mut t = Tracker::default();
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[window("Beta01", "D2"), chatgpt("D5")], false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop.as_deref(), Some("D5"));
	// nothing it could have been typed into: not recorded
	let firefox = WindowInfo { process: "firefox".to_owned(), title: "x".to_owned(), desktop: Some("D1".to_owned()), hwnd: 0 };
	let mut t = Tracker::default();
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[firefox, window("Beta01", "D2")], false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop, None);
}

#[test]
fn codex_borrows_the_same_named_claude_desktop() {
	let codex = named(Tool::Codex, "x", "Alpha01", None);
	let t = tracker(vec![codex.clone(), named(Tool::Claude, "a", "alpha01 ", Some("D3")), named(Tool::Claude, "b", "Alpha02", Some("D4"))]);
	assert_eq!(t.namesake_desktop(&codex).as_deref(), Some("D3"));
}

#[test]
fn no_desktop_when_namesakes_disagree_or_are_missing() {
	let codex = named(Tool::Codex, "x", "Alpha01", None);
	let split = tracker(vec![named(Tool::Claude, "a", "Alpha01", Some("D3")), named(Tool::Claude, "b", "Alpha01", Some("D5"))]);
	assert_eq!(split.namesake_desktop(&codex), None);
	let only_codex = tracker(vec![named(Tool::Codex, "y", "Alpha01", Some("D3"))]);
	assert_eq!(only_codex.namesake_desktop(&codex), None);
}

// ---- refresh key

fn chatgpt(desktop: &str) -> WindowInfo {
	WindowInfo { process: "ChatGPT".to_owned(), title: "ChatGPT".to_owned(), desktop: Some(desktop.to_owned()), hwnd: 0 }
}

/// A session that has answered and is waiting to be read.
fn done(tool: Tool, id: &str, name: &str, desktop: Option<&str>) -> Session {
	Session { state: State::Done, since: 1_000, last: 1_000, ..named(tool, id, name, desktop) }
}

#[test]
fn refresh_removes_claude_sessions_whose_window_is_gone() {
	let mut t = tracker(vec![
		done(Tool::Claude, "a", "Alpha01", Some("D3")),
		done(Tool::Claude, "b", "Closed", Some("D4")),
		done(Tool::Claude, "c", "Deck", Some("D1")), // its window is the untitled one
	]);
	let claude = [window("Alpha01", "D3"), window(CLAUDE_APP_TITLE, "D1")];
	assert_eq!(t.sweep(2_000, false, &claude, &[], None), vec!["Claude Closed"]);
	assert_eq!(live(&t), 2);
	// pressing again finds nothing more
	assert!(t.sweep(2_001, false, &claude, &[], None).is_empty());
}

#[test]
fn a_session_cleared_by_mistake_comes_back_with_its_desktop() {
	let mut t = tracker(vec![done(Tool::Codex, S, "Here", Some("D4"))]);
	assert_eq!(t.sweep(2_000, false, &[], &[], None).len(), 1);
	assert!(t.views(2_001, false).is_empty());
	feed(&mut t, Tool::Codex, false, vec![tool("PreToolUse", 3_000, "a", 1)]);
	let views = t.views(3_001, false);
	assert_eq!((views[0].desktop.as_deref(), views[0].state), (Some("D4"), State::Working));
}

#[test]
fn refresh_keeps_sessions_that_need_the_user_or_are_working() {
	let mut t = Tracker::default();
	feed(&mut t, Tool::Claude, false, vec![tool("PreToolUse", 1_000, "a", 1), ask(1_001, 1)]);
	let mut working = named(Tool::Codex, "w", "Busy", Some("D9"));
	working.state = State::Working;
	working.last = 1_500;
	t.sessions.insert(key(Tool::Codex, "w"), working);
	// nothing shows the Codex one either, as far as is known
	assert!(t.sweep(2_000, false, &[], &[], Some(&[])).is_empty());
	// working with no sign of life for long enough is fair game
	assert_eq!(t.sweep(1_500 + STALE_MS + 1, false, &[], &[], Some(&[])).len(), 1);
}

fn stop_with(ts: u64, tasks: &[(&str, &str)]) -> Event {
	let tasks = tasks.iter().map(|(kind, status)| BackgroundTask { kind: (*kind).to_owned(), status: (*status).to_owned() });
	Event { background_tasks: Some(tasks.collect()), ..ev("Stop", ts) }
}

#[test]
fn a_turn_ending_with_background_work_going_on_is_background_until_it_wakes_up() {
	let mut t = Tracker::default();
	feed(&mut t, Tool::Claude, false, vec![ev("UserPromptSubmit", 10), stop_with(20, &[("shell", "running"), ("subagent", "running")])]);
	assert_eq!(state(&t, Tool::Claude, 21, false), State::Background);
	// the work is done: Claude Code wakes the session up for a turn of its own
	// ... and nobody typed that prompt, so whatever is in front says nothing
	t.apply(Tool::Claude, ev("UserPromptSubmit", 30), &[terminal("me@server: ~", "D5")], false);
	assert_eq!(state(&t, Tool::Claude, 31, false), State::Working);
	assert_eq!(t.sessions[&key(Tool::Claude, S)].desktop, None);
	feed(&mut t, Tool::Claude, false, vec![stop_with(40, &[])]);
	assert_eq!(state(&t, Tool::Claude, 41, false), State::Done);
	// Codex and older Claude Code send no list: a plain answer
	feed(&mut t, Tool::Claude, false, vec![ev("UserPromptSubmit", 50), ev("Stop", 60)]);
	assert_eq!(state(&t, Tool::Claude, 61, false), State::Done);
}

#[test]
fn a_hidden_session_leaves_the_deck_until_its_next_event() {
	let mut t = tracker(vec![named(Tool::Claude, "a", "Old tab", Some("D1")), named(Tool::Claude, "b", "Other", Some("D1"))]);
	feed(&mut t, Tool::Claude, false, vec![Event { session_id: "a".to_owned(), ..ev("Stop", 10) }]);
	assert_eq!(t.hide(&key(Tool::Claude, "a"), 20), Some("Claude Old tab".to_owned()));
	let labels = |t: &Tracker, now| t.views(now, false).into_iter().map(|v| v.label).collect::<Vec<_>>();
	assert_eq!(labels(&t, 21), vec!["Other"]);
	// hiding it again, or a session that is not there, does nothing
	assert_eq!(t.hide(&key(Tool::Claude, "a"), 22), None);
	assert_eq!(t.hide("Claude:nope", 22), None);
	// it comes back as soon as it does something
	feed(&mut t, Tool::Claude, false, vec![Event { session_id: "a".to_owned(), ..ev("UserPromptSubmit", 30) }]);
	let back = t.views(31, false).into_iter().find(|v| v.label == "Old tab").unwrap();
	assert_eq!((back.state, back.desktop.as_deref()), (State::Working, Some("D1")));
}

#[test]
fn the_details_say_what_placed_it_what_runs_in_the_background_and_when_it_last_acted() {
	let mut t = tracker(vec![Session { cwd: Some(r"C:\src\notes-app".to_owned()), ..named(Tool::Claude, S, "NotesApp", None) }]);
	t.apply(Tool::Claude, ev("UserPromptSubmit", 10), &[window("NotesApp", "D1")], false);
	feed(&mut t, Tool::Claude, false, vec![stop_with(20, &[("monitor", "running"), ("shell", "running")])]);
	let view = t.views(30, false).remove(0);
	assert_eq!(view.id, key(Tool::Claude, S));
	let d = view.detail;
	assert_eq!((d.folder.as_deref(), d.placed_by, d.asks, d.last), (Some("notes-app"), "App window", 0, 20));
	assert_eq!(d.background, vec!["monitor", "shell"]);
	// once it is back at work, there is no background work to show
	feed(&mut t, Tool::Claude, false, vec![ev("UserPromptSubmit", 40)]);
	assert!(t.views(41, false)[0].detail.background.is_empty());
}

#[test]
fn background_work_never_looks_stalled_and_refresh_keeps_it() {
	let mut t = tracker(vec![named(Tool::Claude, "b", "Build", Some("D2"))]);
	feed(&mut t, Tool::Claude, false, vec![Event { session_id: "b".to_owned(), ..stop_with(1_000, &[("shell", "running")]) }]);
	let later = 1_000 + 2 * STALE_MS;
	let view = t.views(later, false).into_iter().find(|v| v.label == "Build").unwrap();
	assert_eq!((view.state, view.stale), (State::Background, false));
	// no window shows it (e.g. it runs in a terminal), and still it stays
	assert!(t.sweep(later, false, &[], &[], Some(&[])).is_empty());
}

#[test]
fn refresh_removes_codex_threads_no_chatgpt_window_shows() {
	// Desktop 1's ChatGPT window shows the review; "Schedule" there was closed.
	let mut t = tracker(vec![
		done(Tool::Codex, "a", "Review", Some("D1")),
		done(Tool::Codex, "b", "Schedule", Some("D1")),
		done(Tool::Codex, "c", "Elsewhere", Some("D1")), // shown in another desktop's window
	]);
	let threads = [showing("Review", "D1"), showing("Elsewhere", "D3")];
	assert_eq!(t.sweep(2_000, false, &[], &[chatgpt("D1"), chatgpt("D3")], Some(&threads)), vec!["Codex Schedule"]);
	assert_eq!(live(&t), 2);
}

#[test]
fn without_the_threads_refresh_judges_codex_by_its_desktop_or_by_quiet_time() {
	let mut t = tracker(vec![
		done(Tool::Codex, "a", "Here", Some("D3")),
		done(Tool::Codex, "b", "WindowGone", Some("D4")),
		done(Tool::Codex, "c", "NoDesktop", None),
	]);
	assert_eq!(t.sweep(2_000, false, &[], &[chatgpt("D3")], None), vec!["Codex WindowGone"]);
	assert_eq!(t.sweep(1_000 + SWEEP_IDLE_MS + 1, false, &[], &[chatgpt("D3")], None), vec!["Codex NoDesktop"]);
	assert_eq!(live(&t), 1);
}

/// `w` with window handle `hwnd`.
fn at(hwnd: isize, w: WindowInfo) -> WindowInfo {
	WindowInfo { hwnd, ..w }
}

#[test]
fn a_session_remembers_the_window_that_placed_it() {
	let mut t = Tracker::default();
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[at(7, terminal("codex", "D3"))], false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].window, Some(7));
	// a weaker window does not replace the app's
	t.apply(Tool::Codex, ev("Stop", 20), &[], false);
	t.apply(Tool::Codex, ev("UserPromptSubmit", 30), &[at(8, chatgpt("D3"))], false);
	t.apply(Tool::Codex, ev("Stop", 40), &[], false);
	t.apply(Tool::Codex, ev("UserPromptSubmit", 50), &[at(9, terminal("codex", "D3"))], false);
	let s = &t.sessions[&key(Tool::Codex, S)];
	assert_eq!((s.desktop.as_deref(), s.window), (Some("D3"), Some(8)));
	// the app window named after it, found later, is remembered too
	let mut t = tracker(vec![named(Tool::Claude, "a", "alpha", None)]);
	assert!(t.place_by_windows(&[at(5, window("alpha", "D1"))]));
	assert_eq!(t.sessions[&key(Tool::Claude, "a")].window, Some(5));
}

#[test]
fn a_session_that_came_before_the_saved_ones_could_be_read_gets_what_was_saved_about_it() {
	let mut saved = named(Tool::Codex, S, "saved", Some("D2"));
	saved.ended = Some(1_000);
	// the file could not be read at the start: the same session starts again
	let mut t = Tracker::default();
	feed(&mut t, Tool::Codex, false, vec![ev("SessionStart", 5_000), ev("UserPromptSubmit", 6_000)]);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].name, None);

	t.recover(HashMap::from([(key(Tool::Codex, S), saved)]), 7_000);
	let s = &t.sessions[&key(Tool::Codex, S)];
	assert_eq!((s.name.as_deref(), s.desktop.as_deref()), (Some("saved"), Some("D2")));
	assert_eq!((s.state, s.ended, s.prompted), (State::Working, None, true));
}

#[test]
fn what_happened_before_the_saved_sessions_could_be_read_stays() {
	let saved = HashMap::from([
		(key(Tool::Codex, S), named(Tool::Codex, S, "saved", Some("D2"))),
		(key(Tool::Claude, "c"), named(Tool::Claude, "c", "cleared", Some("D1"))),
		(key(Tool::Claude, "k"), named(Tool::Claude, "k", "kept", Some("D1"))),
	]);
	let mut t = Tracker::default();
	let mut c = ev("UserPromptSubmit", 5_000);
	c.session_id = "c".to_owned();
	feed(&mut t, Tool::Claude, false, vec![c]);
	feed(&mut t, Tool::Codex, false, vec![ev("SessionStart", 5_000)]);
	// cleared away by hand, and a desktop found for the Codex thread
	t.hide(&key(Tool::Claude, "c"), 6_000);
	t.sessions.get_mut(&key(Tool::Codex, S)).unwrap().desktop = Some("D3".to_owned());

	t.recover(saved, 7_000);
	assert_eq!(t.sessions[&key(Tool::Claude, "c")].ended, Some(6_000));
	assert_eq!(t.sessions[&key(Tool::Claude, "c")].name.as_deref(), Some("cleared"));
	let codex = &t.sessions[&key(Tool::Codex, S)];
	assert_eq!((codex.name.as_deref(), codex.desktop.as_deref()), (Some("saved"), Some("D3")));
	// a session saved alone is there, as after a normal start
	assert_eq!(t.sessions[&key(Tool::Claude, "k")].name.as_deref(), Some("kept"));
	assert_eq!(t.sessions.len(), 3);
}

#[test]
fn saved_sessions_past_keeping_when_they_are_read_are_let_go_unless_they_came_back() {
	let mut back = named(Tool::Codex, S, "back", Some("D2"));
	back.ended = Some(1_000);
	let mut gone = named(Tool::Codex, "g", "gone", None);
	gone.ended = Some(1_000);
	let saved = HashMap::from([(key(Tool::Codex, S), back), (key(Tool::Codex, "g"), gone)]);
	let mut t = Tracker::default();
	feed(&mut t, Tool::Codex, false, vec![ev("SessionStart", 1_000 + FORGET_MS - 60_000)]);

	t.recover(saved, 1_000 + FORGET_MS + 60_000);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].name.as_deref(), Some("back"));
	assert!(!t.sessions.contains_key(&key(Tool::Codex, "g")));
}
