//! Local time of day, as Windows has it.

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

/// The local time of day ("13:02") of a time in ms since the Unix epoch, in
/// the time zone (and daylight saving) Windows has for that date.
pub fn local_clock(ms: u64) -> Option<String> {
	// FILETIME counts 100 ns steps since 1601.
	let ticks = ms.checked_mul(10_000)?.checked_add(116_444_736_000_000_000)?;
	let file_time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
	let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
	// SAFETY: plain conversions between structs on the stack.
	unsafe {
		FileTimeToSystemTime(&file_time, &mut utc).ok()?;
		SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
	}
	Some(format!("{:02}:{:02}", local.wHour, local.wMinute))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_time_reads_as_hours_and_minutes() {
		let clock = local_clock(1_700_000_000_000).unwrap();
		assert_eq!(clock.len(), 5);
		assert_eq!(&clock[2..3], ":");
		// 1 h later is a different hour, the same minute, whatever the zone
		let later = local_clock(1_700_000_000_000 + 3_600_000).unwrap();
		assert_eq!(&clock[3..], &later[3..]);
		assert_ne!(&clock[..2], &later[..2]);
	}
}
