//! Made-up input: a mouse move by nothing, and the keyboard shortcut that
//! switches virtual desktops.

use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::{
	INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput,
	VIRTUAL_KEY, VK_LCONTROL, VK_LEFT, VK_LWIN, VK_RIGHT,
};

fn send(inputs: &[INPUT]) {
	// SAFETY: the inputs are well-formed and their size is passed with them.
	unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
}

/// A mouse move by nothing: input that changes nothing visible, after which
/// Windows lets this program bring a window to the front.
pub fn nudge() {
	send(&[INPUT { r#type: INPUT_MOUSE, ..Default::default() }]);
}

fn key(vk: VIRTUAL_KEY, up: bool, extended: bool) -> INPUT {
	let mut flags = KEYBD_EVENT_FLAGS(0);
	if up {
		flags |= KEYEVENTF_KEYUP;
	}
	if extended {
		flags |= KEYEVENTF_EXTENDEDKEY;
	}
	INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}

/// Move `delta` virtual desktops to the right (positive) or left (negative)
/// with Windows' own Win+Ctrl+Left/Right shortcut.
pub fn step_desktops(delta: i64) {
	let arrow = if delta > 0 { VK_RIGHT } else { VK_LEFT };
	let combo = [
		key(VK_LWIN, false, true),
		key(VK_LCONTROL, false, false),
		key(arrow, false, true),
		key(arrow, true, true),
		key(VK_LCONTROL, true, false),
		key(VK_LWIN, true, true),
	];
	for _ in 0..delta.unsigned_abs() {
		send(&combo);
		// Give the switch animation time to start, or Windows drops presses.
		std::thread::sleep(Duration::from_millis(250));
	}
}
