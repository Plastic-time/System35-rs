//! Real-time input loops, independent of a platform window.

use crate::{
    Error,
    input::{KeyRepeat, MenuInput, MenuUpdate},
    timing,
};

/// Retain logical indices actually submitted by CE, independently of other
/// changes already made to its source DIB before the partial submissions.
pub fn update_shown(
    shown: &mut Option<crate::Frame>,
    surface: &crate::Surface,
    palette: &crate::Palette,
    viewport: crate::Rect,
    regions: &[crate::Rect],
) -> Result<(), Error> {
    let size = (viewport.width, viewport.height);
    if shown.as_ref().is_none_or(|frame| {
        (frame.width, frame.height) != size
            || frame.indices.len() as u64 != u64::from(size.0) * u64::from(size.1)
    }) {
        *shown = Some(crate::Frame {
            width: size.0,
            height: size.1,
            indices: surface.region(viewport)?,
            palette: *palette,
        });
    }
    let frame = shown.as_mut().ok_or(Error::Bounds("shown frame"))?;
    for dirty in regions {
        let left =
            (i64::from(dirty.x) - i64::from(viewport.x)).clamp(0, i64::from(size.0)) as usize;
        let top = (i64::from(dirty.y) - i64::from(viewport.y)).clamp(0, i64::from(size.1)) as usize;
        let right = (i64::from(dirty.x) + i64::from(dirty.width) - i64::from(viewport.x))
            .clamp(0, i64::from(size.0)) as usize;
        let bottom = (i64::from(dirty.y) + i64::from(dirty.height) - i64::from(viewport.y))
            .clamp(0, i64::from(size.1)) as usize;
        if left >= right || top >= bottom {
            continue;
        }
        let source = surface.region(crate::Rect::new(
            viewport.x + left as i32,
            viewport.y + top as i32,
            (right - left) as u32,
            (bottom - top) as u32,
        ))?;
        for (row, y) in (top..bottom).enumerate() {
            let at = y * size.0 as usize + left;
            frame.indices[at..at + right - left]
                .copy_from_slice(&source[row * (right - left)..(row + 1) * (right - left)]);
        }
    }
    frame.palette = *palette;
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Pump {
    pub open: bool,
    /// At least one removed message had wParam 16 (0x424598).
    pub wait_exit: bool,
}

pub trait Window {
    fn skip(&self) -> bool {
        false
    }
    fn clear_skip(&mut self) {}
    fn ticks(&self) -> u32;
    fn pump(&mut self) -> Result<Pump, Error>;
    /// One native Peek/Dispatch boundary, separate from UI responsiveness.
    fn audio_pump(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn active(&self) -> bool;
    fn key(&self, mode: u16) -> u16;
    fn idle(&mut self);
}

fn pump(window: &mut impl Window) -> Result<Pump, Error> {
    let events = window.pump()?;
    if !events.open {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "window closed",
        )));
    }
    Ok(events)
}

pub fn poll_key(
    window: &mut impl Window,
    state: &mut KeyRepeat,
    repeat: bool,
) -> Result<u16, Error> {
    if let Some(deadline) = state.before_poll(repeat, window.ticks()) {
        while window.ticks() < deadline {
            pump(window)?;
            window.idle();
        }
    }
    window.clear_skip();
    pump(window)?;
    window.audio_pump()?;
    let mut mask = window.key(1);
    if mask == 16 {
        loop {
            pump(window)?;
            window.audio_pump()?;
            let pressed = window.key(6) & 48;
            if pressed == 48 {
                mask = 48;
                break;
            }
            if pressed != 16 {
                break;
            }
            window.idle();
        }
    }
    if !window.active() {
        mask = 0;
    }
    state.sampled(mask);
    Ok(mask)
}

pub fn wait_key(window: &mut impl Window, state: &mut KeyRepeat, mode: u16) -> Result<u16, Error> {
    if !window.active() {
        return Ok(0);
    }
    loop {
        if mode == 0 && window.skip() {
            return Ok(0);
        }
        let keys = poll_key(window, state, mode == 0)?;
        if keys != 0 {
            return Ok(keys);
        }
        window.idle();
    }
}

pub fn until(
    window: &mut impl Window,
    state: &mut KeyRepeat,
    deadline: u32,
    interrupt: bool,
) -> Result<u16, Error> {
    if interrupt {
        let input = poll_key(window, state, false)?;
        if input != 0 {
            return Ok(input);
        }
    }
    while window.ticks() < deadline {
        pump(window)?;
        if interrupt {
            let input = poll_key(window, state, false)?;
            if input != 0 {
                return Ok(input);
            }
        }
        window.idle();
    }
    Ok(0)
}

pub fn y3(window: &mut impl Window, frames: u16, interrupt: bool) -> Result<u16, Error> {
    let deadline = window.ticks().wrapping_add(timing::wait_ms(frames));
    let mut input = 0;
    while window.ticks() < deadline {
        if pump(window)?.wait_exit {
            window.audio_pump()?;
            break;
        }
        window.audio_pump()?;
        input |= (window.key(3) | window.key(2)) & 48;
        if interrupt && input != 0 {
            break;
        }
        window.idle();
    }
    Ok(input)
}

/// The system cursor and menu pointer of a window, in client coordinates.
pub trait MenuWindow: Window {
    fn cursor_steps(&self) -> Option<u16> {
        Some(8)
    }
    fn client_to_screen(&self, point: (i32, i32)) -> Result<(i32, i32), Error>;
    /// None when the desktop rejects GetCursorPos.
    fn cursor_position(&self) -> Option<(i32, i32)>;
    /// A rejected SetCursorPos is a native no-op, not an error.
    fn set_cursor_position(&mut self, point: (i32, i32)) -> Result<(), Error>;
    /// Client pointer and button mask, as `0x4223F6` samples them.
    fn menu_pointer(&self) -> [u16; 3];
}

/// `0x4224A6` calls `0x422C41` when a menu opens with the cursor outside it.
pub fn enter_menu(window: &mut impl MenuWindow, menu: &mut MenuInput) -> Result<(), Error> {
    let Some(steps) = window.cursor_steps() else {
        return Ok(());
    };
    let Some(target) = menu.cursor_target() else {
        return Ok(());
    };
    let screen = window.client_to_screen(target)?;
    // 0x422C51 ignores a failed GetCursorPos and interpolates from an
    // uninitialized point. Start at the target instead.
    let start = window.cursor_position().unwrap_or(target);
    let mut motion = timing::CursorMotion::new(start, target, steps, window.ticks());
    while !motion.finished() {
        if let Some(point) = motion.poll(window.ticks()) {
            window.set_cursor_position(point)?;
        } else {
            window.idle();
        }
    }
    menu.cursor_moved(screen.1);
    Ok(())
}

/// One pass of the `0x4223F6` loop after the caller pumped and refreshed
/// the geometry. `0x4221C5` sees an inactive window as no input.
pub fn poll_menu(window: &impl MenuWindow, menu: &mut MenuInput) -> MenuUpdate {
    menu.poll_active(
        window.ticks(),
        window.menu_pointer(),
        window.key(3),
        window.active(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn partial_shown_indices_use_the_viewport_origin_and_leave_other_pixels_unsubmitted() {
        let mut surface = crate::Surface::new(8, 4).unwrap();
        surface.fill(crate::Rect::new(2, 1, 3, 2), 5);
        let palette = [[0; 3]; 256];
        let mut shown = Some(crate::Frame {
            width: 3,
            height: 2,
            indices: vec![7; 6],
            palette,
        });
        update_shown(
            &mut shown,
            &surface,
            &palette,
            crate::Rect::new(2, 1, 3, 2),
            &[crate::Rect::new(3, 2, 1, 1)],
        )
        .unwrap();
        assert_eq!(shown.unwrap().indices, [7, 7, 7, 7, 5, 7]);
    }

    #[derive(Clone, Copy)]
    struct Sample {
        keys: u16,
        mouse: u16,
        active: bool,
        exit: bool,
    }
    impl Default for Sample {
        fn default() -> Self {
            Self {
                keys: 0,
                mouse: 0,
                active: true,
                exit: false,
            }
        }
    }
    struct Fake {
        now: u32,
        current: Sample,
        samples: VecDeque<Sample>,
        polls: u32,
        audio_polls: u32,
        cursor: Option<(i32, i32)>,
        moves: Vec<(i32, i32)>,
        pointer: [u16; 3],
    }
    impl Fake {
        fn new(samples: impl IntoIterator<Item = Sample>) -> Self {
            Self {
                now: 0,
                current: Sample::default(),
                samples: samples.into_iter().collect(),
                polls: 0,
                audio_polls: 0,
                cursor: None,
                moves: Vec::new(),
                pointer: [0; 3],
            }
        }
    }
    impl Window for Fake {
        fn audio_pump(&mut self) -> Result<(), Error> {
            self.audio_polls += 1;
            Ok(())
        }
        fn ticks(&self) -> u32 {
            self.now
        }
        fn pump(&mut self) -> Result<Pump, Error> {
            self.polls += 1;
            if let Some(sample) = self.samples.pop_front() {
                self.current = sample;
            }
            assert!(self.polls < 2000, "unexpected blocking input loop");
            Ok(Pump {
                open: true,
                wait_exit: self.current.exit,
            })
        }
        fn active(&self) -> bool {
            self.current.active
        }
        fn key(&self, mode: u16) -> u16 {
            if !self.active() {
                return 0;
            }
            match mode {
                2 => self.current.mouse,
                3 => self.current.keys,
                _ => self.current.keys | self.current.mouse,
            }
        }
        fn idle(&mut self) {
            self.now = self.now.wrapping_add(1);
        }
    }
    impl MenuWindow for Fake {
        fn client_to_screen(&self, point: (i32, i32)) -> Result<(i32, i32), Error> {
            Ok((point.0 + 1000, point.1 + 500))
        }
        fn cursor_position(&self) -> Option<(i32, i32)> {
            self.cursor
        }
        fn set_cursor_position(&mut self, point: (i32, i32)) -> Result<(), Error> {
            self.moves.push(point);
            Ok(())
        }
        fn menu_pointer(&self) -> [u16; 3] {
            self.pointer
        }
    }
    fn outside_menu() -> MenuInput {
        MenuInput::new(crate::Rect::new(10, 10, 100, 61), 20, 3, [0, 0, 0]).unwrap()
    }
    #[test]
    fn menu_entry_moves_in_client_space_and_keeps_the_screen_row() {
        let mut window = Fake::new([]);
        window.cursor = Some((-80, 20));
        let mut menu = outside_menu();
        enter_menu(&mut window, &mut menu).unwrap();
        assert_eq!(window.moves.len(), 9);
        assert_eq!(window.moves[0], (-80, 20));
        assert_eq!(window.moves[4], (-11, 20));
        assert_eq!(window.moves[8], (59, 20));
        // The pointer reaches the client target, whose y differs from the
        // retained screen y, so the first poll recomputes the row.
        window.pointer = [59, 20, 0];
        assert_eq!(poll_menu(&window, &mut menu).highlight, Some(0));
    }
    #[test]
    fn menu_entry_starts_at_the_target_when_the_cursor_is_unreadable() {
        let mut window = Fake::new([]);
        let mut menu = outside_menu();
        enter_menu(&mut window, &mut menu).unwrap();
        assert_eq!(window.moves, [(59, 20); 9]);
    }
    #[test]
    fn menu_polls_pass_focus_loss_to_the_native_helper() {
        let mut window = Fake::new([]);
        window.pointer = [20, 50, 0];
        let mut menu =
            MenuInput::new(crate::Rect::new(10, 10, 100, 61), 20, 3, window.pointer).unwrap();
        assert_eq!(poll_menu(&window, &mut menu).highlight, Some(2));
        window.current.active = false;
        assert_eq!(poll_menu(&window, &mut menu).highlight, Some(0));
    }
    #[test]
    fn waits_use_unsigned_absolute_deadlines_and_expired_ce_still_polls() {
        let mut window = Fake::new([]);
        window.now = u32::MAX - 2;
        assert_eq!(
            until(&mut window, &mut KeyRepeat::default(), 5, false).unwrap(),
            0
        );
        assert_eq!(y3(&mut window, 60, false).unwrap(), 0);
        assert_eq!(window.polls, 0);
        window.current.keys = 32;
        assert_eq!(
            until(&mut window, &mut KeyRepeat::default(), 5, true).unwrap(),
            32
        );
        assert_eq!(window.polls, 1);
    }
    #[test]
    fn confirm_release_retains_both_buttons_and_focus_loss_clears_the_result() {
        for (next, expected) in [
            (
                Sample {
                    mouse: 48,
                    ..Sample::default()
                },
                48,
            ),
            (
                Sample {
                    active: false,
                    ..Sample::default()
                },
                0,
            ),
        ] {
            let mut window = Fake::new([
                Sample {
                    keys: 16,
                    ..Sample::default()
                },
                next,
            ]);
            assert_eq!(
                poll_key(&mut window, &mut KeyRepeat::default(), false).unwrap(),
                expected
            );
            assert_eq!(window.polls, 2);
        }
    }
    #[test]
    fn y3_accumulates_both_inputs_even_when_break_is_disabled() {
        let mut window = Fake::new([
            Sample {
                mouse: 16,
                ..Sample::default()
            },
            Sample {
                keys: 32,
                ..Sample::default()
            },
            Sample::default(),
        ]);
        assert_eq!(y3(&mut window, 1, false).unwrap(), 48);
        assert_eq!(window.now, 16);
        let mut zero = Fake::new([Sample {
            mouse: 16,
            ..Sample::default()
        }]);
        assert_eq!(y3(&mut zero, 0, true).unwrap(), 0);
        assert_eq!(zero.polls, 0);
    }
    #[test]
    fn y3_message_exit_precedes_input_sampling_and_ignores_break_mode() {
        for interrupt in [false, true] {
            let mut window = Fake::new([Sample {
                exit: true,
                mouse: 32,
                ..Sample::default()
            }]);
            assert_eq!(y3(&mut window, 60, interrupt).unwrap(), 0);
            assert_eq!(window.polls, 1);
        }
        let mut window = Fake::new([
            Sample {
                mouse: 16,
                ..Sample::default()
            },
            Sample {
                exit: true,
                mouse: 32,
                ..Sample::default()
            },
        ]);
        assert_eq!(y3(&mut window, 60, false).unwrap(), 16);
        assert_eq!(window.polls, 2);
    }
    #[test]
    fn inactive_ik_waits_return_without_pumping_or_waiting_for_a_key() {
        for mode in [0, 1] {
            let mut window = Fake::new([]);
            window.current.active = false;
            assert_eq!(
                wait_key(&mut window, &mut KeyRepeat::default(), mode).unwrap(),
                0
            );
            assert_eq!(window.polls, 0);
        }
    }

    #[test]
    fn repeat_busy_wait_keeps_the_ui_responsive_without_dispatching_audio() {
        let mut window = Fake::new([]);
        window.current.keys = 1;
        let mut state = KeyRepeat::default();
        assert_eq!(state.before_poll(true, 0), None);
        state.sampled(1);
        assert_eq!(poll_key(&mut window, &mut state, true).unwrap(), 1);
        assert_eq!(window.now, 333);
        assert_eq!(window.polls, 334);
        assert_eq!(window.audio_polls, 1);
    }

    #[test]
    fn timed_busy_waits_and_cursor_motion_do_not_dispatch_audio() {
        let mut window = Fake::new([]);
        until(&mut window, &mut KeyRepeat::default(), 10, false).unwrap();
        assert_eq!(window.polls, 10);
        assert_eq!(window.audio_polls, 0);
        enter_menu(&mut window, &mut outside_menu()).unwrap();
        assert_eq!(window.audio_polls, 0);
    }

    #[test]
    fn y3_and_confirm_release_dispatch_once_per_native_poll() {
        let mut window = Fake::new([]);
        y3(&mut window, 1, false).unwrap();
        assert_eq!((window.polls, window.audio_polls), (16, 16));
        let mut window = Fake::new([
            Sample {
                keys: 16,
                ..Sample::default()
            },
            Sample {
                keys: 16,
                ..Sample::default()
            },
            Sample::default(),
        ]);
        assert_eq!(
            poll_key(&mut window, &mut KeyRepeat::default(), false).unwrap(),
            16
        );
        assert_eq!((window.polls, window.audio_polls), (3, 3));
        let mut window = Fake::new([Sample {
            exit: true,
            ..Sample::default()
        }]);
        y3(&mut window, 1, false).unwrap();
        assert_eq!((window.polls, window.audio_polls), (1, 1));
    }
}
