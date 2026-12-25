//! All sessions and the rules that move them, from hook events, windows and
//! names read from disk. No I/O: what it needs from Windows or the disk is
//! handed in, so every rule is unit tested (`tracker/tests.rs`).

use std::collections::{HashMap, HashSet};

use super::event::{Event, Hook, in_turn, next_state};
use super::model::{Detail, State, Tool, View};
use super::names::ClaudeRead;
use super::session::{Evidence, REVIEW_OVERDUE_MS, Sent, Session};
use super::windows::{CLAUDE_APP_TITLE, is_titled, typed_from};
use crate::win::window::WindowInfo;

/// The refresh key removes a Codex session with no known desktop once it has
/// been quiet for this long.
const SWEEP_IDLE_MS: u64 = 30 * 60 * 1000;
/// How often a session's name, and who reviews an approval request while that
/// is not known, is read again from disk.
const NAME_REFRESH_MS: u64 = 10_000;
/// Codex names its automatic approval-review subagents like this.
const CODEX_REVIEWER: &str = "Guardian review";

/// Claude Code holds a prompt sent while it is busy and runs its hook only
/// when it takes the prompt in, by when the user may well be on another
/// desktop. (Codex takes such a prompt in at once: its hook comes while the
/// window it was typed into is still around.)
fn hook_waits_for_busy_session(tool: Tool) -> bool {
	tool == Tool::Claude
}

/// The key of a session in `Tracker::sessions` and `View::id`.
pub fn key(tool: Tool, session_id: &str) -> String {
	format!("{tool:?}:{session_id}")
}

/// A transcript due to be read.
#[derive(Debug, PartialEq)]
pub struct TranscriptDue {
	/// Of the session in `Tracker::sessions`.
	pub key: String,
	/// The session's id.
	pub id: String,
	pub path: String,
	/// How far it has been read.
	pub offset: u64,
}

/// What is due to be read from disk (`Tracker::names_due`).
pub struct NamesDue {
	pub claude: Vec<TranscriptDue>,
	/// Whether the Codex thread names and settings are.
	pub codex: bool,
}

/// A prompt of a Claude session of which it is to be read from the session's
/// transcript who sent it (`Tracker::prompt_read`).
#[derive(Debug, PartialEq)]
pub struct PromptDue {
	/// The session's key.
	pub key: String,
	/// The transcript.
	pub path: String,
	/// The prompt's id.
	pub prompt: String,
}

/// A turn of a Codex thread whose reviewer is to be read from the thread's
/// transcript (`Tracker::reviewers_due`).
#[derive(Debug, PartialEq)]
pub struct TurnDue {
	/// The session's key.
	pub key: String,
	/// The transcript.
	pub path: String,
	/// The turn's id.
	pub turn: String,
}

#[derive(Default)]
pub struct Tracker {
	/// Live sessions, and ended ones kept for a while (`Session::ended`).
	pub sessions: HashMap<String, Session>,
}

impl Tracker {
	/// Apply one hook event. Returns whether anything may have changed.
	///
	/// `recent` is the windows that were in front around the time of a
	/// prompt, likeliest first (see `front::around`); `desktops` the GUIDs of
	/// the desktops there are now.
	pub fn apply(&mut self, tool: Tool, mut event: Event, recent: &[WindowInfo], desktops: &[String], codex_auto_review: bool) -> bool {
		// Codex reports its subagents with agent_*, under the parent's session
		// id. Claude reports subagent work inside the parent session, which is fine.
		if tool == Tool::Codex && (event.agent_id.is_some() || event.agent_type.is_some()) {
			return false;
		}
		let key = key(tool, &event.session_id);
		if self.sessions.get(&key).and_then(|s| s.ended).is_some_and(|ended| event.ts <= ended) {
			return false; // from before the session ended
		}
		if event.hook == Hook::SessionEnd {
			let session = self.sessions.entry(key).or_insert_with(|| Session::new(tool, &event.session_id, event.ts));
			if event.ts < session.last {
				log::info!("{tool:?} {}: an old SessionEnd arrived late, ignored", session.label());
				return false; // the session has gone on since
			}
			// its transcript says who started it, which those it started itself
			// may need still (`above_live`), also when this is all we hear of it
			session.take_in(&mut event);
			if session.ended.is_none() {
				log::info!("{tool:?} {}: ended", session.label());
			}
			session.end(event.ts);
			return true;
		}

		let others = self.others(tool, &key);
		let session = self.sessions.entry(key).or_insert_with(|| Session::new(tool, &event.session_id, event.ts));
		if let Some(ended) = session.ended.take() {
			// Resumed: a fresh start, but its name and desktop are still good.
			log::info!("{tool:?} {}: resumed", session.label());
			session.state = State::Idle;
			session.since = event.ts;
			session.last = ended;
		}
		let before = session.shown(event.ts, codex_auto_review).0;

		session.take_in(&mut event);
		if event.hook == Hook::SessionStart {
			let source = event.source.as_deref().unwrap_or("?");
			log::info!("{tool:?} {}: session start ({source})", session.label());
		}
		if event.hook == Hook::UserPromptSubmit {
			prompt_sent(session, &event, recent, desktops, &others);
		}

		if in_turn(&event) {
			session.prompted = true; // also when the prompt itself was missed
		}

		session.track_calls(&event);
		if let Some(tasks) = event.background_tasks.as_ref().filter(|t| !t.is_empty()) {
			let tasks: Vec<String> = tasks.iter().map(|t| format!("{} {}", t.kind, t.status)).collect();
			log::info!("{tool:?} {}: turn over, background work going on: {tasks:?}", session.label());
		}
		if event.ts >= session.last {
			session.last = event.ts;
			session.background = event.background_tasks.iter().flatten().map(|t| t.kind.clone()).collect();
			if let Some(state) = next_state(&event)
				&& state != session.state
			{
				session.state = state;
				session.since = event.ts;
			}
		}
		let after = session.shown(event.ts, codex_auto_review).0;
		if after != before {
			log::info!("{tool:?} {}: {before:?} -> {after:?} ({})", session.label(), event.hook.name());
		}
		true
	}

	/// The sessions of `tool` but `key`: a window titled with the name of one
	/// is that one's (`place_by_prompt`).
	fn others(&self, tool: Tool, key: &str) -> Vec<Other> {
		let others = self.sessions.iter().filter(|(k, s)| *k != key && s.tool == tool);
		others
			.filter_map(|(_, s)| Some(Other { name: s.name.clone()?, typed_in: s.window.filter(|_| s.typed_in), ended: s.ended.is_some() }))
			.collect()
	}

	/// The prompt of session `id` waiting to be told who sent it, if any.
	pub fn prompt_due(&self, tool: Tool, id: &str) -> Option<PromptDue> {
		let key = key(tool, id);
		let s = self.sessions.get(&key)?;
		let (path, prompt) = (s.transcript.clone()?, s.sent.as_ref()?.id.clone());
		Some(PromptDue { key, path, prompt })
	}

	/// Whether the user sent the prompt `due`, as read from the transcript
	/// (`None` = it does not say, nor will it): if so, that shows where the
	/// session is. Returns whether it moved.
	pub fn prompt_read(&mut self, due: &PromptDue, by_user: Option<bool>, desktops: &[String]) -> bool {
		let Some(s) = self.sessions.get_mut(&due.key) else { return false };
		let Some(sent) = s.sent.take_if(|sent| sent.id == due.prompt) else { return false };
		if by_user == Some(false) {
			log::info!("{:?} {}: prompt not sent by the user, no window looked for", s.tool, s.label());
			return false;
		}
		let (tool, before) = (s.tool, (s.desktop.clone(), s.window));
		let others = self.others(tool, &due.key);
		let Some(s) = self.sessions.get_mut(&due.key) else { return false };
		place_by_prompt(s, by_user.is_some(), &sent.windows, desktops, &others);
		(s.desktop.clone(), s.window) != before
	}

	/// Sessions to show on the deck. `desktops` are the GUIDs of the desktops
	/// there are now.
	pub fn views(&self, now: u64, codex_auto_review: bool, desktops: &[String]) -> Vec<View> {
		self.sessions
			.iter()
			.filter(|(_, s)| s.visible())
			.map(|(id, s)| {
				let (state, since) = s.shown(now, codex_auto_review);
				let (mut window, mut by_parent, mut title) = (s.window, None, Some(s.label()));
				let (desktop, placed_by) = if s.on_one_of(desktops) {
					(s.desktop.clone(), s.desktop_from.label())
				} else if let Some(desktop) = s.desktop.is_none().then(|| self.namesake_desktop(s)).flatten() {
					(Some(desktop), "Claude namesake")
				} else if let Some(parent) = self.placed_ancestor(s, desktops) {
					window = parent.window;
					by_parent = Some(parent.label());
					// a folder is no title: another session's window may have it
					title = parent.title();
					(parent.desktop.clone(), "Parent session")
				} else {
					(s.desktop.clone(), s.desktop_from.label())
				};
				let detail = Detail {
					folder: s.folder(),
					placed_by,
					background: if state == State::Background { s.background.clone() } else { Vec::new() },
					asks: s.waiting(now, codex_auto_review),
					last: s.last,
				};
				View {
					id: id.clone(),
					tool: s.tool,
					label: s.label(),
					state,
					stale: s.is_stale(now),
					since,
					desktop,
					by_parent,
					title,
					window,
					detail,
				}
			})
			.collect()
	}

	/// Take a session off the deck by hand, as the refresh key does with one
	/// that looks closed: it comes back with its next event. Returns its label.
	pub fn hide(&mut self, id: &str, now: u64) -> Option<String> {
		let s = self.sessions.get_mut(id).filter(|s| s.ended.is_none())?;
		s.end(now);
		Some(format!("{:?} {}", s.tool, s.label()))
	}

	/// Every ChatGPT window is titled just "ChatGPT", so a Codex thread that
	/// has not had a prompt typed since we started tracking it borrows the
	/// desktop of the Claude session with the same name (the user names a
	/// project's Claude session and Codex thread alike). Not stored, so it
	/// follows the Claude window if it moves; none if same-named sessions sit
	/// on different desktops.
	fn namesake_desktop(&self, codex: &Session) -> Option<String> {
		if codex.tool != Tool::Codex {
			return None;
		}
		let name = codex.name.as_deref()?.trim();
		let mut desktops = self
			.sessions
			.values()
			.filter(|s| s.tool == Tool::Claude && !s.hidden && s.ended.is_none())
			.filter(|s| s.name.as_deref().is_some_and(|n| n.trim().eq_ignore_ascii_case(name)))
			.filter_map(|s| s.desktop.as_deref());
		let first = desktops.next()?;
		desktops.all(|d| d == first).then(|| first.to_owned())
	}

	/// A session started by another one, whose own window has never been
	/// opened, or was on a desktop that is not among `desktops` any more,
	/// borrows the place of the one that started it: there it is reached from,
	/// and most often it is opened there. If that one's desktop
	/// is not known either, or is not among `desktops` any more, of the one
	/// that started that, and so on. A guess, so it is not stored: its own
	/// window, or a prompt, says better.
	fn placed_ancestor(&self, s: &Session, desktops: &[String]) -> Option<&Session> {
		let mut parent = s.parent.as_deref()?;
		// no more steps than there are sessions: they may name each other
		for _ in 0..self.sessions.len() {
			let above = self.sessions.get(&key(s.tool, parent))?;
			if above.on_one_of(desktops) {
				return Some(above);
			}
			parent = above.parent.as_deref()?;
		}
		None
	}

	/// The keys of the sessions above one that has not ended (`Session::parent`),
	/// all the way up. The place of any of them may be borrowed
	/// (`placed_ancestor`), so they are kept up to date also when they have
	/// ended themselves: one hidden by hand still has its window.
	fn above_live(&self) -> HashSet<String> {
		let mut above = HashSet::new();
		for mut s in self.sessions.values().filter(|s| s.ended.is_none()) {
			while let Some(up) = s.parent.as_deref().map(|p| key(s.tool, p)) {
				let Some(parent) = self.sessions.get(&up) else { break };
				if !above.insert(up) {
					break; // been there: they may name each other
				}
				s = parent;
			}
		}
		above
	}

	/// Put `tool`'s sessions on the desktop of the app window that shows them
	/// by name (`windows::is_titled`): a Claude window titled with the session
	/// name, a ChatGPT window showing the Codex thread. Returns whether there
	/// is anything new to show or save: one has moved, or is in another window
	/// on the same desktop. Of several windows with its name, all on one
	/// desktop, it stays with the one recorded: the others may be another
	/// session's. When they sit on different desktops, what is recorded stays.
	///
	/// When another Claude session has the same name, also one that has ended,
	/// for as long as it is kept (one hidden by hand still has its window), the
	/// name does not tell whose window it is. A session then goes along with
	/// the window recorded for it for as long as that is open, wherever the
	/// others are, also when its desktop cannot be told for once. After that,
	/// what is recorded stays:
	/// - with no place on any of `desktops` (GUIDs of those there are now): one
	///   that another session started may well have no window at all;
	/// - for one that has ended, but is above one that has not (`above_live`);
	/// - when every window with that name is the one recorded for another.
	///
	/// A Claude window titled just "Claude" says nothing of whose it is, but
	/// for the one recorded for a session, whose title is gone for a while. Not
	/// even to a session of that name: a session whose place is not known is
	/// shown as such, and a prompt says where it is.
	pub fn place_by_names(&mut self, tool: Tool, windows: &[WindowInfo], desktops: &[String]) -> bool {
		let names: Vec<(String, String, Option<isize>)> =
			self.sessions.iter().filter(|(_, s)| s.tool == tool).filter_map(|(k, s)| Some((k.clone(), s.title()?, s.window))).collect();
		let above = self.above_live();
		let mut any = false;
		for (k, s) in self.sessions.iter_mut().filter(|(k, s)| s.tool == tool && (s.ended.is_none() || above.contains(*k))) {
			let its_name = |w: &WindowInfo| s.name.as_deref().is_some_and(|name| is_titled(w, name));
			let untitled = |w: &WindowInfo| tool == Tool::Claude && w.title == CLAUDE_APP_TITLE;
			let named = || windows.iter().filter(|w| its_name(w) && !untitled(w) && w.desktop.is_some());
			let recorded = |w: &&WindowInfo| s.window == Some(w.hwnd);
			let own = windows.iter().filter(recorded).find(|w| its_name(w) || untitled(w));
			let title = s.title();
			let namesakes = || names.iter().filter(|(other, n, _)| tool == Tool::Claude && other != k && Some(n) == title.as_ref());
			let shared = namesakes().next().is_some();
			let anothers = |w: &WindowInfo| namesakes().any(|(_, _, window)| *window == Some(w.hwnd));
			let mut on_one = named();
			let first = on_one.next().filter(|first| on_one.all(|w| w.desktop == first.desktop));
			let its = if shared {
				let known = s.ended.is_none() && s.on_one_of(desktops);
				own.or_else(|| first.filter(|_| known).and_then(|_| named().find(|w| !anothers(w))))
			} else if named().next().is_some() {
				first.map(|first| named().find(recorded).unwrap_or(first))
			} else {
				own
			};
			let before = s.window;
			s.window_gone = own.is_none();
			let Some(its) = its else { continue };
			let moved = s.place(its, Evidence::App);
			if moved {
				log::info!("{tool:?} {}: placed by its app window", s.label());
			}
			any |= moved || s.window != before;
		}
		any
	}

	/// Remove sessions that look closed, for the refresh key. Returns their
	/// labels.
	///
	/// A closed session does not always send SessionEnd. Sessions that need
	/// the user or are at work stay whatever the windows say. Of the rest:
	/// - Claude goes when no window is titled with its name, and none titled
	///   just "Claude" may be its own: one on its desktop, or the one that
	///   placed it, wherever that is now. With no place recorded on any of
	///   `desktops` (GUIDs of those there are now), any may be.
	/// - Codex goes when no ChatGPT window shows its thread (`codex_threads`,
	///   read through UI Automation). When that could not be read, all that
	///   is known is where the windows are (`codex`), and it goes when its
	///   desktop has no ChatGPT window left, or, with no desktop recorded,
	///   when nothing has happened in it for `SWEEP_IDLE_MS`.
	///
	/// They are marked ended, not dropped: one cleared by mistake comes back
	/// with its next hook event, name and desktop intact.
	pub fn sweep(
		&mut self,
		now: u64,
		codex_auto_review: bool,
		desktops: &[String],
		claude: &[WindowInfo],
		codex: &[WindowInfo],
		codex_threads: Option<&[WindowInfo]>,
	) -> Vec<String> {
		let own = |s: &Session| s.name.as_deref().is_some_and(|n| claude.iter().any(|w| is_titled(w, n)));
		let closed = |s: &Session| {
			let state = s.shown(now, codex_auto_review).0;
			let at_work = state.at_work() && !s.is_stale(now);
			if s.ended.is_some() || state.needs_user() || at_work {
				return false;
			}
			match s.tool {
				Tool::Claude => {
					let maybe = |w: &WindowInfo| !s.on_one_of(desktops) || w.desktop == s.desktop || s.window == Some(w.hwnd);
					!own(s) && !claude.iter().any(|w| w.title == CLAUDE_APP_TITLE && maybe(w))
				}
				Tool::Codex => match (codex_threads, s.name.as_deref(), &s.desktop) {
					(Some(threads), Some(name), _) => !threads.iter().any(|w| w.title == name),
					(_, _, Some(desktop)) => !codex.iter().any(|w| w.desktop.as_ref() == Some(desktop)),
					(_, _, None) => now.saturating_sub(s.last.max(s.since)) > SWEEP_IDLE_MS,
				},
			}
		};
		let mut gone = Vec::new();
		for s in self.sessions.values_mut().filter(|s| closed(s)) {
			gone.push(format!("{:?} {}", s.tool, s.label()));
			s.end(now);
		}
		gone
	}

	/// Forget sessions, live or ended, that are too old. Returns whether a
	/// live one went.
	pub fn prune(&mut self, now: u64) -> bool {
		let live = |sessions: &HashMap<String, Session>| sessions.values().filter(|s| s.ended.is_none()).count();
		let before = live(&self.sessions);
		self.sessions.retain(|_, s| !s.forgotten(now));
		live(&self.sessions) != before
	}

	// ---- names, read from disk by `names`

	/// Sessions whose name, and the one that started them, is due to be read
	/// again.
	pub fn names_due(&self, now: u64) -> NamesDue {
		let above = &self.above_live();
		let due = |tool: Tool| {
			let wanted = move |k: &String, s: &Session| s.tool == tool && (s.ended.is_none() || above.contains(k));
			self.sessions.iter().filter(move |(k, s)| wanted(k, s) && now.saturating_sub(s.name_checked) >= NAME_REFRESH_MS)
		};
		NamesDue {
			claude: due(Tool::Claude)
				.filter_map(|(k, s)| {
					Some(TranscriptDue { key: k.clone(), id: s.id.clone(), path: s.transcript.clone()?, offset: s.title_offset })
				})
				.collect(),
			codex: due(Tool::Codex).next().is_some(),
		}
	}

	/// The turns with an open approval request not known to go to the automatic
	/// reviewer or to the user, each once, where a transcript may say. They are
	/// taken to be read now: due again only after a while.
	pub fn reviewers_due(&mut self, now: u64) -> Vec<TurnDue> {
		let mut due = Vec::new();
		for (key, s) in self.sessions.iter_mut().filter(|(_, s)| s.tool == Tool::Codex && s.ended.is_none()) {
			let Some(path) = &s.transcript else { continue };
			for ask in s.asks.iter_mut().filter(|a| a.reviewer.is_none() && a.next_read <= now) {
				let Some(turn) = &ask.turn else { continue };
				ask.next_read = now + NAME_REFRESH_MS;
				let turn = TurnDue { key: key.clone(), path: path.clone(), turn: turn.clone() };
				if !due.contains(&turn) {
					due.push(turn);
				}
			}
		}
		due
	}

	/// Read all of that again at the next chance (the refresh key).
	pub fn names_due_now(&mut self) {
		for s in self.sessions.values_mut() {
			s.name_checked = 0;
			s.asks.iter_mut().for_each(|a| a.next_read = 0);
		}
	}

	/// The session whose transcript was read, unless a hook has named another
	/// one since: then what was read, and how far, says nothing about that.
	fn read_from(&mut self, key: &str, path: &str) -> Option<&mut Session> {
		self.sessions.get_mut(key).filter(|s| s.transcript.as_deref() == Some(path))
	}

	/// What was read from a Claude session's transcript (`path`): its newest
	/// title and the session that started it, if found, and how far it has been
	/// read. No session found in all of it: none is known any more, whatever
	/// was read, and saved, before. Returns whether its name or that session
	/// changed.
	pub fn claude_read(&mut self, key: &str, path: &str, read: ClaudeRead, now: u64) -> bool {
		let Some(s) = self.read_from(key, path) else { return false };
		s.name_checked = now;
		s.title_offset = read.read_to;
		let mut any = false;
		if read.title.is_some() && read.title != s.name {
			s.name = read.title;
			any = true;
		}
		if (read.parent.is_some() || read.whole) && read.parent != s.parent {
			s.parent = read.parent;
			any = true;
		}
		any
	}

	/// What a Codex thread's transcript says of a turn: whether its approval
	/// requests go to the automatic reviewer or to the user, or neither
	/// (`None`), if it could be read. It only ever adds what was not known, so
	/// it does not matter which of several reads comes first, or fails.
	/// Returns whether anything changed.
	pub fn codex_reviewer_read(&mut self, turn: &TurnDue, read: std::io::Result<Option<bool>>, now: u64) -> bool {
		let Some(s) = self.read_from(&turn.key, &turn.path) else { return false };
		let Ok(reviewer) = read else { return false };
		let mut any = false;
		for ask in s.asks.iter_mut().filter(|a| a.reviewer.is_none() && a.turn.as_ref() == Some(&turn.turn)) {
			ask.reviewer = reviewer;
			any |= reviewer.is_some();
			// the turn began before its request: it will not turn up any more
			if reviewer.is_none() && now.saturating_sub(ask.at) >= REVIEW_OVERDUE_MS {
				ask.next_read = u64::MAX;
			}
		}
		if any {
			log::info!("Codex {}: this turn's approval requests go to the automatic reviewer: {reviewer:?}", s.label());
		}
		any
	}

	/// The Codex thread names, by thread id. The automatic reviewer's threads
	/// are kept out of sight. Returns whether a name changed.
	pub fn codex_names_read(&mut self, names: &HashMap<String, String>, now: u64) -> bool {
		let mut any = false;
		for s in self.sessions.values_mut().filter(|s| s.tool == Tool::Codex) {
			s.name_checked = now;
			if let Some(name) = names.get(&s.id) {
				let hidden = name == CODEX_REVIEWER;
				if s.name.as_deref() != Some(name) || s.hidden != hidden {
					s.name = Some(name.clone());
					s.hidden = hidden;
					any = true;
				}
			}
		}
		any
	}
}

/// Another session of the same tool, for `place_by_prompt`.
struct Other {
	name: String,
	/// The window its last prompt was typed into, as far as known.
	typed_in: Option<isize>,
	ended: bool,
}

/// A prompt was sent: where the session is can be told by it, at once or, for
/// Claude Code, once its transcript says that the user sent it (`prompt_read`).
fn prompt_sent(session: &mut Session, event: &Event, recent: &[WindowInfo], desktops: &[String], others: &[Other]) {
	let tool = session.tool;
	session.prompted = true;
	session.name_checked = 0; // a first prompt is when names usually appear
	// In Background, the prompt is most likely Claude Code waking the
	// session up when its background work is done: nobody typed it.
	let busy = matches!(session.state, State::Working | State::Input | State::Background) || !session.asks.is_empty();
	if hook_waits_for_busy_session(tool) && busy && !session.is_stale(event.ts) {
		if let Some(front) = recent.first() {
			let label = session.label();
			log::info!("{tool:?} {label}: prompt held while busy or sent by Claude Code itself, desktop of {:?} not used", front.title);
		}
		return;
	}
	match event.prompt_id.clone().filter(|_| tool == Tool::Claude && session.transcript.is_some()) {
		Some(id) => session.sent = Some(Sent { id, windows: recent.to_vec() }),
		None => place_by_prompt(session, tool == Tool::Codex, recent, desktops, others),
	}
}

/// Put the session on the desktop of the window its prompt was most likely
/// typed into, of those in front around then (`recent`). A window titled with
/// the name of another of the tool's sessions (`others`) that has not ended is
/// that session's. But a Claude session with no place on any of `desktops`
/// that has the same name is not put anywhere by it
/// (`Tracker::place_by_names`), so for that one only the window the other's
/// prompt was typed into is another's. That the other was put there by the
/// name alone does not count: the window may be this one's.
///
/// A Claude session that has the name of another, also of one that has ended,
/// stays with its own window until that is known to be gone, as in
/// `place_by_names`, which could not put it right.
///
/// When it is not known that the user sent the prompt (`by_user`), it may have
/// come from another session, with any window in front. Then a session that
/// another one started, and that is shown where that one is, goes only to a
/// window with its own name.
fn place_by_prompt(session: &mut Session, by_user: bool, recent: &[WindowInfo], desktops: &[String], others: &[Other]) {
	let tool = session.tool;
	// The hook comes a moment after the prompt was sent (about 2 s for
	// Codex), and the user may have clicked another window since, so any
	// window in front lately that the prompt could have been typed into will
	// do, the likeliest first.
	let by_prompt_only = tool == Tool::Claude && !session.on_one_of(desktops);
	let named = |w: &WindowInfo| session.name.as_deref().is_some_and(|name| is_titled(w, name));
	let own = |w: &WindowInfo| session.window == Some(w.hwnd) && (named(w) || w.title == CLAUDE_APP_TITLE);
	let title = session.title();
	let shared = tool == Tool::Claude && others.iter().any(|o| title.as_deref() == Some(o.name.trim()));
	let keeps = shared && session.desktop_from != Evidence::Terminal && session.window.is_some() && !session.window_gone;
	let only_named = by_prompt_only && session.parent.is_some() && !by_user;
	let could_be = |w: &&WindowInfo| {
		if keeps {
			return own(w);
		}
		let anothers = |o: &Other| {
			!o.ended && is_titled(w, &o.name) && (!by_prompt_only || session.name.as_ref() != Some(&o.name) || o.typed_in == Some(w.hwnd))
		};
		!others.iter().any(anothers) && (!only_named || named(w))
	};
	let mut windows = recent.iter().filter(|w| typed_from(tool, &w.process).is_some() && w.desktop.is_some());
	let typed_in = windows.find(could_be).and_then(|w| Some((w.desktop.as_deref()?, typed_from(tool, &w.process)?, w)));
	let label = session.label();
	match (typed_in, recent.first()) {
		(Some((desktop, evidence, window)), _) => {
			let moved = session.place(window, evidence);
			session.typed_in |= session.window == Some(window.hwnd);
			if !moved && session.desktop.as_deref() != Some(desktop) {
				log::info!(
					"{tool:?} {label}: {:?} {:?} is weaker evidence than what placed it, desktop kept",
					window.process,
					window.title
				);
			}
		}
		(None, Some(front)) => log::info!(
			"{tool:?} {label}: no window it could be typed into in front lately ({:?} {:?}), desktop not recorded",
			front.process,
			front.title
		),
		(None, None) => {}
	}
}

#[cfg(test)]
mod tests;
