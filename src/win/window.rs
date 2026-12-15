//! Top-level windows: which program owns them, which virtual desktop they are
//! on, which one is in front, and bringing one to the front.

use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::{
	EnumWindows, GW_OWNER, GWL_EXSTYLE, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
	IsWindow, IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindow, WS_EX_TOOLWINDOW,
};
use windows::core::PWSTR;

#[derive(Clone, Debug, PartialEq)]
pub struct WindowInfo {
	/// Executable name without extension, e.g. "claude", "ChatGPT"
	pub process: String,
	pub title: String,
	/// Virtual desktop GUID, formatted like `desktops::Snapshot::ids`
	pub desktop: Option<String>,
	/// The window handle, to bring it to the front later; 0 for none.
	pub hwnd: isize,
}

fn handle(hwnd: isize) -> HWND {
	HWND(hwnd as *mut std::ffi::c_void)
}

fn process_name(hwnd: HWND) -> String {
	let mut pid = 0u32;
	// SAFETY: plain query with a valid out pointer.
	unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
	if pid == 0 {
		return String::new();
	}
	// SAFETY: the process handle is closed before returning; the buffer and
	// its length go together.
	unsafe {
		let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
			return String::new();
		};
		let mut buf = [0u16; 1024];
		let mut len = buf.len() as u32;
		let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
		let _ = CloseHandle(process);
		if !ok {
			return String::new();
		}
		let path = String::from_utf16_lossy(&buf[..len as usize]);
		std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
	}
}

fn title(hwnd: HWND) -> String {
	let mut buf = [0u16; 512];
	// SAFETY: the buffer is ours and its length is passed with it.
	let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
	String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn desktop_of(hwnd: HWND) -> Option<String> {
	let desktop = match winvd::get_desktop_by_window(hwnd) {
		Ok(d) => d,
		Err(e) => {
			log::debug!("no desktop for window: {e:?}");
			return None;
		}
	};
	let id = desktop.get_id().ok()?;
	Some(format!("{id:?}"))
}

fn info(hwnd: HWND) -> WindowInfo {
	WindowInfo { process: process_name(hwnd), title: title(hwnd), desktop: desktop_of(hwnd), hwnd: hwnd.0 as isize }
}

/// The window `hwnd`, if it is still there and shown. A handle can be reused
/// by a new window once its own has closed: callers check that it is still
/// the program they expect.
pub fn at(hwnd: isize) -> Option<WindowInfo> {
	let h = handle(hwnd);
	// SAFETY: both only ask about the handle, which may be stale.
	let live = hwnd != 0 && unsafe { IsWindow(h) }.as_bool() && unsafe { IsWindowVisible(h) }.as_bool();
	live.then(|| info(h))
}

/// Bring the window to the front, restoring it if it is minimized. Returns
/// whether Windows let it.
pub fn bring_to_front(hwnd: isize) -> bool {
	let h = handle(hwnd);
	// SAFETY: these act on a handle that may be stale, which they report.
	unsafe {
		if IsIconic(h).as_bool() {
			let _ = ShowWindow(h, SW_RESTORE);
		}
	}
	// Windows lets a program bring a window to the front only if it had the
	// last input.
	super::input::nudge();
	// SAFETY: as above.
	unsafe { SetForegroundWindow(h) }.as_bool()
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
	// SAFETY: `lparam` is the `Vec` that `shown` passes to EnumWindows, which
	// calls this before it returns.
	let list = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
	list.push(hwnd);
	BOOL(1)
}

/// The visible, unowned, non-tool top-level windows of the given programs on
/// every virtual desktop, front first.
pub fn shown(programs: &[&str]) -> Vec<WindowInfo> {
	let mut all: Vec<HWND> = Vec::new();
	// SAFETY: `collect` only pushes into `all`, which outlives the call.
	unsafe {
		let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut Vec<HWND> as isize));
	}
	all.into_iter()
		// SAFETY: plain queries about the handles just listed.
		.filter(|&h| unsafe { IsWindowVisible(h) }.as_bool())
		.filter(|&h| unsafe { GetWindow(h, GW_OWNER) }.map(|owner| owner.0.is_null()).unwrap_or(true))
		.filter(|&h| (unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32) & WS_EX_TOOLWINDOW.0 == 0)
		.filter(|&h| {
			let name = process_name(h);
			programs.iter().any(|p| p.eq_ignore_ascii_case(&name))
		})
		.map(info)
		.collect()
}

/// Something that changes when another window comes to the front or the one
/// in front changes its title: its handle and title. Cheap to ask often.
pub fn foreground_key() -> Option<(isize, String)> {
	// SAFETY: a plain query.
	let hwnd = unsafe { GetForegroundWindow() };
	(!hwnd.0.is_null()).then(|| (hwnd.0 as isize, title(hwnd)))
}

/// The window the user is typing into right now.
pub fn foreground() -> Option<WindowInfo> {
	// SAFETY: a plain query.
	let hwnd = unsafe { GetForegroundWindow() };
	(!hwnd.0.is_null()).then(|| info(hwnd))
}
