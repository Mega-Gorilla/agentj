//! What the agent part deals in: the tools, the states a session can be in,
//! and a session as the deck shows it.

use agentj::protocol;
use serde::{Deserialize, Serialize};

use super::session::Evidence;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Tool {
	Claude,
	Codex,
}

impl Tool {
	pub const ALL: [Tool; 2] = [Tool::Claude, Tool::Codex];

	/// Its name in hook paths, on agentj-hook's command line and in key
	/// settings: "claude", "codex".
	pub fn name(self) -> &'static str {
		match self {
			Tool::Claude => protocol::CLAUDE,
			Tool::Codex => protocol::CODEX,
		}
	}

	/// The tool with that name, in any case.
	pub fn named(name: &str) -> Option<Tool> {
		Tool::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(name))
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
	Idle,
	Working,
	/// Claude Code: the turn is over, but background work it started (a
	/// shell, a subagent, a monitor...) is still going and will wake it up.
	Background,
	/// Codex: an approval request is with the automatic reviewer. Nothing for
	/// the user to do.
	Reviewing,
	Permission,
	Input,
	Done,
	Error,
}

impl State {
	/// Lower = needs the user sooner.
	pub fn urgency(self) -> u8 {
		match self {
			State::Permission => 0,
			State::Input => 1,
			State::Error => 2,
			State::Done => 3,
			State::Reviewing => 4,
			State::Working => 5,
			State::Background => 6,
			State::Idle => 7,
		}
	}

	/// The user has to do something before the session can go on.
	pub fn needs_user(self) -> bool {
		matches!(self, State::Permission | State::Input | State::Error)
	}

	/// The session is getting on with something, and needs nobody for now.
	pub fn at_work(self) -> bool {
		matches!(self, State::Working | State::Background | State::Reviewing)
	}
}

/// A session as shown on the deck.
#[derive(Clone, Debug)]
pub struct View {
	/// Which session it is, for `hide`.
	pub id: String,
	pub tool: Tool,
	pub label: String,
	pub state: State,
	/// "Working" with no sign of life for a long time.
	pub stale: bool,
	/// When it entered `state` (ms since epoch).
	pub since: u64,
	/// Virtual desktop GUID, if known.
	pub desktop: Option<String>,
	/// `desktop` and `window` are a guess: those of the session that started
	/// this one, of this name (`Tracker::placed_ancestor`).
	pub by_parent: Option<String>,
	/// What the window to bring to the front on a jump is titled, if that is
	/// known: the session's name, or for a guess (`by_parent`), that of the
	/// one whose window it is.
	pub title: Option<String>,
	/// The window that put it on its desktop, to bring to the front on a jump.
	pub window: Option<isize>,
	/// What kind of window that was (`windows::is_still`).
	pub window_from: Evidence,
	pub detail: Detail,
}

/// A session as shown, with the index of its desktop: `None` when that is not
/// known, or there is no such desktop any more.
pub type Placed = (View, Option<usize>);

/// More about a session, for the detail screen of its key.
#[derive(Clone, Debug, Default)]
pub struct Detail {
	/// The last part of its working folder.
	pub folder: Option<String>,
	/// What put it on its desktop.
	pub placed_by: &'static str,
	/// The kind of each piece of background work going on (Background only).
	pub background: Vec<String>,
	/// Approval requests not answered yet, as far as we know.
	pub asks: usize,
	/// Newest hook time seen (ms since epoch); 0 for none.
	pub last: u64,
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_tool_is_found_by_its_name_in_any_case() {
		for tool in Tool::ALL {
			assert_eq!(Tool::named(tool.name()), Some(tool));
			assert_eq!(Tool::named(&tool.name().to_uppercase()), Some(tool));
		}
		assert_eq!(Tool::named("gemini"), None);
	}

	#[test]
	fn what_needs_the_user_comes_first() {
		let all =
			[State::Idle, State::Working, State::Background, State::Reviewing, State::Permission, State::Input, State::Done, State::Error];
		for needs in all.iter().filter(|s| s.needs_user()) {
			for other in all.iter().filter(|s| !s.needs_user()) {
				assert!(needs.urgency() < other.urgency(), "{needs:?} before {other:?}");
			}
		}
		assert!(all.iter().all(|s| !(s.needs_user() && s.at_work())));
	}
}
