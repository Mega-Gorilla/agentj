//! A session key's detail screen (see `screen`): what each key shows on it.

use super::screen::DetailPress;
use crate::agents::View;
use crate::agents::render;
use crate::desktops::Snapshot;

/// What the detail screen shows on each AI Session key, in key order (the
/// suggested layout's two rows of five). Keys beyond these stay dark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DetailKey {
	/// Which session it is: tool and name.
	Name,
	State,
	Desktop,
	Folder,
	PlacedBy,
	Jump,
	Hide,
	Background,
	Asks,
	LastEvent,
}

pub const DETAIL_KEYS: [DetailKey; 10] = [
	DetailKey::Name,
	DetailKey::State,
	DetailKey::Desktop,
	DetailKey::Folder,
	DetailKey::PlacedBy,
	DetailKey::Jump,
	DetailKey::Hide,
	DetailKey::Background,
	DetailKey::Asks,
	DetailKey::LastEvent,
];

/// What key `k` of the detail screen shows.
pub fn detail_key(k: usize) -> Option<DetailKey> {
	DETAIL_KEYS.get(k).copied()
}

/// What pressing key `k` of the detail screen about a session on desktop index
/// `desktop` does: nothing if the key only tells something or, like Jump with
/// nowhere to go, is dark (`face`).
pub fn press(k: usize, desktop: Option<usize>) -> Option<DetailPress> {
	match detail_key(k)? {
		DetailKey::Jump => desktop.map(|_| DetailPress::Jump),
		DetailKey::Hide => Some(DetailPress::Hide),
		_ => None,
	}
}

/// The face of key `what` of the detail screen about `s`, on desktop index
/// `desktop` if that is known. With none there is nowhere to jump to: that
/// key is dark.
pub fn face(what: DetailKey, s: &View, desktop: Option<usize>, snap: &Snapshot, now: u64) -> String {
	let d = &s.detail;
	match what {
		DetailKey::Name => render::session_name(s.tool, &s.label),
		DetailKey::State => {
			let since = crate::win::time::local_clock(s.since);
			render::state(s.state, s.stale, now.saturating_sub(s.since), since.as_deref())
		}
		DetailKey::Desktop => {
			let name = match desktop {
				Some(d) => snap.names.get(d).filter(|n| !n.is_empty()).map_or("(no name)", String::as_str),
				None => "not known",
			};
			render::info("Desktop", &render::desktop_number(desktop, s.by_parent.is_some()), Some(name))
		}
		DetailKey::Folder => render::info("Folder", d.folder.as_deref().unwrap_or("-"), None),
		DetailKey::PlacedBy => render::info("Placed by", d.placed_by, None),
		DetailKey::LastEvent => {
			let ago = if d.last == 0 { "none".to_owned() } else { render::ago(now.saturating_sub(d.last)) };
			render::info("Last event", &ago, None)
		}
		DetailKey::Background => {
			let kinds = tally(&d.background);
			render::info("Background", kinds.first().map_or("none", String::as_str), kinds.get(1).map(String::as_str))
		}
		DetailKey::Asks => render::info("Approvals", &d.asks.to_string(), Some("waiting")),
		DetailKey::Jump => desktop.map_or_else(crate::render::empty, render::jump_button),
		DetailKey::Hide => render::hide_button(),
	}
}

/// "shell", "monitor", "monitor" -> "monitor ×2", "shell": most first.
fn tally(kinds: &[String]) -> Vec<String> {
	let mut counts: Vec<(&str, usize)> = Vec::new();
	for kind in kinds {
		match counts.iter_mut().find(|(k, _)| k == kind) {
			Some((_, n)) => *n += 1,
			None => counts.push((kind, 1)),
		}
	}
	counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
	counts.into_iter().map(|(k, n)| if n > 1 { format!("{k} ×{n}") } else { k.to_owned() }).collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn background_kinds_are_counted_most_first() {
		let kinds: Vec<String> = ["shell", "monitor", "subagent", "monitor"].map(str::to_owned).to_vec();
		assert_eq!(tally(&kinds), vec!["monitor ×2", "shell", "subagent"]);
		assert!(tally(&[]).is_empty());
	}

	#[test]
	fn in_demo_mode_the_detail_screen_shows_no_real_desktop_name() {
		let real = Snapshot {
			names: (0..6).map(|i| format!("Real desktop {i}")).collect(),
			ids: (0..6).map(|i| format!("D{i}")).collect(),
			current: 0,
		};
		// what a redraw in demo mode draws from (`deck::redraw`)
		let shown = crate::demo::snapshot(&real);
		let now = 1_000_000_000;
		let sessions = super::super::demo::sessions(&shown, now);
		assert!(!sessions.is_empty());
		for s in &sessions {
			let desktop = shown.ids.iter().position(|id| Some(id) == s.desktop.as_ref());
			assert!(desktop.is_some());
			for what in DETAIL_KEYS {
				let key = face(what, s, desktop, &shown, now);
				assert!(!key.contains("Real desktop"), "{what:?} of {} shows a real name", s.label);
			}
		}
		let desktop = face(DetailKey::Desktop, &sessions[0], Some(1), &shown, now);
		assert!(desktop.contains(crate::demo::DESKTOP_NAMES[1]));
	}

	#[test]
	fn the_detail_screen_says_when_the_desktop_is_guessed_or_not_known() {
		let snap = Snapshot { names: vec!["one".to_owned()], ids: vec!["D0".to_owned()], current: 0 };
		let known = super::super::demo::sessions(&snap, 0).remove(0);
		let guess = View { by_parent: Some("parent".to_owned()), ..known.clone() };
		let desktop = |s: &View, on| face(DetailKey::Desktop, s, on, &snap, 0);
		assert!(desktop(&known, Some(0)).contains(">1<"));
		assert!(desktop(&guess, Some(0)).contains(">1?<") && desktop(&guess, Some(0)).contains(">one<"));
		assert!(desktop(&known, None).contains(">?<"));
		// nowhere to go: no Jump key
		assert_eq!(face(DetailKey::Jump, &known, None, &snap, 0), crate::render::empty());
		assert_ne!(face(DetailKey::Jump, &guess, Some(0), &snap, 0), crate::render::empty());
	}

	#[test]
	fn the_detail_screen_opens_with_name_and_state_and_has_its_actions_first_on_the_second_row() {
		let at = |what| DETAIL_KEYS.iter().position(|k| *k == what);
		assert_eq!(
			(at(DetailKey::Name), at(DetailKey::State), at(DetailKey::Jump), at(DetailKey::Hide)),
			(Some(0), Some(1), Some(5), Some(6))
		);
		assert_eq!(detail_key(DETAIL_KEYS.len()), None);
	}
}
