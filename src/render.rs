//! Drawing helpers shared by every key: 144x144 SVG, sent as data URLs.
//! What each key shows is drawn in `desktops::render` and `agents::render`.

use base64::Engine;

const FONT: &str = "'Yu Gothic UI','Meiryo','Segoe UI',sans-serif";
/// Usable text width inside the key.
const TEXT_W: f32 = 128.0;

/// Every key image AgentJ sends says whether it was drawn in demo mode, in a
/// comment after the SVG, so that `tools/screenshot.ps1` can tell that the
/// window shows only made-up names before it saves a picture for the README.
pub const DEMO_MARK: &str = "<!--agentj:demo-->";
pub const LIVE_MARK: &str = "<!--agentj:live-->";

pub fn mark(mut svg: String, demo: bool) -> String {
	svg.push_str(if demo { DEMO_MARK } else { LIVE_MARK });
	svg
}

pub fn data_url(svg: &str) -> String {
	format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg))
}

/// A whole key: the background colour and what goes on it.
pub fn svg(background: &str, inner: &str) -> String {
	format!(
		r#"<svg xmlns="http://www.w3.org/2000/svg" width="144" height="144" viewBox="0 0 144 144" font-family="{FONT}"><rect width="144" height="144" fill="{background}"/>{inner}</svg>"#
	)
}

fn escape(s: &str) -> String {
	s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Approximate rendered width of `s` in em (CJK is about 1em, Latin about half).
fn em_width(s: &str) -> f32 {
	s.chars()
		.map(|c| match c {
			' ' => 0.3,
			c if c.is_ascii_uppercase() || c.is_ascii_digit() => 0.64,
			c if c.is_ascii() => 0.54,
			_ => 1.0,
		})
		.sum()
}

/// A wider guess than `em_width`, for text that must not run past its room
/// (the names on a Desktop key, on a panel): in the bold font the keys use,
/// m and W are about 1em, and most Latin letters wider than `em_width` takes
/// them. Measured in Yu Gothic UI Bold: "common" 3.95em, "WWW管理" 4.86em.
fn careful_em_width(s: &str) -> f32 {
	s.chars()
		.map(|c| match c {
			' ' => 0.3,
			'm' | 'w' | 'M' | 'W' | '@' | '%' => 1.0,
			'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' => 0.32,
			'f' | 'r' | 't' => 0.42,
			c if c.is_ascii_uppercase() || c.is_ascii_digit() => 0.7,
			c if c.is_ascii() => 0.62,
			_ => 1.0,
		})
		.sum()
}

/// Pick the largest font size (up to `max`) that fits; below `min`, cut the
/// text and add an ellipsis.
pub fn fit(s: &str, max: f32, min: f32) -> (String, f32) {
	fit_by(em_width, s, TEXT_W, max, min)
}

/// `fit` for a line `room` wide that must not run past it, with the wider
/// guess `careful_em_width`.
pub fn fit_width(s: &str, room: f32, max: f32, min: f32) -> (String, f32) {
	fit_by(careful_em_width, s, room, max, min)
}

fn fit_by(em_width: fn(&str) -> f32, s: &str, room: f32, max: f32, min: f32) -> (String, f32) {
	let width = em_width(s).max(0.1);
	let size = (room / width).min(max);
	if size >= min {
		return (s.to_owned(), size.floor());
	}
	let mut out = String::new();
	for c in s.chars() {
		let candidate = format!("{out}{c}…");
		if em_width(&candidate) * min > room {
			break;
		}
		out.push(c);
	}
	(format!("{out}…"), min)
}

/// A line of text starting at `x`, `y` being its middle.
pub fn left(x: f32, y: f32, size: f32, fill: &str, weight: u16, text: &str) -> String {
	format!(
		r#"<text x="{x}" y="{y}" font-size="{size}" font-weight="{weight}" fill="{fill}" dominant-baseline="central">{}</text>"#,
		escape(text)
	)
}

/// A line of text centred across the key, `y` being its middle.
pub fn centered(y: f32, size: f32, fill: &str, weight: u16, text: &str) -> String {
	format!(
		r#"<text x="72" y="{y}" font-size="{size}" font-weight="{weight}" fill="{fill}" text-anchor="middle" dominant-baseline="central">{}</text>"#,
		escape(text)
	)
}

/// "You are here": a red frame, with a thin white line inside so that it
/// also reads on the orange and red backgrounds. Drawn over a key.
pub const HERE: &str = r##"<rect x="3.5" y="3.5" width="137" height="137" rx="10" fill="none" stroke="#FF3B30" stroke-width="7"/><rect x="7.75" y="7.75" width="128.5" height="128.5" rx="7" fill="none" stroke="#FFFFFF" stroke-width="1.5"/>"##;

/// Previous / next page of keys (AI sessions, or desktops). `target` is
/// (page, pages) it would go to, if anywhere; orange when a session over
/// there needs the user.
pub fn page_arrow(next: bool, target: Option<(usize, usize)>, attention: bool) -> String {
	let glyph = if next { "▶" } else { "◀" };
	match target {
		Some((page, pages)) => {
			let (background, sub) = if attention { ("#7C2D12", "#FDBA74") } else { ("#1E293B", "#94A3B8") };
			let inner = format!(
				"{}{}",
				centered(58.0, 50.0, "#E2E8F0", 400, glyph),
				centered(112.0, 24.0, sub, 700, &format!("{}/{}", page + 1, pages))
			);
			svg(background, &inner)
		}
		None => svg("#0B1120", &centered(58.0, 50.0, "#334155", 400, glyph)),
	}
}

/// A key with nothing behind it.
pub fn empty() -> String {
	svg("#000000", "")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_image_says_whether_it_was_drawn_in_demo_mode() {
		let key = svg("#000000", "");
		assert!(mark(key.clone(), true).ends_with("</svg><!--agentj:demo-->"));
		assert!(mark(key, false).ends_with("</svg><!--agentj:live-->"));
	}
}
