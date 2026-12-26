//! Who is on each desktop, for the Desktop Agents keys: the sessions of each
//! tool, the most pressing first. Counted from the same list as the AI keys
//! (`agent_view`), across all its pages.

use crate::agents::{Placed, State, Tool};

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

	/// The state whose colour the desktop's key takes, if any (see `key_rank`).
	pub fn key_state(&self) -> Option<(State, bool)> {
		self.claude
			.iter()
			.chain(&self.codex)
			.filter_map(|&s| key_rank(s).map(|rank| (rank, s)))
			.min_by_key(|(rank, _)| *rank)
			.map(|(_, s)| s)
	}
}

/// Which session colours a Desktop key, lower first: one that waits on the
/// user; then one at work, because the user looks at a desktop once all its
/// agents are done; then an answer to read, then a stalled one. Within each,
/// the order of `State::urgency`. Idle colours nothing: the key stays plain,
/// so that green means an answer to read.
fn key_rank((state, stale): (State, bool)) -> Option<(u8, u8)> {
	let tier = if stale {
		3
	} else if state.needs_user() {
		0
	} else if state.at_work() {
		1
	} else if state == State::Done {
		2
	} else {
		return None;
	};
	Some((tier, state.urgency()))
}

/// Lower = more pressing: the order of `State::urgency`, with a stalled
/// session just after an answer to read. It may want a look, but nothing
/// waits on it the way an approval does.
fn rank((state, stale): (State, bool)) -> u8 {
	if stale { 7 } else { state.urgency() * 2 }
}

/// The sessions on each of `desktops` desktops. Those whose desktop is not
/// known are on none.
pub fn tally(sessions: &[Placed], desktops: usize) -> Vec<Tally> {
	let mut out: Vec<Tally> = (0..desktops).map(|_| Tally::default()).collect();
	for (s, desktop) in sessions {
		let Some(t) = desktop.and_then(|d| out.get_mut(d)) else { continue };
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

/// The sessions whose names a Desktop key shows, as indexes into `sessions`,
/// in the order it shows them: the one that colours it (`key_rank`) first,
/// idle ones last; within one state, the one that has been in it longest.
pub fn key_sessions(sessions: &[Placed], desktop: usize) -> Vec<usize> {
	let mut here: Vec<usize> = (0..sessions.len()).filter(|&i| sessions[i].1 == Some(desktop)).collect();
	here.sort_by_key(|&i| {
		let s = &sessions[i].0;
		(key_rank((s.state, s.stale)).unwrap_or((4, s.state.urgency())), s.since)
	});
	here
}

/// The sessions on a desktop, the most pressing first, as indexes into
/// `sessions`; within one state, the one that has waited longest first. The
/// order of the list a held Desktop Agents key opens, so that its first is
/// where a press goes (`most_pressing`).
pub fn pressing_order(sessions: &[Placed], desktop: usize) -> Vec<usize> {
	let mut here: Vec<usize> = (0..sessions.len()).filter(|&i| sessions[i].1 == Some(desktop)).collect();
	here.sort_by_key(|&i| {
		let s = &sessions[i].0;
		(rank((s.state, s.stale)), s.since)
	});
	here
}

/// The session on a desktop to go to: the most pressing there, as an index
/// into `sessions`; within one state, the one that has waited longest.
pub fn most_pressing(sessions: &[Placed], desktop: usize) -> Option<usize> {
	pressing_order(sessions, desktop).first().copied()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::agents::{Detail, View};

	fn session(tool: Tool, state: State, stale: bool, desktop: usize) -> Placed {
		let view = View {
			id: String::new(),
			tool,
			label: String::new(),
			state,
			stale,
			since: 0,
			desktop: None,
			by_parent: None,
			title: None,
			window: None,
			window_from: Default::default(),
			detail: Detail::default(),
		};
		(view, Some(desktop))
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
	fn a_session_with_no_desktop_is_on_none() {
		let lost = (session(Tool::Claude, State::Permission, false, 0).0, None);
		let sessions = [lost, session(Tool::Claude, State::Idle, false, 0)];
		assert_eq!(tally(&sessions, 1)[0].claude, [(State::Idle, false)]);
		assert_eq!((key_sessions(&sessions, 0), pressing_order(&sessions, 0)), (vec![1], vec![1]));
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
	fn the_desktop_key_takes_the_colour_of_one_waiting_then_one_at_work() {
		let on_one = |states: &[(State, bool)]| {
			let sessions: Vec<_> = states.iter().map(|&(state, stale)| session(Tool::Claude, state, stale, 0)).collect();
			tally(&sessions, 1)[0].key_state()
		};
		let order = [
			(State::Permission, false),
			(State::Input, false),
			(State::Error, false),
			(State::Reviewing, false),
			(State::Working, false),
			(State::Background, false),
			(State::Done, false),
			(State::Working, true),
		];
		for (i, first) in order.iter().enumerate() {
			for later in &order[i..] {
				assert_eq!(on_one(&[*later, *first]), Some(*first), "{first:?} over {later:?}");
			}
		}
		// one still at work and one done: the desktop is not done yet
		assert_eq!(on_one(&[(State::Done, false), (State::Working, false)]), Some((State::Working, false)));
		// idle colours nothing, alone or with others
		assert_eq!(on_one(&[(State::Idle, false)]), None);
		assert_eq!(on_one(&[(State::Idle, false), (State::Done, false)]), Some((State::Done, false)));
		assert_eq!(on_one(&[]), None);
	}

	#[test]
	fn the_desktop_key_names_the_session_that_colours_it_first() {
		let mut sessions = vec![
			session(Tool::Claude, State::Done, false, 0),
			session(Tool::Codex, State::Working, false, 0),
			session(Tool::Claude, State::Idle, false, 1),
			session(Tool::Codex, State::Idle, false, 1),
		];
		sessions[2].0.since = 20;
		sessions[3].0.since = 10;
		// work over an answer, as for the colour
		assert_eq!(key_sessions(&sessions, 0), [1, 0]);
		// idle alone: the one idle longest first
		assert_eq!(key_sessions(&sessions, 1), [3, 2]);
		assert!(key_sessions(&sessions, 2).is_empty());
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

	#[test]
	fn the_list_of_a_desktop_starts_where_a_press_goes() {
		let mut sessions = vec![
			session(Tool::Claude, State::Working, false, 1),
			session(Tool::Codex, State::Done, false, 1),
			session(Tool::Claude, State::Permission, false, 0),
			session(Tool::Codex, State::Input, false, 1),
			session(Tool::Claude, State::Idle, false, 1),
		];
		sessions[0].0.since = 5;
		let order = pressing_order(&sessions, 1);
		assert_eq!(order, vec![3, 1, 0, 4]);
		assert_eq!(order.first().copied(), most_pressing(&sessions, 1));
		assert!(pressing_order(&sessions, 2).is_empty());
	}
}
