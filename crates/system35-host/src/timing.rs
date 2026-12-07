//! Clock-independent schedules used by the native drawing commands.

use crate::{Error, Frame, Palette, Rect, Surface};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirtyBlit {
    pub source: Rect,
    pub destination: Rect,
}

/// 0x418E87 projects origin and extent separately, without clipping the
/// source to the viewport. The destination DC supplies the client clip.
pub fn dirty_blit(
    viewport: Rect,
    dirty: Rect,
    client: (u32, u32),
) -> Result<Option<DirtyBlit>, Error> {
    if viewport.width == 0 || viewport.height == 0 {
        return Err(Error::Bounds("partial viewport"));
    }
    if i64::from(dirty.x) > i64::from(viewport.x) + i64::from(viewport.width)
        || i64::from(dirty.y) > i64::from(viewport.y) + i64::from(viewport.height)
        || i64::from(viewport.x) > i64::from(dirty.x) + i64::from(dirty.width)
        || i64::from(viewport.y) > i64::from(dirty.y) + i64::from(dirty.height)
    {
        return Ok(None);
    }
    let coordinate = |value: i64, client: u32, logical: u32| {
        i32::try_from(value * i64::from(client) / i64::from(logical))
            .map_err(|_| Error::Bounds("partial projection"))
    };
    let extent = |value: u32, client: u32, logical: u32| {
        u32::try_from(u64::from(value) * u64::from(client) / u64::from(logical))
            .map_err(|_| Error::Bounds("partial projection"))
    };
    Ok(Some(DirtyBlit {
        source: dirty,
        destination: Rect::new(
            coordinate(
                i64::from(dirty.x) - i64::from(viewport.x),
                client.0,
                viewport.width,
            )?,
            coordinate(
                i64::from(dirty.y) - i64::from(viewport.y),
                client.1,
                viewport.height,
            )?,
            extent(dirty.width, client.0, viewport.width)?,
            extent(dirty.height, client.1, viewport.height)?,
        ),
    }))
}

/// Cursor helper 0x422C41: one interpolation step per tick *change*.
/// Missed tick values do not cause catch-up steps; the final target is exact.
pub struct CursorMotion {
    start: (i32, i32),
    target: (i32, i32),
    steps: u16,
    index: u32,
    previous_tick: u32,
}
impl CursorMotion {
    /// `0x4383CC` starts at 8 steps; the application menu offers 16, 8 and 2.
    pub fn menu(start: (i32, i32), target: (i32, i32), now: u32) -> Self {
        Self::new(start, target, 8, now)
    }
    pub fn new(start: (i32, i32), target: (i32, i32), steps: u16, now: u32) -> Self {
        Self {
            start,
            target,
            steps,
            index: 0,
            previous_tick: now,
        }
    }
    pub fn finished(&self) -> bool {
        self.index > u32::from(self.steps)
    }
    pub fn poll(&mut self, now: u32) -> Option<(i32, i32)> {
        if self.finished() || self.index != 0 && now == self.previous_tick {
            return None;
        }
        self.previous_tick = now;
        let point = if self.index == u32::from(self.steps) {
            self.target
        } else {
            let coordinate = |start, target| {
                (i64::from(start)
                    + (i64::from(target) - i64::from(start)) * i64::from(self.index)
                        / i64::from(self.steps)) as i32
            };
            (
                coordinate(self.start.0, self.target.0),
                coordinate(self.start.1, self.target.1),
            )
        };
        self.index += 1;
        Some(point)
    }
}

/// Clock, input and presentation services for an animated drawing command.
pub trait AnimationHost {
    fn capture_source(&mut self, _: &Surface, _: &Palette, _: Rect) -> Result<(), Error> {
        Ok(())
    }
    fn ticks(&self) -> u32;
    fn present(&mut self, frame: &Frame) -> Result<(), Error>;
    /// Wait while `ticks() < deadline`, using the native unsigned comparison.
    fn wait_until(&mut self, deadline: u32) -> Result<(), Error>;
    fn input(&mut self) -> Result<u16, Error>;
    /// Poll once before testing the deadline, then pump until the deadline
    /// or a nonzero native input mask. An expired deadline still polls once.
    fn wait_until_or_input(&mut self, deadline: u32) -> Result<u16, Error>;

    /// Present only this DIB rectangle, leaving the rest of the window intact.
    fn present_region(&mut self, frame: &Frame, _: Rect) -> Result<(), Error> {
        self.present(frame)
    }

    fn present_regions(
        &mut self,
        surface: &Surface,
        palette: &Palette,
        viewport: Rect,
        regions: &[Rect],
    ) -> Result<(), Error> {
        let frame = Frame {
            width: viewport.width,
            height: viewport.height,
            indices: surface.region(viewport)?,
            palette: *palette,
        };
        for &rect in regions {
            self.present_region(&frame, rect)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FadeSchedule {
    interval_ms: u32,
}

impl FadeSchedule {
    pub const fn new(duration: u8) -> Self {
        Self {
            interval_ms: 100 * duration as u32 / 3,
        }
    }

    pub const fn interval_ms(self) -> u32 {
        self.interval_ms
    }

    /// The first palette step is immediate. Steps are numbered 1 through 8.
    pub fn step_at_ms(self, step: u8) -> Result<u32, Error> {
        if !(1..=8).contains(&step) {
            return Err(Error::Bounds("fade step"));
        }
        Ok(u32::from(step - 1) * self.interval_ms)
    }

    pub const fn end_ms(self) -> u32 {
        8 * self.interval_ms
    }

    /// The most recent due step; completion still waits after step eight.
    pub fn step_at(self, elapsed_ms: u32) -> u8 {
        match elapsed_ms.checked_div(self.interval_ms) {
            Some(intervals) => intervals.min(7) as u8 + 1,
            None => 8,
        }
    }

    pub const fn finished(self, elapsed_ms: u32) -> bool {
        elapsed_ms >= self.end_ms()
    }
}

/// A single same-DIB BitBlt. Read its source when this copy executes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevealCopy {
    pub source: Rect,
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevealStep {
    /// Both copies precede both partial presentations.
    pub copies: [Option<RevealCopy>; 2],
    pub at_ms: u32,
    pub wait_until_ms: u32,
    pub final_copy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevealSchedule {
    effect: u16,
    source: Rect,
    x: i32,
    y: i32,
    iterations: u32,
}

impl RevealSchedule {
    pub fn new(effect: u16, source: Rect, x: i32, y: i32) -> Result<Self, Error> {
        if !(1..=4).contains(&effect) {
            return Err(Error::Unsupported("animated copy effect"));
        }
        // Native command dimensions are words. An odd scanline reveal may
        // also address the row or column immediately before its rectangle.
        if source.width > u32::from(u16::MAX)
            || source.height > u32::from(u16::MAX)
            || [source.x, source.y, x, y].contains(&i32::MIN)
            || source.x.checked_add(source.width as i32).is_none()
            || source.y.checked_add(source.height as i32).is_none()
            || x.checked_add(source.width as i32).is_none()
            || y.checked_add(source.height as i32).is_none()
        {
            return Err(Error::Bounds("animated copy rectangle"));
        }
        let iterations = match effect {
            1 | 2 => source.height / 4 + 1,
            3 => source.height.div_ceil(2),
            _ => source.width.div_ceil(2),
        };
        Ok(Self {
            effect,
            source,
            x,
            y,
            iterations,
        })
    }

    /// Includes the final full copy, even when the preceding copy was full.
    pub const fn steps(self) -> u32 {
        self.iterations + 1
    }

    /// Number of events due by this elapsed time. Drain them in index order.
    pub fn steps_due(self, elapsed_ms: u32) -> u32 {
        if self.effect < 3 {
            self.steps()
        } else {
            (elapsed_ms / 10 + 1).min(self.steps())
        }
    }

    pub fn step(self, index: u32) -> Option<RevealStep> {
        if index > self.iterations {
            return None;
        }
        let timed = self.effect >= 3;
        let at_ms = if timed { index * 10 } else { 0 };
        if index == self.iterations {
            return Some(RevealStep {
                copies: [Some(self.copy(self.source, self.x, self.y)), None],
                at_ms,
                wait_until_ms: at_ms,
                final_copy: true,
            });
        }
        let mut source = self.source;
        let (first, second) = match self.effect {
            1 | 2 => {
                let remaining = source.height - index * 4;
                source.height = index * 4;
                let first = if self.effect == 1 {
                    source.y += remaining as i32;
                    self.copy(source, self.x, self.y)
                } else {
                    self.copy(source, self.x, self.y + remaining as i32)
                };
                (first, None)
            }
            3 => {
                let offset = (index * 2) as i32;
                let back = source.height as i32 - 1 - (source.height & 1) as i32 - offset;
                source.height = 1;
                source.y += offset;
                let first = self.copy(source, self.x, self.y + offset);
                source.y = self.source.y + back;
                (first, Some(self.copy(source, self.x, self.y + back)))
            }
            _ => {
                let offset = (index * 2) as i32;
                let back = source.width as i32 - 1 - (source.width & 1) as i32 - offset;
                source.width = 1;
                source.x += offset;
                let first = self.copy(source, self.x + offset, self.y);
                source.x = self.source.x + back;
                (first, Some(self.copy(source, self.x + back, self.y)))
            }
        };
        Some(RevealStep {
            copies: [Some(first), second],
            at_ms,
            wait_until_ms: if timed { at_ms + 10 } else { 0 },
            final_copy: false,
        })
    }

    fn copy(self, source: Rect, x: i32, y: i32) -> RevealCopy {
        RevealCopy { source, x, y }
    }
}

/// Y3 measures its argument in sixtieths of a second, rounding down.
pub const fn wait_ms(units: u16) -> u32 {
    1000 * units as u32 / 60
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_blits_subtract_the_viewport_origin_and_project_extent_separately() {
        let view = Rect::new(10, 20, 3, 3);
        let dirty = Rect::new(11, 21, 1, 1);
        let blit = dirty_blit(view, dirty, (5, 5)).unwrap().unwrap();
        assert_eq!(blit.source, dirty);
        assert_eq!(blit.destination, Rect::new(1, 1, 1, 1));
        let before = dirty_blit(view, Rect::new(9, 19, 2, 2), (5, 5))
            .unwrap()
            .unwrap();
        assert_eq!(before.destination, Rect::new(-1, -1, 3, 3));
        assert!(
            dirty_blit(view, Rect::new(0, 0, 1, 1), (5, 5))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn cursor_steps_follow_tick_changes_truncate_signed_deltas_and_finish_exactly() {
        let mut motion = CursorMotion::new((10, 20), (0, 30), 4, u32::MAX);
        assert_eq!(motion.poll(u32::MAX), Some((10, 20)));
        assert_eq!(motion.poll(u32::MAX), None);
        assert_eq!(motion.poll(0), Some((8, 22)));
        assert_eq!(motion.poll(50), Some((5, 25)));
        assert_eq!(motion.poll(50), None);
        assert_eq!(motion.poll(51), Some((3, 27)));
        assert_eq!(motion.poll(52), Some((0, 30)));
        assert!(motion.finished());
        assert_eq!(motion.poll(53), None);
        assert_eq!(
            CursorMotion::new((0, 0), (9, 8), 0, 0).poll(0),
            Some((9, 8))
        );
    }

    #[test]
    fn default_menu_cursor_uses_eight_tick_changes_and_nine_positions() {
        let mut motion = CursorMotion::menu((0, 0), (160, 80), 50);
        for index in 0..=8 {
            assert_eq!(
                motion.poll(50 + index),
                Some((index as i32 * 20, index as i32 * 10))
            );
        }
        assert!(motion.finished());
    }
    use crate::Scene;
    use system35_core::sco::{ExecutablePage, InstructionKind, Opcode};
    use system35_core::vm::GraphicResult;

    #[derive(Default)]
    struct Clock {
        now: u32,
        frames: Vec<(u32, u8, u8)>,
        regions: Vec<Rect>,
        polls: usize,
        break_poll: Option<usize>,
        break_during_wait: bool,
    }

    impl AnimationHost for Clock {
        fn ticks(&self) -> u32 {
            self.now
        }
        fn present(&mut self, frame: &Frame) -> Result<(), Error> {
            self.frames
                .push((self.now, frame.palette[10][0], frame.palette[255][0]));
            Ok(())
        }
        fn wait_until(&mut self, deadline: u32) -> Result<(), Error> {
            if self.now < deadline {
                self.now = deadline;
            }
            Ok(())
        }
        fn input(&mut self) -> Result<u16, Error> {
            self.polls += 1;
            Ok(if self.break_poll == Some(self.polls) {
                0x60
            } else {
                0
            })
        }
        fn wait_until_or_input(&mut self, deadline: u32) -> Result<u16, Error> {
            if self.break_during_wait {
                self.now = self.now.wrapping_add(5);
                Ok(0x10)
            } else {
                self.wait_until(deadline)?;
                Ok(0)
            }
        }
        fn present_region(&mut self, frame: &Frame, rect: Rect) -> Result<(), Error> {
            self.regions.push(rect);
            self.present(frame)
        }
    }

    fn opcode(bytes: &[u8]) -> Opcode {
        let mut body = bytes.to_vec();
        for _ in 0..16 {
            body.extend([0x40, 0x7f]);
        }
        let mut bytes = b"S350".to_vec();
        bytes.extend(32u32.to_le_bytes());
        bytes.extend((32 + body.len() as u32).to_le_bytes());
        bytes.resize(32, 0);
        bytes.extend(body);
        let page = ExecutablePage::decode(&bytes).unwrap();
        let instruction = page.instruction(32, false, |_| Some(0)).unwrap();
        let InstructionKind::Command { opcode, .. } = instruction.kind else {
            panic!("expected command");
        };
        opcode
    }

    fn scene() -> Scene {
        let palette = std::array::from_fn(|index| [index as u8; 3]);
        let mut scene = Scene::with_palette(palette).unwrap();
        command(&mut scene, b"WW", &[8, 8, 8]);
        command(&mut scene, b"WV", &[0, 0, 8, 8]);
        scene
    }

    fn command(scene: &mut Scene, bytes: &[u8], values: &[u16]) {
        scene
            .command(opcode(bytes), values, |_| panic!("unexpected image"))
            .unwrap();
    }

    #[test]
    fn fade_steps_and_completion_use_different_deadlines() {
        let schedule = FadeSchedule::new(1);
        assert_eq!(schedule.interval_ms(), 33);
        for step in 1..=8 {
            let deadline = u32::from(step - 1) * 33;
            assert_eq!(schedule.step_at_ms(step).unwrap(), deadline);
            assert_eq!(schedule.step_at(deadline), step);
            assert_eq!(schedule.step_at(deadline + 1), step);
            if step > 1 {
                assert_eq!(schedule.step_at(deadline - 1), step - 1);
            }
        }
        assert!(!schedule.finished(263));
        assert!(schedule.finished(264));
        assert!(schedule.finished(265));
        assert_eq!(FadeSchedule::new(2).end_ms(), 528);
        assert_eq!(FadeSchedule::new(255).end_ms(), 68_000);
        assert!(schedule.step_at_ms(0).is_err());
        assert!(schedule.step_at_ms(9).is_err());
    }

    #[test]
    fn immediate_fades_have_no_wait() {
        let schedule = FadeSchedule::new(0);
        assert_eq!(schedule.step_at(0), 8);
        assert!(schedule.finished(0));
    }

    #[test]
    fn vertical_reveals_poll_and_return_interrupts_before_the_final_copy() {
        for effect in [1, 2] {
            let mut scene = scene();
            command(&mut scene, b"CF", &[0, 0, 2, 4, 10]);
            let mut host = Clock {
                break_poll: Some(1),
                ..Clock::default()
            };
            assert_eq!(
                scene
                    .animate(opcode(b"CE"), &[0, 0, 2, 4, 4, 0, effect, 0, 1], &mut host)
                    .unwrap(),
                GraphicResult::Value(0x60)
            );
            assert_eq!(host.polls, 1);
            assert_eq!(host.frames.len(), 1);
            assert_eq!(scene.frame().unwrap().indices[4], 0);
        }
    }

    #[test]
    fn unknown_ce_effects_notice_and_return_zero_without_copying_or_waiting() {
        for effect in [0, 5, u16::MAX] {
            let mut scene = scene();
            command(&mut scene, b"CF", &[0, 0, 2, 4, 10]);
            let before = scene.frame().unwrap().indices;
            let mut host = Clock::default();
            let args = [0, 0, 2, 4, 4, 0, effect, 0, 1];
            assert_eq!(
                scene.animate(opcode(b"CE"), &args, &mut host).unwrap(),
                GraphicResult::Value(0)
            );
            assert_eq!(scene.take_unavailable_effect(), Some(effect));
            assert_eq!(scene.take_unavailable_effect(), None);
            assert_eq!(scene.frame().unwrap().indices, before);
            assert_eq!((host.frames.len(), host.polls), (0, 0));
            assert_eq!(
                scene
                    .command(opcode(b"CE"), &args, |_| panic!("no load"))
                    .unwrap(),
                GraphicResult::Value(0)
            );
            assert_eq!(scene.take_unavailable_effect(), Some(effect));
            assert_eq!(scene.frame().unwrap().indices, before);
        }
    }

    #[test]
    fn vertical_slides_grow_by_four_without_an_imposed_clock_delay() {
        let source = Rect::new(10, 20, 3, 5);
        let up = RevealSchedule::new(1, source, 30, 40).unwrap();
        let down = RevealSchedule::new(2, source, 30, 40).unwrap();
        assert_eq!(up.steps(), 3);
        assert_eq!(
            up.step(0).unwrap().copies[0].unwrap().source,
            Rect::new(10, 25, 3, 0)
        );
        let copy = up.step(1).unwrap();
        assert_eq!(
            copy.copies[0].unwrap(),
            RevealCopy {
                source: Rect::new(10, 21, 3, 4),
                x: 30,
                y: 40
            }
        );
        assert_eq!(
            down.step(1).unwrap().copies[0].unwrap(),
            RevealCopy {
                source: Rect::new(10, 20, 3, 4),
                x: 30,
                y: 41
            }
        );
        for index in 0..up.steps() {
            let step = up.step(index).unwrap();
            assert_eq!((step.at_ms, step.wait_until_ms), (0, 0));
        }
        assert!(up.step(2).unwrap().final_copy);
        assert_eq!(up.step(2).unwrap().copies[0].unwrap().source, source);
        assert!(up.step(3).is_none());
    }

    #[test]
    fn scanline_reveals_preserve_odd_dimension_overshoot_and_copy_order() {
        let source = Rect::new(10, 20, 5, 5);
        for (effect, horizontal) in [(3, false), (4, true)] {
            let schedule = RevealSchedule::new(effect, source, 30, 40).unwrap();
            assert_eq!(schedule.steps(), 4);
            assert_eq!(
                [0, 9, 10, 11, 19, 20, 29, 30, 31].map(|ms| schedule.steps_due(ms)),
                [1, 1, 2, 2, 2, 3, 3, 4, 4]
            );
            for (index, forward, backward) in [(0, 0, 3), (1, 2, 1), (2, 4, -1)] {
                let step = schedule.step(index).unwrap();
                assert_eq!(
                    (step.at_ms, step.wait_until_ms),
                    (index * 10, (index + 1) * 10)
                );
                let a = step.copies[0].unwrap();
                let b = step.copies[1].unwrap();
                if horizontal {
                    assert_eq!(
                        (a.source.x, b.source.x, a.x, b.x),
                        (10 + forward, 10 + backward, 30 + forward, 30 + backward)
                    );
                    assert_eq!((a.source.width, b.source.width), (1, 1));
                } else {
                    assert_eq!(
                        (a.source.y, b.source.y, a.y, b.y),
                        (20 + forward, 20 + backward, 40 + forward, 40 + backward)
                    );
                    assert_eq!((a.source.height, b.source.height), (1, 1));
                }
            }
            let final_copy = schedule.step(3).unwrap();
            assert_eq!(final_copy.at_ms, 30);
            assert!(final_copy.final_copy);
            assert_eq!(final_copy.copies[0].unwrap().source, source);
        }
    }

    #[test]
    fn reveals_accept_empty_rectangles_and_reject_invalid_geometry() {
        assert_eq!(
            RevealSchedule::new(1, Rect::new(0, 0, 0, 0), 0, 0)
                .unwrap()
                .steps(),
            2
        );
        assert_eq!(
            RevealSchedule::new(3, Rect::new(0, 0, 0, 0), 0, 0)
                .unwrap()
                .steps(),
            1
        );
        for effect in [0, 5, u16::MAX] {
            assert!(RevealSchedule::new(effect, Rect::default(), 0, 0).is_err());
        }
        assert!(RevealSchedule::new(3, Rect::new(0, i32::MIN, 1, 1), 0, 0).is_err());
        assert!(RevealSchedule::new(3, Rect::new(0, 0, 1, 1), 0, i32::MAX).is_err());
        assert!(RevealSchedule::new(3, Rect::new(0, 0, 1, 65_536), 0, 0).is_err());
    }

    #[test]
    fn waits_truncate_sixtieths_without_accumulating_rounding_error() {
        assert_eq!(
            [0, 1, 2, 3, 59, 60, u16::MAX].map(wait_ms),
            [0, 16, 33, 50, 983, 1000, 1_092_250]
        );
    }

    #[test]
    fn animated_fade_presents_eight_steps_then_repeats_the_final_frame() {
        let mut scene = scene();
        let start = 1000;
        let mut clock = Clock {
            now: start,
            ..Clock::default()
        };
        assert_eq!(
            scene.animate(opcode(b"PF\x01"), &[1], &mut clock).unwrap(),
            GraphicResult::Value(0)
        );
        assert_eq!(
            clock
                .frames
                .iter()
                .map(|frame| frame.0.wrapping_sub(start))
                .collect::<Vec<_>>(),
            [0, 33, 66, 99, 132, 165, 198, 231, 264]
        );
        assert_eq!(
            clock.frames.iter().map(|frame| frame.1).collect::<Vec<_>>(),
            [8, 7, 6, 5, 3, 2, 1, 0, 0]
        );
        assert_eq!(clock.now.wrapping_sub(start), 264);
        assert_eq!(clock.polls, 0);
        assert!(scene.frozen());
    }

    #[test]
    fn wrapped_absolute_deadlines_finish_early_like_the_native_waits() {
        let mut scene = scene();
        let start = u32::MAX - 10;
        let mut clock = Clock {
            now: start,
            ..Clock::default()
        };
        scene.animate(opcode(b"PF\x01"), &[1], &mut clock).unwrap();
        assert_eq!(clock.frames.len(), 9);
        assert!(clock.frames.iter().all(|frame| frame.0 == start));
        assert_eq!(clock.now, start);
    }

    #[test]
    fn fade_input_break_preserves_the_last_palette_and_sets_the_selector_state() {
        let mut scene = scene();
        let mut clock = Clock {
            break_poll: Some(3),
            ..Clock::default()
        };
        assert_eq!(
            scene
                .animate(opcode(b"PW\x03"), &[1, 1], &mut clock)
                .unwrap(),
            GraphicResult::Value(0x60)
        );
        assert_eq!(clock.frames.len(), 2);
        assert_eq!(clock.now, 66);
        assert_eq!(scene.palette()[10], [72; 3]);
        assert!(scene.frozen());
        let mut clock = Clock {
            break_poll: Some(1),
            ..Clock::default()
        };
        assert_eq!(
            scene
                .animate(opcode(b"PF\x02"), &[1, 1], &mut clock)
                .unwrap(),
            GraphicResult::Value(0x60)
        );
        assert!(clock.frames.is_empty());
        assert_eq!(scene.palette()[10], [72; 3]);
        assert!(!scene.frozen());
    }

    #[test]
    fn immediate_fade_keeps_colour_255_and_does_not_poll_for_input() {
        let mut scene = scene();
        let mut clock = Clock {
            break_poll: Some(1),
            ..Clock::default()
        };
        assert_eq!(
            scene
                .animate(opcode(b"PF\x03"), &[256, 1], &mut clock)
                .unwrap(),
            GraphicResult::Value(0)
        );
        assert_eq!(clock.frames, [(0, 0, 255)]);
        assert_eq!(clock.polls, 0);
        assert!(scene.frozen());
        let mut clock = Clock {
            break_poll: Some(1),
            ..Clock::default()
        };
        scene
            .animate(opcode(b"PW\x02"), &[1, 256], &mut clock)
            .unwrap();
        assert_eq!(clock.polls, 0);
        assert_eq!(clock.frames.len(), 9);
        assert!(!scene.frozen());
    }

    #[test]
    fn animated_copy_keeps_the_source_live_between_overlapping_batches() {
        let mut scene = scene();
        for y in 0..8 {
            command(&mut scene, b"CF", &[0, y, 8, 1, y + 1]);
        }
        let mut clock = Clock::default();
        assert_eq!(
            scene
                .animate(opcode(b"CE"), &[0, 0, 3, 5, 0, 1, 3, 0, 0], &mut clock)
                .unwrap(),
            GraphicResult::Value(0)
        );
        let frame = scene.frame().unwrap();
        assert_eq!(
            (0..6).map(|y| frame.indices[y * 8]).collect::<Vec<_>>(),
            [1, 1, 1, 1, 3, 4]
        );
        assert_eq!(clock.now, 30);
        assert_eq!(
            clock.regions,
            [
                Rect::new(0, 1, 3, 1),
                Rect::new(0, 4, 3, 1),
                Rect::new(0, 3, 3, 1),
                Rect::new(0, 2, 3, 1),
                Rect::new(0, 5, 3, 1),
                Rect::new(0, 0, 3, 1),
                Rect::new(0, 1, 3, 5)
            ]
        );
    }

    #[test]
    fn reveal_interrupts_during_the_wait_and_does_not_do_the_final_copy() {
        let mut scene = scene();
        command(&mut scene, b"CF", &[0, 0, 3, 5, 9]);
        let mut clock = Clock {
            break_during_wait: true,
            ..Clock::default()
        };
        assert_eq!(
            scene
                .animate(opcode(b"CE"), &[0, 0, 3, 5, 4, 0, 3, 0, 1], &mut clock)
                .unwrap(),
            GraphicResult::Value(0x10)
        );
        assert_eq!(clock.now, 5);
        assert_eq!(clock.regions.len(), 2);
        let frame = scene.frame().unwrap();
        assert_eq!(frame.indices[4], 9);
        assert_eq!(frame.indices[8 + 4], 0);
        assert_eq!(frame.indices[24 + 4], 9);
    }

    #[test]
    fn frozen_reveal_updates_the_dib_without_presenting_it() {
        let mut scene = scene();
        command(&mut scene, b"CF", &[0, 0, 3, 5, 9]);
        command(&mut scene, b"PF\x01", &[0]);
        let mut clock = Clock::default();
        scene
            .animate(opcode(b"CE"), &[0, 0, 3, 5, 4, 0, 1, 0, 0], &mut clock)
            .unwrap();
        assert!(clock.frames.is_empty());
        assert_eq!(clock.now, 0);
        assert_eq!(scene.frame().unwrap().indices[8 + 4], 9);
    }
}
