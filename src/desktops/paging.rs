//! Which desktops a device's Desktop keys show: pages of as many desktops as
//! it has Desktop keys. Rules only, no keys or I/O, so they are unit tested.

/// One device's page of desktops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
	/// Desktops on a page: the device's Desktop keys (or, without any, its
	/// Desktop Agents keys). 0 when it has neither.
	pub size: usize,
	/// The page shown, from 0.
	pub page: usize,
	/// How many pages the desktops take; at least 1.
	pub pages: usize,
}

impl Page {
	/// Pages of `size` desktops for `count` desktops, showing `wanted` (or
	/// the last page, when there are fewer now).
	pub fn new(size: usize, count: usize, wanted: usize) -> Self {
		let pages = if size == 0 { 1 } else { count.div_ceil(size).max(1) };
		Page { size, page: wanted.min(pages - 1), pages }
	}

	/// The page a device shows: the one turned to by hand, or else the page
	/// of the `current` desktop. A device without page keys (`paged` false,
	/// as in the old layout) cannot turn its page, so it always shows the
	/// first one: its keys stay on the same desktops, as before pages.
	pub fn shown(size: usize, count: usize, current: usize, turned: Option<usize>, paged: bool) -> Self {
		let wanted = if paged { turned.unwrap_or(Self::of(size, current)) } else { 0 };
		Self::new(size, count, wanted)
	}

	/// The page that shows desktop `index`.
	pub fn of(size: usize, index: usize) -> usize {
		index.checked_div(size).unwrap_or(0)
	}

	/// The desktop the `k`-th key (in reading order) shows.
	pub fn desktop(&self, k: usize) -> usize {
		self.page * self.size + k
	}

	/// The page a previous / next key goes to, if there is one that way.
	pub fn step(&self, next: bool) -> Option<usize> {
		if next { (self.page + 1 < self.pages).then_some(self.page + 1) } else { self.page.checked_sub(1) }
	}

	/// Whether a desktop on a page that way wants the user (`attention`, by
	/// desktop index).
	pub fn attention_toward(&self, next: bool, attention: &[bool]) -> bool {
		attention.iter().enumerate().any(|(i, &wants)| {
			let page = Self::of(self.size, i);
			wants && if next { page > self.page } else { page < self.page }
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn desktops_fill_pages_of_as_many_as_there_are_keys() {
		assert_eq!(Page::new(5, 5, 0).pages, 1);
		assert_eq!(Page::new(5, 6, 0).pages, 2);
		assert_eq!(Page::new(5, 11, 0).pages, 3);
		// the old layout's ten keys: seven desktops on one page, as before
		assert_eq!(Page::new(10, 7, 0), Page { size: 10, page: 0, pages: 1 });
		// a device with no Desktop key has one page and nothing on it
		assert_eq!(Page::new(0, 7, 3).pages, 1);
	}

	#[test]
	fn the_keys_of_a_page_show_its_desktops_in_order() {
		let page = Page::new(5, 8, 1);
		assert_eq!((page.desktop(0), page.desktop(2)), (5, 7));
		assert_eq!(Page::of(5, 7), 1);
		assert_eq!(Page::of(0, 7), 0);
	}

	#[test]
	fn a_device_with_page_keys_follows_the_current_desktop() {
		assert_eq!(Page::shown(5, 12, 7, None, true).page, 1);
		// a page turned by hand stays
		assert_eq!(Page::shown(5, 12, 7, Some(2), true).page, 2);
	}

	#[test]
	fn the_old_layout_keeps_its_keys_on_the_same_desktops() {
		// ten Desktop keys and no page keys, on desktop 11 of 11: the keys
		// still go to desktops 1 to 10, as before pages
		let page = Page::shown(10, 11, 10, None, false);
		assert_eq!(page.page, 0);
		assert_eq!((page.desktop(0), page.desktop(9)), (0, 9));
	}

	#[test]
	fn a_page_gone_with_its_desktops_shows_the_last_one() {
		assert_eq!(Page::new(5, 6, 4).page, 1);
	}

	#[test]
	fn the_arrows_go_to_a_page_that_is_there() {
		let first = Page::new(5, 12, 0);
		assert_eq!((first.step(false), first.step(true)), (None, Some(1)));
		let last = Page::new(5, 12, 2);
		assert_eq!((last.step(false), last.step(true)), (Some(1), None));
	}

	#[test]
	fn an_arrow_lights_up_for_a_desktop_that_way_that_wants_the_user() {
		let mut attention = vec![false; 12];
		attention[11] = true; // on page 3
		let middle = Page::new(5, 12, 1);
		assert!(middle.attention_toward(true, &attention) && !middle.attention_toward(false, &attention));
		// one on the page shown lights neither
		assert!(!Page::new(5, 12, 2).attention_toward(true, &attention));
		assert!(!Page::new(5, 12, 2).attention_toward(false, &attention));
	}
}
