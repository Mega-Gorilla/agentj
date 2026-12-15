//! Who is on each desktop, for the Desktop keys: how many sessions of each
//! tool, and the most pressing state among them. Counted from the same list
//! as the AI keys (`agent_view`), across all its pages.

use crate::agents::{State, Tool, View};

/// The sessions on one desktop.
#[derive(Debug, Default, PartialEq)]
pub struct Tally {
	pub claude: usize,
	pub codex: usize,
	/// The most pressing state, with whether that session is stalled; `None`
	/// when no session is there.
	pub top: Option<(State, bool)>,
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
		match s.tool {
			Tool::Claude => t.claude += 1,
			Tool::Codex => t.codex += 1,
		}
		let this = (s.state, s.stale);
		if t.top.is_none_or(|top| rank(this) < rank(top)) {
			t.top = Some(this);
		}
	}
	out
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

	fn top(sessions: &[(View, usize)]) -> Option<(State, bool)> {
		tally(sessions, 1)[0].top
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
		assert_eq!((t[0].claude, t[0].codex), (1, 2));
		assert_eq!(t[1], Tally::default());
		assert_eq!((t[2].claude, t[2].codex, t[2].top), (0, 1, Some((State::Done, false))));
	}

	#[test]
	fn sessions_on_every_desktop_count_however_many_pages_the_ai_keys_need() {
		// one session on each of 12 desktops: more columns than an AI page has
		let sessions: Vec<_> = (0..12).map(|d| session(Tool::Claude, State::Working, false, d)).collect();
		assert!(tally(&sessions, 12).iter().all(|t| t.claude == 1));
		// a desktop that is not there any more is left out
		assert_eq!(tally(&sessions, 3).len(), 3);
	}

	#[test]
	fn the_most_pressing_state_is_the_one_shown() {
		let on_one = |states: &[(State, bool)]| {
			let sessions: Vec<_> = states.iter().map(|&(state, stale)| session(Tool::Claude, state, stale, 0)).collect();
			top(&sessions)
		};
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
		for (i, first) in order.iter().enumerate() {
			for later in &order[i..] {
				assert_eq!(on_one(&[*later, *first]), Some(*first), "{first:?} over {later:?}");
			}
		}
		// working and idle on one desktop: working, not the green of an answer
		assert_eq!(on_one(&[(State::Idle, false), (State::Working, false)]), Some((State::Working, false)));
		assert_eq!(top(&[]), None);
	}
}
