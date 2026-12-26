//! The tracker's rules, one behaviour per test.

use super::*;
use crate::agents::event::BackgroundTask;
use crate::agents::session::{Ask, FORGET_MS, REVIEW_OVERDUE_MS, STALE_MS};
use crate::agents::windows::pick_window;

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

/// Codex's request in turn "t1" to run a command: it goes to the thread's
/// reviewer.
fn command_ask(ts: u64, call: u64) -> Event {
	Event { tool_name: Some("Bash".to_owned()), turn_id: Some("t1".to_owned()), ..ask(ts, call) }
}

/// The transcript of `thread()`.
const LOG: &str = "one.jsonl";

/// A Codex thread with a transcript.
fn thread() -> Session {
	Session { transcript: Some(LOG.to_owned()), ..named(Tool::Codex, S, "Beta01", Some("D2")) }
}

/// Turn `turn` of `thread()`, to be read from its transcript.
fn turn_due(turn: &str) -> TurnDue {
	TurnDue { key: key(Tool::Codex, S), path: LOG.to_owned(), turn: turn.to_owned() }
}

/// The transcript of `thread()` is read, and says who reviews turn `turn`.
fn read_reviewer(tracker: &mut Tracker, turn: &str, auto: bool) -> bool {
	tracker.codex_reviewer_read(&turn_due(turn), Ok(Some(auto)), 0)
}

/// It could not be read.
fn unreadable() -> std::io::Result<Option<bool>> {
	Err(std::io::Error::other("held"))
}

fn feed(tracker: &mut Tracker, tool: Tool, auto_review: bool, events: Vec<Event>) {
	for event in events {
		tracker.apply(tool, event, &[], &desktops(), auto_review);
	}
}

/// Sessions that are not ended.
fn live(tracker: &Tracker) -> usize {
	tracker.sessions.values().filter(|s| s.ended.is_none()).count()
}

fn state(tracker: &Tracker, tool: Tool, now: u64, auto_review: bool) -> State {
	tracker.sessions[&key(tool, S)].shown(now, auto_review).0
}

/// The GUIDs of the desktops there are: D0 to D9.
fn desktops() -> Vec<String> {
	(0..10).map(|i| format!("D{i}")).collect()
}

/// The sessions shown.
fn views(tracker: &Tracker, now: u64, auto_review: bool) -> Vec<View> {
	tracker.views(now, auto_review, &desktops())
}

/// Place the Claude sessions by `windows`, as the periodic check does.
/// The periodic check of the Claude windows. Returns what `place_by_names` does.
fn place(tracker: &mut Tracker, windows: &[WindowInfo]) -> bool {
	tracker.place_by_names(Tool::Claude, windows, &desktops())
}

/// As after a restart: what is saved, read back.
fn restarted(tracker: Tracker) -> Tracker {
	let saved = serde_json::to_string(&tracker.sessions).unwrap();
	Tracker { sessions: serde_json::from_str(&saved).unwrap() }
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
fn a_command_the_threads_reviewer_answers_never_waits_for_the_user() {
	let key = key(Tool::Codex, S);
	for name in ["Bash", "apply_patch"] {
		let asked = |ts, call| Event { tool_name: Some(name.to_owned()), ..command_ask(ts, call) };
		let mut t = tracker(vec![thread()]);
		feed(&mut t, Tool::Codex, true, vec![ev("UserPromptSubmit", 500), tool("PreToolUse", 1_000, "a", 1), asked(1_001, 1)]);
		assert!(read_reviewer(&mut t, "t1", true));
		// whatever the config file says
		assert_eq!(state(&t, Tool::Codex, 4_000, false), State::Reviewing);
		assert_eq!(views(&t, 4_000, false)[0].detail.asks, 1);
		// reviewed long ago: the call is running, however long that takes
		let later = 1_001 + REVIEW_OVERDUE_MS;
		assert_eq!(t.sessions[&key].shown(later, true), (State::Working, 500), "{name}");
		let view = views(&t, 1_001 + 2 * STALE_MS, true).remove(0);
		assert_eq!((view.state, view.stale, view.detail.asks), (State::Working, false, 0));
		// a call started next to it is in review by itself
		feed(&mut t, Tool::Codex, true, vec![asked(1_500, 2)]);
		assert!(read_reviewer(&mut t, "t1", true));
		assert_eq!(t.sessions[&key].shown(later, true), (State::Reviewing, 1_500));
		assert_eq!(views(&t, later, true)[0].detail.asks, 1);
	}
}

#[test]
fn a_request_the_user_may_have_to_answer_is_not_taken_for_reviewed() {
	let key = key(Tool::Codex, S);
	let app_ask = |ts, call| Event { tool_name: Some("mcp__calendar__create_event".to_owned()), ..command_ask(ts, call) };
	let later = 1_002 + REVIEW_OVERDUE_MS;
	// an app's tool, whose reviewer the config file can set by itself, and a
	// request from a hook command that does not say which tool it is for
	for unsure in [app_ask(1_002, 2), ask(1_002, 2)] {
		let mut t = tracker(vec![thread()]);
		feed(&mut t, Tool::Codex, true, vec![ev("UserPromptSubmit", 500), command_ask(1_001, 1), unsure]);
		read_reviewer(&mut t, "t1", true);
		// as before the thread was read, also next to a command
		assert_eq!(t.sessions[&key].shown(4_000, true), (State::Reviewing, 1_001));
		assert_eq!(t.sessions[&key].shown(4_000, false), (State::Permission, 1_002));
		assert_eq!(t.sessions[&key].shown(later, true), (State::Permission, 1_002));
		assert_eq!(views(&t, later, true)[0].detail.asks, 1);
		// answered: only the command is left, and it is running
		feed(&mut t, Tool::Codex, true, vec![tool("PostToolUse", later, "b", 2)]);
		assert_eq!(state(&t, Tool::Codex, later, true), State::Working);
	}
}

#[test]
fn a_codex_thread_known_to_ask_the_user_does_so_at_once() {
	let mut t = tracker(vec![thread()]);
	feed(&mut t, Tool::Codex, true, vec![tool("PreToolUse", 1_000, "a", 1), command_ask(1_001, 1)]);
	assert!(read_reviewer(&mut t, "t1", false));
	assert_eq!(state(&t, Tool::Codex, 1_002, true), State::Permission);
}

#[test]
fn who_reviews_a_turn_stays_known_whatever_is_read_later() {
	let later = 1_001 + REVIEW_OVERDUE_MS;
	let mut t = tracker(vec![thread()]);
	feed(&mut t, Tool::Codex, true, vec![ev("UserPromptSubmit", 500), command_ask(1_001, 1)]);
	let at_work = |t: &Tracker| {
		let view = views(t, later, true).remove(0);
		assert_eq!((view.state, view.stale, view.detail.asks), (State::Working, false, 0));
	};
	// a read that failed or found nothing, before the one that found it
	assert!(!t.codex_reviewer_read(&turn_due("t1"), unreadable(), later));
	assert!(!t.codex_reviewer_read(&turn_due("t1"), Ok(None), 2_000));
	assert_eq!(state(&t, Tool::Codex, later, true), State::Permission);
	assert!(read_reviewer(&mut t, "t1", true));
	at_work(&t);
	// and after it, as when the refresh key and the periodic work read at once
	assert!(!t.codex_reviewer_read(&turn_due("t1"), unreadable(), later));
	assert!(!t.codex_reviewer_read(&turn_due("t1"), Ok(None), later));
	assert!(!read_reviewer(&mut t, "t1", true));
	at_work(&t);
	// there is nothing left to read, not even for the refresh key
	t.names_due_now();
	assert!(t.reviewers_due(later).is_empty());
}

#[test]
fn a_transcript_that_could_not_be_read_is_read_again() {
	let mut t = tracker(vec![thread()]);
	feed(&mut t, Tool::Codex, true, vec![command_ask(1_001, 1)]);
	// at once, then every so often for as long as the request is open
	let mut now = 1_001;
	for _ in 0..20 {
		assert_eq!(t.reviewers_due(now), [turn_due("t1")]);
		assert!(t.reviewers_due(now + NAME_REFRESH_MS - 1).is_empty()); // being read
		t.codex_reviewer_read(&turn_due("t1"), unreadable(), now);
		now += NAME_REFRESH_MS;
	}
	assert!(now > 1_001 + REVIEW_OVERDUE_MS);
	assert_eq!(state(&t, Tool::Codex, now, true), State::Permission);
	assert_eq!(t.reviewers_due(now), [turn_due("t1")]);
	assert!(read_reviewer(&mut t, "t1", true));
	assert_eq!(state(&t, Tool::Codex, now, true), State::Working);
}

#[test]
fn a_turn_that_is_not_in_the_transcript_is_not_looked_for_for_ever() {
	let later = 1_001 + REVIEW_OVERDUE_MS;
	let mut t = tracker(vec![thread()]);
	feed(&mut t, Tool::Codex, true, vec![command_ask(1_001, 1)]);
	assert_eq!(t.reviewers_due(1_001).len(), 1);
	t.codex_reviewer_read(&turn_due("t1"), Ok(None), 1_100);
	assert_eq!(t.reviewers_due(later).len(), 1);
	t.codex_reviewer_read(&turn_due("t1"), Ok(None), later);
	assert!(t.reviewers_due(later + STALE_MS).is_empty());
	// the refresh key, or another transcript, is worth another look
	t.names_due_now();
	assert_eq!(t.reviewers_due(later).len(), 1);
	t.codex_reviewer_read(&turn_due("t1"), Ok(None), later);
	let moved = Event { transcript_path: Some("two.jsonl".to_owned()), ..tool("PreToolUse", 1_200, "b", 2) };
	feed(&mut t, Tool::Codex, true, vec![moved]);
	assert_eq!(t.reviewers_due(later), [TurnDue { path: "two.jsonl".to_owned(), ..turn_due("t1") }]);
}

#[test]
fn only_open_requests_not_known_have_a_transcript_read_each_turn_once() {
	let id = |id: &str, event: Event| Event { session_id: id.to_owned(), ..event };
	let mut t = tracker(vec![thread(), named(Tool::Codex, "no transcript", "Beta02", None)]);
	assert!(t.reviewers_due(1).is_empty()); // no request
	let no_turn = Event { turn_id: None, ..command_ask(1_003, 3) };
	feed(&mut t, Tool::Codex, true, vec![command_ask(1_001, 1), command_ask(1_002, 2), no_turn]);
	feed(&mut t, Tool::Codex, true, vec![id("no transcript", command_ask(1_001, 1))]);
	assert_eq!(t.reviewers_due(2_000), [turn_due("t1")]);
	// answered while it was read: not brought back, and the other one is known
	feed(&mut t, Tool::Codex, true, vec![tool("PostToolUse", 2_100, "a", 1)]);
	assert!(read_reviewer(&mut t, "t1", true));
	let asks = &t.sessions[&key(Tool::Codex, S)].asks;
	assert_eq!(asks.iter().map(|a| (a.call, a.reviewer)).collect::<Vec<_>>(), [(2, Some(true)), (3, None)]);
	assert!(t.reviewers_due(1_000_000).iter().all(|due| due.key != key(Tool::Codex, S)));
}

#[test]
fn who_reviewed_one_turn_says_nothing_of_the_next() {
	let key = key(Tool::Codex, S);
	let later = 1_001 + REVIEW_OVERDUE_MS;
	let next = |turn: Option<&str>| Event { turn_id: turn.map(str::to_owned), ..command_ask(1_001, 1) };
	// the next turn is not in the transcript (its hooks name none, so the old
	// one is read), or the hook does not say its turn
	for turn in [Some("t2"), None] {
		for auto in [true, false] {
			let mut t = tracker(vec![thread()]);
			feed(&mut t, Tool::Codex, true, vec![ev("UserPromptSubmit", 500), next(turn)]);
			assert_eq!(t.sessions[&key].transcript.as_deref(), Some(LOG));
			assert!(!read_reviewer(&mut t, "t1", auto));
			assert!(!t.codex_reviewer_read(&turn_due("t2"), Ok(None), 2_000));
			// as the config file says
			assert_eq!(state(&t, Tool::Codex, 4_000, true), State::Reviewing);
			assert_eq!(state(&t, Tool::Codex, 4_000, false), State::Permission);
			assert_eq!((state(&t, Tool::Codex, later, true), views(&t, later, true)[0].detail.asks), (State::Permission, 1));
		}
	}
	// requests of two turns side by side, each as its own turn says
	let mut t = tracker(vec![thread()]);
	feed(&mut t, Tool::Codex, true, vec![command_ask(1_001, 1), Event { turn_id: Some("t2".to_owned()), ..command_ask(1_002, 2) }]);
	assert!(read_reviewer(&mut t, "t1", true));
	assert!(read_reviewer(&mut t, "t2", false));
	assert_eq!(t.sessions[&key].shown(later + 1, true), (State::Permission, 1_002));
}

#[test]
fn what_one_transcript_says_is_not_used_once_there_is_another() {
	let mut t = tracker(vec![thread()]);
	let moved = Event { transcript_path: Some("two.jsonl".to_owned()), ..command_ask(1_001, 1) };
	assert_eq!(t.sessions[&key(Tool::Codex, S)].transcript.as_deref(), Some(LOG));
	feed(&mut t, Tool::Codex, true, vec![moved]);
	assert!(!read_reviewer(&mut t, "t1", false));
	assert_eq!(state(&t, Tool::Codex, 2_000, true), State::Reviewing);
}

#[test]
fn requests_saved_before_their_turn_was_kept_can_still_be_read() {
	let ask: Ask = serde_json::from_str(r#"{ "call": 7, "at": 1001 }"#).unwrap();
	assert_eq!(ask, Ask::new(7, 1_001));
	let mut t = tracker(vec![Session { asks: vec![ask], ..thread() }]);
	assert!(t.reviewers_due(2_000).is_empty());
	assert_eq!(state(&t, Tool::Codex, 2_000, true), State::Reviewing);
	assert_eq!(state(&t, Tool::Codex, 1_001 + REVIEW_OVERDUE_MS, true), State::Permission);
	// what is known is saved with a request; when to read it is not
	let known = Ask { threads: true, turn: Some("t1".to_owned()), reviewer: Some(true), next_read: 5, ..Ask::new(7, 1_001) };
	let saved: Ask = serde_json::from_str(&serde_json::to_string(&known).unwrap()).unwrap();
	assert_eq!(saved, Ask { next_read: 0, ..known });
}

#[test]
fn another_transcript_is_read_from_its_start() {
	let key = key(Tool::Claude, S);
	let mut t = tracker(vec![Session { transcript: Some(LOG.to_owned()), ..named(Tool::Claude, S, "Alpha01", None) }]);
	let from = |path: &str, ts| Event { transcript_path: Some(path.to_owned()), ..ev("UserPromptSubmit", ts) };
	t.claude_read(&key, LOG, ClaudeRead { title: None, parent: None, read_to: 10, whole: true }, 0);
	feed(&mut t, Tool::Claude, false, vec![from(LOG, 20)]);
	assert_eq!(t.sessions[&key].title_offset, 10);
	feed(&mut t, Tool::Claude, false, vec![from("two.jsonl", 30)]);
	assert_eq!(
		t.names_due(NAME_REFRESH_MS).claude,
		[TranscriptDue { key, id: S.to_owned(), path: "two.jsonl".to_owned(), offset: 0, ended: false }]
	);
}

#[test]
fn a_title_read_from_a_transcript_since_replaced_is_not_used() {
	let mut t = tracker(vec![Session { transcript: Some("new.jsonl".to_owned()), ..named(Tool::Claude, S, "Alpha01", None) }]);
	let key = key(Tool::Claude, S);
	let titled = |title: &str| ClaudeRead { title: Some(title.to_owned()), parent: None, read_to: 70, whole: true };
	assert!(!t.claude_read(&key, "old.jsonl", titled("Old"), 5));
	assert_eq!((t.sessions[&key].label(), t.sessions[&key].title_offset, t.sessions[&key].name_checked), ("Alpha01".to_owned(), 0, 0));
	assert!(t.claude_read(&key, "new.jsonl", titled("New"), 5));
	assert_eq!((t.sessions[&key].label(), t.sessions[&key].title_offset, t.sessions[&key].name_checked), ("New".to_owned(), 70, 5));
}

#[test]
fn a_request_says_the_session_is_at_work_when_the_events_before_it_were_missed() {
	let key = key(Tool::Codex, S);
	let later = 1_001 + REVIEW_OVERDUE_MS;
	// OpenDeck was not running when the turn and its call started
	for before in [State::Done, State::Idle] {
		let mut t = tracker(vec![Session { state: before, ..thread() }]);
		feed(&mut t, Tool::Codex, true, vec![command_ask(1_001, 1)]);
		assert!(read_reviewer(&mut t, "t1", true));
		assert_eq!(state(&t, Tool::Codex, 4_000, true), State::Reviewing);
		assert_eq!(t.sessions[&key].shown(later, true), (State::Working, 1_001));
		// and the refresh key keeps it, though ChatGPT shows another thread
		assert!(t.sweep(later, true, &desktops(), &[], &[], Some(&[showing("Alpha01", "D2")])).is_empty());
	}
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
	assert!(views(&t, 31, false).is_empty());
	// a later event is the session being resumed
	feed(&mut t, Tool::Claude, false, vec![ev("UserPromptSubmit", 40)]);
	assert_eq!(state(&t, Tool::Claude, 41, false), State::Working);
	assert_eq!(live(&t), 1);
}

#[test]
fn a_resumed_session_still_knows_its_name_and_desktop() {
	let mut t = tracker(vec![named(Tool::Codex, S, "Beta01", Some("D5"))]);
	feed(&mut t, Tool::Codex, false, vec![ev("UserPromptSubmit", 10), ev("SessionEnd", 20)]);
	assert!(views(&t, 21, false).is_empty());
	// e.g. the app was restarted; no prompt has been typed yet
	feed(&mut t, Tool::Codex, false, vec![ev("SessionStart", 30)]);
	let views = views(&t, 31, false);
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
	assert!(!t.apply(Tool::Codex, sub, &[], &desktops(), false));
	assert_eq!(live(&t), 1);
}

// ---- desktops

#[test]
fn a_window_with_the_sessions_name_places_it() {
	let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", Some("D5"))]);
	assert!(place(&mut t, &[window("Alpha01", "D3"), window("Other", "D1")]));
	assert_eq!(t.sessions["Claude:a"].desktop.as_deref(), Some("D3"));
}

#[test]
fn a_window_with_the_apps_name_after_the_sessions_is_that_sessions() {
	// it places its session, also one with no desktop yet
	let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", None), named(Tool::Claude, S, "Child", Some("D1"))]);
	let front = window("Alpha01 — Claude", "D3");
	assert!(place(&mut t, std::slice::from_ref(&front)));
	assert_eq!(t.sessions["Claude:a"].desktop.as_deref(), Some("D3"));
	// a prompt another session gets while it is in front was not typed there
	t.apply(Tool::Claude, ev("UserPromptSubmit", 10), &[front], &desktops(), false);
	assert_eq!(t.sessions[&key(Tool::Claude, S)].desktop.as_deref(), Some("D1"));
	// and the refresh key does not take its session for closed
	let mut t = tracker(vec![done(Tool::Claude, "a", "Alpha01", Some("D3")), done(Tool::Claude, "b", "Closed", Some("D3"))]);
	assert_eq!(t.sweep(2_000, false, &desktops(), &[window("Alpha01 — Claude", "D3")], &[], None), vec!["Claude Closed"]);
}

/// A ChatGPT window showing the Codex thread `thread`.
fn showing(thread: &str, desktop: &str) -> WindowInfo {
	WindowInfo { process: "ChatGPT".to_owned(), title: thread.to_owned(), desktop: Some(desktop.to_owned()), hwnd: 0 }
}

#[test]
fn the_chatgpt_window_showing_a_thread_places_it_over_a_terminal() {
	// Bluebird, put on desktop 5 by a terminal that was in front
	let mut t = Tracker::default();
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[terminal("me@server: ~", "D5")], &desktops(), false);
	t.sessions.get_mut(&key(Tool::Codex, S)).unwrap().name = Some("Bluebird".to_owned());
	assert!(t.place_by_names(Tool::Codex, &[showing("Bluebird", "D2"), showing("Alpha01", "D3")], &desktops()));
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop.as_deref(), Some("D2"));
	// and only Codex sessions: a Claude session of that name stays
	let mut t = tracker(vec![named(Tool::Claude, "a", "Bluebird", Some("D9"))]);
	assert!(!t.place_by_names(Tool::Codex, &[showing("Bluebird", "D2")], &desktops()));
	assert_eq!(t.sessions["Claude:a"].desktop.as_deref(), Some("D9"));
}

#[test]
fn same_named_windows_on_different_desktops_place_nothing() {
	let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", Some("D5")), named(Tool::Claude, "b", "Alpha01", None)]);
	assert!(!place(&mut t, &[window("Alpha01", "D3"), window("Alpha01", "D5")]));
	assert_eq!(t.sessions["Claude:a"].desktop.as_deref(), Some("D5"));
	assert_eq!(t.sessions["Claude:b"].desktop, None);
}

#[test]
fn an_untitled_window_places_no_session() {
	let windows = [window("Alpha01", "D3"), window(CLAUDE_APP_TITLE, "D1")];
	// not even the only one without a window of its own: the window may be of
	// a session not heard of
	let placed = Session { desktop_from: Evidence::App, ..named(Tool::Claude, "a", "Alpha01", Some("D3")) };
	let mut t = tracker(vec![placed, named(Tool::Claude, "b", "Deck", None)]);
	assert!(!place(&mut t, &windows));
	assert_eq!(t.sessions["Claude:b"].desktop, None);
	// a prompt sent from it says that it is this one's
	let prompt = Event { session_id: "b".to_owned(), ..ev("UserPromptSubmit", 10) };
	t.apply(Tool::Claude, prompt, &windows[1..], &desktops(), false);
	assert_eq!(t.sessions["Claude:b"].desktop.as_deref(), Some("D1"));
}

#[test]
fn a_session_named_claude_is_not_placed_by_an_untitled_window() {
	let mut t = tracker(vec![named(Tool::Claude, "p", "parent", Some("D1")), child("Claude", "p", None)]);
	assert!(!place(&mut t, &[window(CLAUDE_APP_TITLE, "D2")]));
	assert_eq!(shown(&t, "Claude").by_parent.as_deref(), Some("parent"));
	// the app may say that it is that session's
	assert!(place(&mut t, &[window("Claude — Claude", "D3")]));
	assert_eq!(shown(&t, "Claude").desktop.as_deref(), Some("D3"));
	// the refresh key does not take it for closed while there is one
	let mut t = tracker(vec![done(Tool::Claude, "a", "Claude", Some("D1")), done(Tool::Claude, "b", "Closed", Some("D1"))]);
	assert_eq!(t.sweep(2_000, false, &desktops(), &[window(CLAUDE_APP_TITLE, "D2")], &[], None), vec!["Claude Closed"]);
}

#[test]
fn a_window_whose_name_two_sessions_have_places_only_one_already_placed() {
	// "b" is on no known desktop, or on one that is gone: the window may well
	// be the other's
	for before in [None, Some("gone")] {
		let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", Some("D2")), named(Tool::Claude, "b", "Alpha01", before)]);
		assert!(place(&mut t, &[at(5, window("Alpha01", "D3"))])); // it has moved
		assert_eq!((t.sessions["Claude:a"].desktop.as_deref(), t.sessions["Claude:a"].window), (Some("D3"), Some(5)));
		assert_eq!(t.sessions["Claude:b"].desktop.as_deref(), before);
	}
}

#[test]
fn a_hidden_session_still_has_its_window() {
	// the one to be hidden has a place, or nobody can tell whose the window is
	for (hidden, other) in [(Some("D3"), None), (Some("D3"), Some("gone")), (None, None)] {
		let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", hidden), named(Tool::Claude, "b", "Alpha01", other)]);
		place(&mut t, &[at(5, window(CLAUDE_APP_TITLE, "D3"))]);
		assert!(t.hide("Claude:a", 5).is_some());
		// whatever the window shows meanwhile, or when it was not to be seen
		// for a while; then also after a restart each time
		for restart in [false, true] {
			for title in ["Alpha01", "Other", "Alpha01", CLAUDE_APP_TITLE, "Alpha01"] {
				place(&mut t, &[at(5, window(title, "D3"))]);
				assert_eq!(t.sessions["Claude:b"].desktop.as_deref(), other, "{hidden:?}, {title}, {restart}");
				if restart {
					place(&mut t, &[]);
					t = restarted(t);
				}
			}
			t = restarted(t);
			assert_eq!(t.sessions["Claude:b"].desktop.as_deref(), other);
		}
		// a prompt tells
		let prompt = Event { session_id: "b".to_owned(), ..ev("UserPromptSubmit", 10) };
		t.apply(Tool::Claude, prompt, &[at(5, window("Alpha01", "D3"))], &desktops(), false);
		assert_eq!(t.sessions["Claude:b"].desktop.as_deref(), Some("D3"));
	}
	// once it is forgotten, one of that name is of the only one left
	let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", None), named(Tool::Claude, "b", "Alpha01", None)]);
	assert!(t.hide("Claude:a", 5).is_some());
	t.sessions.get_mut("Claude:b").unwrap().last = 100;
	assert!(!t.prune(5 + FORGET_MS));
	assert!(place(&mut t, &[at(5, window("Alpha01", "D3"))]));
	assert_eq!(t.sessions["Claude:b"].desktop.as_deref(), Some("D3"));
}

#[test]
fn a_prompt_moves_no_placed_session_to_a_window_of_a_namesake() {
	// two of a name, each in its own window; after a restart it is not known
	// that a prompt was typed there. The user went to the other one's window
	// right after sending the prompt.
	// Also when that name is what the app titles any window.
	for name in ["Alpha01", "Claude"] {
		let recent = [at(5, window(name, "D1")), at(6, window(name, "D2"))];
		let mut t = tracker(vec![
			Session { window: Some(5), ..named(Tool::Claude, "a", name, Some("D1")) },
			Session { window: Some(6), ..named(Tool::Claude, S, name, Some("D2")) },
		]);
		t.apply(Tool::Claude, ev("UserPromptSubmit", 10), &recent, &desktops(), false);
		let s = &t.sessions[&key(Tool::Claude, S)];
		assert_eq!((s.desktop.as_deref(), s.window), (Some("D2"), Some(6)));
	}
	// nor a Codex thread, placed or not
	for before in [None, Some("D2")] {
		let mut t = tracker(vec![named(Tool::Codex, "a", "Alpha01", Some("D1")), named(Tool::Codex, S, "Alpha01", before)]);
		t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[at(5, terminal("Alpha01", "D1"))], &desktops(), false);
		assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop.as_deref(), before);
	}
}

#[test]
fn a_prompt_places_a_session_whose_name_another_one_has() {
	let prompt = |ts| ev("UserPromptSubmit", ts);
	let id = key(Tool::Claude, S);
	let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", None), named(Tool::Claude, S, "Alpha01", None)]);
	// the window a prompt of the other one was typed into is that one's
	let first = Event { session_id: "a".to_owned(), ..prompt(5) };
	t.apply(Tool::Claude, first, &[at(5, window("Alpha01", "D2"))], &desktops(), false);
	assert_eq!(t.sessions["Claude:a"].desktop.as_deref(), Some("D2"));
	t.apply(Tool::Claude, prompt(10), &[at(5, window("Alpha01", "D2"))], &desktops(), false);
	assert_eq!(t.sessions[&id].desktop, None);
	t.apply(Tool::Claude, ev("Stop", 20), &[], &desktops(), false);
	// another window of that name is its own, also when the other one, whose
	// window shows something else by now, has been put there by the name
	let own = [at(5, window("Something", "D2")), at(6, window("Alpha01", "D4"))];
	place(&mut t, &own);
	assert_eq!((t.sessions["Claude:a"].window, t.sessions[&id].desktop.as_deref()), (Some(6), None));
	t.apply(Tool::Claude, prompt(30), &own[1..], &desktops(), false);
	assert_eq!((t.sessions[&id].desktop.as_deref(), t.sessions[&id].window), (Some("D4"), Some(6)));
}

#[test]
fn a_prompt_records_the_desktop_only_when_typed_there_now() {
	let prompt = |ts| ev("UserPromptSubmit", ts);
	let mut t = tracker(vec![named(Tool::Claude, "other", "Other", None)]);
	t.apply(Tool::Claude, prompt(10), &[window("Claude", "D1")], &desktops(), false);
	assert_eq!(t.sessions[&key(Tool::Claude, S)].desktop.as_deref(), Some("D1"));
	// delivered from the queue while the session is busy
	t.apply(Tool::Claude, prompt(20), &[window("Claude", "D2")], &desktops(), false);
	assert_eq!(t.sessions[&key(Tool::Claude, S)].desktop.as_deref(), Some("D1"));
	// another session's window is in front
	t.apply(Tool::Claude, ev("Stop", 30), &[], &desktops(), false);
	t.apply(Tool::Claude, prompt(40), &[window("Other", "D3")], &desktops(), false);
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
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[chatgpt("D2")], &desktops(), false);
	t.apply(Tool::Codex, ev("Stop", 20), &[], &desktops(), false);
	t.apply(Tool::Codex, ev("UserPromptSubmit", 30), &[terminal("me@server: ~", "D5")], &desktops(), false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop.as_deref(), Some("D2"));
	// its app still moves it
	t.apply(Tool::Codex, ev("Stop", 40), &[], &desktops(), false);
	t.apply(Tool::Codex, ev("UserPromptSubmit", 50), &[chatgpt("D4")], &desktops(), false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop.as_deref(), Some("D4"));
	// a session only ever seen in a terminal (a CLI) follows the terminal
	let mut t = Tracker::default();
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[terminal("codex", "D3")], &desktops(), false);
	t.apply(Tool::Codex, ev("Stop", 20), &[], &desktops(), false);
	t.apply(Tool::Codex, ev("UserPromptSubmit", 30), &[terminal("codex", "D6")], &desktops(), false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop.as_deref(), Some("D6"));
}

#[test]
fn codex_prompt_sent_while_busy_is_placed_but_claude_one_is_not() {
	// Codex takes a prompt in at once; Claude Code holds it until it is free
	for (tool, front, expected) in [(Tool::Codex, chatgpt("D2"), Some("D2")), (Tool::Claude, window("Claude", "D2"), None)] {
		let mut t = Tracker::default();
		let busy = self::tool("PreToolUse", 10, "w", 7);
		feed(&mut t, tool, false, vec![busy]);
		t.apply(tool, ev("UserPromptSubmit", 20), &[front], &desktops(), false);
		assert_eq!(t.sessions[&key(tool, S)].desktop.as_deref(), expected, "{tool:?}");
	}
}

#[test]
fn a_prompt_is_placed_by_a_window_it_could_have_been_typed_into() {
	// Codex's hook came after the user had clicked the Claude window:
	// the ChatGPT window that was in front just before is the one.
	let mut t = Tracker::default();
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[window("Beta01", "D2"), chatgpt("D5")], &desktops(), false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop.as_deref(), Some("D5"));
	// nothing it could have been typed into: not recorded
	let firefox = WindowInfo { process: "firefox".to_owned(), title: "x".to_owned(), desktop: Some("D1".to_owned()), hwnd: 0 };
	let mut t = Tracker::default();
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[firefox, window("Beta01", "D2")], &desktops(), false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].desktop, None);
}

#[test]
fn codex_borrows_the_same_named_claude_desktop() {
	let codex = named(Tool::Codex, "x", "Alpha01", None);
	let t = tracker(vec![codex.clone(), named(Tool::Claude, "a", "alpha01 ", Some("D3")), named(Tool::Claude, "b", "Alpha02", Some("D4"))]);
	assert_eq!(t.namesake_desktop(&codex).as_deref(), Some("D3"));
}

#[test]
fn codex_borrows_no_desktop_in_place_of_one_that_is_gone() {
	let desktop = |own: Option<&str>| {
		let t = tracker(vec![named(Tool::Codex, "x", "Alpha01", own), named(Tool::Claude, "a", "Alpha01", Some("D3"))]);
		views(&t, 0, false).into_iter().find(|v| v.tool == Tool::Codex).unwrap().desktop
	};
	assert_eq!(desktop(None).as_deref(), Some("D3"));
	assert_eq!(desktop(Some("gone")).as_deref(), Some("gone"));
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
	assert_eq!(t.sweep(2_000, false, &desktops(), &claude, &[], None), vec!["Claude Closed"]);
	assert_eq!(live(&t), 2);
	// pressing again finds nothing more
	assert!(t.sweep(2_001, false, &desktops(), &claude, &[], None).is_empty());
}

#[test]
fn refresh_keeps_claude_sessions_an_untitled_window_may_be_of() {
	let untitled = |desktop| at(5, window(CLAUDE_APP_TITLE, desktop));
	// as the refresh key does: the periodic check, then the sweep
	let refresh = |t: &mut Tracker, claude: &[WindowInfo]| {
		place(t, claude);
		let mut gone = t.sweep(2_000, false, &desktops(), claude, &[], None);
		gone.sort();
		gone
	};
	// the window that placed it has moved to another desktop
	let placed = Session { window: Some(5), ..done(Tool::Claude, "a", "Deck", Some("D1")) };
	let mut t = tracker(vec![placed.clone(), done(Tool::Claude, "b", "Closed", Some("D4"))]);
	assert_eq!(refresh(&mut t, &[untitled("D3")]), vec!["Claude Closed"]);
	// also when it moved between the two
	let mut t = tracker(vec![placed.clone()]);
	assert!(t.sweep(2_000, false, &desktops(), &[untitled("D3")], &[], None).is_empty());
	// but not one that has the handle of the terminal it was in
	let terminal = Session { desktop_from: Evidence::Terminal, ..placed.clone() };
	assert_eq!(refresh(&mut tracker(vec![terminal]), &[untitled("D3")]), vec!["Claude Deck"]);
	// or shows another session by now
	let mut t = tracker(vec![placed, done(Tool::Claude, "b", "Other", Some("D1"))]);
	assert_eq!(refresh(&mut t, &[at(5, window("Other", "D1"))]), vec!["Claude Deck"]);
	// not placed by any window, or on a desktop that is gone: any may be its
	// own, however many there are, and however many such sessions, one of them
	// with no name, waiting for an approval, heard of before or after the check
	let windows = [untitled("D3"), at(6, window(CLAUDE_APP_TITLE, "D4")), window("Alpha01", "D1")];
	for asked_first in [true, false] {
		let mut t = tracker(vec![
			done(Tool::Claude, "a", "Deck", None),
			done(Tool::Claude, "b", "Alpha01", Some("D1")),
			done(Tool::Claude, "c", "Child", Some("gone")),
		]);
		if !asked_first {
			place(&mut t, &windows[1..]);
		}
		feed(&mut t, Tool::Claude, false, vec![ask(1_500, 1)]);
		assert!(refresh(&mut t, &windows[1..]).is_empty());
		t = restarted(t);
		assert!(refresh(&mut t, &windows).is_empty());
		// that places neither, and they go when the last one does
		assert_eq!((t.sessions["Claude:a"].desktop.as_deref(), t.sessions["Claude:a"].window), (None, None));
		assert_eq!(refresh(&mut t, &windows[2..]), vec!["Claude Child", "Claude Deck"]);
	}
}

#[test]
fn an_untitled_window_does_not_take_the_place_of_the_one_a_session_was_placed_by() {
	// the parent runs in a terminal; the only untitled window is another's
	for desktop in ["D1", "D2"] {
		let mut t = tracker(vec![named(Tool::Claude, S, "parent", None), child("c", S, None)]);
		let typed_in = at(7, terminal("me@pc", "D1"));
		t.apply(Tool::Claude, ev("UserPromptSubmit", 10), std::slice::from_ref(&typed_in), &desktops(), false);
		let windows = [at(5, window(CLAUDE_APP_TITLE, desktop))];
		place(&mut t, &windows);
		let view = shown(&t, "c");
		assert_eq!((view.by_parent.as_deref(), view.desktop.as_deref(), view.window), (Some("parent"), Some("D1"), Some(7)));
		// and a press of the child brings that one
		assert_eq!(pick_window(&view, "D1", Some(&typed_in), &windows), Some(7));
	}
}

#[test]
fn another_window_on_the_same_desktop_is_news_too() {
	// it has to be saved: after a restart, it may be titled just "Claude"
	for tool in [Tool::Claude, Tool::Codex] {
		let shows = |hwnd| [at(hwnd, if tool == Tool::Claude { window("Alpha01", "D1") } else { showing("Alpha01", "D1") })];
		let mut t = tracker(vec![Session { window: Some(5), ..named(tool, S, "Alpha01", Some("D1")) }]);
		assert!(t.place_by_names(tool, &shows(6), &desktops()));
		assert_eq!(t.sessions[&key(tool, S)].window, Some(6));
		assert!(!t.place_by_names(tool, &shows(6), &desktops()));
	}
}

#[test]
fn refresh_keeps_a_session_next_to_one_named_claude() {
	// the untitled window may be of either
	let windows = [at(5, window(CLAUDE_APP_TITLE, "D3"))];
	let mut t = tracker(vec![done(Tool::Claude, "a", "Claude", None), done(Tool::Claude, "b", "Deck", None)]);
	place(&mut t, &windows);
	assert!(t.sweep(2_000, false, &desktops(), &windows, &[], None).is_empty());
	assert!(t.sessions.values().all(|s| s.desktop.is_none()));
}

#[test]
fn a_session_cleared_by_mistake_comes_back_with_its_desktop() {
	let mut t = tracker(vec![done(Tool::Codex, S, "Here", Some("D4"))]);
	assert_eq!(t.sweep(2_000, false, &desktops(), &[], &[], None).len(), 1);
	assert!(views(&t, 2_001, false).is_empty());
	feed(&mut t, Tool::Codex, false, vec![tool("PreToolUse", 3_000, "a", 1)]);
	let views = views(&t, 3_001, false);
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
	assert!(t.sweep(2_000, false, &desktops(), &[], &[], Some(&[])).is_empty());
	// working with no sign of life for long enough is fair game
	assert_eq!(t.sweep(1_500 + STALE_MS + 1, false, &desktops(), &[], &[], Some(&[])).len(), 1);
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
	t.apply(Tool::Claude, ev("UserPromptSubmit", 30), &[terminal("me@server: ~", "D5")], &desktops(), false);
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
	let labels = |t: &Tracker, now| views(t, now, false).into_iter().map(|v| v.label).collect::<Vec<_>>();
	assert_eq!(labels(&t, 21), vec!["Other"]);
	// hiding it again, or a session that is not there, does nothing
	assert_eq!(t.hide(&key(Tool::Claude, "a"), 22), None);
	assert_eq!(t.hide("Claude:nope", 22), None);
	// it comes back as soon as it does something
	feed(&mut t, Tool::Claude, false, vec![Event { session_id: "a".to_owned(), ..ev("UserPromptSubmit", 30) }]);
	let back = views(&t, 31, false).into_iter().find(|v| v.label == "Old tab").unwrap();
	assert_eq!((back.state, back.desktop.as_deref()), (State::Working, Some("D1")));
}

#[test]
fn the_details_say_what_placed_it_what_runs_in_the_background_and_when_it_last_acted() {
	let mut t = tracker(vec![Session { cwd: Some(r"C:\src\notes-app".to_owned()), ..named(Tool::Claude, S, "NotesApp", None) }]);
	t.apply(Tool::Claude, ev("UserPromptSubmit", 10), &[window("NotesApp", "D1")], &desktops(), false);
	feed(&mut t, Tool::Claude, false, vec![stop_with(20, &[("monitor", "running"), ("shell", "running")])]);
	let view = views(&t, 30, false).remove(0);
	assert_eq!(view.id, key(Tool::Claude, S));
	let d = view.detail;
	assert_eq!((d.folder.as_deref(), d.placed_by, d.asks, d.last), (Some("notes-app"), "App window", 0, 20));
	assert_eq!(d.background, vec!["monitor", "shell"]);
	// once it is back at work, there is no background work to show
	feed(&mut t, Tool::Claude, false, vec![ev("UserPromptSubmit", 40)]);
	assert!(views(&t, 41, false)[0].detail.background.is_empty());
}

#[test]
fn background_work_never_looks_stalled_and_refresh_keeps_it() {
	let mut t = tracker(vec![named(Tool::Claude, "b", "Build", Some("D2"))]);
	feed(&mut t, Tool::Claude, false, vec![Event { session_id: "b".to_owned(), ..stop_with(1_000, &[("shell", "running")]) }]);
	let later = 1_000 + 2 * STALE_MS;
	let view = views(&t, later, false).into_iter().find(|v| v.label == "Build").unwrap();
	assert_eq!((view.state, view.stale), (State::Background, false));
	// no window shows it (e.g. it runs in a terminal), and still it stays
	assert!(t.sweep(later, false, &desktops(), &[], &[], Some(&[])).is_empty());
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
	assert_eq!(t.sweep(2_000, false, &desktops(), &[], &[chatgpt("D1"), chatgpt("D3")], Some(&threads)), vec!["Codex Schedule"]);
	assert_eq!(live(&t), 2);
}

#[test]
fn without_the_threads_refresh_judges_codex_by_its_desktop_or_by_quiet_time() {
	let mut t = tracker(vec![
		done(Tool::Codex, "a", "Here", Some("D3")),
		done(Tool::Codex, "b", "WindowGone", Some("D4")),
		done(Tool::Codex, "c", "NoDesktop", None),
	]);
	assert_eq!(t.sweep(2_000, false, &desktops(), &[], &[chatgpt("D3")], None), vec!["Codex WindowGone"]);
	assert_eq!(t.sweep(1_000 + SWEEP_IDLE_MS + 1, false, &desktops(), &[], &[chatgpt("D3")], None), vec!["Codex NoDesktop"]);
	assert_eq!(live(&t), 1);
}

/// `w` with window handle `hwnd`.
fn at(hwnd: isize, w: WindowInfo) -> WindowInfo {
	WindowInfo { hwnd, ..w }
}

#[test]
fn a_session_remembers_the_window_that_placed_it() {
	let mut t = Tracker::default();
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[at(7, terminal("codex", "D3"))], &desktops(), false);
	assert_eq!(t.sessions[&key(Tool::Codex, S)].window, Some(7));
	// a weaker window does not replace the app's
	t.apply(Tool::Codex, ev("Stop", 20), &[], &desktops(), false);
	t.apply(Tool::Codex, ev("UserPromptSubmit", 30), &[at(8, chatgpt("D3"))], &desktops(), false);
	t.apply(Tool::Codex, ev("Stop", 40), &[], &desktops(), false);
	t.apply(Tool::Codex, ev("UserPromptSubmit", 50), &[at(9, terminal("codex", "D3"))], &desktops(), false);
	let s = &t.sessions[&key(Tool::Codex, S)];
	assert_eq!((s.desktop.as_deref(), s.window), (Some("D3"), Some(8)));
	// the app window named after it, found later, is remembered too
	let mut t = tracker(vec![named(Tool::Claude, "a", "alpha", None)]);
	assert!(place(&mut t, &[at(5, window("alpha", "D1"))]));
	assert_eq!(t.sessions[&key(Tool::Claude, "a")].window, Some(5));
}

// ---- sessions started by another one

/// Session `id` started by `parent`, its own desktop as given.
fn child(id: &str, parent: &str, desktop: Option<&str>) -> Session {
	Session { parent: Some(parent.to_owned()), ..named(Tool::Claude, id, id, desktop) }
}

fn shown(t: &Tracker, id: &str) -> View {
	views(t, 0, false).into_iter().find(|v| v.id == key(Tool::Claude, id)).unwrap()
}

#[test]
fn a_session_with_no_place_of_its_own_borrows_that_of_the_one_that_started_it() {
	let parent = Session { window: Some(7), ..named(Tool::Claude, "p", "parent", Some("D1")) };
	let mut t = tracker(vec![parent, child("c", "p", None)]);
	let view = shown(&t, "c");
	assert_eq!((view.desktop.as_deref(), view.window, view.by_parent.as_deref()), (Some("D1"), Some(7), Some("parent")));
	assert_eq!(view.detail.placed_by, "Parent session");
	// it follows the parent, and is not recorded as its own
	place(&mut t, &[window("parent", "D2")]);
	assert_eq!(shown(&t, "c").desktop.as_deref(), Some("D2"));
	assert_eq!(t.sessions[&key(Tool::Claude, "c")].desktop, None);
	// its own window says better
	place(&mut t, &[window("parent", "D2"), window("c", "D3")]);
	let view = shown(&t, "c");
	assert_eq!((view.desktop.as_deref(), view.by_parent, view.detail.placed_by), (Some("D3"), None, "App window"));
}

#[test]
fn the_nearest_one_above_with_a_place_counts() {
	let t = tracker(vec![
		named(Tool::Claude, "p", "parent", Some("D1")),
		child("c", "p", None),
		child("g", "c", None),
		child("placed", "p", Some("D2")),
		child("h", "placed", None),
	]);
	assert_eq!(shown(&t, "g").desktop.as_deref(), Some("D1"));
	assert_eq!(shown(&t, "h").desktop.as_deref(), Some("D2"));
}

#[test]
fn a_place_on_a_desktop_that_is_gone_is_passed_over() {
	let mut t = tracker(vec![named(Tool::Claude, "g", "grand", Some("D1")), child("p", "g", Some("gone")), child("c", "p", None)]);
	for id in ["c", "p"] {
		let view = shown(&t, id); // "p": its own recorded desktop is the one gone
		assert_eq!((view.desktop.as_deref(), view.by_parent.as_deref()), (Some("D1"), Some("grand")), "{id}");
	}
	// what is recorded stays: should that desktop be there after all, it counts
	assert_eq!(t.sessions[&key(Tool::Claude, "p")].desktop.as_deref(), Some("gone"));
	// and with none above that is still there, it is not known
	t.sessions.get_mut(&key(Tool::Claude, "g")).unwrap().desktop = Some("gone too".to_owned());
	assert_eq!((shown(&t, "c").desktop, shown(&t, "c").by_parent), (None, None));
	assert_eq!(shown(&t, "p").by_parent, None);
}

#[test]
fn a_place_is_found_however_far_above() {
	let mut list = vec![named(Tool::Claude, "0", "first", Some("D1"))];
	list.extend((1..=20).map(|i| child(&i.to_string(), &(i - 1).to_string(), None)));
	assert_eq!(shown(&tracker(list), "20").by_parent.as_deref(), Some("first"));
}

#[test]
fn with_no_place_above_the_desktop_stays_unknown() {
	// the parent not known here, or without a place itself; and no endless
	// search should two name each other
	let t = tracker(vec![child("c", "gone", None), child("a", "b", None), child("b", "a", None)]);
	for id in ["c", "a", "b"] {
		let view = shown(&t, id);
		assert_eq!((view.desktop, view.by_parent, view.detail.placed_by), (None, None, "Unknown"), "{id}");
	}
}

#[test]
fn a_child_goes_where_the_window_of_its_hidden_parent_goes() {
	let mut t = tracker(vec![named(Tool::Claude, "p", "parent", Some("D1")), child("c", "p", None)]);
	place(&mut t, &[at(1, window("parent", "D1"))]);
	assert!(t.hide("Claude:p", 5).is_some());
	// moved, then opened again elsewhere
	for (hwnd, desktop) in [(1, "D2"), (2, "D3")] {
		let windows = [at(4, window("child", "D1")), at(hwnd, window("parent", desktop))];
		assert!(place(&mut t, &windows));
		let view = shown(&t, "c");
		assert_eq!((view.desktop.as_deref(), view.by_parent.as_deref(), view.window), (Some(desktop), Some("parent"), Some(hwnd)));
		assert_eq!(pick_window(&view, desktop, Some(&windows[1]), &windows), Some(hwnd));
	}
	assert!(views(&t, 10, false).iter().all(|v| v.id != "Claude:p")); // still hidden
	// not where the window may be another's, or that of no session
	assert!(!place(&mut t, &[at(3, window(CLAUDE_APP_TITLE, "D4"))]));
	t.sessions.insert("Claude:b".to_owned(), named(Tool::Claude, "b", "parent", Some("D5")));
	place(&mut t, &[at(3, window("parent", "D5"))]);
	assert_eq!(shown(&t, "c").desktop.as_deref(), Some("D3"));
	// nor any that has ended and has none left above which it stands
	t.sessions.remove("Claude:b");
	assert!(t.hide("Claude:c", 20).is_some());
	assert!(!place(&mut t, &[at(3, window("parent", "D5"))]));
}

#[test]
fn a_jump_to_a_child_brings_its_parents_window_and_not_a_namesakes() {
	let prompt = |ts| Event { session_id: "p".to_owned(), ..ev("UserPromptSubmit", ts) };
	let own = at(1, window("parent", "D1"));
	// another session's, in front of it
	let windows = [at(2, window("parent", "D1")), own.clone()];
	for (hidden, namesake) in [(false, false), (false, true), (true, false), (true, true)] {
		let mut t = tracker(vec![named(Tool::Claude, "p", "parent", None), child("c", "p", None)]);
		assert!(t.apply(Tool::Claude, prompt(10), std::slice::from_ref(&own), &desktops(), false));
		if hidden {
			assert!(t.hide("Claude:p", 20).is_some());
		}
		if namesake {
			t.sessions.insert("Claude:b".to_owned(), named(Tool::Claude, "b", "parent", Some("D1")));
		}
		place(&mut t, &windows);
		let view = shown(&t, "c");
		assert_eq!((view.desktop.as_deref(), view.window), (Some("D1"), Some(1)), "{hidden} {namesake}");
		assert_eq!(pick_window(&view, "D1", Some(&own), &windows), Some(1));
		assert!(t.sessions["Claude:p"].typed_in);
		// once it has closed, the other is all there is with that name
		assert_eq!(pick_window(&view, "D1", None, &windows[..1]), Some(2));
	}
}

#[test]
fn a_parent_is_not_taken_to_the_desktop_of_a_namesake() {
	let own = at(1, window("parent", "D1"));
	let others = at(2, window("parent", "D2"));
	let in_window = |id: &str, desktop: &str, hwnd| Session { window: Some(hwnd), ..named(Tool::Claude, id, "parent", Some(desktop)) };
	let start = |b: Session| tracker(vec![in_window("p", "D1", 1), b, child("c", "p", None)]);
	let where_to = |t: &Tracker| {
		let view = shown(t, "c");
		(view.desktop.unwrap(), view.window)
	};
	// its window has no name for a while, shows another session, or is closed
	let gone: [&[WindowInfo]; 3] = [&[at(1, window("Claude", "D1"))], &[at(1, window("Other", "D1"))], &[]];
	for (n, now) in gone.into_iter().enumerate() {
		let mut t = start(in_window("b", "D2", 2));
		let windows = [now, std::slice::from_ref(&others)].concat();
		place(&mut t, &windows);
		assert_eq!(where_to(&t), ("D1".to_owned(), Some(1)), "{n}");
		let mut t = restarted(t);
		place(&mut t, &windows);
		place(&mut t, &[others.clone(), own.clone()]);
		assert_eq!(where_to(&t), ("D1".to_owned(), Some(1)), "{n}");
	}
	// nor to that of one whose window is not known yet
	let mut t = start(named(Tool::Claude, "b", "parent", None));
	place(&mut t, &[at(1, window("Claude", "D1")), others.clone()]);
	assert_eq!(where_to(&t), ("D1".to_owned(), Some(1)));
	// but it goes along with its own window, and to a new one that is nobody's
	place(&mut t, &[at(1, window("parent", "D3"))]);
	assert_eq!(where_to(&t), ("D3".to_owned(), Some(1)));
	place(&mut t, &[at(5, window("parent", "D4"))]);
	assert_eq!(where_to(&t), ("D4".to_owned(), Some(5)));
	// with no other of its name, a window with it is its own
	t.sessions.remove("Claude:b");
	place(&mut t, &[at(5, window("Claude", "D4")), at(6, window("parent", "D5"))]);
	assert_eq!(where_to(&t), ("D5".to_owned(), Some(6)));
}

#[test]
fn a_parent_with_a_namesake_goes_along_with_its_own_window() {
	let in_window = |id: &str, desktop: &str, hwnd| Session { window: Some(hwnd), ..named(Tool::Claude, id, "parent", Some(desktop)) };
	let start = |desktop: &str| tracker(vec![in_window("p", desktop, 1), in_window("b", "D2", 2), child("c", "p", None)]);
	let others = at(2, window("parent", "D2"));
	let where_to = |t: &Tracker| {
		let view = shown(t, "c");
		(view.desktop.unwrap(), view.window)
	};
	// moved while the other's stays open, also after it was hidden by hand, or
	// with the desktop it was on gone
	for (hidden, before) in [(false, "D1"), (true, "D1"), (false, "gone")] {
		let mut t = start(before);
		if hidden {
			assert!(t.hide("Claude:p", 20).is_some());
		}
		assert!(place(&mut t, &[others.clone(), at(1, window("parent", "D3"))]));
		assert_eq!(where_to(&t), ("D3".to_owned(), Some(1)), "{hidden} {before}");
		assert_eq!(t.sessions["Claude:b"].desktop.as_deref(), Some("D2"));
	}
	// a prompt typed into it is not taken for one typed into a window that was
	// in front before
	let mut t = start("D1");
	place(&mut t, &[others.clone(), at(1, window("parent", "D1"))]);
	let prompt = Event { session_id: "p".to_owned(), ..ev("UserPromptSubmit", 10) };
	let recent = [at(1, window("parent", "D1")), at(7, window("Claude", "D5"))];
	t.apply(Tool::Claude, prompt, &recent, &desktops(), false);
	assert_eq!(where_to(&t), ("D1".to_owned(), Some(1)));
	// nor, the other's window being in front by now, for one typed into that:
	// the other hidden, or its window without its name for a while
	for hidden in [true, false] {
		for since in [false, true] {
			let mut t = start("D1");
			let its = at(1, window("parent", "D1"));
			let other = at(2, window(if hidden { "parent" } else { "Claude" }, "D2"));
			place(&mut t, &[others.clone(), its.clone()]);
			if hidden {
				assert!(t.hide("Claude:b", 5).is_some());
			}
			if since {
				t = restarted(t);
				place(&mut t, &[other.clone(), its.clone()]);
			}
			let prompt = |ts| Event { session_id: "p".to_owned(), ..ev("UserPromptSubmit", ts) };
			t.apply(Tool::Claude, prompt(10), &[other.clone(), its.clone()], &desktops(), false);
			place(&mut t, &[others.clone(), its.clone()]);
			assert_eq!(where_to(&t), ("D1".to_owned(), Some(1)), "{hidden} {since}");
			// also when only the other's was in front
			let mut t = if since { restarted(t) } else { t };
			place(&mut t, &[others.clone(), its.clone()]);
			t.apply(Tool::Claude, Event { session_id: "p".to_owned(), ..ev("Stop", 11) }, &[], &desktops(), false);
			t.apply(Tool::Claude, prompt(12), std::slice::from_ref(&other), &desktops(), false);
			place(&mut t, &[others.clone(), its]);
			assert_eq!(where_to(&t), ("D1".to_owned(), Some(1)), "{hidden} {since}");
		}
	}
	// also when it was only its name that placed it, and nothing the other
	{
		let named = |id: &str| named(Tool::Claude, id, "parent", None);
		let mut t = tracker(vec![named("p"), child("c", "p", None)]);
		let its = at(1, window("parent", "D1"));
		place(&mut t, std::slice::from_ref(&its));
		t.sessions.insert("Claude:b".to_owned(), named("b"));
		assert!(t.hide("Claude:b", 5).is_some());
		for (ts, recent) in [(10, &others), (20, &its), (30, &others)] {
			place(&mut t, &[others.clone(), its.clone()]);
			t.apply(Tool::Claude, Event { session_id: "p".to_owned(), ..ev("Stop", ts - 1) }, &[], &desktops(), false);
			let prompt = Event { session_id: "p".to_owned(), ..ev("UserPromptSubmit", ts) };
			t.apply(Tool::Claude, prompt, std::slice::from_ref(recent), &desktops(), false);
			assert_eq!(where_to(&t), ("D1".to_owned(), Some(1)));
		}
	}
	// its own that moved shows with the next prompt, also with no name for a
	// while; and so does another once its own is gone, and is kept then
	{
		let mut t = start("D1");
		assert!(t.hide("Claude:b", 5).is_some());
		let sent = |t: &mut Tracker, ts, w: &WindowInfo| {
			t.apply(Tool::Claude, Event { session_id: "p".to_owned(), ..ev("Stop", ts - 1) }, &[], &desktops(), false);
			let prompt = Event { session_id: "p".to_owned(), ..ev("UserPromptSubmit", ts) };
			t.apply(Tool::Claude, prompt, std::slice::from_ref(w), &desktops(), false);
			where_to(t)
		};
		assert_eq!(sent(&mut t, 10, &at(1, window("Claude", "D3"))), ("D3".to_owned(), Some(1)));
		place(&mut t, std::slice::from_ref(&others));
		assert_eq!(sent(&mut t, 20, &at(5, window("Claude", "D4"))), ("D4".to_owned(), Some(5)));
		assert_eq!(sent(&mut t, 30, &others), ("D4".to_owned(), Some(5)));
	}
	// opened again in the window of the other: that shows once the other is
	// hidden and a prompt is sent (the README says so)
	let its = |hook, ts| Event { session_id: "p".to_owned(), ..ev(hook, ts) };
	for (ts, hidden, desktop) in [(20, false, "D1"), (40, true, "D2")] {
		assert_eq!(hidden, hidden && t.hide("Claude:b", 30).is_some());
		t.apply(Tool::Claude, its("Stop", ts - 1), &[], &desktops(), false);
		t.apply(Tool::Claude, its("UserPromptSubmit", ts), std::slice::from_ref(&others), &desktops(), false);
		place(&mut t, std::slice::from_ref(&others));
		assert_eq!(where_to(&t).0, desktop, "{hidden}");
	}
}

#[test]
fn a_child_goes_where_its_parents_window_goes_while_that_has_no_name() {
	for namesake in [true, false] {
		let parent = Session { window: Some(1), ..named(Tool::Claude, "p", "parent", Some("D1")) };
		let other = Session { window: Some(2), ..named(Tool::Claude, "b", if namesake { "parent" } else { "other" }, Some("D2")) };
		let title = other.name.clone().unwrap();
		let mut t = tracker(vec![parent, other, child("c", "p", None)]);
		assert!(place(&mut t, &[at(2, window(&title, "D2")), at(1, window("Claude", "D3"))]));
		let view = shown(&t, "c");
		assert_eq!((view.desktop.as_deref(), view.window), (Some("D3"), Some(1)), "{namesake}");
		assert_eq!(t.sessions["Claude:b"].desktop.as_deref(), Some("D2"));
		// one it has not been placed by is still nobody's
		place(&mut t, &[at(2, window(&title, "D2")), at(3, window("Claude", "D4"))]);
		assert_eq!(shown(&t, "c").desktop.as_deref(), Some("D3"), "{namesake}");
	}
}

/// Its window is open, whether or not Windows says for once on which desktop.
#[test]
fn a_parent_keeps_its_window_while_the_desktop_of_that_cannot_be_told() {
	let parent = Session { window: Some(1), ..named(Tool::Claude, "p", "parent", Some("D1")) };
	let unread = |title| WindowInfo { desktop: None, ..at(1, window(title, "D1")) };
	let other = at(2, window("parent", "D2"));
	for title in ["Claude", "parent"] {
		let mut t = tracker(vec![parent.clone(), named(Tool::Claude, "b", "parent", None), child("c", "p", None)]);
		assert!(!place(&mut t, &[other.clone(), unread(title)]));
		assert_eq!((shown(&t, "c").desktop.as_deref(), shown(&t, "c").window), (Some("D1"), Some(1)), "{title}");
		assert!(place(&mut t, &[other.clone(), at(1, window(title, "D3"))]));
		assert_eq!((shown(&t, "c").desktop.as_deref(), shown(&t, "c").window), (Some("D3"), Some(1)), "{title}");
	}
}

#[test]
fn a_child_goes_where_the_window_of_a_parent_with_no_name_goes() {
	let mut t = tracker(vec![Session::new(Tool::Claude, "p", 0), child("c", "p", None)]);
	let prompt = Event { session_id: "p".to_owned(), ..ev("UserPromptSubmit", 10) };
	t.apply(Tool::Claude, prompt, &[at(1, window("Claude", "D1"))], &desktops(), false);
	assert_eq!(shown(&t, "c").desktop.as_deref(), Some("D1"));
	assert!(place(&mut t, &[at(2, window("Claude", "D2")), at(1, window("Claude", "D3"))]));
	assert_eq!((shown(&t, "c").desktop.as_deref(), shown(&t, "c").window), (Some("D3"), Some(1)));
	// once it shows something else, it is nobody's
	assert!(!place(&mut t, &[at(1, window("Other", "D4")), at(2, window("Claude", "D2"))]));
	assert_eq!(shown(&t, "c").desktop.as_deref(), Some("D3"));
}

/// Claude Code starts turns itself, too, as for a message of another session:
/// the window in front then says nothing. Of a session another one started,
/// only a window of the app with its name does.
#[test]
fn only_a_window_with_its_name_shows_where_a_started_session_is() {
	let event = |id: &str, hook, ts| Event { session_id: id.to_owned(), ..ev(hook, ts) };
	let read =
		|parent: Option<&str>| ClaudeRead { title: Some("child".to_owned()), parent: parent.map(str::to_owned), read_to: 9, whole: true };
	let its = at(1, window("parent", "D1"));
	let parent = || Session { window: Some(1), ..named(Tool::Claude, "p", "parent", Some("D1")) };
	let started = || Session { transcript: Some("c.jsonl".to_owned()), ..named(Tool::Claude, "c", "child", None) };
	let prompt = |t: &mut Tracker, ts, front: &WindowInfo| {
		t.apply(Tool::Claude, event("c", "Stop", ts), &[], &desktops(), false);
		t.apply(Tool::Claude, event("c", "UserPromptSubmit", ts + 1), std::slice::from_ref(front), &desktops(), false);
	};
	let where_to = |t: &Tracker| {
		let view = shown(t, "c");
		(view.desktop, view.by_parent)
	};
	let on = |desktop: &str| (Some(desktop.to_owned()), None);
	let guess = (Some("D1".to_owned()), Some("parent".to_owned()));
	let own = at(7, window("child", "D3"));
	let unknown = (None, None);
	let fronts =
		[at(2, window("Claude", "D2")), at(3, window("Somebody", "D2")), at(4, terminal("me@pc", "D2")), at(5, terminal("child", "D2"))];
	for front in &fronts {
		let windows = [front.clone(), its.clone()];
		// a prompt before it is known that another one started it, and after
		let mut t = tracker(vec![parent(), started()]);
		prompt(&mut t, 10, front);
		t.claude_read("Claude:c", "c.jsonl", read(Some("p")), 11);
		assert!(place(&mut t, &windows));
		assert_eq!((where_to(&t), t.sessions["Claude:c"].window), (guess.clone(), None), "{front:?}");
		assert_eq!(t.sessions["Claude:c"].desktop_from, Evidence::Unknown);
		prompt(&mut t, 20, front);
		assert_eq!(where_to(&t), guess, "{front:?}");
		assert!(!place(&mut t, &windows));
		// its own window: by a prompt, or just open; kept once that has closed
		for by_prompt in [true, false] {
			let mut t = restarted(tracker(t.sessions.values().cloned().collect()));
			if by_prompt {
				prompt(&mut t, 30, &own);
			} else {
				place(&mut t, &[front.clone(), own.clone()]);
			}
			assert_eq!(where_to(&t), on("D3"));
			assert!(!place(&mut t, &windows));
			prompt(&mut t, 40, front);
			assert_eq!(where_to(&t), on("D3"), "{front:?}");
			// that its window had its name is not saved: after a restart, only
			// if it has now
			let saved = || tracker(t.sessions.values().cloned().collect());
			let mut open = restarted(saved());
			assert!(!place(&mut open, &[front.clone(), its.clone(), own.clone()]));
			assert_eq!(where_to(&open), on("D3"), "{front:?}");
			let mut closed = restarted(saved());
			assert!(place(&mut closed, &windows));
			assert_eq!(where_to(&closed), guess, "{front:?}");
		}
		// nor by a prompt when it cannot be told which one started it, from the
		// first time it is read, and after a restart
		// (nor is that a session with no id, if there is one)
		let mut t = tracker(vec![parent(), started(), named(Tool::Claude, "", "nobody", Some("D5"))]);
		prompt(&mut t, 10, front);
		t.claude_read("Claude:c", "c.jsonl", read(Some("")), 11);
		assert!(place(&mut t, &windows));
		assert_eq!(where_to(&t), unknown, "{front:?}");
		prompt(&mut t, 20, front);
		assert_eq!(where_to(&t), unknown, "{front:?}");
		let mut t = restarted(t);
		prompt(&mut t, 30, front);
		place(&mut t, &windows);
		assert_eq!(where_to(&t), unknown, "{front:?}");
		prompt(&mut t, 40, &own);
		assert_eq!(where_to(&t), on("D3"), "{front:?}");
		// one that no other started goes by any window it may be typed into
		let mut t = tracker(vec![parent(), started()]);
		prompt(&mut t, 10, front);
		t.claude_read("Claude:c", "c.jsonl", read(None), 11);
		place(&mut t, &windows);
		assert_eq!(where_to(&t), on("D2"), "{front:?}");
		// saved with a wrong place, the one that started it known or not. An
		// untitled window may be its own, but that is known once it has its name
		for known in [Some("p"), None] {
			let from = if front.process == "claude" { Evidence::App } else { Evidence::Terminal };
			let wrong = Session {
				parent: known.map(str::to_owned),
				desktop: Some("D2".to_owned()),
				window: Some(front.hwnd),
				desktop_from: from,
				..started()
			};
			let mut t = restarted(tracker(vec![parent(), wrong]));
			t.claude_read("Claude:c", "c.jsonl", read(Some("p")), 11);
			place(&mut t, &windows);
			assert_eq!(where_to(&t), guess, "{front:?}");
			prompt(&mut t, 20, front);
			assert_eq!(where_to(&t), guess, "{front:?}");
			assert_eq!(t.sessions["Claude:c"].window, (front.title == "Claude").then_some(front.hwnd));
			place(&mut t, &[its.clone(), at(2, window("Somebody", "D2"))]);
			assert_eq!((where_to(&t), t.sessions["Claude:c"].window), (guess.clone(), None), "{front:?}");
		}
	}
	// its own window goes on being that with no name for a while, prompts and all
	let mut t = tracker(vec![parent(), Session { parent: Some("p".to_owned()), ..started() }]);
	prompt(&mut t, 10, &own);
	for (ts, desktop) in [(20, "D4"), (30, "D5")] {
		let untitled = at(7, window("Claude", desktop));
		prompt(&mut t, ts, &untitled);
		place(&mut t, &[untitled, its.clone()]);
		assert_eq!(where_to(&t), on(desktop));
	}
	// named "Claude", which every untitled window seems to be
	let mut t = tracker(vec![parent(), Session { parent: Some("p".to_owned()), ..named(Tool::Claude, "c", "Claude", None) }]);
	prompt(&mut t, 10, &fronts[0]);
	place(&mut t, &[fronts[0].clone(), its.clone()]);
	assert_eq!(where_to(&t), guess);
	// the format has changed, and which one started it cannot be read any
	// more: "?", and a prompt from anywhere changes nothing, now or later
	let mut t = tracker(vec![parent(), Session { parent: Some("p".to_owned()), ..started() }]);
	t.claude_read("Claude:c", "c.jsonl", read(None), 11);
	for ts in [20, 30] {
		for front in &fronts {
			prompt(&mut t, ts, front);
			place(&mut t, &[front.clone(), its.clone()]);
			assert_eq!(where_to(&t), (None, None));
		}
		t = restarted(t);
	}
}

/// Its window is looked for before the place is given up: the name alone would
/// not find it again next to a namesake's.
#[test]
fn a_started_parent_keeps_its_window_when_the_one_above_is_first_read() {
	let saved = Session { window: Some(1), transcript: Some("p.jsonl".to_owned()), ..named(Tool::Claude, "p", "parent", Some("D1")) };
	let namesake = Session { window: Some(2), ..named(Tool::Claude, "b", "parent", Some("D2")) };
	let top = Session { window: Some(3), ..named(Tool::Claude, "g", "top", Some("D3")) };
	let others = [at(2, window("parent", "D2")), at(3, window("top", "D3"))];
	let read = || ClaudeRead { title: None, parent: Some("g".to_owned()), read_to: 9, whole: true };
	for untitled_first in [false, true] {
		let mut t = restarted(tracker(vec![saved.clone(), namesake.clone(), top.clone(), child("c", "p", None)]));
		t.claude_read("Claude:p", "p.jsonl", read(), 1);
		let mut look = |title, desktop, seen| {
			place(&mut t, &[others[0].clone(), others[1].clone(), at(1, window(title, desktop))]);
			let view = shown(&t, "c");
			assert_eq!((view.desktop.as_deref(), view.window), seen, "{title} {desktop}");
			assert_eq!(shown(&t, "p").by_parent.is_none(), seen.1 == Some(1));
		};
		// no name for a while: with the one above, until that shows again
		if untitled_first {
			look("Claude", "D4", (Some("D3"), Some(3)));
		}
		look("parent", "D4", (Some("D4"), Some(1)));
		look("Claude", "D5", (Some("D5"), Some(1)));
	}
	// that has closed while we were not there: with the one above it
	let mut t = restarted(tracker(vec![saved, namesake, top, child("c", "p", None)]));
	t.claude_read("Claude:p", "p.jsonl", read(), 1);
	place(&mut t, &others);
	assert_eq!((shown(&t, "c").desktop.as_deref(), shown(&t, "c").window), (Some("D3"), Some(3)));
}

/// A terminal is not among the app's windows, but it is there all the same.
#[test]
fn a_parent_goes_along_with_its_terminal_and_not_with_a_namesakes_window() {
	let named = |id: &str| named(Tool::Claude, id, "parent", None);
	let event = |hook, ts| Event { session_id: "p".to_owned(), ..ev(hook, ts) };
	let prompt = |t: &mut Tracker, ts, w: &WindowInfo| {
		t.apply(Tool::Claude, event("Stop", ts), &[], &desktops(), false);
		t.apply(Tool::Claude, event("UserPromptSubmit", ts + 1), std::slice::from_ref(w), &desktops(), false);
	};
	let where_to = |t: &Tracker| (shown(t, "c").desktop.unwrap(), shown(t, "c").window);
	let app = at(2, window("parent", "D2"));
	let mut t = tracker(vec![named("p"), named("b"), child("c", "p", None)]);
	prompt(&mut t, 10, &at(5, terminal("me@pc", "D1")));
	place(&mut t, &[app.clone(), at(5, terminal("me@pc", "D1"))]);
	assert_eq!(where_to(&t), ("D1".to_owned(), Some(5)));
	// moved, and its title is the name of both, or the app's
	for (title, desktop) in [("me@pc", "D3"), ("parent", "D4"), ("Claude", "D5")] {
		place(&mut t, &[app.clone(), at(5, terminal(title, desktop))]);
		assert_eq!(where_to(&t), (desktop.to_owned(), Some(5)));
	}
	// where that is cannot be told for once
	let mine = at(5, terminal("me@pc", "D5"));
	place(&mut t, &[app.clone(), WindowInfo { desktop: None, ..mine.clone() }]);
	// prompts nobody typed there, the other hidden, or just after a restart
	assert!(t.hide("Claude:b", 20).is_some());
	prompt(&mut t, 30, &app);
	assert_eq!(where_to(&t), ("D5".to_owned(), Some(5)));
	let mut t = restarted(t);
	prompt(&mut t, 40, &app);
	assert_eq!(where_to(&t), ("D5".to_owned(), Some(5)));
	place(&mut t, &[app.clone(), mine]);
	assert_eq!(where_to(&t), ("D5".to_owned(), Some(5)));
	// it has closed, its handle now that of a window of another program: then
	// it goes by the names again
	place(&mut t, &[app.clone(), at(5, window("Other", "D6"))]);
	assert_eq!(where_to(&t), ("D2".to_owned(), Some(2)));
	// nor is a terminal the window of the app it was in, which has closed
	for title in ["me@pc", "Claude", "parent"] {
		let mut t = tracker(t.sessions.values().cloned().collect());
		place(&mut t, &[at(2, terminal(title, "D7"))]);
		assert_eq!(where_to(&t), ("D2".to_owned(), Some(2)), "{title}");
		place(&mut t, &[at(2, terminal(title, "D7")), at(9, window("parent", "D8"))]);
		assert_eq!(where_to(&t), ("D8".to_owned(), Some(9)), "{title}");
	}
	// nor is a window of the app the terminal it was in, whatever its title
	for title in ["Claude", "Other"] {
		let mut t = tracker(vec![named("p"), child("c", "p", None)]);
		prompt(&mut t, 10, &at(5, terminal("me@pc", "D1")));
		for mut t in [tracker(t.sessions.values().cloned().collect()), restarted(t)] {
			assert!(!place(&mut t, &[at(5, window(title, "D6"))]));
			assert_eq!(where_to(&t).0, "D1", "{title}");
			// on its desktop, a press of the child does not bring it either
			let now = at(5, window(title, "D1"));
			assert!(!place(&mut t, std::slice::from_ref(&now)));
			let view = shown(&t, "c");
			assert_eq!((view.desktop.as_deref(), view.window), (Some("D1"), Some(5)), "{title}");
			assert_eq!(pick_window(&view, "D1", Some(&now), std::slice::from_ref(&now)), None, "{title}");
			assert_eq!(pick_window(&view, "D1", Some(&at(5, terminal("me@pc", "D1"))), &[now]), Some(5), "{title}");
			prompt(&mut t, 20, &at(8, terminal("me@pc", "D4")));
			assert_eq!(where_to(&t), ("D4".to_owned(), Some(8)), "{title}");
		}
	}
	// with no namesake, a window of the app with its name counts more
	let mut t = tracker(vec![named("p"), child("c", "p", None)]);
	prompt(&mut t, 10, &at(5, terminal("me@pc", "D1")));
	place(&mut t, &[at(5, terminal("me@pc", "D3"))]);
	assert_eq!(where_to(&t), ("D3".to_owned(), Some(5)));
	place(&mut t, &[app, at(5, terminal("me@pc", "D3"))]);
	assert_eq!(where_to(&t), ("D2".to_owned(), Some(2)));
}

#[test]
fn a_window_is_not_another_sessions_for_the_handle_of_its_closed_terminal() {
	let prompt = |t: &mut Tracker, id: &str, ts, w: &WindowInfo| {
		let event = |hook, ts| Event { session_id: id.to_owned(), ..ev(hook, ts) };
		t.apply(Tool::Claude, event("Stop", ts), &[], &desktops(), false);
		t.apply(Tool::Claude, event("UserPromptSubmit", ts + 1), std::slice::from_ref(w), &desktops(), false);
	};
	let at_its = |t: &Tracker, id: &str| (t.sessions[&key(Tool::Claude, id)].desktop.clone(), t.sessions[&key(Tool::Claude, id)].window);
	let now = at(5, window("Alpha01", "D2"));
	let on = (Some("D2".to_owned()), Some(5));
	let start = |b: Session| {
		let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", None), b]);
		prompt(&mut t, "a", 10, &at(5, terminal("Alpha01", "D1")));
		assert_eq!(at_its(&t, "a"), (Some("D1".to_owned()), Some(5)));
		t
	};
	// one placed before, whose window has closed, goes by the name
	let mut t = start(Session { window: Some(7), desktop_from: Evidence::App, ..named(Tool::Claude, "b", "Alpha01", Some("D3")) });
	place(&mut t, std::slice::from_ref(&now));
	assert_eq!(at_its(&t, "b"), on);
	// one not placed yet, by its prompt; also when the name has put the other
	// one there meanwhile
	for by_name in [false, true] {
		let mut t = start(named(Tool::Claude, "b", "Alpha01", None));
		if by_name {
			place(&mut t, std::slice::from_ref(&now));
			assert_eq!(at_its(&t, "a"), on);
		}
		prompt(&mut t, "b", 20, &now);
		assert_eq!(at_its(&t, "b"), on, "{by_name}");
	}
	// nor is it the one it was in itself
	let mut t = tracker(vec![named(Tool::Claude, "a", "Alpha01", None)]);
	prompt(&mut t, "a", 10, &at(5, terminal("Alpha01", "D1")));
	place(&mut t, &[at(6, window("Alpha01", "D2")), now]);
	assert_eq!(at_its(&t, "a"), (Some("D2".to_owned()), Some(6)));
	// of what kind it was may not be known, in an old file
	let old = Session { window: Some(5), ..named(Tool::Claude, "a", "Alpha01", Some("D1")) };
	let mut t = tracker(vec![old]);
	assert!(!place(&mut t, &[at(5, terminal(CLAUDE_APP_TITLE, "D2"))]));
	assert!(place(&mut t, &[at(5, window(CLAUDE_APP_TITLE, "D2"))]));
}

#[test]
fn a_window_a_prompt_was_typed_into_stays_that_while_its_place_is_in_doubt() {
	let untitled = at(5, window(CLAUDE_APP_TITLE, "D1"));
	let saved = Session { window: Some(5), desktop_from: Evidence::App, ..named(Tool::Claude, "c", "child", Some("D1")) };
	let saved = Session { transcript: Some("c.jsonl".to_owned()), ..saved };
	let mut t = tracker(vec![saved, named(Tool::Claude, "b", "child", None)]);
	let prompt = |t: &mut Tracker, id: &str, w: &WindowInfo| {
		let event = Event { session_id: id.to_owned(), ..ev("UserPromptSubmit", 10) };
		t.apply(Tool::Claude, event, std::slice::from_ref(w), &desktops(), false);
	};
	prompt(&mut t, "c", &untitled);
	t.claude_read("Claude:c", "c.jsonl", ClaudeRead { title: None, parent: Some("p".to_owned()), read_to: 9, whole: true }, 11);
	assert!(place(&mut t, &[untitled]));
	assert_eq!(t.sessions["Claude:c"].desktop, None);
	assert_eq!(shown(&t, "c").detail.placed_by, "Unknown");
	// a terminal is not that window, though it has its handle now
	let mut closed = tracker(t.sessions.values().cloned().collect());
	prompt(&mut closed, "b", &at(5, terminal("child", "D2")));
	assert_eq!(closed.sessions["Claude:b"].desktop.as_deref(), Some("D2"));
	// the window is forgotten once it is gone, which is to be saved
	assert!(place(&mut closed, &[]));
	assert_eq!(closed.sessions["Claude:c"].window, None);
	// it has its name again: a prompt of the namesake is not from there
	let its = at(5, window("child", "D1"));
	place(&mut t, std::slice::from_ref(&its));
	assert_eq!(t.sessions["Claude:c"].desktop.as_deref(), Some("D1"));
	prompt(&mut t, "b", &its);
	assert_eq!(t.sessions["Claude:b"].desktop, None);
	// of what kind it was is known from now on, if an old file did not say
	let old = Session { window: Some(5), ..child("c", "p", Some("D1")) };
	let mut t = tracker(vec![old]);
	assert!(place(&mut t, &[at(5, window(CLAUDE_APP_TITLE, "D1"))]));
	assert_eq!(t.sessions["Claude:c"].placement(), (None, Evidence::App, Some(5)));
}

/// The handle of a closed terminal may be that of the session's own window on
/// the same desktop: what was recorded of the kind is to be saved then.
#[test]
fn a_window_of_another_kind_with_the_same_handle_is_recorded_as_that() {
	let prompt_in = |t: &mut Tracker, ts, w: WindowInfo| {
		t.apply(Tool::Claude, ev("Stop", ts), &[], &desktops(), false);
		t.apply(Tool::Claude, ev("UserPromptSubmit", ts + 1), &[w], &desktops(), false);
	};
	let mut t = tracker(vec![named(Tool::Claude, S, "alpha", None)]);
	prompt_in(&mut t, 10, at(5, terminal("me@pc", "D1")));
	assert_eq!(t.sessions[&key(Tool::Claude, S)].desktop_from, Evidence::Terminal);
	let own = at(5, window("alpha", "D1"));
	assert!(place(&mut t, std::slice::from_ref(&own)));
	assert!(!place(&mut t, &[own]));
	// so that it is known after a restart, also while it has no name
	let mut t = restarted(t);
	assert!(place(&mut t, &[at(5, window(CLAUDE_APP_TITLE, "D3"))]));
	assert_eq!(t.sessions[&key(Tool::Claude, S)].desktop.as_deref(), Some("D3"));
	// a terminal with that handle counts less, so no prompt was typed there
	prompt_in(&mut t, 20, at(5, terminal("me@pc", "D2")));
	let s = &t.sessions[&key(Tool::Claude, S)];
	assert_eq!((s.desktop.as_deref(), s.desktop_from, s.typed_in), (Some("D3"), Evidence::App, false));
	// but it does count when only the window is known, not where it is
	let mut s = Session { desktop: None, ..s.clone() };
	assert!(s.place(&at(6, terminal("me@pc", "D2")), Evidence::Terminal));
	assert_eq!((s.window, s.desktop_from), (Some(6), Evidence::Terminal));
}

/// The rules for sessions of the same name are for Claude.
#[test]
fn a_codex_thread_is_not_kept_in_its_window_by_the_name_of_another() {
	let a = named(Tool::Codex, "a", "Alpha01", Some("D1"));
	let before = Session { window: Some(5), desktop_from: Evidence::Terminal, ..named(Tool::Codex, S, "Alpha01", Some("D1")) };
	let mut t = tracker(vec![a, before]);
	let recent = [at(5, terminal("Alpha01", "D1")), at(6, terminal("me@pc", "D2"))];
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &recent, &desktops(), false);
	let s = &t.sessions[&key(Tool::Codex, S)];
	assert_eq!((s.desktop.as_deref(), s.window), (Some("D2"), Some(6)));
	// nor in the window of its app
	for (ts, hwnd, desktop) in [(20, 7, "D1"), (30, 8, "D3")] {
		t.apply(Tool::Codex, ev("UserPromptSubmit", ts), &[at(hwnd, chatgpt(desktop))], &desktops(), false);
		let s = &t.sessions[&key(Tool::Codex, S)];
		assert_eq!((s.desktop.as_deref(), s.window), (Some(desktop), Some(hwnd)));
	}
}

#[test]
fn refresh_finds_the_chatgpt_window_that_shows_a_thread_now() {
	// two threads of a name, a prompt typed into the window of each; the first
	// is hidden, and the other one opened in its window
	let prompt = |id: &str, ts| Event { session_id: id.to_owned(), ..ev("UserPromptSubmit", ts) };
	let app = |hwnd| at(hwnd, chatgpt("D1"));
	let mut t = tracker(vec![named(Tool::Codex, "a", "Alpha01", None), named(Tool::Codex, "b", "Alpha01", None)]);
	assert!(t.apply(Tool::Codex, prompt("a", 10), &[app(1)], &desktops(), false));
	assert!(t.apply(Tool::Codex, prompt("b", 20), &[app(2)], &desktops(), false));
	assert!(t.hide("Codex:a", 30).is_some());
	let threads = [at(1, showing("Alpha01", "D1")), at(2, showing("Other", "D1"))];
	assert!(t.place_by_names(Tool::Codex, &threads, &desktops()));
	let view = views(&t, 30, false).into_iter().find(|v| v.id == key(Tool::Codex, "b")).unwrap();
	assert_eq!(view.window, Some(1));
	assert_eq!(pick_window(&view, "D1", Some(&app(1)), &[app(2), app(1)]), Some(1));
}

#[test]
fn a_session_first_heard_of_as_it_ends_still_leads_to_the_one_above() {
	let end = |ts, path: &str| Event { session_id: "p".to_owned(), transcript_path: Some(path.to_owned()), ..ev("SessionEnd", ts) };
	let read = |parent: &str| ClaudeRead { title: None, parent: Some(parent.to_owned()), read_to: 10, whole: true };
	let mut t = tracker(vec![named(Tool::Claude, "g", "top", Some("D1")), child("c", "p", None)]);
	assert!(t.apply(Tool::Claude, end(1_000, "p.jsonl"), &[], &desktops(), false));
	assert!(t.names_due(20_000).claude.iter().all(|d| d.ended == (d.id == "p")));
	let due = |t: &Tracker| t.names_due(20_000).claude.into_iter().find(|d| d.id == "p").map(|d| (d.path, d.offset));
	assert_eq!(due(&t), Some(("p.jsonl".to_owned(), 0)));
	assert!(t.claude_read("Claude:p", "p.jsonl", read("g"), 2_000));
	let view = shown(&t, "c");
	assert_eq!((view.desktop.as_deref(), view.by_parent.as_deref()), (Some("D1"), Some("top")));
	assert!(views(&t, 3_000, false).iter().all(|v| v.id != "Claude:p"));
	// another file is read from its start; an old end changes nothing
	assert!(t.apply(Tool::Claude, end(3_000, "q.jsonl"), &[], &desktops(), false));
	assert!(!t.apply(Tool::Claude, end(2_500, "p.jsonl"), &[], &desktops(), false));
	assert_eq!(due(&t), Some(("q.jsonl".to_owned(), 0)));
	// gone on, it is not read from where only its end said, but from where the
	// hooks of a session at work say; also after a restart, before or since
	let goes_on = |ts, path: Option<&str>| Event {
		session_id: "p".to_owned(),
		transcript_path: path.map(str::to_owned),
		..ev("UserPromptSubmit", ts)
	};
	for (before, since) in [(false, false), (true, false), (false, true)] {
		let mut t = tracker(t.sessions.values().cloned().collect());
		t = if before { restarted(t) } else { t };
		t.apply(Tool::Claude, goes_on(4_000, None), &[], &desktops(), false);
		t = if since { restarted(t) } else { t };
		assert!(t.sessions["Claude:p"].ended.is_none());
		assert_eq!(due(&t), None);
		t.apply(Tool::Claude, goes_on(5_000, Some("moved.jsonl")), &[], &desktops(), false);
		assert_eq!(due(&t), Some(("moved.jsonl".to_owned(), 0)));
		assert!(t.names_due(20_000).claude.iter().all(|d| !d.ended));
	}
	// that of a Codex thread is only ever opened in Codex's own folder
	let thread = Session { transcript: Some("t.jsonl".to_owned()), ended: Some(1), ..Session::new(Tool::Codex, S, 0) };
	let mut t = tracker(vec![thread]);
	t.apply(Tool::Codex, ev("UserPromptSubmit", 10), &[], &desktops(), false);
	let thread = &t.sessions[&key(Tool::Codex, S)];
	assert_eq!((thread.ended, thread.transcript.as_deref()), (None, Some("t.jsonl")));
}

#[test]
fn an_ended_session_between_a_child_and_a_place_is_read_too() {
	// saved by a version that knew no parents, "p" having ended since
	let transcript = |id: &str| Some(format!("{id}.jsonl"));
	let mut t = tracker(vec![
		named(Tool::Claude, "g", "top", Some("D1")),
		Session { transcript: transcript("p"), ended: Some(5), ..named(Tool::Claude, "p", "middle", None) },
		Session { transcript: transcript("c"), ..named(Tool::Claude, "c", "child", None) },
		Session { transcript: transcript("x"), ended: Some(5), ..named(Tool::Claude, "x", "other", None) },
	]);
	// the periodic check: what is due is read
	let mut now = 20_000;
	let mut check = |t: &mut Tracker| {
		now += NAME_REFRESH_MS;
		let mut read: Vec<String> = t.names_due(now).claude.into_iter().map(|d| d.id).collect();
		read.sort();
		for id in &read {
			let parent = [("p", "g"), ("c", "p"), ("x", "g")].iter().find(|(child, _)| child == id).map(|(_, p)| (*p).to_owned());
			t.claude_read(
				&key(Tool::Claude, id),
				&format!("{id}.jsonl"),
				ClaudeRead { title: None, parent, read_to: 10, whole: true },
				now,
			);
		}
		read
	};
	assert_eq!(check(&mut t), vec!["c"]);
	assert_eq!(shown(&t, "c").desktop, None);
	assert_eq!(check(&mut t), vec!["c", "p"]); // "x" has nothing below it
	assert_eq!((shown(&t, "c").desktop.as_deref(), shown(&t, "c").by_parent.as_deref()), (Some("D1"), Some("top")));
	assert!(t.sessions["Claude:p"].ended.is_some());
	// and when they name each other, that ends
	t.sessions.get_mut("Claude:g").unwrap().parent = Some("c".to_owned());
	assert_eq!(check(&mut t), vec!["c", "p"]);
}

#[test]
fn a_child_is_only_ever_a_guess_until_something_shows_its_own_window() {
	// a "Claude" window of a session not heard of, on another desktop
	let windows = [at(1, window("parent", "D1")), at(2, window(CLAUDE_APP_TITLE, "D2"))];
	let id = key(Tool::Claude, "c");
	let read = |parent: Option<&str>| ClaudeRead { title: None, parent: parent.map(str::to_owned), read_to: 10, whole: true };
	// what the deck shows once the transcript is read and the windows are
	// looked at, as the periodic check does: desktop, and whose it is
	let check = |t: &mut Tracker, parent: Option<&str>| {
		t.claude_read(&id, "c.jsonl", read(parent), 1);
		place(t, &windows);
		let view = shown(t, "c");
		(view.desktop, view.by_parent)
	};
	let guess = || (Some("D1".to_owned()), Some("parent".to_owned()));
	// first heard of, or recorded on a desktop that is gone
	for before in [None, Some("gone")] {
		let started = Session { transcript: Some("c.jsonl".to_owned()), prompted: true, ..named(Tool::Claude, "c", "child", before) };
		let mut t = tracker(vec![named(Tool::Claude, "p", "parent", Some("D1")), started]);
		place(&mut t, &windows);
		assert_eq!(t.sessions[&id].desktop.as_deref(), before); // not read yet
		assert_eq!(check(&mut t, Some("p")), guess());
		// started again, the file as it was saved
		let mut t: Tracker = tracker(t.sessions.into_values().map(|s| Session { title_offset: 0, name_checked: 0, ..s }).collect());
		assert!(!place(&mut t, &windows));
		assert_eq!((shown(&t, "c").desktop, shown(&t, "c").by_parent), guess());
		// the format has changed: read anew, no parent can be made out. Back
		// to "?", with no place recorded, so that it is a guess again when
		// that can be read
		let (desktop, by_parent) = check(&mut t, None);
		assert_eq!((desktop, by_parent), (None, None));
		assert_eq!(t.sessions[&id].desktop, None);
		assert_eq!(check(&mut t, Some("p")), guess());
	}
}

#[test]
fn a_child_named_like_another_session_is_not_taken_for_it() {
	let id = key(Tool::Claude, "c");
	// like the one that started it, or one on another desktop
	for (other, desktop) in [("p", "D1"), ("x", "D2")] {
		let mut t = tracker(vec![
			named(Tool::Claude, "p", "parent", Some("D1")),
			named(Tool::Claude, "x", "other", Some("D2")),
			child("c", "p", None),
		]);
		let name = t.sessions[&key(Tool::Claude, other)].name.clone();
		t.sessions.get_mut(&id).unwrap().name = name.clone();
		place(&mut t, &[at(1, window("parent", "D1")), at(2, window("other", "D2"))]);
		assert_eq!(t.sessions[&id].desktop, None, "{other} {desktop}");
		let view = shown(&t, "c");
		assert_eq!((view.label, view.desktop.as_deref(), view.by_parent.as_deref()), (name.unwrap(), Some("D1"), Some("parent")));
		// a press brings the window of the one that started it
		assert_eq!((view.title.as_deref(), view.window), (Some("parent"), Some(1)));
	}
}

/// A window shows a new name before we read it from disk: that of another
/// session, renamed to the name of a child, is not taken for the child's.
#[test]
fn a_child_does_not_take_the_window_of_a_session_renamed_to_its_name() {
	let read = |title: Option<&str>| ClaudeRead { title: title.map(str::to_owned), parent: None, read_to: 9, whole: false };
	for ended in [None, Some(1)] {
		// not due by itself: read a moment ago, or ended
		let x =
			Session { transcript: Some("x.jsonl".to_owned()), ended, name_checked: 1_000, ..named(Tool::Claude, "x", "other", Some("D2")) };
		let start = |x: &Session| {
			let x = Session { window: Some(2), desktop_from: Evidence::App, ..x.clone() };
			tracker(vec![named(Tool::Claude, "p", "parent", Some("D1")), x, child("c", "p", None)])
		};
		let due = |t: &Tracker| t.names_due(1_000).claude.into_iter().any(|d| d.id == "x");
		let guess = |t: &Tracker| {
			let view = shown(t, "c");
			let recorded = t.sessions[&key(Tool::Claude, "c")].placement();
			assert_eq!((recorded.0, recorded.2), (None, None), "{ended:?}");
			assert_eq!(
				(view.desktop.as_deref(), view.by_parent.as_deref(), view.window),
				(Some("D1"), Some("parent"), Some(1)),
				"{ended:?}"
			);
		};
		let windows = |title: &str| [at(1, window("parent", "D1")), at(2, window(title, "D2"))];

		// renamed: a guess before its name is read, and after
		let mut t = start(&x);
		place(&mut t, &windows("other"));
		assert!(!due(&t));
		for _ in 0..2 {
			place(&mut t, &windows("c"));
			assert!(due(&t), "{ended:?}");
			guess(&t);
		}
		assert!(t.claude_read("Claude:x", "x.jsonl", read(Some("c")), 1_000));
		for _ in 0..2 {
			place(&mut t, &windows("c"));
			assert!(!due(&t));
			guess(&t);
		}

		// not renamed: the window shows the child now
		let mut t = start(&x);
		place(&mut t, &windows("c"));
		guess(&t);
		t.claude_read("Claude:x", "x.jsonl", read(None), 1_000);
		assert!(place(&mut t, &windows("c")));
		let own = |t: &Tracker| (shown(t, "c").desktop, shown(t, "c").by_parent, shown(t, "c").window);
		assert_eq!(own(&t), (Some("D2".to_owned()), None, Some(2)), "{ended:?}");
		// that was read before it had this name: another title, read anew
		let mut t = start(&x);
		place(&mut t, &windows("something"));
		t.claude_read("Claude:x", "x.jsonl", read(None), 1_000);
		place(&mut t, &windows("c"));
		assert!(due(&t));
		guess(&t);

		// a window of its own elsewhere is the child's all the same
		let mut t = start(&x);
		let [parent, renamed] = windows("c");
		assert!(place(&mut t, &[renamed, parent, at(3, window("c", "D3"))]));
		assert_eq!(own(&t), (Some("D3".to_owned()), None, Some(3)), "{ended:?}");
		// one that no other started does not wait: it has a window
		let mut t = start(&x);
		t.sessions.get_mut("Claude:c").unwrap().parent = None;
		place(&mut t, &windows("c"));
		assert_eq!(own(&t), (Some("D2".to_owned()), None, Some(2)), "{ended:?}");
		// with no transcript there is nothing to wait for
		let mut t = start(&Session { transcript: None, ..x.clone() });
		place(&mut t, &windows("c"));
		assert_eq!(own(&t), (Some("D2".to_owned()), None, Some(2)), "{ended:?}");
	}
}

#[test]
fn a_window_that_shows_another_codex_thread_has_no_names_read() {
	let thread = Session { transcript: Some("a.jsonl".to_owned()), name_checked: 1_000, ..named(Tool::Codex, "a", "one", Some("D1")) };
	let mut t = tracker(vec![Session { window: Some(1), desktop_from: Evidence::App, ..thread }]);
	let shows = |title: &str| WindowInfo { title: title.to_owned(), ..at(1, chatgpt("D1")) };
	t.place_by_names(Tool::Codex, &[shows("two")], &desktops());
	assert!(!t.names_due(1_000).codex);
}

#[test]
fn windows_named_like_a_child_on_several_desktops_leave_it_with_its_parent() {
	let mut t = tracker(vec![named(Tool::Claude, "p", "parent", Some("D1")), child("c", "p", None)]);
	place(&mut t, &[at(3, window("c", "D1")), at(4, window("c", "D2")), at(1, window("parent", "D1"))]);
	let view = shown(&t, "c");
	assert_eq!((view.desktop.as_deref(), view.by_parent.as_deref()), (Some("D1"), Some("parent")));
	assert_eq!((view.title.as_deref(), view.window), (Some("parent"), Some(1)));
}

#[test]
fn only_a_name_says_what_the_window_of_a_guessed_place_is_titled() {
	let folder = |s: Session| Session { cwd: Some("C:/work/proj".to_owned()), ..s };
	let mut nameless = folder(child("c", "p", None));
	nameless.name = None;
	nameless.prompted = true;
	let mut t = tracker(vec![folder(named(Tool::Claude, "p", "parent", Some("D1"))), nameless]);
	let view = shown(&t, "c");
	assert_eq!((view.label.as_str(), view.title.as_deref()), ("proj", Some("parent")));
	assert_eq!(shown(&t, "p").title.as_deref(), Some("parent"));
	// nor has the parent one: its folder is no title
	t.sessions.get_mut(&key(Tool::Claude, "p")).unwrap().name = None;
	t.sessions.get_mut(&key(Tool::Claude, "p")).unwrap().prompted = true;
	assert_eq!((shown(&t, "c").by_parent.as_deref(), shown(&t, "c").title), (Some("proj"), None));
}

#[test]
fn what_a_transcript_says_is_kept_until_it_says_otherwise() {
	let c = Session { transcript: Some("c.jsonl".to_owned()), ..Session::new(Tool::Claude, "c", 0) };
	let mut t = tracker(vec![c]);
	let id = key(Tool::Claude, "c");
	let read = |title: Option<&str>, parent: Option<&str>, read_to, whole| ClaudeRead {
		title: title.map(str::to_owned),
		parent: parent.map(str::to_owned),
		read_to,
		whole,
	};
	assert!(t.claude_read(&id, "c.jsonl", read(Some("child"), Some("p"), 10, true), 1));
	// nothing in what was added, or not read at all: as before
	assert!(!t.claude_read(&id, "c.jsonl", read(None, None, 20, false), 2));
	// read from another transcript than the session has now: says nothing
	assert!(!t.claude_read(&id, "old.jsonl", read(Some("other"), Some("q"), 99, true), 3));
	let s = &t.sessions[&id];
	assert_eq!((s.name.as_deref(), s.parent.as_deref(), s.title_offset), (Some("child"), Some("p"), 20));
	// all of it read, as after a restart, and no parent in it that can be
	// read: only that there was one is known still (a name stays: it may have
	// come from a hook)
	assert!(t.claude_read(&id, "c.jsonl", read(None, None, 30, true), 4));
	let s = &t.sessions[&id];
	assert_eq!((s.name.as_deref(), s.parent.as_deref()), (Some("child"), Some("")));
	assert!(!t.claude_read(&id, "c.jsonl", read(None, None, 30, true), 5));
	assert!(t.claude_read(&id, "c.jsonl", read(None, Some("p"), 40, false), 6));
	assert_eq!(t.sessions[&id].parent.as_deref(), Some("p"));
	// that there was one says less than which
	assert!(!t.claude_read(&id, "c.jsonl", read(None, Some(""), 50, false), 7));
	assert_eq!(t.sessions[&id].parent.as_deref(), Some("p"));
	assert!(t.claude_read(&id, "c.jsonl", read(None, Some(""), 50, true), 8));
	assert_eq!(t.sessions[&id].parent.as_deref(), Some(""));
	// none known, none found
	let mut t = tracker(vec![Session { transcript: Some("c.jsonl".to_owned()), ..Session::new(Tool::Claude, "c", 0) }]);
	assert!(!t.claude_read(&id, "c.jsonl", read(None, None, 30, true), 1));
	assert_eq!(t.sessions[&id].parent, None);
}

#[test]
fn a_session_first_heard_of_in_the_middle_of_a_turn_is_shown() {
	// no name, and its prompt was sent before we listened
	let mut t = Tracker::default();
	feed(&mut t, Tool::Claude, false, vec![ask(10, 1)]);
	let view = views(&t, 11, false).remove(0);
	assert_eq!((view.state, view.desktop), (State::Permission, None));
	feed(&mut t, Tool::Claude, false, vec![ev("Stop", 20)]);
	assert_eq!(views(&t, 21, false)[0].state, State::Done);
	// the first of it may be the reminder that it waits for an approval
	let mut t = Tracker::default();
	let reminder = Event { notification_type: Some("permission_prompt".to_owned()), ..ev("Notification", 10) };
	feed(&mut t, Tool::Claude, false, vec![reminder]);
	assert_eq!(views(&t, 11, false)[0].state, State::Permission);
	// one only started, or idle since, has nothing to show
	let mut t = Tracker::default();
	let idle = Event { notification_type: Some("idle_prompt".to_owned()), ..ev("Notification", 20) };
	feed(&mut t, Tool::Claude, false, vec![ev("SessionStart", 10), idle]);
	assert!(views(&t, 21, false).is_empty());
}

/// The history says which window a prompt was typed into, not where that is
/// now: it may have been moved since it came to the front.
#[test]
fn a_prompt_does_not_take_a_session_back_to_where_its_window_was() {
	let app = |hwnd, title: &str, desktop: &str| at(hwnd, window(title, desktop));
	for other in ["other", "parent"] {
		let start = || {
			let sessions = [("p", "parent"), ("b", other)].map(|(id, name)| named(Tool::Claude, id, name, None));
			tracker(sessions.into_iter().chain([child("c", "p", None)]).collect())
		};
		// the parent's window, as when it came to the front, and one in front
		// of it now; `now` is where they are, as far as can be told
		let prompt = |t: &mut Tracker, ts, now: [Option<&str>; 2]| {
			let event = |hook, ts| Event { session_id: "p".to_owned(), ..ev(hook, ts) };
			let recent = vec![app(1, "parent", "D1"), app(2, "Somebody", "D1")];
			let recent = t.where_now(Tool::Claude, "p", recent, now.map(|d| d.map(str::to_owned)).into(), &desktops());
			t.apply(Tool::Claude, event("Stop", ts), &[], &desktops(), false);
			t.apply(Tool::Claude, event("UserPromptSubmit", ts + 1), &recent, &desktops(), false);
			(t.sessions["Claude:p"].desktop.clone().unwrap(), shown(t, "c").desktop.unwrap(), shown(t, "c").window)
		};
		let on = |d: &str, window| (d.to_owned(), d.to_owned(), Some(window));
		// a first place: from the history only if there is nothing better
		assert_eq!(prompt(&mut start(), 10, [Some("D2"), Some("D1")]), on("D2", 1), "{other}");
		let mut t = start();
		assert_eq!(prompt(&mut t, 10, [None, None]), on("D1", 1), "{other}");
		// moved, and seen there: also when that cannot be told this time
		assert!(place(&mut t, &[app(1, "parent", "D3"), app(2, "Somebody", "D1")]));
		assert_eq!(prompt(&mut t, 20, [Some("D3"), Some("D1")]), on("D3", 1), "{other}");
		assert_eq!(prompt(&mut t, 30, [None, Some("D1")]), on("D3", 1), "{other}");
		// which says nothing of another window
		let recent = vec![app(2, "Somebody", "D1"), app(1, "parent", "D1")];
		let recent = t.where_now(Tool::Claude, "p", recent, vec![None, None], &desktops());
		assert_eq!(recent, [app(2, "Somebody", "D1"), app(1, "parent", "D3")]);
		// moved, and not seen there yet
		assert_eq!(prompt(&mut t, 40, [Some("D4"), Some("D1")]), on("D4", 1), "{other}");
		// the desktop recorded is gone: that says nothing
		t.sessions.get_mut("Claude:p").unwrap().desktop = Some("gone".to_owned());
		assert_eq!(prompt(&mut t, 50, [None, Some("D1")]).0, "D1", "{other}");
	}
}

/// Whatever is done with the windows of two sessions of the same name, in any
/// order, a child stays with its parent's window for as long as that is open.
#[test]
fn a_child_stays_with_its_parents_window_whatever_happens_to_a_namesakes() {
	let event = |id: &str, hook, ts| Event { session_id: id.to_owned(), ..ev(hook, ts) };
	for run in 0..500_u64 {
		let mut seed = run.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
		let mut pick = |n: u64| {
			seed ^= seed << 13;
			seed ^= seed >> 7;
			seed ^= seed << 17;
			(seed >> 20) % n
		};
		// 1 is the parent's window, 2 the other's, 3 of a session not known
		let its = if pick(3) == 0 { terminal } else { window };
		let mut windows = vec![at(1, its("parent", "D1")), at(2, window("parent", "D2")), at(3, window("Claude", "D3"))];
		let mut t =
			tracker(vec![named(Tool::Claude, "p", "parent", None), named(Tool::Claude, "b", "parent", None), child("c", "p", None)]);
		let mut done = Vec::new();
		t.apply(Tool::Claude, event("p", "UserPromptSubmit", 1), &windows[..1], &desktops(), false);
		if pick(2) == 0 {
			t.apply(Tool::Claude, event("b", "UserPromptSubmit", 1), &windows[1..2], &desktops(), false);
		}
		for step in 1..25 {
			let ts = step * 10;
			let what = pick(13);
			done.push(what);
			match what {
				0 => windows[0].desktop = Some(format!("D{}", pick(5))),
				1 => windows[1].desktop = Some(format!("D{}", pick(5))),
				2 | 3 => {
					let w = &mut windows[what as usize - 2];
					w.title = if w.title == "parent" { "Claude" } else { "parent" }.to_owned();
				}
				4 => drop(t.hide(["Claude:p", "Claude:b"][pick(2) as usize], ts)),
				// and a prompt comes before the windows are looked at
				5 => {
					t = restarted(t);
					if pick(2) == 0 {
						t.apply(Tool::Claude, event("p", "Stop", ts), &[], &desktops(), false);
						t.apply(Tool::Claude, event("p", "UserPromptSubmit", ts + 1), &windows[1..2], &desktops(), false);
					}
				}
				6..=8 => {
					let id = ["p", "p", "b"][what as usize - 6];
					let its = if id == "p" { 0 } else { 1 };
					// the one typed into, and others in front around then
					let mut recent = vec![windows[its].clone()];
					for _ in 0..pick(3) {
						recent.insert(pick(recent.len() as u64 + 1) as usize, windows[pick(3) as usize].clone());
					}
					// some were on another desktop when they came to the
					// front, and where the parent's is cannot always be told
					let mut now: Vec<_> = recent.iter().map(|w| w.desktop.clone()).collect();
					for (w, now) in recent.iter_mut().zip(&mut now) {
						if pick(2) == 0 {
							w.desktop = Some(format!("D{}", pick(5)));
						}
						if w.hwnd == 1 && pick(2) == 0 {
							*now = None;
						}
					}
					let recent = t.where_now(Tool::Claude, id, recent, now, &desktops());
					t.apply(Tool::Claude, event(id, "Stop", ts), &[], &desktops(), false);
					t.apply(Tool::Claude, event(id, "UserPromptSubmit", ts + 1), &recent, &desktops(), false);
				}
				// sent by another session, with some other window in front
				9 => {
					let recent = [windows[1 + pick(2) as usize].clone()];
					t.apply(Tool::Claude, event("p", "Stop", ts), &[], &desktops(), false);
					t.apply(Tool::Claude, event("p", "UserPromptSubmit", ts + 1), &recent, &desktops(), false);
				}
				// and to the child, which has no window, with any in front
				11 => {
					let desktop = format!("D{}", pick(5));
					let more = [at(8, window("Somebody", &desktop)), at(9, terminal("me@pc", &desktop))];
					let front = windows.iter().chain(&more).nth(pick(5) as usize).unwrap().clone();
					t.apply(Tool::Claude, event("c", "Stop", ts), &[], &desktops(), false);
					t.apply(Tool::Claude, event("c", "UserPromptSubmit", ts + 1), &[front], &desktops(), false);
				}
				_ => {}
			}
			// nothing but a move waits for the windows to be looked at
			if what > 1 {
				let view = shown(&t, "c");
				assert_eq!((view.desktop, view.window), (windows[0].desktop.clone(), Some(1)), "run {run}, not looked: {done:?}");
			}
			// which desktop a window is on cannot be told now and then
			if what == 10 {
				let mut unread = windows.clone();
				unread[pick(2) as usize].desktop = None;
				place(&mut t, &unread);
			} else {
				place(&mut t, &windows);
			}
			let view = shown(&t, "c");
			assert_eq!((view.desktop, view.window), (windows[0].desktop.clone(), Some(1)), "run {run}: {done:?}");
		}
	}
}
