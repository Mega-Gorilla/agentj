//! Demo mode, for screenshots: the keys show made-up desktops and sessions
//! instead of the real ones, whose names may be private. Each part draws its
//! own made-up content (`desktops::keys`, `agents::keys`); everything else,
//! switching desktops and taking hook events, keeps working as usual.
//!
//! On while a file named `demo` is in the data folder (`paths`), so it can be
//! switched without a restart:
//!
//!   New-Item "$env:LOCALAPPDATA\AgentJ\demo"      # on
//!   Remove-Item "$env:LOCALAPPDATA\AgentJ\demo"   # off

pub fn on() -> bool {
	crate::paths::data_file("demo").exists()
}

/// `snap` under the made-up desktop names: what every key is drawn from in
/// demo mode, so that no key, the detail screen's included, shows a real one.
pub fn snapshot(snap: &crate::desktops::Snapshot) -> crate::desktops::Snapshot {
	let names = (0..snap.count()).map(|i| DESKTOP_NAMES.get(i).copied().unwrap_or("").to_owned()).collect();
	crate::desktops::Snapshot { names, ..snap.clone() }
}

/// Made-up desktop names, by position ("" = never renamed). The made-up
/// sessions (`agents::keys`) are named after the projects of these desktops.
pub const DESKTOP_NAMES: [&str; 6] = ["", "web-app", "api", "docs", "mobile", "design"];
