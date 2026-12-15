//! What the desktop keys look like.

use crate::render::{HERE, centered, fit, svg};

/// The background of a desktop key with no agent on it.
const PLAIN: &str = "#1E293B";

/// How the agents on a desktop show on its key. The agents' side fills it in
/// (`agents::keys::occupants`), so that this module knows nothing of sessions
/// or their states.
#[derive(Clone, Debug, PartialEq)]
pub struct Occupants {
	/// One row per tool, always in the same place: its name, the colour of the
	/// name, and how many there are. A row with none is left blank.
	pub rows: Vec<(&'static str, &'static str, usize)>,
	/// The key's background: the colour of the most pressing state.
	pub background: &'static str,
	/// The most pressing state's name and its colour, if it is shown.
	pub label: Option<(&'static str, &'static str)>,
}

/// A desktop key. `name` is empty when the desktop was never renamed.
/// `occupants` is `None` when no agent is on it: the key then looks as it
/// always did, the name large.
pub fn slot(index: usize, name: &str, current: bool, occupants: Option<&Occupants>) -> String {
	let number = (index + 1).to_string();
	let name = name.trim();
	let (background, mut inner) = match occupants {
		None => (PLAIN, plain(&number, name)),
		Some(o) => (o.background, with_agents(&number, name, o)),
	};
	if current {
		// Not only colour: a frame marks the current desktop, as on the AI keys.
		inner.push_str(HERE);
	}
	svg(background, &inner)
}

/// The number, and the name large under it.
fn plain(number: &str, name: &str) -> String {
	if name.is_empty() {
		return centered(70.0, 64.0, "#E2E8F0", 700, number);
	}
	let (text, size) = fit(name, 40.0, 17.0);
	format!(
		r##"<text x="14" y="36" font-size="26" font-weight="700" fill="#94A3B8">{number}</text>{}"##,
		centered(88.0, size, "#E2E8F0", 700, &text)
	)
}

/// The number and the name on top, a row per tool under them, and the most
/// pressing state at the bottom.
fn with_agents(number: &str, name: &str, o: &Occupants) -> String {
	let mut inner = if name.is_empty() {
		centered(40.0, 34.0, "#FFFFFF", 700, number)
	} else {
		let (text, size) = fit(name, 26.0, 15.0);
		format!(
			r##"<text x="12" y="22" font-size="20" font-weight="700" fill="#FFFFFF" fill-opacity="0.75" dominant-baseline="central">{number}</text>{}"##,
			centered(48.0, size, "#FFFFFF", 700, &text)
		)
	};
	for (i, (tool, colour, count)) in o.rows.iter().enumerate() {
		if *count == 0 {
			continue;
		}
		let y = 76.0 + 22.0 * i as f32;
		inner.push_str(&format!(
			r##"<text x="16" y="{y}" font-size="19" font-weight="700" fill="{colour}" dominant-baseline="central">{tool}</text><text x="128" y="{y}" font-size="21" font-weight="700" fill="#FFFFFF" text-anchor="end" dominant-baseline="central">{count}</text>"##
		));
	}
	if let Some((label, colour)) = o.label {
		inner.push_str(&centered(121.0, 16.0, colour, 700, label));
	}
	inner
}

/// "current / total" and the current desktop's name.
pub fn info(current: Option<(usize, &str)>, count: usize) -> String {
	let Some((index, name)) = current else {
		return svg("#0F172A", &centered(72.0, 40.0, "#64748B", 700, "…"));
	};
	let label = if name.trim().is_empty() { format!("Desktop {}", index + 1) } else { name.trim().to_owned() };
	let (text, size) = fit(&label, 24.0, 15.0);
	let inner = format!(
		"{}{}",
		centered(52.0, 40.0, "#FFFFFF", 700, &format!("{}/{}", index + 1, count)),
		centered(106.0, size, "#94A3B8", 400, &text)
	);
	svg("#0F172A", &inner)
}

/// Previous / next key. `target` is where it would go, if anywhere.
pub fn arrow(next: bool, target: Option<(usize, &str)>) -> String {
	let glyph = if next { "▶" } else { "◀" };
	match target {
		Some((index, name)) => {
			let label = if name.trim().is_empty() { (index + 1).to_string() } else { name.trim().to_owned() };
			let (text, size) = fit(&label, 22.0, 14.0);
			let inner = format!("{}{}", centered(58.0, 50.0, "#E2E8F0", 400, glyph), centered(112.0, size, "#94A3B8", 400, &text));
			svg(PLAIN, &inner)
		}
		None => svg("#0B1120", &centered(58.0, 50.0, "#334155", 400, glyph)),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn occupants(rows: [usize; 2], background: &'static str, label: Option<(&'static str, &'static str)>) -> Occupants {
		Occupants { rows: vec![("Claude", "#F4A98A", rows[0]), ("Codex", "#9FE7C9", rows[1])], background, label }
	}

	#[test]
	fn a_desktop_with_no_agent_looks_as_it_did_and_the_current_one_is_framed() {
		let key = slot(2, "api", false, None);
		assert!(key.contains(r##"fill="#1E293B""##) && key.contains(">3<") && key.contains(">api<"));
		assert!(!key.contains("#FF3B30"));
		// the current desktop: a frame, not a blue background
		let here = slot(2, "api", true, None);
		assert!(here.contains("#FF3B30") && !here.contains("#2563EB"));
	}

	#[test]
	fn a_desktop_with_agents_shows_a_row_per_tool_that_is_there_and_the_state() {
		let key = slot(1, "web-app", false, Some(&occupants([1, 12], "#C2410C", Some(("Approve", "#FFFFFF")))));
		assert!(key.contains(r##"fill="#C2410C""##));
		assert!(key.contains(">web-app<") && key.contains(">2<"));
		assert!(key.contains(">Claude<") && key.contains(">1<") && key.contains(">Codex<") && key.contains(">12<"));
		assert!(key.contains(">Approve<"));
		// no Claude: its row is blank, and Codex keeps its place
		let codex_only = slot(1, "web-app", false, Some(&occupants([0, 2], "#000000", None)));
		assert!(!codex_only.contains(">Claude<"));
		assert!(codex_only.contains(r#"y="98""#) && codex_only.contains(">Codex<"));
	}

	#[test]
	fn a_long_name_is_cut_to_fit() {
		let key = slot(6, "とても長い日本語のデスクトップの名前です", false, Some(&occupants([1, 0], "#000000", None)));
		assert!(key.contains('…'));
	}
}
