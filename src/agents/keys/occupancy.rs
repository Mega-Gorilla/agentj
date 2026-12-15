//! Who is on each desktop, for the Desktop Agents keys: the sessions of each
//! tool, the most pressing first. Counted from the same list as the AI keys
//! (`agent_view`), across all its pages.

use crate::agents::{State, Tool, View};

/// The sessions on one desktop: (state, stalled) of each, by tool, the most
/// pressing first.
#[derive(Debug, Default, PartialEq)]
pub struct Tally {
	pub claude: Vec<(State, bool)>,
	pub codex: Vec<(State, bool)>,
}

impl Tally {
	pub fn is_empty(&self) -> bool {
		self.claude.is_empty() && self.codex.is_empty()
	}

	/// A session here waits for the user's approval, input or a look at an error.
	pub fn attention(&self) -> bool {
		self.claude.iter().chain(&self.codex).any(|&(state, stale)| !stale && state.needs_user())
	}
}

/// Lower = more pressing: the order of `State::urgency`, with a stalled
/// session just after an answer to read. It may want a look, but nothing
/// waits on it the way an approval does.
fn rank((state, stale): (State, bool)) -> u8 {
	if stale { 7 } else { state.urgency() * 2 }
}

/// The sessions on each of `desktops` desktops, from `(session, desktop index)`.
pub fn tally(sessions: &[(View, usize)], desktops: usize) -> Vec<Tally> {
	let mut out: Vec<Tally> = (0..desktops).map(|_| Tally::default()).collect();
	for (s, desktop) in sessions {
		let Some(t) = out.get_mut(*desktop) else { continue };
		let row = match s.tool {
			Tool::Claude => &mut t.claude,
			Tool::Codex => &mut t.codex,
		};
		row.push((s.state, s.stale));
	}
	for t in &mut out {
		t.claude.sort_by_key(|&s| rank(s));
		t.codex.sort_by_key(|&s| rank(s));
	}
	out
}

/// The session on a desktop to go to: the most pressing there, as an index
/// into `sessions`; within one state, the one that has waited longest.
pub fn most_pressing(sessions: &[(View, usize)], desktop: usize) -> Option<usize> {
	sessions
		.iter()
		.enumerate()
		.filter(|(_, (_, d))| *d == desktop)
		.min_by_key(|(_, (s, _))| (rank((s.state, s.stale)), s.since))
		.map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::agents::Detail;

	fn session(tool: Tool, state: State, stale: bool, desktop: usize) -> (View, usize) {
		let view = View {
			id: String::new(),
			tool,
			label: String::new(),
			state,
			stale,
			since: 0,
			desktop: None,
			window: None,
			detail: Detail::default(),
		};
		(view, desktop)
	}

	#[test]
	fn sessions_are_counted_by_tool_on_their_desktop() {
		let sessions = [
			session(Tool::Claude, State::Working, false, 0),
			session(Tool::Codex, State::Working, false, 0),
			session(Tool::Codex, State::Idle, false, 0),
			session(Tool::Codex, State::Done, false, 2),
		];
		let t = tally(&sessions, 3);
		assert_eq!((t[0].claude.len(), t[0].codex.len()), (1, 2));
		assert!(t[1].is_empty());
		assert!(t[2].claude.is_empty() && t[2].codex == [(State::Done, false)]);
	}

	#[test]
	fn sessions_on_every_desktop_count_however_many_pages_the_ai_keys_need() {
		// one session on each of 12 desktops: more columns than an AI page has
		let sessions: Vec<_> = (0..12).map(|d| session(Tool::Claude, State::Working, false, d)).collect();
		assert!(tally(&sessions, 12).iter().all(|t| t.claude.len() == 1));
		// a desktop that is not there any more is left out
		assert_eq!(tally(&sessions, 3).len(), 3);
	}

	#[test]
	fn the_most_pressing_session_comes_first() {
		let order = [
			(State::Permission, false),
			(State::Input, false),
			(State::Error, false),
			(State::Done, false),
			(State::Working, true),
			(State::Reviewing, false),
			(State::Working, false),
			(State::Background, false),
			(State::Idle, false),
		];
		let sessions: Vec<_> = order.iter().rev().map(|&(state, stale)| session(Tool::Claude, state, stale, 0)).collect();
		assert_eq!(tally(&sessions, 1)[0].claude, order);
	}

	#[test]
	fn a_desktop_wants_attention_for_an_approval_input_or_error_only() {
		let on_one = |state, stale| tally(&[session(Tool::Codex, state, stale, 0)], 1).remove(0).attention();
		assert!(on_one(State::Permission, false) && on_one(State::Input, false) && on_one(State::Error, false));
		assert!(!on_one(State::Done, false) && !on_one(State::Working, false) && !on_one(State::Idle, false));
		assert!(!on_one(State::Working, true));
	}

	#[test]
	fn the_session_to_go_to_is_the_most_pressing_on_that_desktop() {
		let mut sessions = vec![
			session(Tool::Claude, State::Working, false, 1),
			session(Tool::Codex, State::Input, false, 1),
			session(Tool::Claude, State::Permission, false, 0),
			session(Tool::Codex, State::Input, false, 1),
		];
		sessions[1].0.since = 20;
		sessions[3].0.since = 10;
		// on desktop 1: input over working, and of two inputs the older
		assert_eq!(most_pressing(&sessions, 1), Some(3));
		assert_eq!(most_pressing(&sessions, 0), Some(2));
		assert_eq!(most_pressing(&sessions, 2), None);
	}
}
