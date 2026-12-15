//! AgentJ, an OpenDeck plugin: AI agent sessions on the keys, a press away,
//! and Windows 11 virtual desktops.
//!
//! Two parts, one plugin:
//! - `desktops`: the virtual desktops and the keys that show and switch them.
//!   It knows nothing of AI agents.
//! - `agents`: Claude Code / Codex sessions, fed by their hooks, and the keys
//!   that show them and jump to their desktop. It uses the desktop part only
//!   through `desktops::get()`.
//!
//! Shared by both: `deck` (what every key needs, and redrawing both parts),
//! `render` (drawing helpers), `win` (the Windows calls), `paths` (where data
//! files live), `clock`, and `demo` (whether the keys show made-up content
//! for screenshots). The hook program's side of the wire is in the library,
//! `agentj::protocol`. This file only starts things.
//!
//! `agentj.exe --selftest` prints what it reads from Windows and writes
//! preview.html, without switching anything (`selftest`).
//! `agentj.exe --install-hooks` / `--uninstall-hooks` adds or removes the
//! Claude Code and Codex hooks (`agents::hooks`).

mod agents;
mod clock;
mod deck;
mod demo;
mod desktops;
mod paths;
mod render;
mod selftest;
mod win;

use std::process::ExitCode;
use std::time::Duration;

fn init_logging(to_file: bool) {
	use simplelog::*;
	let config = ConfigBuilder::new().set_time_offset_to_local().unwrap_or_else(|b| b).build();
	// Keep the previous run's log: a restart (deploy) would otherwise wipe
	// what led up to it.
	let file = to_file.then(|| paths::data_file("agentj.log")).and_then(|p| {
		let _ = std::fs::rename(&p, p.with_file_name("agentj.prev.log"));
		std::fs::File::create(p).ok()
	});
	let _ = match file {
		Some(f) => WriteLogger::init(LevelFilter::Info, config, f),
		None => TermLogger::init(LevelFilter::Info, config, TerminalMode::Stdout, ColorChoice::Never),
	};
}

/// Redraw every key whenever `changes` says something changed.
fn redraw_on<T: Send + Sync + 'static>(mut changes: tokio::sync::watch::Receiver<T>) {
	tokio::spawn(async move {
		while changes.changed().await.is_ok() {
			deck::redraw_all().await;
		}
	});
}

#[tokio::main]
async fn main() -> ExitCode {
	let args: Vec<String> = std::env::args().collect();
	if args.iter().any(|a| a == "--selftest") {
		init_logging(false);
		return selftest::run();
	}
	// `--install-hooks [claude] [codex]` / `--uninstall-hooks [claude] [codex]`
	if let Some(at) = args.iter().position(|a| a == "--install-hooks" || a == "--uninstall-hooks") {
		let ok = agents::hooks::run(args[at] == "--install-hooks", &args[at + 1..]);
		return if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE };
	}

	init_logging(true);
	log::info!("agentj {} starting", env!("CARGO_PKG_VERSION"));
	desktops::init();
	agents::front::start();

	desktops::keys::register().await;
	agents::keys::register().await;

	tokio::spawn(agents::serve());
	redraw_on(desktops::get().subscribe());
	redraw_on(agents::subscribe());
	// Names, window positions, "minutes ago" and stale sessions.
	tokio::spawn(async {
		let mut tick = tokio::time::interval(Duration::from_secs(3));
		loop {
			tick.tick().await;
			agents::maintain().await;
			deck::redraw_all().await;
		}
	});

	match openaction::run(args).await {
		Ok(()) => ExitCode::SUCCESS,
		Err(e) => {
			log::error!("plugin stopped: {e}");
			ExitCode::FAILURE
		}
	}
}
