//! What each AI key shows, from the sessions and the screen that is open.
//! Pure, so the keys and the `--selftest` preview are drawn the same way.

use super::{detail, list};
use crate::agents::layout::{DevicePage, option_keys};
use crate::agents::prefs::Prefs;
use crate::agents::render::{self, AgentCard};
use crate::agents::{Placed, State, Tool, View};
use crate::desktops::{ListFaces, Snapshot};

/// What is going on, the same for every device.
pub struct Scene<'a> {
	/// The sessions shown, in display order.
	pub sessions: &'a [Placed],
	pub snap: &'a Snapshot,
	pub now: u64,
	pub prefs: Prefs,
	/// How many sessions the refresh key removed, while it shows that.
	pub swept: Option<usize>,
}

/// What one device's AI Session keys show (see `screen::Screen`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Overlay {
	Sessions,
	Settings,
	/// About the session at this index in `Scene::sessions`.
	Detail(usize),
}

/// The faces of one device's AI keys.
pub struct Faces {
	/// Its AI Session keys, in order.
	pub sessions: Vec<String>,
	pub prev: String,
	pub next: String,
	pub refresh: String,
	pub summary: String,
}

/// A session's key. Sessions on the desktop showing get a frame.
fn card<'a>(s: &'a View, desktop: Option<usize>, scene: &Scene) -> AgentCard<'a> {
	AgentCard {
		tool: s.tool,
		name: &s.label,
		state: s.state,
		stale: s.stale,
		desktop,
		guess: s.by_parent.is_some(),
		elapsed_ms: scene.now.saturating_sub(s.since),
		here: desktop == Some(scene.snap.current),
	}
}

/// How many sessions need the user, have answered, and are at work.
fn tally(sessions: &[Placed]) -> (usize, usize, usize) {
	let count = |f: &dyn Fn(&View) -> bool| sessions.iter().filter(|(s, _)| f(s)).count();
	(count(&|s| s.state.needs_user()), count(&|s| s.state == State::Done), count(&|s| s.state.at_work() && !s.stale))
}

/// The faces of a device's AI keys: its AI Session keys are for `lanes` and
/// show `page` (None for a device without them).
pub fn faces(scene: &Scene, lanes: &[Option<Tool>], page: Option<&DevicePage>, overlay: Overlay) -> Faces {
	let sessions = match overlay {
		Overlay::Sessions => page
			.map(|p| p.picks.iter().map(|pick| pick.map_or_else(crate::render::empty, |i| session_face(scene, i))).collect())
			.unwrap_or_default(),
		Overlay::Settings => {
			let options = option_keys(lanes);
			(0..lanes.len())
				.map(|k| match options.iter().find(|(_, key)| *key == Some(k)) {
					Some((tool, _)) => render::jump_option(*tool, scene.prefs.jumps_to(*tool)),
					None => crate::render::empty(),
				})
				.collect()
		}
		Overlay::Detail(i) => {
			let (s, desktop) = &scene.sessions[i];
			(0..lanes.len())
				.map(|k| {
					detail::detail_key(k).map_or_else(crate::render::empty, |what| detail::face(what, s, *desktop, scene.snap, scene.now))
				})
				.collect()
		}
	};
	if let Overlay::Detail(_) = overlay {
		// The next-page key (bottom right in the suggested layout) closes the
		// screen; the others have nothing to do with it.
		return Faces {
			sessions,
			prev: crate::render::empty(),
			next: render::close_button("Close"),
			refresh: crate::render::empty(),
			summary: crate::render::empty(),
		};
	}
	let arrow = |next: bool| {
		let target = page.and_then(|p| Some((p.step(next)?, p.pages)));
		let attention = page.is_some_and(|p| p.attention_toward(next, scene.sessions));
		render::page_arrow(next, target, attention)
	};
	let summary = match overlay {
		Overlay::Settings => render::close_button("Close"),
		_ => {
			let (attention, done, working) = tally(scene.sessions);
			render::summary(attention, done, working)
		}
	};
	Faces { sessions, prev: arrow(false), next: arrow(true), refresh: render::refresh(scene.swept), summary }
}

fn session_face(scene: &Scene, i: usize) -> String {
	let (s, desktop) = &scene.sessions[i];
	render::agent(&card(s, *desktop, scene))
}

/// The faces of a held Desktop Agents key's list (`list`) on a device with
/// `size` keys for it, showing `page`: each session as its AI Session key
/// shows it, the desktop and its count, and the arrows of the list's pages.
pub fn list_faces(scene: &Scene, list: &list::Shown, page: usize, size: usize) -> ListFaces {
	let keys = list.page(page, size).into_iter().map(|pick| pick.map_or_else(crate::render::empty, |i| session_face(scene, i))).collect();
	let count = list.picks.iter().flatten().count();
	let title = format!("Desktop {}", list.desktop + 1);
	let name = scene.snap.names.get(list.desktop).map(|n| n.trim()).filter(|n| !n.is_empty()).unwrap_or(&title);
	let agents = if count == 1 { "1 agent".to_owned() } else { format!("{count} agents") };
	let info = render::info(&title, name, Some(&agents));
	let pages = list.pages(size);
	let arrow = |next: bool| {
		let to = if next { (page + 1 < pages).then_some(page + 1) } else { page.checked_sub(1) };
		let attention = list.attention_toward(page, size, next, |i| {
			let s = &scene.sessions[i].0;
			!s.stale && s.state.needs_user()
		});
		crate::render::page_arrow(next, to.map(|to| (to, pages)), attention)
	};
	ListFaces { keys, info, prev: arrow(false), next: arrow(true) }
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::agents::Detail;

	fn view(tool: Tool, state: State, stale: bool) -> View {
		View {
			id: String::new(),
			tool,
			label: "x".to_owned(),
			state,
			stale,
			since: 0,
			desktop: None,
			by_parent: None,
			title: None,
			window: None,
			window_from: Default::default(),
			detail: Detail::default(),
		}
	}

	fn snap() -> Snapshot {
		Snapshot { names: vec![String::new(); 3], ids: vec!["D0".into(), "D1".into(), "D2".into()], current: 0 }
	}

	#[test]
	fn the_summary_counts_who_needs_the_user_who_answered_and_who_is_at_work() {
		use State::*;
		let sessions: Vec<_> = [
			(Permission, false),
			(Error, false),
			(Done, false),
			(Working, false),
			(Working, true), // stalled: not counted as at work
			(Background, false),
			(Reviewing, false),
			(Idle, false),
		]
		.into_iter()
		.map(|(state, stale)| (view(Tool::Claude, state, stale), Some(0)))
		.collect();
		assert_eq!(tally(&sessions), (2, 1, 3));
	}

	#[test]
	fn a_desktop_that_is_guessed_or_not_known_says_so() {
		let guess = View { by_parent: Some("parent".to_owned()), ..view(Tool::Claude, State::Working, false) };
		let sessions =
			[(view(Tool::Claude, State::Working, false), Some(0)), (guess, Some(0)), (view(Tool::Codex, State::Permission, false), None)];
		let snap = snap();
		let scene = Scene { sessions: &sessions, snap: &snap, now: 0, prefs: Prefs::default(), swept: None };
		let framed = |face: &str| face.contains(crate::render::HERE);
		let [known, guess, lost] = [0, 1, 2].map(|i| session_face(&scene, i));
		assert!(known.contains(">1<") && framed(&known));
		assert!(guess.contains(">1?<") && framed(&guess));
		assert!(lost.contains(">?<") && !framed(&lost));
		// one with no desktop counts like the others
		assert_eq!(tally(&sessions), (1, 0, 2));
	}

	#[test]
	fn each_screen_puts_its_own_faces_on_the_keys() {
		let sessions = vec![(view(Tool::Claude, State::Done, false), Some(0)), (view(Tool::Codex, State::Permission, false), Some(1))];
		let snap = snap();
		let scene = Scene { sessions: &sessions, snap: &snap, now: 0, prefs: Prefs::default(), swept: Some(1) };
		let lanes = [Some(Tool::Claude), Some(Tool::Claude), Some(Tool::Codex), Some(Tool::Codex)];
		let placed: Vec<_> = sessions.iter().map(|(s, d)| (s.tool, *d)).collect();
		let page = DevicePage::new(&lanes, &placed, 0);
		let empty = crate::render::empty();

		let usual = faces(&scene, &lanes, Some(&page), Overlay::Sessions);
		assert_eq!(usual.sessions.len(), 4);
		assert_eq!(usual.sessions[0], session_face(&scene, 0));
		assert_eq!(usual.sessions[1], empty);
		assert_eq!(usual.sessions[3], session_face(&scene, 1));
		assert_eq!(usual.refresh, render::refresh(Some(1)));
		assert_eq!(usual.summary, render::summary(1, 1, 0));

		let settings = faces(&scene, &lanes, Some(&page), Overlay::Settings);
		assert_eq!(settings.sessions[0], render::jump_option(Tool::Claude, true));
		assert_eq!(settings.sessions[2], render::jump_option(Tool::Codex, true));
		assert_eq!((settings.sessions[1] == empty, settings.sessions[3] == empty), (true, true));
		assert_eq!(settings.summary, render::close_button("Close"));
		assert_eq!(settings.next, usual.next);

		let detail = faces(&scene, &lanes, Some(&page), Overlay::Detail(1));
		assert_eq!(detail.sessions[0], render::session_name(Tool::Codex, "x"));
		assert_eq!((detail.next, detail.prev == empty, detail.summary == empty), (render::close_button("Close"), true, true));

		// a device with none of the session keys still has the others
		let elsewhere = faces(&scene, &[], None, Overlay::Sessions);
		assert!(elsewhere.sessions.is_empty());
		assert_eq!(elsewhere.next, render::page_arrow(true, None, false));
	}
}
