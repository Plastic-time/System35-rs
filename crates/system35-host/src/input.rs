//! Menu input at the native polling boundary (0x4221C5, 0x4223F6).

use crate::{Error, Rect};

/// Repeat state retained by 0x422950 across both waiting and polling calls.
#[derive(Default)]
pub struct KeyRepeat {
    previous: u16,
    armed: bool,
}

impl KeyRepeat {
    pub fn before_poll(&mut self, repeat: bool, now: u32) -> Option<u32> {
        if repeat {
            if self.previous == 0 {
                self.armed = true;
            } else if self.armed {
                self.armed = false;
                return Some(now.wrapping_add(333));
            }
        }
        None
    }

    pub fn sampled(&mut self, mask: u16) {
        self.previous = mask;
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct MenuUpdate {
    pub highlight: Option<usize>,
    /// One-based option, or zero for cancellation.
    pub answer: Option<usize>,
}

/// 0x422155 projects inclusive bounds before computing a row number.
pub fn project_menu(
    rect: Rect,
    row: u16,
    count: usize,
    client: (u32, u32),
    viewport: (u32, u32),
) -> Result<(Rect, u32), Error> {
    project_menu_height(rect, row, count, client, viewport, false)
}

pub fn project_menu_height(
    rect: Rect,
    row: u16,
    count: usize,
    client: (u32, u32),
    viewport: (u32, u32),
    fixed: bool,
) -> Result<(Rect, u32), Error> {
    if viewport.0 == 0
        || viewport.1 == 0
        || viewport.0 > crate::MAX_SIDE
        || viewport.1 > crate::MAX_SIDE
        || client.0 > u32::from(u16::MAX)
        || client.1 > u32::from(u16::MAX)
        || !(1..=15).contains(&count)
    {
        return Err(Error::Bounds("menu projection"));
    }
    let x = |value: i64| value * i64::from(client.0) / i64::from(viewport.0);
    let y = |value: i64| value * i64::from(client.1) / i64::from(viewport.1);
    let left = x(i64::from(rect.x));
    let top = y(i64::from(rect.y));
    let right = x(i64::from(rect.x) + i64::from(rect.width) - 1);
    let bottom = y(i64::from(rect.y)
        + if fixed {
            i64::from(rect.height) - 1
        } else {
            i64::from(row) * count as i64
        });
    let rect = Rect::new(
        i32::try_from(left).map_err(|_| Error::Bounds("menu projection"))?,
        i32::try_from(top).map_err(|_| Error::Bounds("menu projection"))?,
        u32::try_from((right - left + 1).max(0)).map_err(|_| Error::Bounds("menu projection"))?,
        u32::try_from((bottom - top + 1).max(0)).map_err(|_| Error::Bounds("menu projection"))?,
    );
    let height = u32::try_from(y(i64::from(row))).map_err(|_| Error::Bounds("menu projection"))?;
    Ok((rect, height))
}

#[derive(Clone, Copy, Default)]
pub struct MenuState {
    remembered: i32,
    previous_keys: u16,
    repeat_at: u32,
}

pub struct MenuInput {
    rect: Rect,
    row: i32,
    count: i32,
    selected: i32,
    inside: bool,
    previous_y: i32,
    pressed: bool,
    state: MenuState,
    cursor_target: Option<(i32, i32)>,
    enter: Option<([u16; 3], u16)>,
}

impl MenuInput {
    pub fn new(rect: Rect, row: u32, count: usize, pointer: [u16; 3]) -> Result<Self, Error> {
        Self::with_state(rect, row, count, pointer, MenuState::default())
    }

    pub fn with_state(
        mut rect: Rect,
        row: u32,
        count: usize,
        pointer: [u16; 3],
        state: MenuState,
    ) -> Result<Self, Error> {
        if row > (i32::MAX as u32) / 15 || !(1..=15).contains(&count) {
            return Err(Error::Bounds("menu input geometry"));
        }
        if rect.height == 0 {
            rect.height = row * count as u32 + 1;
        }
        let mut menu = Self {
            rect,
            row: row as i32,
            count: count as i32,
            selected: -1,
            inside: false,
            previous_y: i32::from(pointer[1] as i16),
            pressed: false,
            state,
            cursor_target: None,
            enter: None,
        };
        menu.point(pointer);
        if !menu.inside && row != 0 {
            menu.selected = -1;
            let x = (2 * i64::from(rect.x) + i64::from(rect.width) - 1) / 2;
            let y = i64::from(rect.y)
                + i64::from(row / 2)
                + i64::from(state.remembered.min(count as i32 - 1)) * i64::from(row);
            menu.cursor_target = Some((
                i32::try_from(x).map_err(|_| Error::Bounds("menu cursor"))?,
                i32::try_from(y).map_err(|_| Error::Bounds("menu cursor"))?,
            ));
        }
        Ok(menu)
    }

    pub fn cursor_target(&self) -> Option<(i32, i32)> {
        self.cursor_target
    }
    /// The native entry path retains the converted target's screen y.
    pub fn cursor_moved(&mut self, screen_y: i32) {
        self.previous_y = screen_y;
    }
    pub fn state(&self) -> MenuState {
        self.state
    }

    fn point(&mut self, pointer: [u16; 3]) {
        if self.row == 0 {
            self.inside = false;
            self.selected = -1;
            return;
        }
        let x = i32::from(pointer[0] as i16);
        let y = i32::from(pointer[1] as i16);
        self.inside = x >= self.rect.x
            && i64::from(x) < i64::from(self.rect.x) + i64::from(self.rect.width)
            && y >= self.rect.y
            && i64::from(y) < i64::from(self.rect.y) + i64::from(self.rect.height);
        self.selected = (y - self.rect.y + 1) / self.row;
    }

    pub fn count(&self) -> usize {
        self.count as usize
    }

    /// Bounds are recalculated on every native menu poll after a resize.
    pub fn geometry(&mut self, rect: Rect, row: u32) -> Result<(), Error> {
        if row > (i32::MAX as u32) / 15 {
            return Err(Error::Bounds("menu input geometry"));
        }
        self.rect = rect;
        self.row = row as i32;
        Ok(())
    }

    /// `keys` uses IK3 bits; the mouse mask is supplied separately.
    pub fn poll(&mut self, now: u32, pointer: [u16; 3], keys: u16) -> MenuUpdate {
        self.poll_active(now, pointer, keys, true)
    }

    pub fn poll_active(
        &mut self,
        now: u32,
        pointer: [u16; 3],
        keys: u16,
        active: bool,
    ) -> MenuUpdate {
        if self.row == 0 {
            return MenuUpdate {
                highlight: None,
                answer: None,
            };
        }
        // 0x4221C5 snapshots every input bit before its Enter-release loop.
        // The helper cannot update the menu or repeat globals until it returns.
        let pending = self.enter.take();
        let helper_active = active || pending.is_some();
        let (pointer, keys, confirmed) = if let Some(sample) = pending {
            if keys & 16 != 0 && keys & 32 == 0 {
                self.enter = Some(sample);
                return MenuUpdate {
                    highlight: self.highlight(),
                    answer: None,
                };
            }
            (sample.0, sample.1, true)
        } else if active && keys & 16 != 0 {
            if keys & 32 == 0 {
                self.enter = Some((pointer, keys));
                return MenuUpdate {
                    highlight: self.highlight(),
                    answer: None,
                };
            }
            (pointer, keys, true)
        } else if active {
            (pointer, keys, false)
        } else {
            self.selected = 0;
            ([pointer[0], pointer[1], 0], 0, false)
        };
        let arrows = keys & 15;
        let left = pointer[2] & 16 != 0;
        let right = pointer[2] & 32 != 0 || keys & 32 != 0;
        let enter = keys & 16 != 0;
        if arrows != 0 {
            self.inside = true;
        }
        // 0x4221C5 stores only an arrow-present bit, not its direction.
        let signature = if arrows != 0 { 0x8000 } else { 0 }
            | (u16::from(enter))
            | (u16::from(right) << 1)
            | ((keys & 64) >> 4)
            | ((keys & 128) >> 4)
            | (pointer[2] & 16);
        if arrows != 0 && (signature != self.state.previous_keys || now >= self.state.repeat_at) {
            self.state.repeat_at = now.wrapping_add(1500);
            let mut next = self.selected;
            if arrows & 1 != 0 {
                next = self.selected - 1;
            }
            if arrows & 2 != 0 {
                next = self.selected + 1;
            }
            if arrows & 4 != 0 {
                next = 0;
            }
            if arrows & 8 != 0 {
                next = self.count - 1;
            }
            self.selected = next.clamp(0, self.count - 1);
            self.inside = true;
        }
        if helper_active {
            self.state.previous_keys = signature;
        }
        // The helper's word result is zero-extended before the parent's
        // mouse-y branch can overwrite it with a raw signed quotient.
        self.selected = i32::from(self.selected as u16);
        // The native loop recomputes mouse selection only when y changes.
        let y = i32::from(pointer[1] as i16);
        if active && self.previous_y != y {
            self.previous_y = y;
            self.point(pointer);
        }
        let highlight = self.highlight();
        let mut answer = if right && !left { Some(0) } else { None };
        if self.inside {
            if left {
                if right {
                    answer = highlight.map(|n| n + 1);
                } else {
                    self.pressed = true;
                }
            } else if self.pressed {
                answer = highlight.map(|n| n + 1);
                self.pressed = false;
            }
            // 0x4221C5 waits for Enter release (Space also ends that wait).
            if confirmed {
                answer = highlight.map(|n| n + 1);
            }
        } else {
            self.pressed = false;
        }
        if answer.is_some() {
            self.state.remembered = self.selected;
        }
        MenuUpdate { highlight, answer }
    }

    fn highlight(&self) -> Option<usize> {
        (self.inside && (0..self.count).contains(&self.selected)).then_some(self.selected as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_motion_on_the_same_row_recomputes_inside_after_screen_conversion() {
        let mut menu = MenuInput::new(Rect::new(10, 10, 100, 61), 20, 3, [0, 20, 0]).unwrap();
        assert_eq!(menu.cursor_target(), Some((59, 20)));
        menu.cursor_moved(250);
        assert_eq!(menu.poll(0, [59, 20, 0], 0).highlight, Some(0));
        assert_eq!(menu.poll(1, [59, 20, 16], 0).answer, None);
        assert_eq!(menu.poll(2, [59, 20, 0], 0).answer, Some(1));
    }

    #[test]
    fn cancellation_remembers_the_raw_signed_mouse_row_before_reopening() {
        let rect = Rect::new(10, 10, 100, 61);
        let mut menu = MenuInput::new(rect, 20, 3, [20, 50, 0]).unwrap();
        assert_eq!(menu.poll(0, [0, (-20i16) as u16, 32], 0).answer, Some(0));
        let next = MenuInput::with_state(rect, 20, 3, [0, 0, 0], menu.state()).unwrap();
        assert_eq!(next.cursor_target(), Some((59, 0)));
    }

    #[test]
    fn enter_retains_its_initial_arrow_signature_across_the_release_and_next_menu() {
        let rect = Rect::new(10, 10, 100, 61);
        let mut menu = MenuInput::new(rect, 20, 3, [20, 10, 0]).unwrap();
        assert_eq!(menu.poll(0, [20, 10, 0], 8 | 16).answer, None);
        assert_eq!(menu.poll(1, [20, 10, 0], 8).answer, Some(3));
        let mut next =
            MenuInput::with_state(Rect::new(10, 10, 100, 41), 20, 2, [20, 10, 0], menu.state())
                .unwrap();
        assert_eq!(next.poll(2, [20, 10, 0], 8).highlight, Some(1));
    }

    #[test]
    fn menu_focus_loss_resets_the_selected_row_without_mouse_movement() {
        let mut menu = MenuInput::new(Rect::new(10, 10, 100, 61), 20, 3, [20, 50, 0]).unwrap();
        assert_eq!(menu.poll(0, [20, 50, 0], 0).highlight, Some(2));
        assert_eq!(
            menu.poll_active(1, [20, 50, 0], 0, false).highlight,
            Some(0)
        );
        assert_eq!(menu.poll(2, [20, 50, 16], 0).answer, None);
        assert_eq!(menu.poll(3, [20, 50, 0], 0).answer, Some(1));
    }
    #[test]
    fn held_arrows_mark_the_menu_inside_even_before_the_repeat_deadline() {
        let mut menu = MenuInput::new(Rect::new(10, 10, 100, 61), 20, 3, [0, 0, 0]).unwrap();
        menu.poll(0, [0, 0, 0], 2);
        menu.poll(1, [0, 1, 0], 2);
        assert!(!menu.inside);
        menu.poll(2, [0, 1, 0], 2);
        assert!(menu.inside);
    }
    #[test]
    fn menu_repeat_deadlines_use_unsigned_comparisons_after_wrap() {
        let mut menu = MenuInput::new(Rect::new(10, 10, 100, 61), 20, 3, [20, 10, 0]).unwrap();
        assert_eq!(menu.poll(u32::MAX - 10, [20, 10, 0], 2).highlight, Some(1));
        assert_eq!(menu.poll(u32::MAX - 9, [20, 10, 0], 2).highlight, Some(2));
    }
    #[test]
    fn menus_retain_repeat_globals_and_clamp_the_remembered_cursor_target() {
        let mut menu = MenuInput::new(Rect::new(10, 10, 100, 61), 20, 3, [20, 10, 0]).unwrap();
        menu.poll(10, [20, 10, 0], 8);
        menu.poll(11, [20, 10, 16], 8);
        assert_eq!(menu.poll(12, [20, 10, 0], 8).answer, Some(3));
        let state = menu.state();
        let mut next =
            MenuInput::with_state(Rect::new(10, 10, 100, 41), 20, 2, [0, 0, 0], state).unwrap();
        assert_eq!(next.cursor_target(), Some((59, 40)));
        assert_eq!(next.state.previous_keys, state.previous_keys);
        assert_eq!(next.state.repeat_at, state.repeat_at);
        next.poll(13, [0, 0, 0], 8);
        assert_eq!(next.state.repeat_at, state.repeat_at);
    }
    #[test]
    fn an_outside_row_becomes_unsigned_before_the_first_arrow() {
        let mut menu = MenuInput::new(Rect::new(10, 10, 100, 61), 20, 3, [0, 0, 0]).unwrap();
        assert_eq!(menu.poll(0, [0, 0, 0], 0).highlight, None);
        assert_eq!(menu.poll(1, [0, 0, 0], 1).highlight, Some(2));
    }
    #[test]
    fn focus_loss_keeps_the_held_arrow_signature_until_the_repeat_deadline() {
        let mut menu = menu();
        assert_eq!(menu.poll(0, [30, 25, 0], 2).highlight, Some(1));
        assert_eq!(
            menu.poll_active(1, [30, 25, 0], 2, false).highlight,
            Some(0)
        );
        assert_eq!(menu.poll(2, [30, 25, 0], 2).highlight, Some(0));
        assert_eq!(menu.poll(1499, [30, 25, 0], 2).highlight, Some(0));
        assert_eq!(menu.poll(1500, [30, 25, 0], 2).highlight, Some(1));
    }
    #[test]
    fn both_mouse_buttons_outside_the_menu_do_not_cancel() {
        let mut menu = MenuInput::new(Rect::new(10, 10, 100, 61), 20, 3, [0, 0, 0]).unwrap();
        assert_eq!(menu.poll(0, [0, 0, 48], 0).answer, None);
        assert_eq!(menu.poll(1, [0, 0, 32], 0).answer, Some(0));
    }
    #[test]
    fn confirm_repeat_arms_on_zero_and_delays_only_once_after_input() {
        let mut repeat = KeyRepeat::default();
        assert_eq!(repeat.before_poll(true, 0), None);
        repeat.sampled(16);
        assert_eq!(repeat.before_poll(false, 1), None);
        assert_eq!(repeat.before_poll(true, 2), Some(335));
        assert_eq!(repeat.before_poll(true, 3), None);
        repeat.sampled(0);
        assert_eq!(repeat.before_poll(true, 4), None);
        repeat.sampled(32);
        assert_eq!(repeat.before_poll(true, u32::MAX - 10), Some(322));
    }
    fn menu() -> MenuInput {
        MenuInput::new(Rect::new(10, 20, 100, 0), 20, 5, [30, 25, 0]).unwrap()
    }
    #[test]
    fn menu_tracks_rows_and_confirms_on_release() {
        let mut menu = menu();
        assert_eq!(menu.poll(0, [30, 105, 0], 0).highlight, Some(4));
        assert_eq!(menu.poll(1, [30, 105, 16], 0).answer, None);
        assert_eq!(menu.poll(2, [30, 105, 0], 0).answer, Some(5));
    }
    #[test]
    fn x_only_motion_keeps_the_native_selection_until_y_changes() {
        let mut menu = menu();
        assert_eq!(menu.poll(0, [120, 25, 0], 0).highlight, Some(0));
        assert_eq!(menu.poll(1, [120, 26, 16], 0).highlight, None);
        assert_eq!(menu.poll(2, [120, 26, 0], 0).answer, None);
    }
    #[test]
    fn right_or_space_cancels_but_escape_and_tab_do_not() {
        for (buttons, keys, answer) in [
            (32, 0, Some(0)),
            (0, 32, Some(0)),
            (0, 64, None),
            (0, 128, None),
            (48, 0, Some(1)),
        ] {
            assert_eq!(menu().poll(0, [30, 25, buttons], keys).answer, answer);
        }
    }
    #[test]
    fn row_boundary_uses_the_native_plus_one_and_bounds() {
        let mut menu = menu();
        assert_eq!(menu.poll(0, [109, 39, 0], 0).highlight, Some(1));
        assert_eq!(menu.poll(0, [109, 120, 0], 0).highlight, None);
        assert_eq!(menu.poll(0, [110, 121, 16], 0).answer, None);
        assert_eq!(
            MenuInput::new(Rect::new(0, 0, 1, 1), 0, 1, [0; 3])
                .unwrap()
                .poll(0, [0, 0, 48], 32)
                .answer,
            None
        );
        assert!(MenuInput::new(Rect::new(0, 0, 1, 1), 1, 16, [0; 3]).is_err());
    }
    #[test]
    fn arrows_clamp_repeat_after_1500_ms_and_enter_waits_for_release() {
        let mut menu = menu();
        assert_eq!(menu.poll(0, [30, 25, 0], 2).highlight, Some(1));
        assert_eq!(menu.poll(1499, [30, 25, 0], 2).highlight, Some(1));
        assert_eq!(menu.poll(1500, [30, 25, 0], 2).highlight, Some(2));
        assert_eq!(menu.poll(1501, [30, 25, 0], 8).highlight, Some(2));
        menu.poll(1502, [30, 25, 0], 0);
        assert_eq!(menu.poll(1503, [30, 25, 0], 8).highlight, Some(4));
        assert_eq!(menu.poll(1504, [30, 25, 0], 16).answer, None);
        assert_eq!(menu.poll(1505, [30, 25, 0], 0).answer, Some(5));
    }

    #[test]
    fn menu_projection_preserves_client_pixel_boundaries_before_the_plus_one() {
        let (rect, row) =
            project_menu(Rect::new(10, 20, 100, 0), 20, 5, (1280, 800), (640, 400)).unwrap();
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height, row),
            (20, 40, 199, 201, 40)
        );
        let mut menu = MenuInput::new(rect, row, 5, [30, 78, 0]).unwrap();
        assert_eq!(menu.poll(0, [30, 78, 0], 0).highlight, Some(0));
        assert_eq!(menu.poll(0, [30, 79, 0], 0).highlight, Some(1));
        let (rect, row) =
            project_menu(Rect::new(10, 20, 100, 0), 20, 5, (853, 533), (640, 400)).unwrap();
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height, row),
            (13, 26, 133, 134, 26)
        );
        menu.geometry(rect, row).unwrap();
        assert_eq!(menu.poll(0, [30, 51, 0], 0).highlight, Some(1));
        assert!(project_menu(rect, 20, 5, (0, 0), (0, 400)).is_err());
        assert!(project_menu(Rect::new(0, 0, 1, 1), 1, 1, (65535, 65535), (1, 1)).is_ok());
        assert!(project_menu(rect, 20, 5, (65536, 400), (640, 400)).is_err());
        assert!(project_menu(rect, 20, 5, (640, 400), (8193, 400)).is_err());
    }
}
