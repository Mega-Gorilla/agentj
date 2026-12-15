//! What the desktop keys look like.

use crate::render::{HERE, centered, fit, svg};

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
	pub names: Vec<String>,
}

/// A desktop key: the number, and the name large under it. `name` is empty
/// when the desktop was never renamed. `background` is the colour of the
/// agents on it, if any (`Occupants::background`); the text is then white.
pub fn slot(index: usize, names: &[&str], current: bool, background: Option<&str>) -> String {
	let number = (index + 1).to_string();
	let names: Vec<&str> = names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()).collect();
	let (fill, number_paint, text_fill) = match background {
		Some(colour) => (colour, r##"fill="#FFFFFF" fill-opacity="0.75""##, "#FFFFFF"),
		None => (PLAIN, r##"fill="#94A3B8""##, "#E2E8F0"),
	};
	let mut inner = if names.is_empty() {
		centered(70.0, 64.0, text_fill, 700, &number)
	} else {
		format!(r##"<text x="14" y="36" font-size="26" font-weight="700" {number_paint}>{number}</text>{}"##, name_lines(&names, text_fill))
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

/// The names under a Desktop key's number: one large, or one per line, all
/// in the size the longest needs.
fn name_lines(names: &[&str], fill: &str) -> String {
	if let [name] = names {
		let (text, size) = fit(name, 40.0, 17.0);
		return centered(88.0, size, fill, 700, &text);
	}
	let mut lines: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
	if lines.len() > NAMES_PER_KEY {
		let rest = lines.len() - (NAMES_PER_KEY - 1);
		lines.truncate(NAMES_PER_KEY - 1);
		lines.push(format!("+{rest}"));
	}
	// (largest size, smallest, the first line's middle, line to line)
	let (max, min, top, step) = if lines.len() == 2 { (24.0, 18.0, 68.0, 34.0) } else { (20.0, 16.0, 62.0, 27.0) };
	let fitted: Vec<(String, f32)> = lines.iter().map(|n| fit(n, max, min)).collect();
	let size = fitted.iter().map(|(_, s)| *s).fold(max, f32::min);
	fitted.iter().enumerate().map(|(k, (text, _))| centered(top + step * k as f32, size, fill, 700, text)).collect()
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
		let key = slot(2, &["api"], false, None);
		assert!(key.contains(r##"fill="#1E293B""##) && key.contains(">3<") && key.contains(">api<"));
		assert!(!key.contains("#FF3B30"));
		// the current desktop: a frame, not a blue background
		let here = slot(2, &["api"], true, None);
		assert!(here.contains("#FF3B30") && !here.contains("#2563EB"));
		// never renamed: the number alone, large
		assert!(slot(0, &[" "], false, None).contains(r#"font-size="64""#));
	}

	#[test]
	fn a_desktop_key_takes_the_colour_of_its_agents_with_white_text() {
		let key = slot(1, &["web-app"], true, Some("#C2410C"));
		assert!(key.contains(r##"<rect width="144" height="144" fill="#C2410C"/>"##));
		assert!(
			key.contains(r##"fill="#FFFFFF" fill-opacity="0.75">2<"##)
				&& key.contains(r##"fill="#FFFFFF" text-anchor="middle" dominant-baseline="central">web-app<"##)
		);
		// framed as the current desktop, the frame's white line inside it
		assert!(key.contains(HERE));
	}

	#[test]
	fn a_long_name_is_cut_to_fit() {
		assert!(slot(6, &["とても長い日本語のデスクトップの名前です"], false, None).contains('…'));
		// several names: one per line, the same size, a long one cut
		let two = slot(1, &["web-app", "api-tests"], false, None);
		assert!(two.contains(">web-app<") && two.contains(">api-tests<") && two.matches(r#"font-size="24""#).count() == 2);
		let long = slot(1, &["とても長い日本語のセッションの名前", "api", "docs"], false, None);
		assert!(long.contains('…') && long.matches(r#"font-size="16""#).count() == 3);
		// more than fit: the last line counts the rest
		let five = slot(1, &["a", "b", "c", "d", "e"], false, None);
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
