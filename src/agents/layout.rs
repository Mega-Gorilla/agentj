//! Where sessions go on the keys and where the summary key takes the user.
//! Rules only, no keys or I/O, so they are unit tested.

use super::prefs::Prefs;
use super::{Placed, State, Tool};

/// Where every session goes on one device, page by page.
#[derive(Debug, PartialEq)]
pub struct Pages {
	/// Per page, the session each key shows (an index into the session list).
	pub keys: Vec<Vec<Option<usize>>>,
	/// The page each session is on; None when no key can show it.
	pub page_of: Vec<Option<usize>>,
}

/// Lay the sessions out on one device's AI Session keys.
///
/// `lanes` is the tool of each key, in reading order; `sessions` is (tool,
/// desktop) of each session, in display order (by desktop, those with none
/// known last, which are laid out like one more desktop). The k-th
/// key of every tool's row makes column k, the Claude row above the Codex
/// row. Each desktop with sessions takes the next column(s): its Claude
/// sessions in the Claude row and its Codex sessions in the Codex row, so one
/// desktop's sessions sit one above the other. Columns run on to further
/// pages, without splitting a desktop across two pages when it fits on one.
/// Keys set to no tool list, in order, the sessions of tools that have no row
/// (all of them when no key is set to a tool).
pub fn paginate<D: PartialEq>(lanes: &[Option<Tool>], sessions: &[(Tool, D)]) -> Pages {
	const TOOLS: [Tool; 2] = Tool::ALL;
	let rows: Vec<Vec<usize>> = TOOLS.iter().map(|t| (0..lanes.len()).filter(|&k| lanes[k] == Some(*t)).collect()).collect();
	let spare: Vec<usize> = (0..lanes.len()).filter(|&k| lanes[k].is_none()).collect();
	let width = rows.iter().map(Vec::len).filter(|&n| n > 0).min().unwrap_or(0);
	let row_of = |j: usize| TOOLS.iter().position(|t| *t == sessions[j].0).filter(|&r| !rows[r].is_empty());

	let mut cells: Vec<(usize, usize, usize)> = Vec::new(); // (row, column, session)
	let mut listed: Vec<usize> = Vec::new();
	let mut column = 0;
	let mut start = 0;
	while start < sessions.len() {
		// One desktop's sessions.
		let desktop = &sessions[start].1;
		let end = (start..sessions.len()).find(|&j| sessions[j].1 != *desktop).unwrap_or(sessions.len());
		let need = (0..TOOLS.len()).map(|r| (start..end).filter(|&j| row_of(j) == Some(r)).count()).max().unwrap_or(0);
		if need > 0 && need <= width && column % width + need > width {
			column += width - column % width; // start this desktop on the next page
		}
		let mut used = [0usize; TOOLS.len()];
		for j in start..end {
			match row_of(j) {
				Some(r) => {
					cells.push((r, column + used[r], j));
					used[r] += 1;
				}
				None => listed.push(j),
			}
		}
		column += need;
		start = end;
	}

	let grid_pages = if width == 0 { 0 } else { column.div_ceil(width) };
	let list_pages = if spare.is_empty() { 0 } else { listed.len().div_ceil(spare.len()) };
	let count = grid_pages.max(list_pages).max(1);
	let mut keys = vec![vec![None; lanes.len()]; count];
	let mut page_of = vec![None; sessions.len()];
	for (r, c, j) in cells {
		keys[c / width][rows[r][c % width]] = Some(j);
		page_of[j] = Some(c / width);
	}
	if !spare.is_empty() {
		for (n, j) in listed.into_iter().enumerate() {
			keys[n / spare.len()][spare[n % spare.len()]] = Some(j);
			page_of[j] = Some(n / spare.len());
		}
	}
	Pages { keys, page_of }
}

/// One device's AI Session keys on the page it shows.
#[derive(Debug, PartialEq)]
pub struct DevicePage {
	/// The session each key shows, an index into the session list.
	pub picks: Vec<Option<usize>>,
	pub page: usize,
	pub pages: usize,
	/// The page each session is on (see `Pages`).
	pub page_of: Vec<Option<usize>>,
}

impl DevicePage {
	/// Lay `sessions` (tool, desktop) out on keys for `lanes` (see
	/// `paginate`) and show page `wanted`, or the last page if there are no
	/// longer that many.
	pub fn new<D: PartialEq>(lanes: &[Option<Tool>], sessions: &[(Tool, D)], wanted: usize) -> Self {
		let Pages { mut keys, page_of } = paginate(lanes, sessions);
		let pages = keys.len();
		let page = wanted.min(pages - 1);
		DevicePage { picks: keys.swap_remove(page), page, pages, page_of }
	}

	/// The page the previous / next key goes to, if there is one.
	pub fn step(&self, next: bool) -> Option<usize> {
		let to = if next { self.page + 1 } else { self.page.checked_sub(1)? };
		(to < self.pages).then_some(to)
	}

	/// Whether a session on a page that way needs the user.
	pub fn attention_toward(&self, next: bool, sessions: &[Placed]) -> bool {
		sessions
			.iter()
			.zip(&self.page_of)
			.any(|((s, _), page)| s.state.needs_user() && page.is_some_and(|p| if next { p > self.page } else { p < self.page }))
	}
}

/// Which of one device's AI Session keys (their tools, in reading order) hold
/// the Claude and the Codex checkbox of the summary key's settings screen:
/// the first key of that tool's row, or failing that the next key set to no
/// tool.
pub fn option_keys(lanes: &[Option<Tool>]) -> [(Tool, Option<usize>); 2] {
	let mut spare = (0..lanes.len()).filter(|&k| lanes[k].is_none());
	Tool::ALL.map(|tool| (tool, lanes.iter().position(|l| *l == Some(tool)).or_else(|| spare.next())))
}

/// The desktops with a session waiting for the user, in the order the summary
/// key visits them: approval first, then input, error, answered; within one
/// kind, the longest wait first. Each desktop once; `None` stands for the
/// sessions whose desktop is not known. Only sessions of the tools ticked in
/// the key's settings count.
pub fn tour_stops(sessions: &[Placed], prefs: Prefs) -> Vec<Option<usize>> {
	let mut stops = Vec::new();
	for i in waiting(sessions, prefs) {
		if !stops.contains(&sessions[i].1) {
			stops.push(sessions[i].1);
		}
	}
	stops
}

/// The session the summary key goes to at the stop `desktop`: the one there
/// that put the desktop on the tour (see `tour_stops`). An index into `sessions`.
pub fn tour_session(sessions: &[Placed], prefs: Prefs, desktop: Option<usize>) -> Option<usize> {
	waiting(sessions, prefs).into_iter().find(|&i| sessions[i].1 == desktop)
}

/// The sessions waiting for the user, as indexes into `sessions`, in the
/// order of `tour_stops`.
fn waiting(sessions: &[Placed], prefs: Prefs) -> Vec<usize> {
	let mut waiting: Vec<(u8, u64, usize)> = sessions
		.iter()
		.enumerate()
		.filter(|(_, (s, _))| prefs.jumps_to(s.tool) && s.state.urgency() <= State::Done.urgency())
		.map(|(i, (s, _))| (s.state.urgency(), s.since, i))
		.collect();
	waiting.sort_unstable();
	waiting.into_iter().map(|(_, _, i)| i).collect()
}

/// Which of `stops` (not empty) to go to. `last` is the stops and position of
/// a recent press: with the same stops, go on to the next and wrap round;
/// otherwise start from the first.
pub fn tour_step<S: PartialEq>(last: Option<(&[S], usize)>, stops: &[S]) -> usize {
	match last {
		Some((before, at)) if before == stops => (at + 1) % stops.len(),
		_ => 0,
	}
}

/// The page of AI Session keys to turn to for session `target`, an index into
/// `sessions`: its own, or when no key can show it (none is for its tool), that
/// of another session on its desktop. `page_of` is the page of each (see `Pages`).
pub fn page_to_show(target: usize, sessions: &[Placed], page_of: &[Option<usize>]) -> Option<usize> {
	let same_desktop = || sessions.iter().zip(page_of).find_map(|((_, on), page)| if *on == sessions[target].1 { *page } else { None });
	page_of[target].or_else(same_desktop)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::agents::View;
	use Tool::{Claude, Codex};

	/// 3 columns: a Claude row over a Codex row.
	const LANES3: [Option<Tool>; 6] = [Some(Claude), Some(Claude), Some(Claude), Some(Codex), Some(Codex), Some(Codex)];

	fn keys(lanes: &[Option<Tool>], sessions: &[(Tool, usize)]) -> Vec<Vec<Option<usize>>> {
		paginate(lanes, sessions).keys
	}

	#[test]
	fn same_desktop_sits_in_one_column() {
		// desktop 0: Claude only; desktop 2: Claude + Codex; desktop 4: Codex only
		let sessions = [(Claude, 0), (Claude, 2), (Codex, 2), (Codex, 4)];
		assert_eq!(keys(&LANES3, &sessions), vec![vec![Some(0), Some(1), None, None, Some(2), Some(3)]]);
	}

	#[test]
	fn a_desktop_with_two_of_one_tool_takes_two_columns() {
		let sessions = [(Claude, 1), (Claude, 1), (Codex, 1), (Claude, 3)];
		assert_eq!(keys(&LANES3, &sessions), vec![vec![Some(0), Some(1), Some(3), Some(2), None, None]]);
	}

	#[test]
	fn columns_run_on_to_the_next_page_without_splitting_a_desktop() {
		// desktop 2 needs 2 columns but only 1 is left on page 1
		let sessions = [(Claude, 0), (Claude, 1), (Claude, 2), (Claude, 2), (Codex, 2)];
		let pages = paginate(&LANES3, &sessions);
		assert_eq!(pages.keys, vec![vec![Some(0), Some(1), None, None, None, None], vec![Some(2), Some(3), None, Some(4), None, None]]);
		assert_eq!(pages.page_of, vec![Some(0), Some(0), Some(1), Some(1), Some(1)]);
	}

	#[test]
	fn a_tool_without_a_row_goes_to_keys_for_no_tool() {
		let lanes = [Some(Claude), Some(Claude), None];
		assert_eq!(keys(&lanes, &[(Codex, 0), (Claude, 0)]), vec![vec![Some(1), None, Some(0)]]);
	}

	#[test]
	fn keys_for_no_tool_list_everything_in_pages() {
		let sessions = [(Claude, 0), (Codex, 0), (Claude, 1)];
		assert_eq!(keys(&[None, None], &sessions), vec![vec![Some(0), Some(1)], vec![Some(2), None]]);
	}

	#[test]
	fn no_sessions_is_one_empty_page() {
		assert_eq!(keys(&LANES3, &[]), vec![vec![None; 6]]);
	}

	#[test]
	fn sessions_with_no_desktop_take_the_last_columns() {
		// desktop 0, then two of Claude and one of Codex nowhere known
		let sessions = [(Claude, Some(0)), (Claude, None), (Claude, None), (Codex, None)];
		assert_eq!(paginate(&LANES3, &sessions).keys, vec![vec![Some(0), Some(1), Some(2), None, Some(3), None]]);
	}

	fn view(state: State, since: u64) -> View {
		View {
			id: String::new(),
			tool: Claude,
			label: String::new(),
			state,
			stale: false,
			since,
			desktop: None,
			by_parent: None,
			title: None,
			window: None,
			window_from: Default::default(),
			detail: Default::default(),
		}
	}

	#[test]
	fn summary_key_visits_the_most_urgent_first_and_each_desktop_once() {
		use State::*;
		let sessions = [
			(view(Done, 10), Some(4)),
			(view(Working, 1), Some(0)), // needs nobody
			(view(Permission, 50), Some(2)),
			(view(Permission, 40), Some(5)), // waiting longer than the one on 2
			(view(Done, 20), Some(2)),       // desktop 2 is already a stop
			(view(Error, 30), Some(1)),
			(view(Idle, 1), Some(3)),
		];
		assert_eq!(tour_stops(&sessions, Prefs::default()), vec![Some(5), Some(2), Some(1), Some(4)]);
		// at a stop, its window is that of the session that made it one
		assert_eq!(tour_session(&sessions, Prefs::default(), Some(2)), Some(2));
		assert_eq!(tour_session(&sessions, Prefs::default(), Some(3)), None);
	}

	#[test]
	fn summary_key_turns_the_deck_to_the_page_of_the_session_it_goes_to() {
		use State::*;
		// 3 columns a page: desktops 0, 1, 2 on page 1, desktop 5 on page 2
		let sessions = [(view(Done, 1), Some(0)), (view(Done, 1), Some(1)), (view(Done, 1), Some(2)), (view(Permission, 1), Some(5))];
		let placed: Vec<_> = sessions.iter().map(|(s, d)| (s.tool, *d)).collect();
		let pages = paginate(&LANES3, &placed);
		let page = |sessions: &[Placed], pages: &Pages, stop| {
			page_to_show(tour_session(sessions, Prefs::default(), stop).unwrap(), sessions, &pages.page_of)
		};
		assert_eq!(page(&sessions, &pages, Some(5)), Some(1));
		assert_eq!(page(&sessions, &pages, Some(1)), Some(0));

		// more on one desktop, or on none known, than a page has columns: the
		// page of the one that waits, not the first with others of them
		for on in [Some(0), None] {
			let mut sessions: Vec<Placed> = (0..4).map(|_| (view(Working, 1), on)).collect();
			sessions[3].0.state = Permission;
			let placed: Vec<_> = sessions.iter().map(|(s, d)| (s.tool, *d)).collect();
			assert_eq!(tour_stops(&sessions, Prefs::default()), [on]);
			assert_eq!(page(&sessions, &paginate(&LANES3, &placed), on), Some(1), "{on:?}");
		}
	}

	#[test]
	fn summary_key_turns_the_deck_to_the_desktop_of_a_session_no_key_can_show() {
		use State::*;
		// every key is for Claude; the Codex session waits beside a Claude one
		let codex = |state| View { tool: Codex, ..view(state, 1) };
		let sessions =
			[(view(Working, 1), Some(0)), (view(Working, 1), Some(1)), (codex(Permission), Some(1)), (codex(Permission), Some(2))];
		let placed: Vec<_> = sessions.iter().map(|(s, d)| (s.tool, *d)).collect();
		let page_of = paginate(&[Some(Claude)], &placed).page_of;
		assert_eq!(page_of, [Some(0), Some(1), None, None]);
		assert_eq!(page_to_show(2, &sessions, &page_of), Some(1));
		// nobody there that a key can show: the page stays
		assert_eq!(page_to_show(3, &sessions, &page_of), None);
	}

	#[test]
	fn summary_key_visits_the_sessions_with_no_desktop_as_one_stop() {
		use State::*;
		let sessions = [
			(view(Done, 1), Some(0)),
			(view(Input, 1), Some(1)),
			(view(Done, 1), Some(2)),
			(view(Input, 5), None),
			(view(Permission, 9), None),
			(view(Working, 1), None),
		];
		assert_eq!(tour_stops(&sessions, Prefs::default()), vec![None, Some(1), Some(0), Some(2)]);
		assert_eq!(tour_session(&sessions, Prefs::default(), None), Some(4));
		// they are on page 2, after the three desktops
		let placed: Vec<_> = sessions.iter().map(|(s, d)| (s.tool, *d)).collect();
		assert_eq!(paginate(&LANES3, &placed).page_of[4], Some(1));
	}

	#[test]
	fn summary_key_skips_tools_not_ticked_in_its_settings() {
		use State::*;
		let codex = |state, since| View { tool: Codex, ..view(state, since) };
		let sessions = [(view(Done, 10), Some(4)), (codex(Permission, 5), Some(2)), (codex(Done, 1), Some(4))];
		let only_claude = Prefs { jump_claude: true, jump_codex: false };
		assert_eq!(tour_stops(&sessions, only_claude), vec![Some(4)]);
		assert_eq!(tour_session(&sessions, only_claude, Some(4)), Some(0));
		assert_eq!(tour_session(&sessions, Prefs { jump_claude: false, jump_codex: true }, Some(4)), Some(2));
		assert_eq!(tour_stops(&sessions, Prefs { jump_claude: false, jump_codex: true }), vec![Some(2), Some(4)]);
		assert!(tour_stops(&sessions, Prefs { jump_claude: false, jump_codex: false }).is_empty());
	}

	#[test]
	fn a_device_shows_the_page_it_was_on_and_arrows_point_to_waiting_sessions() {
		use State::*;
		// two pages: desktops 0 to 2, then desktop 5
		let sessions = [(view(Done, 1), Some(0)), (view(Done, 1), Some(1)), (view(Done, 1), Some(2)), (view(Permission, 1), Some(5))];
		let placed: Vec<_> = sessions.iter().map(|(s, d)| (s.tool, *d)).collect();
		let first = DevicePage::new(&LANES3, &placed, 0);
		assert_eq!((first.page, first.pages, first.step(false), first.step(true)), (0, 2, None, Some(1)));
		assert!(first.attention_toward(true, &sessions) && !first.attention_toward(false, &sessions));
		let second = DevicePage::new(&LANES3, &placed, 1);
		assert_eq!(second.picks, vec![Some(3), None, None, None, None, None]);
		assert_eq!((second.step(false), second.step(true)), (Some(0), None));
		assert!(!second.attention_toward(false, &sessions));
		// sessions gone since the page was picked: the last page there is
		assert_eq!(DevicePage::new(&LANES3, &placed[..1], 1).page, 0);
	}

	#[test]
	fn settings_checkboxes_sit_on_the_first_key_of_each_row() {
		let at = |lanes: &[Option<Tool>]| option_keys(lanes).map(|(_, key)| key);
		assert_eq!(at(&LANES3), [Some(0), Some(3)]);
		// no rows: the first two keys
		assert_eq!(at(&[None, None, None]), [Some(0), Some(1)]);
		// a Claude row only: Codex takes the first key set to no tool
		assert_eq!(at(&[Some(Claude), Some(Claude), None]), [Some(0), Some(2)]);
		assert_eq!(at(&[Some(Claude)]), [Some(0), None]);
	}

	#[test]
	fn summary_key_goes_on_to_the_next_stop_and_round_again() {
		let stops = [5, 2, 1];
		assert_eq!(tour_step(None, &stops), 0);
		assert_eq!(tour_step(Some((&stops, 0)), &stops), 1);
		assert_eq!(tour_step(Some((&stops, 2)), &stops), 0);
		// the stops changed since the last press: from the top
		assert_eq!(tour_step(Some((&[5, 2], 0)), &stops), 0);
	}
}
