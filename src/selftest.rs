//! `agentj.exe --selftest`: a read-only check. Prints what it reads from
//! Windows (the desktops, the agents' windows), makes a no-op switch to the
//! current desktop, and writes preview.html with both key layouts (the AI one
//! with made-up sessions) to the current folder.

use std::process::ExitCode;

use crate::agents::{self, Tool};
use crate::win::window::WindowInfo;
use crate::{desktops, render};

const STYLE: &str = "body{background:#111;color:#ccc;font-family:sans-serif;margin:24px}\
	div{display:grid;grid-template-columns:repeat(5,96px);gap:12px;margin-bottom:24px}\
	img{width:96px;height:96px;border-radius:12px}h2{font-size:14px}";

fn grid(title: &str, cells: &[String]) -> String {
	let imgs: String = cells.iter().map(|s| format!(r#"<img src="{}">"#, render::data_url(s))).collect();
	format!(r#"<h2>{title}</h2><div>{imgs}</div>"#)
}

pub fn run() -> ExitCode {
	let snap = match desktops::read() {
		Ok(s) => s,
		Err(e) => {
			println!("FAILED to read desktops: {e:?}");
			return ExitCode::FAILURE;
		}
	};
	println!("desktops: {}", snap.count());
	for (i, name) in snap.names.iter().enumerate() {
		println!("  {}{}: {:?}", i + 1, if i == snap.current { " *" } else { "" }, name);
	}
	match winvd::switch_desktop(snap.current as u32) {
		Ok(()) => println!("switch call (to the current desktop, no visible change): ok"),
		Err(e) => println!("switch call FAILED: {e:?} (keyboard fallback would be used)"),
	}
	let desktop_of = |w: &WindowInfo| w.desktop.as_ref().and_then(|g| snap.ids.iter().position(|x| x == g)).map(|i| i + 1);
	println!("claude windows:");
	for w in agents::windows::app_windows(Tool::Claude) {
		println!("  desktop {:?}: {:?}", desktop_of(&w), w.title);
	}
	println!("codex threads shown in ChatGPT windows:");
	for w in agents::windows::chatgpt_threads() {
		println!("  desktop {:?}: {:?}", desktop_of(&w), w.title);
	}

	let (sample_desktops, sample_occupants) = agents::keys::desktops_sample();
	// the Desktop profile's refresh key is the agent part's AI Refresh
	let default = |snap: &desktops::Snapshot, occupants: &[Option<desktops::Occupants>], page: usize| {
		let mut keys = desktops::keys::preview(snap, occupants, page);
		keys[13] = agents::keys::refresh_sample();
		keys
	};
	let sample: String = (0..2)
		.map(|page| grid(&format!("Default page {}/2 (sample data)", page + 1), &default(&sample_desktops, &sample_occupants, page)))
		.collect();
	let grids: String = agents::keys::list_sample().iter().chain(&agents::keys::preview()).map(|(title, keys)| grid(title, keys)).collect();
	// the page of the current desktop, as the deck shows it (in demo mode,
	// under the made-up names, as `deck::redraw` draws it)
	let demo = crate::demo::on();
	let live = if demo { crate::demo::snapshot(&snap) } else { snap.clone() };
	let occupants = agents::keys::occupants(&agents::keys::shown(&live, demo), live.count());
	let html = format!(
		r#"<!doctype html><meta charset="utf-8"><title>AgentJ preview</title><style>{STYLE}</style>{}{sample}{grids}"#,
		grid("Default", &default(&live, &occupants, live.current / 5)),
	);
	let path = std::env::current_dir().unwrap_or_default().join("preview.html");
	match std::fs::write(&path, html) {
		Ok(()) => println!("preview: {}", path.display()),
		Err(e) => println!("could not write preview: {e}"),
	}
	ExitCode::SUCCESS
}
