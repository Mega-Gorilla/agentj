//! The agents' windows: which programs are an agent's app, which window a
//! prompt was typed into, which window to bring to the front on a jump, and
//! which Codex thread each ChatGPT window shows.

use super::model::{Tool, View};
use super::session::Evidence;
use crate::win::uia::Uia;
use crate::win::window::{self, WindowInfo};

/// Title of a Claude desktop window that does not show its session's name.
pub const CLAUDE_APP_TITLE: &str = "Claude";
/// What the Claude desktop app puts after the session's name in the title of
/// some of its windows, now and then: "NotesApp — Claude".
const CLAUDE_TITLE_END: &str = " — Claude";

/// Programs a prompt is typed into when an agent runs in a terminal.
const TERMINALS: [&str; 8] = ["WindowsTerminal", "Code", "cmd", "powershell", "pwsh", "conhost", "OpenConsole", "wezterm-gui"];

/// The programs of each tool's own app.
pub fn own_apps(tool: Tool) -> &'static [&'static str] {
	match tool {
		Tool::Claude => &["claude"],
		Tool::Codex => &["ChatGPT", "Codex"],
	}
}

/// Whether a prompt for this tool could have been typed into a window of
/// `process`, and how much that says (see `Evidence`). A prompt submitted
/// while something else is in front (e.g. sent from a phone) says nothing.
pub fn typed_from(tool: Tool, process: &str) -> Option<Evidence> {
	let is = |names: &[&str]| names.iter().any(|p| p.eq_ignore_ascii_case(process));
	if is(own_apps(tool)) {
		Some(Evidence::App)
	} else if is(&TERMINALS) {
		Some(Evidence::Terminal)
	} else {
		None
	}
}

/// Whether `window`, by its handle the one recorded as `kind` for a session of
/// this tool, is of that kind still: once a window has closed, its handle may
/// be used again for any other.
pub fn is_still(tool: Tool, kind: Evidence, window: &WindowInfo) -> bool {
	typed_from(tool, &window.process).is_some_and(|now| now == kind || kind == Evidence::Unknown)
}

/// Whether `window` is titled with the session name `name`, alone or, for the
/// Claude app, with the app's own name after it (`CLAUDE_TITLE_END`).
pub fn is_titled(window: &WindowInfo, name: &str) -> bool {
	let claude = || own_apps(Tool::Claude).iter().any(|p| p.eq_ignore_ascii_case(&window.process));
	window.title == name || (window.title.strip_suffix(CLAUDE_TITLE_END) == Some(name) && claude())
}

/// Whether `window` is one of the Claude app that does not say what it shows.
pub fn is_untitled(tool: Tool, window: &WindowInfo) -> bool {
	tool == Tool::Claude && window.title == CLAUDE_APP_TITLE && typed_from(tool, &window.process) == Some(Evidence::App)
}

/// The windows Claude sessions may be in: the titled ones of its app, and all
/// terminals.
pub fn claude_and_terminals() -> Vec<WindowInfo> {
	let programs = [own_apps(Tool::Claude), &TERMINALS].concat();
	let mut windows = window::shown(&programs);
	windows.retain(|w| !w.title.is_empty() || typed_from(Tool::Claude, &w.process) == Some(Evidence::Terminal));
	windows
}

/// The titled windows of the tool's app.
pub fn app_windows(tool: Tool) -> Vec<WindowInfo> {
	window::shown(own_apps(tool)).into_iter().filter(|w| !w.title.is_empty()).collect()
}

/// The Codex thread each ChatGPT window shows, as `title`, with the window's
/// desktop. Every ChatGPT window is titled just "ChatGPT", but through UI
/// Automation the conversation it shows is a Document element named after
/// the thread. A window that shows no single conversation is left out.
///
/// Reading makes the app build its accessibility tree, which costs it some
/// speed from then on, so this is only done on request (the refresh key).
pub fn chatgpt_threads() -> Vec<WindowInfo> {
	let windows = window::shown(&["ChatGPT"]);
	if windows.is_empty() {
		return Vec::new();
	}
	let uia = match Uia::new() {
		Ok(uia) => uia,
		Err(e) => {
			log::warn!("could not read ChatGPT windows: {e}");
			return Vec::new();
		}
	};
	windows
		.into_iter()
		.filter_map(|w| match uia.document_names(w.hwnd).as_deref() {
			Some([thread]) => Some(WindowInfo { process: "ChatGPT".to_owned(), title: thread.clone(), ..w }),
			_ => None,
		})
		.collect()
}

/// The window to bring to the front on a jump to a session on `desktop`,
/// from the shown windows of its tool's app (`windows`, front first) and the
/// window that placed it (`remembered`, if it is still there), in this order:
/// - an app window titled with the session's name (Claude's window for it);
/// - the remembered window, if it is still the app, or a terminal, as it was
///   (`is_still`);
/// - Claude: a window titled just "Claude";
/// - the app window in front.
///
/// When its place is that of the session that started it (`View::by_parent`),
/// it is that one's window that is looked for, by its name and handle, and no
/// other will do: a window titled with the session's own name would have
/// placed it, were it known to be its own (`Tracker::place_by_names`). Nor
/// will one titled just "Claude" do by that name, if that is the name. Of
/// several titled with it, the remembered one comes first: the others may be
/// another session's.
///
/// Only windows on `desktop` count: the jump is there.
pub(super) fn pick_window(view: &View, desktop: &str, remembered: Option<&WindowInfo>, windows: &[WindowInfo]) -> Option<isize> {
	let here = |w: &&WindowInfo| w.desktop.as_deref() == Some(desktop);
	let untitled = || windows.iter().filter(here).find(|w| w.title == CLAUDE_APP_TITLE);
	let guess = view.by_parent.is_some();
	let remembered = remembered.filter(here).filter(|w| is_still(view.tool, view.window_from, w));
	let titled = |name: &str| {
		let named = || windows.iter().filter(here).filter(|w| is_titled(w, name) && !(guess && w.title == CLAUDE_APP_TITLE));
		let its = || named().find(|w| guess && remembered.is_some_and(|r| r.hwnd == w.hwnd));
		its().or_else(|| named().next())
	};
	let known = view.title.as_deref().and_then(titled).or(remembered);
	let any = || if view.tool == Tool::Claude { untitled() } else { None }.or_else(|| windows.iter().find(here));
	known.or_else(|| if guess { None } else { any() }).map(|w| w.hwnd)
}

/// Bring the session's window to the front, once its desktop is showing.
/// Blocking: reads the windows.
pub fn bring_forward(view: &View) {
	let Some(desktop) = view.desktop.as_deref() else { return };
	let windows = window::shown(own_apps(view.tool));
	let remembered = view.window.and_then(window::at);
	match pick_window(view, desktop, remembered.as_ref(), &windows) {
		Some(hwnd) => {
			let done = window::bring_to_front(hwnd);
			log::info!("{:?} {}: window to the front ({})", view.tool, view.label, if done { "done" } else { "refused" });
		}
		None => log::info!("{:?} {}: no window of it on its desktop", view.tool, view.label),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::agents::model::{Detail, State};

	fn window(title: &str, desktop: &str) -> WindowInfo {
		WindowInfo { process: "claude".to_owned(), title: title.to_owned(), desktop: Some(desktop.to_owned()), hwnd: 0 }
	}

	fn terminal(title: &str, desktop: &str) -> WindowInfo {
		WindowInfo { process: "WindowsTerminal".to_owned(), ..window(title, desktop) }
	}

	fn chatgpt(desktop: &str) -> WindowInfo {
		WindowInfo { process: "ChatGPT".to_owned(), ..window("ChatGPT", desktop) }
	}

	/// `w` with window handle `hwnd`.
	fn at(hwnd: isize, w: WindowInfo) -> WindowInfo {
		WindowInfo { hwnd, ..w }
	}

	fn shown_as(tool: Tool, label: &str) -> View {
		View {
			id: String::new(),
			tool,
			label: label.to_owned(),
			state: State::Done,
			stale: false,
			since: 0,
			desktop: Some("D2".to_owned()),
			by_parent: None,
			title: Some(label.to_owned()),
			window: None,
			window_from: Evidence::Unknown,
			detail: Detail::default(),
		}
	}

	#[test]
	fn a_prompt_typed_into_the_app_says_more_than_one_typed_into_a_terminal() {
		assert_eq!(typed_from(Tool::Claude, "claude"), Some(Evidence::App));
		assert_eq!(typed_from(Tool::Codex, "chatgpt"), Some(Evidence::App));
		assert_eq!(typed_from(Tool::Codex, "pwsh"), Some(Evidence::Terminal));
		// the other tool's app, or a browser, says nothing
		assert_eq!(typed_from(Tool::Claude, "ChatGPT"), None);
		assert_eq!(typed_from(Tool::Claude, "firefox"), None);
	}

	#[test]
	fn a_claude_window_may_have_the_apps_name_after_the_sessions() {
		assert!(is_titled(&window("alpha", "D1"), "alpha"));
		assert!(is_titled(&window("alpha — Claude", "D1"), "alpha"));
		assert!(is_titled(&window("alpha — Claude", "D1"), "alpha — Claude"));
		assert!(!is_titled(&window("alpha — Claude", "D1"), "beta"));
		assert!(!is_titled(&window("alpha two — Claude", "D1"), "alpha"));
		assert!(!is_titled(&window(CLAUDE_APP_TITLE, "D1"), ""));
		// only the Claude app does that
		assert!(!is_titled(&terminal("alpha — Claude", "D1"), "alpha"));
		// and a jump finds the window by it
		let windows = [at(1, window("beta", "D2")), at(2, window("alpha — Claude", "D2"))];
		assert_eq!(pick_window(&shown_as(Tool::Claude, "alpha"), "D2", None, &windows), Some(2));
	}

	#[test]
	fn a_jump_brings_the_window_titled_with_the_session_first() {
		let view = shown_as(Tool::Claude, "alpha");
		let windows = [at(1, window("beta", "D2")), at(2, window("alpha", "D1")), at(3, window("alpha", "D2"))];
		let remembered = at(9, terminal("alpha", "D2"));
		assert_eq!(pick_window(&view, "D2", Some(&remembered), &windows), Some(3));
	}

	#[test]
	fn a_jump_to_a_session_placed_by_its_parent_brings_the_parents_window() {
		let view = View { by_parent: Some("parent".to_owned()), title: Some("parent".to_owned()), ..shown_as(Tool::Claude, "child") };
		let windows = [at(1, window("beta", "D2")), at(2, window("parent", "D2")), at(3, window("parent", "D1"))];
		assert_eq!(pick_window(&view, "D2", Some(&at(1, window("beta", "D2"))), &windows), Some(2));
		// not one with the session's name: it is not known whose that is
		let windows = [at(4, window("child", "D2")), at(2, window("parent", "D2"))];
		assert_eq!(pick_window(&view, "D2", None, &windows), Some(2));
		// the parent has no name: the window it was last seen in, not one
		// titled as their folder
		let view = View { label: "folder".to_owned(), title: None, ..view };
		let windows = [at(5, window("folder", "D2")), at(6, window("renamed", "D2")), at(7, window(CLAUDE_APP_TITLE, "D2"))];
		assert_eq!(pick_window(&view, "D2", Some(&windows[1]), &windows), Some(6));
		// and that has closed, or was never seen: no other is brought instead
		assert_eq!(pick_window(&view, "D2", None, &windows), None);
		// two windows with the parent's name: the one it was last seen in
		let view = View { title: Some("parent".to_owned()), ..view };
		let windows = [at(5, window("parent", "D2")), at(6, window("parent", "D2")), at(7, window("parent", "D1"))];
		assert_eq!(pick_window(&view, "D2", Some(&windows[1]), &windows), Some(6));
		assert_eq!(pick_window(&view, "D2", Some(&windows[2]), &windows), Some(5));
		assert_eq!(pick_window(&view, "D2", None, &windows), Some(5));
		// not the one with the handle of the terminal it was seen in
		let was = |window_from| View { window_from, ..view.clone() };
		assert_eq!(pick_window(&was(Evidence::Terminal), "D2", Some(&windows[1]), &windows), Some(5));
		assert_eq!(pick_window(&was(Evidence::App), "D2", Some(&windows[1]), &windows), Some(6));
		// a parent called "Claude": any window may be titled just that
		let view = View { title: Some(CLAUDE_APP_TITLE.to_owned()), ..view };
		let windows = [at(5, window(CLAUDE_APP_TITLE, "D2")), at(6, window("Claude — Claude", "D2"))];
		let remembered = at(9, terminal("~", "D2"));
		assert_eq!(pick_window(&view, "D2", Some(&remembered), &windows), Some(6));
		assert_eq!(pick_window(&view, "D2", Some(&remembered), &windows[..1]), Some(9));
		assert_eq!(pick_window(&view, "D2", Some(&windows[0]), &windows[..1]), Some(5));
		assert_eq!(pick_window(&view, "D2", None, &windows[..1]), None);
	}

	#[test]
	fn a_jump_brings_the_remembered_window_if_it_is_still_the_agents() {
		let view = shown_as(Tool::Claude, "alpha");
		let windows = [at(1, window("beta", "D2"))];
		assert_eq!(pick_window(&view, "D2", Some(&at(9, terminal("~", "D2"))), &windows), Some(9));
		// not once its handle went to another program, nor on another desktop
		let other = WindowInfo { process: "notepad".to_owned(), ..at(9, terminal("~", "D2")) };
		assert_eq!(pick_window(&view, "D2", Some(&other), &windows), Some(1));
		assert_eq!(pick_window(&view, "D2", Some(&at(9, terminal("~", "D4"))), &windows), Some(1));
		// nor to a window of the other kind, whatever its title: for a guess,
		// no other will do
		let guess = View { by_parent: Some("parent".to_owned()), title: Some("parent".to_owned()), ..view.clone() };
		let one_of = |kind| if kind == Evidence::App { window } else { terminal };
		for (was, now) in [(Evidence::Terminal, Evidence::App), (Evidence::App, Evidence::Terminal)] {
			for title in [CLAUDE_APP_TITLE, "other"] {
				let [closed, still] = [now, was].map(|kind| at(9, one_of(kind)(title, "D2")));
				let picked = |view: &View, w| pick_window(&View { window_from: was, ..view.clone() }, "D2", Some(w), &windows);
				assert_eq!((picked(&guess, &closed), picked(&view, &closed)), (None, Some(1)), "{was:?} {title}");
				assert_eq!((picked(&guess, &still), picked(&view, &still)), (Some(9), Some(9)), "{was:?} {title}");
			}
		}
	}

	#[test]
	fn without_its_own_window_a_jump_brings_the_apps_window_on_that_desktop() {
		// Claude: the untitled window before another session's
		let view = shown_as(Tool::Claude, "alpha");
		let windows = [at(1, window("beta", "D2")), at(2, window(CLAUDE_APP_TITLE, "D2"))];
		assert_eq!(pick_window(&view, "D2", None, &windows), Some(2));
		// Codex: every ChatGPT window is titled "ChatGPT"; the one in front
		let view = shown_as(Tool::Codex, "alpha");
		let windows = [at(4, chatgpt("D1")), at(5, chatgpt("D2")), at(6, chatgpt("D2"))];
		assert_eq!(pick_window(&view, "D2", None, &windows), Some(5));
		// nothing on that desktop: nothing to bring
		assert_eq!(pick_window(&view, "D3", None, &windows), None);
	}
}
