//! What the desktop keys look like.

use crate::render::{HERE, centered, fit, fit_width, left, svg};

/// The background of a desktop key.
const PLAIN: &str = "#1E293B";
/// The background of a Desktop Agents key.
const AGENTS_BACKGROUND: &str = "#0F172A";

/// The most tiles in one tool's row. With more sessions, one fewer tile and
/// "+N" for the rest.
pub const TILES_PER_ROW: usize = 4;

/// One session as a tile: its colour, an edge where the colour is too dark
/// to see on the key, and a mark (and its colour) for the states that want
/// the user.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
	pub fill: &'static str,
	pub edge: Option<&'static str>,
	pub mark: Option<(&'static str, &'static str)>,
}

/// One tool's row on a Desktop Agents key.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolRow {
	/// The tool's name and its colour.
	pub name: &'static str,
	pub colour: &'static str,
	/// The tiles shown, at most `TILES_PER_ROW`, the most pressing first.
	pub tiles: Vec<Tile>,
	/// How many more sessions there are than tiles.
	pub more: usize,
}

/// The agents on one desktop, as its keys show them. The agents' side fills
/// it in (`agents::keys::occupants`), so that this module knows nothing of
/// sessions or their states.
#[derive(Clone, Debug, PartialEq)]
pub struct Occupants {
	/// The Claude row, then the Codex row of its Desktop Agents key, always in
	/// the same place. A row with no tile is left blank.
	pub rows: Vec<ToolRow>,
	/// A session here waits for the user: lights the page arrows toward it.
	pub attention: bool,
	/// The colour of its Desktop key: that of the session that colours it;
	/// `None` keeps the key plain.
	pub background: Option<&'static str>,
	/// The names its Desktop key shows in place of the desktop's: of the
	/// session that colours it first, idle ones last, each once.
	pub names: Vec<Name>,
}

/// What a device's Desktops keys show while a held Desktop Agents key's list
/// is open over them. The agents' side draws it (`agents::keys::lists`), so
/// that this module knows nothing of sessions: only where each image goes.
#[derive(Clone, Debug, PartialEq)]
pub struct ListFaces {
	/// The sessions, one per key: the device's Desktop keys, then its Desktop
	/// Agents keys, each in reading order.
	pub keys: Vec<String>,
	/// On the Desktop Info key: the listed desktop and how many are on it.
	pub info: String,
	/// On the Desktop Page Previous / Next keys: the list's pages.
	pub prev: String,
	pub next: String,
}

/// A name on a Desktop key, in the colour of its agent's state.
#[derive(Clone, Debug, PartialEq)]
pub struct Name {
	pub text: String,
	pub colour: &'static str,
}

/// The colour of a desktop's own name, when no agent is there.
pub const DESKTOP_NAME: &str = "#E2E8F0";
/// The dark panel the names sit on, on a key in an agent's colour, so that
/// each name can take its own state's colour.
const NAME_PANEL: &str = r##"<rect x="10" y="46" width="124" height="88" rx="6" fill="#0F172A"/>"##;

/// A desktop key: the number, and under it the names, left-aligned, each
/// (text, colour). With none (a desktop never renamed and nobody there), the
/// number alone, large. `background` is the colour of the agents on it, if
/// any (`Occupants::background`); the names then sit on a dark panel, the
/// key's colour showing around it.
pub fn slot(index: usize, names: &[(&str, &str)], current: bool, background: Option<&str>) -> String {
	let number = (index + 1).to_string();
	let names: Vec<(&str, &str)> = names.iter().map(|&(n, c)| (n.trim(), c)).filter(|(n, _)| !n.is_empty()).collect();
	let (fill, number_paint, number_fill) = match background {
		Some(colour) => (colour, r##"fill="#FFFFFF" fill-opacity="0.75""##, "#FFFFFF"),
		None => (PLAIN, r##"fill="#94A3B8""##, DESKTOP_NAME),
	};
	let mut inner = if names.is_empty() {
		centered(70.0, 64.0, number_fill, 700, &number)
	} else {
		let panel = if background.is_some() { NAME_PANEL } else { "" };
		format!(r##"<text x="14" y="36" font-size="26" font-weight="700" {number_paint}>{number}</text>{panel}{}"##, name_lines(&names))
	};
	if current {
		// Not only colour: a frame marks the current desktop, as on the AI keys.
		// Its white inner line keeps it visible on the orange and red keys.
		inner.push_str(HERE);
	}
	svg(fill, &inner)
}

/// How many names a Desktop key shows under its number. With more, the last
/// line counts the rest ("+2").
pub const NAMES_PER_KEY: usize = 3;

/// Where the names start, and how wide they may be: inside the panel (to
/// x = 130 of its 134), measured with `fit_width`'s careful guess.
const NAME_X: f32 = 16.0;
const NAME_W: f32 = 114.0;

/// The names under a Desktop key's number, left-aligned, each in its colour:
/// one large, or one per line, all in the size the longest needs.
fn name_lines(names: &[(&str, &str)]) -> String {
	let mut lines: Vec<(String, &str)> = names.iter().map(|&(n, c)| (n.to_owned(), c)).collect();
	if lines.len() > NAMES_PER_KEY {
		let rest = lines.len() - (NAMES_PER_KEY - 1);
		lines.truncate(NAMES_PER_KEY - 1);
		lines.push((format!("+{rest}"), "#CBD5E1"));
	}
	// (largest size, smallest, the first line's middle, line to line)
	let (max, min, top, step) = match lines.len() {
		1 => (34.0, 17.0, 90.0, 0.0),
		2 => (24.0, 16.0, 73.0, 34.0),
		_ => (20.0, 16.0, 63.0, 27.0),
	};
	let fitted: Vec<(String, f32, &str)> = lines
		.iter()
		.map(|(n, c)| {
			let (text, size) = fit_width(n, NAME_W, max, min);
			(text, size, *c)
		})
		.collect();
	let size = fitted.iter().map(|(_, s, _)| *s).fold(max, f32::min);
	fitted.iter().enumerate().map(|(k, (text, _, colour))| left(NAME_X, top + step * k as f32, size, colour, 700, text)).collect()
}

/// A tile's width and height, and the room between two.
const TILE_W: f32 = 30.0;
const TILE_H: f32 = 36.0;
const GAP: f32 = 4.0;

fn tile_x(k: usize) -> f32 {
	6.0 + (TILE_W + GAP) * k as f32
}

/// A Desktop Agents key: the sessions on the desktop above it, one tile
/// each, a row per tool. `None` when nobody is there.
pub fn agents(occupants: Option<&Occupants>) -> String {
	let Some(o) = occupants else { return svg(AGENTS_BACKGROUND, "") };
	let mut inner = String::new();
	for (i, row) in o.rows.iter().enumerate() {
		if row.tiles.is_empty() {
			continue;
		}
		let top = 68.0 * i as f32;
		inner.push_str(&format!(
			r##"<text x="7" y="{}" font-size="15" font-weight="700" fill="{}" dominant-baseline="central">{}</text>"##,
			top + 15.0,
			row.colour,
			row.name
		));
		let y = top + 27.0;
		for (k, tile) in row.tiles.iter().enumerate() {
			inner.push_str(&tile_at(tile_x(k), y, tile));
		}
		if row.more > 0 {
			inner.push_str(&format!(
				r##"<text x="{}" y="{}" font-size="18" font-weight="700" fill="#CBD5E1" text-anchor="middle" dominant-baseline="central">+{}</text>"##,
				tile_x(row.tiles.len()) + TILE_W / 2.0,
				y + TILE_H / 2.0,
				row.more
			));
		}
	}
	svg(AGENTS_BACKGROUND, &inner)
}

fn tile_at(x: f32, y: f32, tile: &Tile) -> String {
	let rect = match tile.edge {
		// drawn inside the tile's bounds, so every tile looks the same size
		Some(edge) => format!(
			r##"<rect x="{}" y="{}" width="{}" height="{}" rx="5" fill="{}" stroke="{edge}" stroke-width="3"/>"##,
			x + 1.5,
			y + 1.5,
			TILE_W - 3.0,
			TILE_H - 3.0,
			tile.fill
		),
		None => format!(r##"<rect x="{x}" y="{y}" width="{TILE_W}" height="{TILE_H}" rx="5" fill="{}"/>"##, tile.fill),
	};
	let mark = match tile.mark {
		Some((mark, colour)) => format!(
			r##"<text x="{}" y="{}" font-size="24" font-weight="700" fill="{colour}" text-anchor="middle" dominant-baseline="central">{mark}</text>"##,
			x + TILE_W / 2.0,
			y + TILE_H / 2.0
		),
		None => String::new(),
	};
	rect + &mark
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

/// Previous / next desktop key. `target` is where it would go, if anywhere.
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

	const ORANGE: Tile = Tile { fill: "#C2410C", edge: None, mark: Some(("!", "#FFFFFF")) };
	const DARK: Tile = Tile { fill: "#000000", edge: Some("#94A3B8"), mark: None };

	fn row(name: &'static str, tiles: Vec<Tile>, more: usize) -> ToolRow {
		ToolRow { name, colour: "#FFFFFF", tiles, more }
	}

	#[test]
	fn a_desktop_key_shows_the_number_and_name_and_the_current_one_is_framed() {
		let key = slot(2, &[("api", DESKTOP_NAME)], false, None);
		assert!(key.contains(r##"fill="#1E293B""##) && key.contains(">3<") && key.contains(">api<"));
		assert!(!key.contains("#FF3B30"));
		// the current desktop: a frame, not a blue background
		let here = slot(2, &[("api", DESKTOP_NAME)], true, None);
		assert!(here.contains("#FF3B30") && !here.contains("#2563EB"));
		// never renamed: the number alone, large
		assert!(slot(0, &[(" ", DESKTOP_NAME)], false, None).contains(r#"font-size="64""#));
	}

	#[test]
	fn a_desktop_key_takes_the_colour_of_its_agents_with_names_on_a_panel() {
		let key = slot(1, &[("web-app", "#FB923C")], true, Some("#C2410C"));
		assert!(key.contains(r##"<rect width="144" height="144" fill="#C2410C"/>"##));
		// a white number on the key's colour; the name left-aligned, in its
		// own colour, on the dark panel
		assert!(key.contains(r##"fill="#FFFFFF" fill-opacity="0.75">2<"##) && key.contains(NAME_PANEL));
		assert!(key.contains(r##"<text x="16" "##) && key.contains(r##"fill="#FB923C" dominant-baseline="central">web-app<"##));
		// a plain key has no panel
		assert!(!slot(1, &[("web", DESKTOP_NAME)], false, None).contains(NAME_PANEL));
		// framed as the current desktop, the frame's white line inside it
		assert!(key.contains(HERE));
	}

	/// The size a name is drawn in on a slot key.
	fn size_of(key: &str, name: &str) -> f32 {
		let end = key.find(&format!(">{name}<")).expect("the name is drawn");
		let start = key[..end].rfind("font-size=\"").expect("with a size") + "font-size=\"".len();
		key[start..].split('"').next().unwrap().parse().unwrap()
	}

	#[test]
	fn names_with_wide_letters_stay_inside_the_panel() {
		// widths measured in Yu Gothic UI Bold, the font the keys use
		for (name, measured_em) in [("common", 3.95), ("WWW管理", 4.86)] {
			for names in [vec![(name, "#F8FAFC")], vec![(name, "#F8FAFC"), ("api", "#F8FAFC")]] {
				let key = slot(1, &names, true, Some("#000000"));
				let right = NAME_X + size_of(&key, name) * measured_em;
				assert!(right <= 134.0, "{name} ends at {right}, past the panel");
			}
		}
	}

	#[test]
	fn a_long_name_is_cut_to_fit() {
		assert!(slot(6, &[("とても長い日本語のデスクトップの名前です", DESKTOP_NAME)], false, None).contains('…'));
		// several names: one per line, the same size, a long one cut
		let two = slot(1, &[("web-app", "#FB923C"), ("api-tests", "#F8FAFC")], false, None);
		assert!(two.contains(">web-app<") && two.contains(">api-tests<") && two.matches(r#"font-size="23""#).count() == 2);
		let long = slot(1, &[("とても長い日本語のセッションの名前", "#FB923C"), ("api", "#F8FAFC"), ("docs", "#4ADE80")], false, None);
		assert!(long.contains('…') && long.matches(r#"font-size="16""#).count() == 3);
		// more than fit: the last line counts the rest
		let five = slot(1, &[("a", "#FB923C"), ("b", "#F8FAFC"), ("c", "#F8FAFC"), ("d", "#F8FAFC"), ("e", "#F8FAFC")], false, None);
		assert!(five.contains(">a<") && five.contains(">b<") && five.contains(">+3<") && !five.contains(">c<"));
	}

	#[test]
	fn the_agents_key_shows_a_tile_per_session_in_a_row_per_tool() {
		let o = Occupants {
			rows: vec![row("Claude", vec![ORANGE, DARK], 0), row("Codex", vec![DARK], 0)],
			attention: true,
			background: None,
			names: Vec::new(),
		};
		let key = agents(Some(&o));
		assert_eq!(key.matches("<rect x=").count(), 3);
		assert!(key.contains(">Claude<") && key.contains(">Codex<") && key.contains(">!<"));
		// a dark tile has an edge
		assert!(key.contains(r##"stroke="#94A3B8""##));
		// no Claude: its row is blank, and Codex keeps its place
		let codex_only = Occupants {
			rows: vec![row("Claude", vec![], 0), row("Codex", vec![DARK], 0)],
			attention: false,
			background: None,
			names: Vec::new(),
		};
		let key = agents(Some(&codex_only));
		assert!(!key.contains(">Claude<") && key.contains(r#"y="83""#));
		// nobody: an empty key
		assert_eq!(agents(None), svg(AGENTS_BACKGROUND, ""));
	}

	#[test]
	fn more_sessions_than_tiles_show_as_a_count_inside_the_key() {
		let o = Occupants {
			rows: vec![row("Claude", vec![ORANGE, DARK, DARK], 9), row("Codex", vec![], 0)],
			attention: true,
			background: None,
			names: Vec::new(),
		};
		assert!(agents(Some(&o)).contains(">+9<"));
		assert!(tile_x(TILES_PER_ROW - 1) + TILE_W <= 144.0 - 6.0);
	}
}
