//! One session as the tracker keeps it: what its events have said, where it
//! is, and the tool calls and approval requests still open.

use serde::{Deserialize, Serialize};

use super::event::{Event, Hook};
use super::model::{State, Tool};
use super::windows::{is_still, is_titled, is_untitled, typed_from};
use crate::win::window::WindowInfo;

/// A session still "working" with no event for this long is shown as unknown
/// (Claude Code has no hook for Esc / interrupt).
pub(super) const STALE_MS: u64 = 15 * 60 * 1000;
/// Sessions with no event for this long are dropped.
pub(super) const FORGET_MS: u64 = 12 * 60 * 60 * 1000;
/// An automatic review takes seconds. A request open for longer than this has
/// been reviewed, if it is known to go to the automatic reviewer: no event says
/// so, but its call is running. If only the config file says so, it is shown as
/// waiting for the user after all: the thread, or the app whose tool it is, may
/// not be using the reviewer the file names (`Session::ask_state`).
pub(super) const REVIEW_OVERDUE_MS: u64 = 2 * 60 * 1000;
/// Codex runs the calls of one batch at once, so they start and make their
/// approval requests within moments of each other; the next batch only starts
/// after every call has come back and the model has answered again, which
/// takes longer than this.
const BATCH_GAP_MS: u64 = 1_000;
/// Finished calls remembered per session, for requests that arrive after them.
const FINISHED_KEEP: usize = 16;

/// Codex: whether what happened at `at` is of an earlier batch than a call
/// that started at `latest`.
fn earlier_batch(at: u64, latest: u64) -> bool {
	at.saturating_add(BATCH_GAP_MS) < latest
}

/// What a recorded desktop rests on, weakest first. A prompt only moves a
/// session to another desktop on evidence at least as strong as what put it
/// where it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Evidence {
	/// Recorded before this was kept, or not known.
	#[default]
	Unknown,
	/// A prompt sent while a terminal was in front. Many terminals are not
	/// the agent (an SSH session, a build), so this is easily wrong.
	Terminal,
	/// The agent's own app: a prompt sent from it, or its window.
	App,
}

impl Evidence {
	/// For the detail screen.
	pub fn label(self) -> &'static str {
		match self {
			Evidence::Unknown => "Unknown",
			Evidence::Terminal => "Terminal",
			Evidence::App => "App window",
		}
	}
}

/// An approval request that has not been answered as far as we know.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
	/// Hash of the tool call it is for; 0 = unknown.
	pub call: u64,
	pub at: u64,
	/// Codex: known to go to whoever reviews the thread's requests
	/// (`Event::goes_to_threads_reviewer`).
	#[serde(default)]
	pub threads: bool,
	/// Codex: the id of the turn it was made in.
	#[serde(default)]
	pub turn: Option<String>,
	/// Codex: whether that turn's requests go to the automatic reviewer or
	/// else to the user, as the thread's transcript says; `None` = not known.
	/// Once known, it stays so: a turn's reviewer does not change.
	#[serde(default)]
	pub reviewer: Option<bool>,
	/// Codex: when to look for that in the transcript (again): 0 = at once.
	#[serde(skip)]
	pub next_read: u64,
}

impl Ask {
	pub fn new(call: u64, at: u64) -> Self {
		Ask { call, at, threads: false, turn: None, reviewer: None, next_read: 0 }
	}
}

/// A tool call that has started and not finished.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Call {
	pub id: String,
	pub at: u64,
}

/// A tool call that finished without an approval request being open for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finished {
	pub id: Option<String>,
	pub call: u64,
	pub at: u64,
}

/// Saved as it is in `agents.json` (see `store`): fields added later need
/// `#[serde(default)]`, so that files from older versions still load.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
	pub tool: Tool,
	pub id: String,
	pub name: Option<String>,
	pub cwd: Option<String>,
	pub transcript: Option<String>,
	/// Claude: the id of the session that started this one, as its transcript
	/// says, if one did. Empty: one did, but which cannot be told (any more).
	#[serde(default)]
	pub parent: Option<String>,
	/// What the events say apart from approvals (never Permission / Reviewing;
	/// those come from `asks`, see `shown`).
	pub state: State,
	/// When `state` last changed (ms since epoch, taken in the hook).
	pub since: u64,
	/// Newest hook time seen; older events arriving late do not change `state`.
	pub last: u64,
	/// Virtual desktop GUID.
	pub desktop: Option<String>,
	/// What `desktop` rests on, and so of what kind `window` was. Kept with
	/// `window` when the desktop is given up (`give_up_unbacked_place`).
	#[serde(default)]
	pub desktop_from: Evidence,
	/// Handle of the window that placed it: the one its last prompt was typed
	/// into, or its app window. Brought to the front when its key is pressed.
	#[serde(default)]
	pub window: Option<isize>,
	/// A prompt of this session was typed into `window`, as far as known since
	/// we started: that it only has its name says less (`place_by_prompt`).
	#[serde(skip)]
	pub typed_in: bool,
	/// `window` was not open any more when last looked, or had the title of
	/// something else (`Tracker::place_by_names`). Not so until looked.
	#[serde(skip)]
	pub window_gone: bool,
	/// Whether `window` had its name, when it placed it or since
	/// (`Tracker::place_by_names`). None when that is not known, as for one
	/// recorded before we started: this is not saved.
	#[serde(skip)]
	pub backed: Option<bool>,
	/// `window` had the title of something else when last looked: that title,
	/// and whether the name was read from disk after it was first seen there,
	/// if it can be. Until then it may be the new name of this very session
	/// (`Tracker::renames_to_read`).
	#[serde(skip)]
	pub retitled: Option<(String, bool)>,
	/// A prompt has been typed into this session since we started tracking
	/// it, as its hook says, or that of a turn going on (`event::in_turn`).
	#[serde(default)]
	pub prompted: bool,
	/// Not a session to show (Codex reviewer threads and other subagents).
	#[serde(default)]
	pub hidden: bool,
	#[serde(default)]
	pub asks: Vec<Ask>,
	#[serde(default)]
	pub open: Vec<Call>,
	#[serde(default)]
	pub finished: Vec<Finished>,
	/// When a turn or a batch of calls last ended: approval requests from
	/// before then are settled, also ones that arrive late.
	#[serde(default)]
	pub settled: u64,
	/// Codex: when the latest tool call started (see `BATCH_GAP_MS`).
	#[serde(default)]
	pub latest_start: u64,
	/// The kind of each piece of background work the last turn left going.
	#[serde(default)]
	pub background: Vec<String>,
	/// When the session ended (or was cleared away by the refresh key). It
	/// is kept, unseen, so that events from before then are dropped and so
	/// that its name and desktop are still known if it is resumed.
	#[serde(default)]
	pub ended: Option<u64>,
	/// When its name was last read from disk (see `names`).
	#[serde(skip)]
	pub name_checked: u64,
	/// How far the transcript has been searched for a title, and for the
	/// session that started this one.
	#[serde(skip)]
	pub title_offset: u64,
}

impl Session {
	pub fn new(tool: Tool, id: &str, ts: u64) -> Self {
		Session {
			tool,
			id: id.to_owned(),
			name: None,
			cwd: None,
			transcript: None,
			parent: None,
			state: State::Idle,
			since: ts,
			last: 0,
			desktop: None,
			desktop_from: Evidence::Unknown,
			window: None,
			typed_in: false,
			window_gone: false,
			backed: None,
			retitled: None,
			prompted: false,
			hidden: false,
			asks: Vec::new(),
			open: Vec::new(),
			finished: Vec::new(),
			settled: 0,
			latest_start: 0,
			background: Vec::new(),
			ended: None,
			name_checked: 0,
			title_offset: 0,
		}
	}

	/// What an event says of the session itself: its folder, transcript and
	/// name.
	pub fn take_in(&mut self, event: &mut Event) {
		if let Some(cwd) = event.cwd.take() {
			self.cwd = Some(cwd);
		}
		if let Some(path) = event.transcript_path.take() {
			if self.transcript.as_ref() != Some(&path) {
				// another file: how far the old one was read, and what was
				// not found there, says nothing
				self.title_offset = 0;
				self.asks.iter_mut().for_each(|a| a.next_read = 0);
			}
			self.transcript = Some(path);
		}
		if let Some(title) = event.session_title.take().filter(|t| !t.trim().is_empty()) {
			self.name = Some(title);
		}
	}

	/// The session is over as of `ts`; see `ended`.
	pub fn end(&mut self, ts: u64) {
		self.ended = Some(ts);
		self.settle(ts);
	}

	/// Nothing has happened in it for so long that it is not worth keeping.
	pub fn forgotten(&self, now: u64) -> bool {
		now.saturating_sub(self.last.max(self.since).max(self.ended.unwrap_or(0))) >= FORGET_MS
	}

	/// Put the session on `window`'s desktop, unless what put it where it is
	/// was stronger evidence. Returns whether it moved.
	pub fn place(&mut self, window: &WindowInfo, evidence: Evidence) -> bool {
		let Some(desktop) = window.desktop.as_deref() else { return false };
		if self.desktop.is_some() && evidence < self.desktop_from {
			return false;
		}
		if window.hwnd != 0 && !self.is_recorded(window) {
			self.window = Some(window.hwnd);
			self.typed_in = false;
			self.window_gone = false;
		}
		self.desktop_from = evidence;
		if self.desktop.as_deref() == Some(desktop) {
			return false;
		}
		self.desktop = Some(desktop.to_owned());
		true
	}

	/// What is saved of where it is.
	pub fn placement(&self) -> (Option<String>, Evidence, Option<isize>) {
		(self.desktop.clone(), self.desktop_from, self.window)
	}

	/// What `desktop` rests on, as shown.
	pub fn placed_by(&self) -> &'static str {
		if self.desktop.is_some() { self.desktop_from } else { Evidence::Unknown }.label()
	}

	/// Whether `w` is a window of its app titled with its name.
	pub fn is_app_titled(&self, w: &WindowInfo) -> bool {
		typed_from(self.tool, &w.process) == Some(Evidence::App) && self.name.as_deref().is_some_and(|name| is_titled(w, name))
	}

	/// Whether `w`, a window there is now, is the one recorded for it, as far as
	/// its handle and its kind tell (`is_still`). The handle alone says nothing:
	/// that of a closed window is used again.
	pub fn is_recorded(&self, w: &WindowInfo) -> bool {
		self.window == Some(w.hwnd) && is_still(self.tool, self.desktop_from, w)
	}

	/// Whether `w` is the window recorded for it, and still its own as far as
	/// can be told: one of its app has its name, or for a while just the app's;
	/// what a terminal is titled says nothing.
	pub fn is_own(&self, w: &WindowInfo) -> bool {
		self.is_recorded(w) && (self.desktop_from == Evidence::Terminal || self.is_app_titled(w) || is_untitled(self.tool, w))
	}

	/// Whether `w` may tell where this is. For a session that another one
	/// started, only a window of its app with its name does, and that one still
	/// when it shows just the app's name for a while.
	pub fn may_be_in(&self, w: &WindowInfo) -> bool {
		let named = self.is_app_titled(w) && !is_untitled(self.tool, w);
		self.parent.is_none() || named || (self.backed == Some(true) && self.is_own(w))
	}

	/// Forget where a session that another one started is, unless it was seen
	/// in a window with its name, by the `windows` there are now if not before.
	/// One recorded before we started that shows no name for a while may be its
	/// own: that window is kept, to be known by its name later.
	pub fn give_up_unbacked_place(&mut self, windows: &[WindowInfo]) {
		let own = windows.iter().find(|w| self.is_own(w));
		if own.is_some_and(|w| self.may_be_in(w)) {
			self.backed = Some(true);
		}
		if self.backed == Some(true) {
			return;
		}
		if own.is_some_and(|w| is_untitled(self.tool, w)) && self.backed.is_none() {
			self.desktop_from = Evidence::App;
		} else {
			(self.window, self.typed_in, self.window_gone, self.backed) = (None, false, false, None);
			self.desktop_from = Evidence::Unknown;
		}
		if self.desktop.take().is_some() {
			log::info!("{:?} {}: started by another session, and no window has its name: place given up", self.tool, self.label());
		}
	}

	/// Whether its window has a title that may be its new name (`retitled`).
	pub fn name_to_read(&self) -> bool {
		matches!(self.retitled, Some((_, false)))
	}

	/// The id of the session that started this one, if that can be told.
	pub fn started_by(&self) -> Option<&str> {
		self.parent.as_deref().filter(|id| !id.is_empty())
	}

	/// Its name, or failing that its folder.
	pub fn label(&self) -> String {
		self.title().or_else(|| self.folder()).unwrap_or_else(|| "(no name)".to_owned())
	}

	/// Its name, as its window is titled; not a stand-in for one.
	pub fn title(&self) -> Option<String> {
		self.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned)
	}

	/// Whether its recorded desktop is one of `desktops` (GUIDs).
	pub fn on_one_of(&self, desktops: &[String]) -> bool {
		self.desktop.as_ref().is_some_and(|d| desktops.contains(d))
	}

	/// The last part of its working folder.
	pub fn folder(&self) -> Option<String> {
		self.cwd.as_deref().and_then(|c| std::path::Path::new(c).file_name()).map(|n| n.to_string_lossy().into_owned())
	}

	/// Not while a request is open: the user is being asked, or its call is
	/// running, and Codex, unlike Claude Code, says when it is interrupted.
	pub fn is_stale(&self, now: u64) -> bool {
		self.state == State::Working && self.asks.is_empty() && now.saturating_sub(self.last) > STALE_MS
	}

	pub fn visible(&self) -> bool {
		self.ended.is_none() && !self.hidden && (self.name.is_some() || self.prompted)
	}

	/// What an open approval request is waiting for: the user (`Permission`),
	/// the automatic reviewer (`Reviewing`), or nobody any more, its call being
	/// at work (`Working`, see `REVIEW_OVERDUE_MS`). `codex_auto_review` is what
	/// the config file says, for a request not known to differ.
	fn ask_state(&self, ask: &Ask, now: u64, codex_auto_review: bool) -> State {
		let in_review = now.saturating_sub(ask.at) < REVIEW_OVERDUE_MS;
		match ask.reviewer {
			_ if self.tool != Tool::Codex => State::Permission,
			Some(false) => State::Permission,
			Some(true) if ask.threads && in_review => State::Reviewing,
			Some(true) if ask.threads => State::Working,
			_ if codex_auto_review && in_review => State::Reviewing,
			_ => State::Permission,
		}
	}

	/// The open approval requests that are not answered yet, as far as we know:
	/// what each is waiting for, and since when.
	fn unanswered(&self, now: u64, codex_auto_review: bool) -> impl Iterator<Item = (State, u64)> {
		let asks = self.asks.iter().map(move |a| (self.ask_state(a, now, codex_auto_review), a.at));
		asks.filter(|(state, _)| *state != State::Working)
	}

	/// How many approval requests are not answered yet.
	pub fn waiting(&self, now: u64, codex_auto_review: bool) -> usize {
		self.unanswered(now, codex_auto_review).count()
	}

	/// The state to show and when it began. An approval request not answered
	/// yet wins over whatever else the session is doing, and one waiting for
	/// the user over one in review.
	pub fn shown(&self, now: u64, codex_auto_review: bool) -> (State, u64) {
		let first = |state| self.unanswered(now, codex_auto_review).filter(|(s, _)| *s == state).map(|(_, at)| at).min();
		let asked = [State::Permission, State::Reviewing].into_iter().find_map(|state| Some((state, first(state)?)));
		asked.unwrap_or((self.state, self.since))
	}

	/// Everything up to `ts` is over: no request or call from before then is
	/// pending, also if its event arrives later.
	fn settle(&mut self, ts: u64) {
		self.settled = self.settled.max(ts);
		self.asks.retain(|a| a.at > ts);
		self.open.retain(|c| c.at > ts);
		self.finished.retain(|f| f.at > ts);
	}

	/// Codex: what happened at `at` (a call starting, a request) belongs to a
	/// batch that is over, because a call of a later batch has started.
	fn batch_over(&self, at: u64) -> bool {
		self.tool == Tool::Codex && earlier_batch(at, self.latest_start)
	}

	/// Follow tool calls and the approval requests made for them.
	///
	/// Order within one call is PreToolUse, PermissionRequest (only when it
	/// needs approval), then PostToolUse once it has run; hooks run in the
	/// background, so they may arrive in any order. Only the Pre and Post
	/// events carry the call's id, so a request is matched to its call by a
	/// hash of the tool input (`Event::call`).
	///
	/// A request is pending until one of:
	/// - its call finishes (PostToolUse / PostToolUseFailure);
	/// - the batch or the turn ends (`settle`);
	/// - Codex only: a call of a later batch starts. Codex sends nothing when
	///   a request is rejected, and the model takes its next step only once
	///   every call of the batch has come back (`batch_over`).
	pub fn track_calls(&mut self, event: &Event) {
		let (ts, call) = (event.ts, event.call.unwrap_or(0));
		match event.hook {
			Hook::PreToolUse => {
				let Some(id) = event.tool_use_id.as_deref() else { return };
				let known = self.open.iter().any(|c| c.id == id) || self.finished.iter().any(|f| f.id.as_deref() == Some(id));
				if !known && ts > self.settled {
					self.open.push(Call { id: id.to_owned(), at: ts });
				}
				if self.tool == Tool::Codex && ts > self.latest_start {
					// Maybe a new batch: what earlier ones asked is settled.
					self.latest_start = ts;
					self.asks.retain(|a| !earlier_batch(a.at, ts));
					self.open.retain(|c| !earlier_batch(c.at, ts));
				}
			}
			Hook::PostToolUse | Hook::PostToolUseFailure => {
				if let Some(id) = event.tool_use_id.as_deref() {
					self.open.retain(|c| c.id != id);
				}
				match self.asks.iter().position(|a| call != 0 && a.call == call && a.at <= ts) {
					Some(i) => {
						self.asks.remove(i);
					}
					// Its request, if any, has not arrived yet.
					None if ts > self.settled => {
						self.finished.push(Finished { id: event.tool_use_id.clone(), call, at: ts });
						if self.finished.len() > FINISHED_KEEP {
							self.finished.remove(0);
						}
					}
					None => {}
				}
			}
			Hook::PermissionRequest => {
				if ts <= self.settled || self.batch_over(ts) {
					return; // late: its turn or batch is over already
				}
				match self.finished.iter().position(|f| call != 0 && f.call == call && f.at >= ts) {
					Some(i) => {
						self.finished.remove(i);
					}
					None => {
						let (threads, turn) = (event.goes_to_threads_reviewer(), event.turn_id.clone());
						self.asks.push(Ask { threads, turn, ..Ask::new(call, ts) });
					}
				}
			}
			// Stands in for a request that did not arrive. Not known which
			// call it is for, so only the end of the batch settles it.
			Hook::Notification if event.is_permission_reminder() => {
				if self.asks.is_empty() && ts > self.settled {
					self.asks.push(Ask::new(0, ts));
				}
			}
			hook if hook.settles() => self.settle(ts),
			_ => {}
		}
	}
}
