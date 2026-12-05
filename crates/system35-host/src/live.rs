//! Real-time input loops, independent of a platform window.

use crate::{Error, input::KeyRepeat, timing};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Pump {
    pub open: bool,
    /// At least one removed message had wParam 16 (0x424598).
    pub wait_exit: bool,
}

pub trait Window {
    fn ticks(&self) -> u32;
    fn pump(&mut self) -> Result<Pump, Error>;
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
    pump(window)?;
    let mut mask = window.key(1);
    if mask == 16 {
        loop {
            pump(window)?;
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
            break;
        }
        input |= (window.key(3) | window.key(2)) & 48;
        if interrupt && input != 0 {
            break;
        }
        window.idle();
    }
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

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
    }
    impl Fake {
        fn new(samples: impl IntoIterator<Item = Sample>) -> Self {
            Self {
                now: 0,
                current: Sample::default(),
                samples: samples.into_iter().collect(),
                polls: 0,
            }
        }
    }
    impl Window for Fake {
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
}
