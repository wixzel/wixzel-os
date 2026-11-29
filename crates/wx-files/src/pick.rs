//! What's selected in the folder (ADR-0018), and where its items are drawn,
//! for the rubber band and for drops.
//!
//! The window keeps the selection as a cursor (the item the keys move from)
//! and a flag per item. A single click or the arrow keys leave the flags
//! empty and only move the cursor; Ctrl-click, Shift-click, Ctrl A and the
//! rubber band set flags. What's selected is every flagged item and the
//! cursor.

/// The selection, as the window draws it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pick {
    pub cursor: Option<usize>,
    pub flags: Vec<bool>,
    /// Where a Shift-click range starts: the last item clicked on its own.
    pub anchor: Option<usize>,
}

impl Pick {
    /// The selected items, in order.
    pub fn items(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self
            .flags
            .iter()
            .enumerate()
            .filter_map(|(i, f)| f.then_some(i))
            .collect();
        if let Some(c) = self.cursor
            && !v.contains(&c)
        {
            v.push(c);
            v.sort_unstable();
        }
        v
    }

    pub fn has(&self, i: usize) -> bool {
        self.cursor == Some(i) || self.flags.get(i).copied().unwrap_or(false)
    }

    fn only(&mut self, i: usize) {
        self.flags.clear();
        self.cursor = Some(i);
        self.anchor = Some(i);
    }

    fn set_flags(&mut self, n: usize, on: impl IntoIterator<Item = usize>) {
        self.flags = vec![false; n];
        for i in on {
            if i < n {
                self.flags[i] = true;
            }
        }
    }

    /// The button went down on item `i` of `n`.
    ///
    /// - On its own: that item alone, unless it's already selected (it may
    ///   be about to be dragged with the rest; the click decides).
    /// - Ctrl: the item is added or taken away.
    /// - Shift: everything from the anchor to it (added to the rest with
    ///   Ctrl too).
    pub fn press(&mut self, i: usize, n: usize, ctrl: bool, shift: bool) {
        if i >= n {
            return;
        }
        if shift {
            let a = self.anchor.or(self.cursor).unwrap_or(i).min(n - 1);
            let (lo, hi) = (a.min(i), a.max(i));
            let mut on = if ctrl { self.items() } else { Vec::new() };
            on.extend(lo..=hi);
            self.set_flags(n, on);
            self.cursor = Some(i);
        } else if ctrl {
            let mut on = self.items();
            if let Some(p) = on.iter().position(|&x| x == i) {
                on.remove(p);
                self.set_flags(n, on.iter().copied());
                // The cursor stays on an item that's still selected, if any.
                self.cursor = on.last().copied();
            } else {
                on.push(i);
                self.set_flags(n, on);
                self.cursor = Some(i);
            }
            self.anchor = Some(i);
        } else if !self.has(i) {
            self.only(i);
        } else {
            self.cursor = Some(i);
        }
    }

    /// The button came up on item `i` without a drag: a plain click leaves
    /// that item alone selected.
    pub fn click(&mut self, i: usize, ctrl: bool, shift: bool) {
        if !ctrl && !shift {
            self.only(i);
        }
    }

    /// A right-click: the menu acts on the selection if the item is in it,
    /// or on the item alone.
    pub fn menu(&mut self, i: usize) {
        if !self.has(i) {
            self.only(i);
        }
    }

    pub fn all(&mut self, n: usize) {
        self.set_flags(n, 0..n);
        if self.cursor.is_none() && n > 0 {
            self.cursor = Some(0);
        }
    }

    pub fn clear(&mut self) {
        self.flags.clear();
        self.cursor = None;
    }

    /// The rubber band touches `hits`: they're selected, added to `base`
    /// (what was selected when it started, with Ctrl held; else nothing).
    pub fn band(&mut self, n: usize, base: &[usize], hits: &[usize]) {
        let mut on = base.to_vec();
        on.extend_from_slice(hits);
        self.set_flags(n, on.iter().copied());
        self.cursor = hits.first().or(base.first()).copied();
        self.anchor = self.cursor;
    }
}

/// A rectangle in the folder's own coordinates (logical pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn touches(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }

    fn holds(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// How the folder lays its items out (the Grid global in files.slint).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub list: bool,
    pub cols: usize,
    pub tile_w: f32,
    pub tile_h: f32,
    pub gap: f32,
    pub row_h: f32,
    /// The folder's width (a list row spans it).
    pub width: f32,
}

/// The list's column header is 32 px, and rows start 2 px under it.
const LIST_TOP: f32 = 34.0;

impl Layout {
    /// Where item `i` is drawn.
    pub fn rect(&self, i: usize) -> Rect {
        if self.list {
            Rect {
                x: 0.0,
                y: LIST_TOP + i as f32 * self.row_h,
                w: self.width,
                h: self.row_h - 2.0,
            }
        } else {
            let cols = self.cols.max(1);
            Rect {
                x: (i % cols) as f32 * (self.tile_w + self.gap),
                y: (i / cols) as f32 * (self.tile_h + self.gap),
                w: self.tile_w,
                h: self.tile_h,
            }
        }
    }

    /// The items of `n` that the band touches.
    pub fn hits(&self, band: Rect, n: usize) -> Vec<usize> {
        (0..n).filter(|&i| self.rect(i).touches(&band)).collect()
    }

    /// The item at (x, y), if any (between tiles there's none).
    pub fn at(&self, x: f32, y: f32, n: usize) -> Option<usize> {
        if x < 0.0 || y < 0.0 || x >= self.width {
            return None;
        }
        let guess = if self.list {
            ((y - LIST_TOP) / self.row_h).floor()
        } else {
            let cols = self.cols.max(1);
            let c = (x / (self.tile_w + self.gap)).floor() as usize;
            let r = (y / (self.tile_h + self.gap)).floor() as usize;
            if c >= cols {
                return None;
            }
            (r * cols + c) as f32
        };
        if guess < 0.0 {
            return None;
        }
        let i = guess as usize;
        (i < n && self.rect(i).holds(x, y)).then_some(i)
    }
}

/// The sidebar's rows: the titlebar's height, then a section title, the
/// places, a gap, a title and the devices (files.slint's sidebar column).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sidebar {
    pub width: f32,
    pub top: f32,
    pub places: usize,
    pub devices: usize,
}

const TITLE_H: f32 = 28.0;
const ROW_H: f32 = 32.0;
const SPACING: f32 = 2.0;
const GAP_H: f32 = 14.0;

impl Sidebar {
    /// The row at (x, y) in the window: places from 0, then the devices.
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        if x < 0.0 || x >= self.width {
            return None;
        }
        let step = ROW_H + SPACING;
        let first = self.top + TITLE_H + SPACING;
        let row = |from: f32, count: usize| -> Option<usize> {
            if y < from {
                return None;
            }
            let k = ((y - from) / step).floor() as usize;
            (k < count && y - from - k as f32 * step < ROW_H).then_some(k)
        };
        if let Some(k) = row(first, self.places) {
            return Some(k);
        }
        let devices = first + self.places as f32 * step + GAP_H + SPACING + TITLE_H + SPACING;
        row(devices, self.devices).map(|k| self.places + k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(n: usize) -> Pick {
        Pick {
            flags: vec![false; n],
            ..Pick::default()
        }
    }

    #[test]
    fn a_click_selects_one_and_shift_a_range() {
        let mut p = pick(8);
        p.press(2, 8, false, false);
        p.click(2, false, false);
        assert_eq!(p.items(), vec![2]);
        p.press(5, 8, false, true);
        assert_eq!(p.items(), vec![2, 3, 4, 5]);
        assert_eq!(p.cursor, Some(5));
        // A range backwards from the same anchor replaces the first.
        p.press(0, 8, false, true);
        assert_eq!(p.items(), vec![0, 1, 2]);
    }

    #[test]
    fn ctrl_toggles_and_ctrl_shift_adds_a_range() {
        let mut p = pick(10);
        p.press(1, 10, false, false);
        p.press(4, 10, true, false);
        p.press(6, 10, true, false);
        assert_eq!(p.items(), vec![1, 4, 6]);
        p.press(4, 10, true, false);
        assert_eq!(p.items(), vec![1, 6]);
        assert_eq!(p.cursor, Some(6));
        // Ctrl Shift from the anchor (4) to 8, kept with the rest.
        p.press(8, 10, true, true);
        assert_eq!(p.items(), vec![1, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn pressing_a_selected_item_keeps_the_set_for_a_drag() {
        let mut p = pick(6);
        p.all(6);
        p.press(3, 6, false, false);
        assert_eq!(p.items().len(), 6);
        // Let go without dragging: that one alone.
        p.click(3, false, false);
        assert_eq!(p.items(), vec![3]);
    }

    #[test]
    fn a_menu_on_an_unselected_item_selects_it_alone() {
        let mut p = pick(5);
        p.press(0, 5, false, false);
        p.press(1, 5, true, false);
        p.menu(1);
        assert_eq!(p.items(), vec![0, 1]);
        p.menu(4);
        assert_eq!(p.items(), vec![4]);
    }

    #[test]
    fn out_of_range_presses_are_ignored() {
        let mut p = pick(2);
        p.press(9, 2, false, true);
        assert_eq!(p.items(), Vec::<usize>::new());
    }

    fn grid() -> Layout {
        Layout {
            list: false,
            cols: 4,
            tile_w: 150.0,
            tile_h: 140.0,
            gap: 10.0,
            row_h: 40.0,
            width: 630.0,
        }
    }

    #[test]
    fn the_band_picks_what_it_touches_in_the_grid() {
        let l = grid();
        // Over the right half of tile 1 and the left of tile 2, first row.
        let band = Rect {
            x: 200.0,
            y: 20.0,
            w: 150.0,
            h: 40.0,
        };
        assert_eq!(l.hits(band, 8), vec![1, 2]);
        // Down into the second row.
        let band = Rect {
            x: 200.0,
            y: 20.0,
            w: 150.0,
            h: 140.0,
        };
        assert_eq!(l.hits(band, 8), vec![1, 2, 5, 6]);
        // Only the gap between tiles: nothing.
        let band = Rect {
            x: 151.0,
            y: 0.0,
            w: 8.0,
            h: 300.0,
        };
        assert!(l.hits(band, 8).is_empty());
        // Items past the end aren't there.
        assert_eq!(l.hits(band_all(), 3), vec![0, 1, 2]);
    }

    fn band_all() -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            w: 1000.0,
            h: 1000.0,
        }
    }

    #[test]
    fn the_band_and_drops_in_the_list() {
        let l = Layout {
            list: true,
            ..grid()
        };
        let band = Rect {
            x: 300.0,
            y: 40.0,
            w: 10.0,
            h: 60.0,
        };
        // Rows at 34, 74, 114: the band from 40 to 100 touches 0 and 1.
        assert_eq!(l.hits(band, 5), vec![0, 1]);
        assert_eq!(l.at(5.0, 80.0, 5), Some(1));
        assert_eq!(l.at(5.0, 10.0, 5), None);
        assert_eq!(l.at(5.0, 34.0 + 5.0 * 40.0, 5), None);
    }

    #[test]
    fn a_drop_lands_on_a_tile_not_between() {
        let l = grid();
        assert_eq!(l.at(10.0, 10.0, 8), Some(0));
        assert_eq!(l.at(165.0, 155.0, 8), Some(5));
        assert_eq!(l.at(155.0, 10.0, 8), None);
        assert_eq!(l.at(10.0, 145.0, 8), None);
        assert_eq!(l.at(10.0, 310.0, 8), None);
        assert_eq!(l.at(700.0, 10.0, 8), None);
    }

    #[test]
    fn sidebar_rows_under_the_pointer() {
        let s = Sidebar {
            width: 156.0,
            top: 40.0,
            places: 6,
            devices: 2,
        };
        // The first place row starts at 40 + 28 + 2 = 70.
        assert_eq!(s.at(20.0, 69.0), None);
        assert_eq!(s.at(20.0, 70.0), Some(0));
        assert_eq!(s.at(20.0, 70.0 + 34.0 * 5.0 + 1.0), Some(5));
        // Between rows (the 2 px spacing).
        assert_eq!(s.at(20.0, 70.0 + 33.0), None);
        // Devices: after 6 rows (204), the gap and the title (14+2+28+2).
        let dev = 70.0 + 6.0 * 34.0 + 46.0;
        assert_eq!(s.at(20.0, dev + 1.0), Some(6));
        assert_eq!(s.at(20.0, dev + 35.0), Some(7));
        assert_eq!(s.at(20.0, dev + 70.0), None);
        assert_eq!(s.at(200.0, 70.0), None);
    }
}
