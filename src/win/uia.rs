//! UI Automation: what a window shows, read through its accessibility tree.
//!
//! Asking makes the app build that tree, which may cost it some speed from
//! then on, so callers only ask when the user wants it.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::{
	CUIAutomation, IUIAutomation, IUIAutomationCondition, TreeScope_Descendants, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId,
};
use windows::core::VARIANT;

pub struct Uia {
	automation: IUIAutomation,
	documents: IUIAutomationCondition,
}

impl Uia {
	pub fn new() -> Result<Self, String> {
		// Each thread that asks needs COM; asking again on one is harmless.
		// SAFETY: initialises COM for this thread.
		let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
		let made = || -> windows::core::Result<Self> {
			// SAFETY: plain COM object creation and a property condition.
			let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }?;
			let documents =
				unsafe { automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_DocumentControlTypeId.0)) }?;
			Ok(Uia { automation, documents })
		};
		made().map_err(|e| e.to_string())
	}

	/// The names of the documents inside window `hwnd` (blank ones left out),
	/// or None if the window could not be read.
	pub fn document_names(&self, hwnd: isize) -> Option<Vec<String>> {
		let read = || -> windows::core::Result<Vec<String>> {
			// SAFETY: COM calls on objects this struct owns; the window
			// handle may be stale, which they report as an error.
			unsafe {
				let window = self.automation.ElementFromHandle(HWND(hwnd as *mut std::ffi::c_void))?;
				let found = window.FindAll(TreeScope_Descendants, &self.documents)?;
				let mut names = Vec::new();
				for i in 0..found.Length()? {
					let name = found.GetElement(i)?.CurrentName()?.to_string();
					if !name.trim().is_empty() {
						names.push(name.trim().to_owned());
					}
				}
				Ok(names)
			}
		};
		read().ok()
	}
}
