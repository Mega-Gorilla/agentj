//! Made-up sessions, for demo mode (`crate::demo`) and the `--selftest`
//! preview.

use crate::agents::{Detail, State, Tool, View};
use crate::desktops::Snapshot;

const MINUTE: u64 = 60_000;

/// One of each state, on the first five desktops, named after the made-up
/// desktop names (`crate::demo::DESKTOP_NAMES`), in display order: (tool,
/// name, state, desktop index, time in that state).
const SAMPLES: [(Tool, &str, State, usize, u64); 9] = [
	(Tool::Claude, "inbox", State::Done, 0, 25 * MINUTE),
	(Tool::Claude, "web-app", State::Permission, 1, MINUTE / 2),
	(Tool::Codex, "web-app", State::Working, 1, 4 * MINUTE),
	(Tool::Claude, "api", State::Working, 2, 2 * MINUTE),
	(Tool::Codex, "api-tests", State::Reviewing, 2, 0),
	(Tool::Claude, "docs", State::Background, 3, 6 * MINUTE),
	(Tool::Codex, "docs-review", State::Done, 3, 12 * MINUTE),
	(Tool::Claude, "mobile", State::Input, 4, 3 * MINUTE),
	(Tool::Codex, "mobile", State::Idle, 4, 40 * MINUTE),
];

/// The preview's extra session: stalled, on a sixth desktop, to fill a second
/// page.
pub const STALLED: (Tool, &str, State, usize, u64) = (Tool::Claude, "infra", State::Working, 5, 20 * MINUTE);

/// A made-up session as of `now`, on the desktop at `desktop` in `snap`.
fn sample(id: usize, (tool, label, state, desktop, age): (Tool, &str, State, usize, u64), snap: &Snapshot, now: u64) -> Option<View> {
	let desktop = snap.ids.get(desktop)?.clone();
	let since = now.saturating_sub(age);
	let detail = Detail {
		folder: Some(label.to_owned()),
		placed_by: "App window",
		background: if state == State::Background { vec!["shell".to_owned(), "subagent".to_owned()] } else { Vec::new() },
		asks: usize::from(state == State::Permission),
		last: since,
	};
	Some(View {
		id: format!("demo:{id}"),
		tool,
		label: label.to_owned(),
		state,
		stale: false,
		since,
		desktop: Some(desktop),
		by_parent: None,
		title: None,
		window: None,
		window_from: Default::default(),
		detail,
	})
}

/// The made-up sessions, on the desktops there are.
pub fn sessions(snap: &Snapshot, now: u64) -> Vec<View> {
	SAMPLES.into_iter().enumerate().filter_map(|(i, s)| sample(i, s, snap, now)).collect()
}

/// `sessions` and the stalled one, for the preview.
pub fn preview_sessions(snap: &Snapshot, now: u64) -> Vec<View> {
	let mut all = sessions(snap, now);
	all.extend(sample(SAMPLES.len(), STALLED, snap, now).map(|s| View { stale: true, ..s }));
	all
}

#[cfg(test)]
mod tests {
	use super::*;

	fn snap(desktops: usize) -> Snapshot {
		Snapshot {
			names: crate::demo::DESKTOP_NAMES.iter().take(desktops).map(|n| (*n).to_owned()).collect(),
			ids: (0..desktops).map(|i| format!("D{i}")).collect(),
			current: 0,
		}
	}

	#[test]
	fn there_is_a_sample_of_every_state_but_error_named_after_its_desktop() {
		use State::*;
		let all = sessions(&snap(6), 1_000_000_000);
		for state in [Idle, Working, Background, Reviewing, Permission, Input, Done] {
			assert!(all.iter().any(|s| s.state == state), "{state:?}");
		}
		for s in all.iter().filter(|s| s.label != "inbox") {
			let desktop: usize = s.desktop.as_deref().unwrap()[1..].parse().unwrap();
			assert!(s.label.starts_with(crate::demo::DESKTOP_NAMES[desktop]), "{} on {desktop}", s.label);
		}
	}

	#[test]
	fn samples_go_only_on_desktops_there_are() {
		assert_eq!(sessions(&snap(2), 0).len(), 3);
		assert_eq!(preview_sessions(&snap(6), 0).len(), SAMPLES.len() + 1);
		assert!(preview_sessions(&snap(6), 0).last().unwrap().stale);
	}
}
