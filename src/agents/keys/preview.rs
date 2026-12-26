//! The AI keys with made-up sessions, for `--selftest`: drawn by `face`, as
//! the keys are.

use super::demo;
use super::face::{self, Overlay, Scene};
use crate::agents::layout::DevicePage;
use crate::agents::prefs::Prefs;
use crate::agents::{Placed, State, Tool, View};
use crate::desktops::{Occupants, Snapshot};

/// The suggested 3x5 layout (`layout/AI.json`) with the made-up sessions,
/// and on a second page a stalled one on a sixth desktop, one it started
/// whose desktop is a guess, and one whose desktop is not known; then the
/// summary key's settings screen and a session's detail screen. Each is a
/// title and 15 key images.
pub fn preview() -> Vec<(String, Vec<String>)> {
	// As if desktop 3 were showing.
	let snap = Snapshot {
		names: crate::demo::DESKTOP_NAMES.map(str::to_owned).to_vec(),
		ids: (0..crate::demo::DESKTOP_NAMES.len()).map(|i| format!("D{i}")).collect(),
		current: 2,
	};
	let now = crate::clock::now_ms();
	let mut views = demo::preview_sessions(&snap, now);
	let stalled = views.last().expect("the stalled sample").clone();
	let more = |id: &str, label: &str, state| View {
		id: id.to_owned(),
		label: label.to_owned(),
		state,
		stale: false,
		since: now,
		..stalled.clone()
	};
	views.push(View { by_parent: Some(stalled.label.clone()), ..more("child", "infra-logs", State::Working) });
	views.push(View { desktop: None, ..more("lost", "scratch", State::Done) });
	let sessions = super::in_order(views, &snap);
	// A Claude row and a Codex row, then [→Default][refresh][◀][summary][▶].
	let lanes: Vec<Option<Tool>> = [Some(Tool::Claude); 5].into_iter().chain([Some(Tool::Codex); 5]).collect();
	let placed: Vec<_> = sessions.iter().map(|(s, desktop)| (s.tool, *desktop)).collect();
	let screen = |page: usize, prefs: Prefs, swept: Option<usize>, overlay: Overlay| {
		let scene = Scene { sessions: &sessions, snap: &snap, now, prefs, swept };
		let faces = face::faces(&scene, &lanes, Some(&DevicePage::new(&lanes, &placed, page)), overlay);
		let mut keys = faces.sessions;
		// the first key of the bottom row is the Starter Pack switch to Default
		keys.extend([crate::render::empty(), faces.refresh, faces.prev, faces.summary, faces.next]);
		keys
	};

	let pages = DevicePage::new(&lanes, &placed, 0).pages;
	let mut out: Vec<_> = (0..pages)
		.map(|page| {
			// the second page shows the refresh key just after a press
			let keys = screen(page, Prefs::default(), (page > 0).then_some(2), Overlay::Sessions);
			(format!("AI page {}/{pages} (sample data)", page + 1), keys)
		})
		.collect();
	let codex_cleared = Prefs { jump_claude: true, jump_codex: false };
	out.push(("AI: summary key held (settings)".to_owned(), screen(0, codex_cleared, None, Overlay::Settings)));
	let background = sessions.iter().position(|(s, _)| s.state == State::Background).expect("a Background sample");
	out.push(("AI: session key held (detail)".to_owned(), screen(0, Prefs::default(), None, Overlay::Detail(background))));
	out
}

/// The AI Refresh key as it usually looks, for the Desktop profile's preview,
/// which has one too.
pub fn refresh_sample() -> String {
	crate::agents::render::refresh(None)
}

/// Made-up desktops for `desktops_sample`, beyond the demo ones: a long
/// Japanese name, two more, and one never renamed with no agent on it.
const MORE_DESKTOPS: [&str; 4] = ["とても長い日本語のデスクトップの名前", "build", "notes", ""];

/// Made-up desktops and the agents on them, for the Desktop keys' preview
/// (`desktops::keys::preview`), as if desktop 3 were showing; two pages of
/// five: every state, states mixed on one desktop, a stalled session, a
/// desktop with Idle alone, one with an error and 12 sessions of a tool, one
/// working only, and one with nobody.
pub fn desktops_sample() -> (Snapshot, Vec<Option<Occupants>>) {
	let (snap, sessions) = sample_sessions();
	let occupants = super::occupants_of(&sessions, snap.count());
	(snap, occupants)
}

/// The desktops and sessions of `desktops_sample`.
fn sample_sessions() -> (Snapshot, Vec<Placed>) {
	let names: Vec<String> = crate::demo::DESKTOP_NAMES.iter().chain(&MORE_DESKTOPS).map(|n| (*n).to_owned()).collect();
	let snap = Snapshot { ids: (0..names.len()).map(|i| format!("D{i}")).collect(), names, current: 2 };
	let mut sessions = super::in_order(demo::preview_sessions(&snap, 0), &snap);
	let more = |tool, state, label: &str, desktop| (View { tool, state, label: label.to_owned(), ..sessions[0].0.clone() }, Some(desktop));
	let first = crate::demo::DESKTOP_NAMES.len();
	let mut extra = vec![
		more(Tool::Codex, State::Idle, "とても長い日本語のセッションの名前", first),
		more(Tool::Claude, State::Error, "build-fix", first + 1),
	];
	extra.extend((0..12).map(|_| more(Tool::Codex, State::Working, "build", first + 1)));
	extra.push(more(Tool::Claude, State::Working, "notes", first + 2));
	// each its own id, as real sessions have (the list keys by it)
	for (i, (view, _)) in extra.iter_mut().enumerate() {
		view.id = format!("more:{i}");
	}
	sessions.extend(extra);
	(snap, sessions)
}

/// A Desktop Agents key held on the desktop of `desktops_sample` with an
/// error and 12 Codex sessions: its list over the Default layout, both pages.
/// The bottom row: the switch to AI (not ours), the listed desktop, the
/// list's ◀, Close (the AI Refresh key) and ▶.
pub fn list_sample() -> Vec<(String, Vec<String>)> {
	let (snap, sessions) = sample_sessions();
	let desktop = crate::demo::DESKTOP_NAMES.len() + 1;
	let now = std::time::Instant::now();
	let mut lists = super::list::Lists::default();
	lists.open("preview", &snap.ids[desktop], &snap, &sessions, now);
	let shown = lists.update(&snap, &sessions, now).remove("preview").expect("sessions on the sample desktop");
	let scene = Scene { sessions: &sessions, snap: &snap, now: 0, prefs: Prefs::default(), swept: None };
	let pages = shown.pages(10);
	(0..pages)
		.map(|page| {
			let faces = face::list_faces(&scene, &shown, page, 10);
			let mut keys = faces.keys;
			keys.extend([crate::render::empty(), faces.info, faces.prev, crate::agents::render::close_button("Close"), faces.next]);
			(format!("Default: Desktop Agents key held (list), page {}/{pages}", page + 1), keys)
		})
		.collect()
}

#[cfg(test)]
mod tests {
	#[test]
	fn the_desktop_preview_fills_the_layout_and_shows_each_kind_of_desktop() {
		let (snap, occupants) = super::desktops_sample();
		let pages: Vec<_> = (0..2).map(|page| crate::desktops::keys::preview(&snap, &occupants, page)).collect();
		// [→AI][n/N][◀][refresh][▶]: ◀ ▶ where the AI profile has them
		assert!(pages.iter().all(|keys| keys.len() == 15));
		let has = |page: usize, key: usize, text: &str| pages[page][key].contains(text);
		// the top row: names, no tiles; desktop 3 is framed
		assert!(has(0, 1, ">web-app<") && !has(0, 1, ">Claude<") && has(0, 2, "#FF3B30"));
		// named after its sessions, the one that colours it first: review
		// over work, work over an answer; stalled; idle alone, cut to fit
		let first = |page: usize, key: usize, a: &str, b: &str| {
			let k = &pages[page][key];
			matches!((k.find(&format!(">{a}<")), k.find(&format!(">{b}<"))), (Some(x), Some(y)) if x < y)
		};
		assert!(has(0, 0, ">inbox<") && first(0, 2, "api-tests", "api") && first(0, 3, "docs", "docs-review"));
		assert!(has(1, 0, ">infra<") && has(1, 1, "…") && first(1, 2, "build-fix", "build") && has(1, 3, ">notes<"));
		// each name in its state's colour: review, then work
		let name = |page: usize, key: usize, colour: &str, text: &str| {
			has(page, key, &format!(r##"fill="{colour}" dominant-baseline="central">{text}<"##))
		};
		assert!(name(0, 0, "#4ADE80", "inbox") && name(0, 2, "#D4D4D8", "api-tests") && name(0, 2, "#F8FAFC", "api"));
		assert!(name(0, 1, "#FB923C", "web-app") && name(1, 0, "#A1A1AA", "infra"));
		// the same name in Claude and in Codex once
		assert_eq!(pages[0][1].matches(">web-app<").count(), 1);
		assert_eq!(pages[0][4].matches(">mobile<").count(), 1);
		// nobody there: the desktop's own name (here only its number)
		assert!(has(1, 4, ">10<"));
		// each in the colour of the session that colours it: an answer alone
		// is green; an approval beats work; stalled, error, work; idle alone
		// and nobody stay plain
		let key = |colour: &str| format!(r##"<rect width="144" height="144" fill="{colour}"/>"##);
		assert!(has(0, 0, &key("#15803D")) && has(0, 1, &key("#C2410C")));
		assert!(has(1, 0, &key("#27272A")) && has(1, 2, &key("#991B1B")) && has(1, 3, &key("#000000")));
		assert!(has(1, 1, &key("#1E293B")) && has(1, 4, &key("#1E293B")));
		// under web-app, its approval with a mark
		assert!(has(0, 6, ">!<"));
		// on page 2: stalled on 6; Idle alone on 7, not green like an answer
		assert!(has(1, 5, r##"fill="#27272A""##));
		assert!(has(1, 6, r##"stroke="#4ADE80""##) && !has(1, 6, r##"fill="#15803D""##));
		// 12 Codex sessions: three tiles and the rest counted; an error marked
		assert!(has(1, 7, ">+9<") && has(1, 7, ">×<"));
		// nobody on desktop 10: no row
		assert!(!has(1, 9, ">Claude<") && !has(1, 9, ">Codex<"));
		// the arrows: lit toward a page with a session that needs the user,
		// dark where there is no page
		let (lit, dark) = (r##"fill="#7C2D12""##, r##"fill="#0B1120""##);
		assert!(has(0, 12, dark) && has(0, 14, lit));
		assert!(has(1, 12, lit) && has(1, 14, dark));
		assert!(has(0, 11, ">3/10<"));
		let ai = super::preview();
		assert!(ai[0].1[12].contains("◀") && ai[0].1[14].contains("▶"), "the AI profile's ◀ ▶ are in the same places");
	}

	#[test]
	fn the_list_preview_shows_the_sessions_of_one_desktop_over_two_pages() {
		let pages = super::list_sample();
		assert_eq!(pages.len(), 2, "13 sessions, 10 keys a page");
		assert!(pages.iter().all(|(_, keys)| keys.len() == 15));
		let has = |page: usize, key: usize, text: &str| pages[page].1[key].contains(text);
		// the error first, where a press of the key goes; then the Codex ones
		assert!(has(0, 0, ">build-fix<") && has(0, 1, ">build<"));
		// three on page 2, the rest dark
		assert!(has(1, 2, ">build<") && pages[1].1[3] == crate::render::empty());
		// the listed desktop and its count; ◀ ▶ over the list's pages
		assert!(has(0, 11, ">Desktop 8<") && has(0, 11, ">build<") && has(0, 11, ">13 agents<"));
		assert!(has(0, 12, r##"fill="#0B1120""##) && has(0, 14, ">2/2<"));
		assert!(has(1, 12, ">1/2<") && has(1, 14, r##"fill="#0B1120""##));
		assert!(has(0, 13, ">Close<"));
	}

	#[test]
	fn every_screen_fills_the_whole_layout() {
		let screens = super::preview();
		assert_eq!(screens.len(), 4); // two pages, settings, detail
		assert!(screens.iter().all(|(_, keys)| keys.len() == 15));
		// page 2: stalled, a guess and one with no desktop known, a column each
		let has = |key: usize, text: &str| screens[1].1[key].contains(text);
		assert!(has(0, ">6<") && has(1, ">6?<") && has(2, ">?<") && has(3, "<svg") && screens[1].1[3] == crate::render::empty());
	}

	#[test]
	fn the_keys_the_old_preview_drew_by_hand_are_drawn_as_on_the_deck() {
		use crate::agents::render;
		let screens = super::preview();
		// the summary key counts the samples: 2 waiting, 3 done, 5 at work
		for (title, keys) in &screens[..2] {
			assert_eq!(keys[13], render::summary(2, 3, 5), "{title}");
		}
		// on the settings screen, ▶ still goes to page 2 of 2, as on the deck;
		// nothing there needs the user, so it is not lit
		assert_eq!(screens[2].1[14], render::page_arrow(true, Some((1, 2)), false), "{}", screens[2].0);
	}
}
