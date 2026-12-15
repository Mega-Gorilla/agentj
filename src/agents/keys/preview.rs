//! The AI keys with made-up sessions, for `--selftest`: drawn by `face`, as
//! the keys are.

use super::demo;
use super::face::{self, Overlay, Scene};
use crate::agents::layout::DevicePage;
use crate::agents::prefs::Prefs;
use crate::agents::{State, Tool};
use crate::desktops::Snapshot;

/// The suggested 3x5 layout (`layout/AI.json`) with the made-up sessions,
/// and a stalled one on a sixth desktop to fill a second page; then the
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
	let sessions: Vec<_> = demo::preview_sessions(&snap, now)
		.into_iter()
		.filter_map(|s| {
			let desktop = snap.ids.iter().position(|d| Some(d) == s.desktop.as_ref())?;
			Some((s, desktop))
		})
		.collect();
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

#[cfg(test)]
mod tests {
	#[test]
	fn every_screen_fills_the_whole_layout() {
		let screens = super::preview();
		assert_eq!(screens.len(), 4); // two pages, settings, detail
		assert!(screens.iter().all(|(_, keys)| keys.len() == 15));
	}

	#[test]
	fn the_keys_the_old_preview_drew_by_hand_are_drawn_as_on_the_deck() {
		use crate::agents::render;
		let screens = super::preview();
		// the summary key counts the samples: 2 waiting, 2 done, 4 at work
		for (title, keys) in &screens[..2] {
			assert_eq!(keys[13], render::summary(2, 2, 4), "{title}");
		}
		// on the settings screen, ▶ still goes to page 2 of 2, as on the deck
		let next = &screens[2].1[14];
		assert!([true, false].iter().any(|&attention| *next == render::page_arrow(true, Some((1, 2)), attention)), "{}", screens[2].0);
	}
}
