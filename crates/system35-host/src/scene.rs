use system35_core::image::IndexedImage;
use system35_core::sco::Opcode;
use system35_core::vm::{ChoiceOption, GraphicResult, TextDraw};

use crate::timing::{AnimationHost, FadeSchedule, RevealSchedule};
use crate::{Error, Frame, Rect, Surface, font};

pub type Palette = [[u8; 3]; 256];

/// One of the eight native palette steps. Division truncates toward zero.
pub fn fade_step(from: &Palette, to: &Palette, step: u8) -> Result<Palette, Error> {
    if !(1..=8).contains(&step) {
        return Err(Error::Bounds("fade step"));
    }
    let mut result = *to;
    for ((result, from), to) in result.iter_mut().zip(from).zip(to) {
        for ((result, from), to) in result.iter_mut().zip(from).zip(to) {
            let delta = i32::from(*to) - i32::from(*from);
            *result = (i32::from(*to) - i32::from(8 - step) * delta / 8) as u8;
        }
    }
    Ok(result)
}

#[derive(Clone, Copy, Default)]
struct Window {
    rect: Rect,
    save: bool,
    border: bool,
}

/// The DIB retains palette indices even while its displayed palette is black.
pub struct Scene {
    surface: Surface,
    saved: Surface,
    viewport: Rect,
    logical: Palette,
    displayed: Palette,
    dib_palette: Palette,
    frozen: bool,
    palette_control: u16,
    next_position: Option<(bool, i32, i32)>,
    position: Option<(bool, i32, i32)>,
    windows: [Window; 100],
    choice_windows: [Window; 100],
    message: Window,
    choice: Window,
    menu_region: Option<Rect>,
    text_color: u8,
    choice_color: u8,
    text_border: u8,
    text_background: u8,
    choice_border: u8,
    choice_background: u8,
    wait_color: u8,
    text_size: u16,
    choice_size: u16,
    erase_after_menu: bool,
    fixed_menu_height: bool,
    font_face: String,
    font: Option<font::Font>,
    missing_images: Vec<u16>,
    unavailable_effect: Option<u16>,
}

impl Scene {
    pub fn new() -> Result<Self, Error> {
        Self::with_palette(font::system_palette()?)
    }

    /// A caller-supplied initial palette also permits platform-independent drawing.
    pub fn with_palette(palette: Palette) -> Result<Self, Error> {
        let mut scene = Self {
            surface: Surface::new(640, 400)?,
            saved: Surface::new(640, 400)?,
            viewport: Rect::new(0, 0, 640, 400),
            logical: palette,
            displayed: palette,
            dib_palette: palette,
            frozen: false,
            palette_control: 7,
            next_position: None,
            position: None,
            windows: [Window::default(); 100],
            choice_windows: [Window::default(); 100],
            message: Window {
                rect: Rect::new(16, 300, 608, 93),
                border: true,
                save: false,
            },
            choice: Window::default(),
            menu_region: None,
            text_color: 255,
            choice_color: 255,
            text_border: 255,
            text_background: 0,
            choice_border: 255,
            choice_background: 0,
            wait_color: 255,
            text_size: 16,
            choice_size: 16,
            // dword_4383A4 starts at 1; ZE 0 turns the clear off.
            erase_after_menu: true,
            fixed_menu_height: false,
            font_face: font::DEFAULT_FACE.to_owned(),
            font: None,
            missing_images: Vec::new(),
            unavailable_effect: None,
        };
        scene.restore_save(&system35_core::asd::default_graphics())?;
        Ok(scene)
    }

    pub fn set_font(&mut self, face: &str) -> Result<(), Error> {
        let font = font::Font::with_face(face)?;
        self.font_face = font.face().to_owned();
        self.font = Some(font);
        Ok(())
    }

    /// Select a face from the settings or the font menu; empty means the
    /// default. Native CreateFontA silently substitutes a face that is no
    /// longer installed, so this falls back to the default face and returns
    /// the rejected face's error for a notice.
    pub fn select_saved_font(&mut self, face: &str) -> Result<Option<Error>, Error> {
        if face.is_empty() || face == font::DEFAULT_FACE {
            self.set_font(font::DEFAULT_FACE)?;
            return Ok(None);
        }
        match self.set_font(face) {
            Ok(()) => Ok(None),
            Err(error) => {
                self.set_font(font::DEFAULT_FACE)?;
                Ok(Some(error))
            }
        }
    }

    pub fn font_face(&self) -> &str {
        &self.font_face
    }

    /// LD restores only this serialized region, not the active windows,
    /// their B2/B4 border flags, pixels, palette or the wait-marker colour.
    /// Sizes that ZM and ZS would refuse are rejected before any change.
    pub fn restore_save(
        &mut self,
        bytes: &[u8; system35_core::asd::GRAPHICS_BYTES],
    ) -> Result<(), Error> {
        let get = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        for size in [get(0), get(2)] {
            if !font::SIZES.contains(&size) {
                return Err(Error::Font(font::Error::InvalidSize(size)));
            }
        }
        self.choice_size = get(0);
        self.text_size = get(2);
        self.text_color = get(6) as u8;
        self.choice_color = get(8) as u8;
        self.choice_border = get(10) as u8;
        self.choice_background = get(12) as u8;
        self.text_border = get(14) as u8;
        self.text_background = get(16) as u8;
        for (table, windows) in [&mut self.choice_windows, &mut self.windows]
            .into_iter()
            .enumerate()
        {
            for (i, window) in windows.iter_mut().enumerate() {
                let at = 20 + table * 101 * 16 + i * 16;
                let x = get(at);
                let y = get(at + 2);
                let right = get(at + 4);
                let bottom = get(at + 6);
                window.rect = Rect::new(
                    i32::from(x),
                    i32::from(y),
                    u32::from(right.wrapping_sub(x).wrapping_add(1)),
                    u32::from(bottom.wrapping_sub(y).wrapping_add(1)),
                );
                window.save = get(at + 8) != 0;
            }
        }
        Ok(())
    }
    pub fn surface(&self) -> &Surface {
        &self.surface
    }
    pub fn palette(&self) -> &Palette {
        &self.displayed
    }
    pub fn logical_palette(&self) -> &Palette {
        &self.logical
    }
    pub fn viewport(&self) -> Rect {
        self.viewport
    }
    pub fn frozen(&self) -> bool {
        self.frozen
    }
    pub fn missing_images(&self) -> &[u16] {
        &self.missing_images
    }

    /// A CE effect outside 1..4 from the last command. `0x418B34` shows a
    /// notice for it and the scenario continues; the caller reports it.
    pub fn take_unavailable_effect(&mut self) -> Option<u16> {
        self.unavailable_effect.take()
    }

    pub fn frame(&self) -> Result<Frame, Error> {
        Ok(Frame {
            width: self.viewport.width,
            height: self.viewport.height,
            indices: self.surface.region(self.viewport)?,
            palette: self.displayed,
        })
    }
    pub fn capture_frame(&self) -> Result<Frame, Error> {
        let mut frame = self.frame()?;
        frame.palette = self.dib_palette;
        Ok(frame)
    }

    /// Execute PF, PW or CE with the native intermediate drawing sequence.
    #[allow(clippy::match_ref_pats)]
    pub fn animate(
        &mut self,
        opcode: Opcode,
        values: &[u16],
        host: &mut impl AnimationHost,
    ) -> Result<GraphicResult, Error> {
        match (opcode.bytes(), values) {
            ([b'P', mode @ (b'F' | b'W'), variant @ 0..=3], values) => {
                let (duration, interrupt) = match values {
                    &[duration] if *variant < 2 => (duration as u8, false),
                    &[duration, interrupt] if *variant >= 2 => {
                        (duration as u8, interrupt as u8 != 0)
                    }
                    _ => return Err(Error::Bounds("fade arguments")),
                };
                let target = if *variant & 1 == 0 {
                    self.logical
                } else if *mode == b'F' {
                    [[0; 3]; 256]
                } else {
                    [[255; 3]; 256]
                };
                let from = self.displayed;
                let schedule = FadeSchedule::new(duration);
                let start = host.ticks();
                if duration == 0 {
                    self.displayed = target;
                    self.displayed[255] = from[255];
                    self.dib_palette = self.displayed;
                } else {
                    for step in 1..=8 {
                        if interrupt {
                            let input = host.input()?;
                            if input != 0 {
                                self.frozen = *variant & 1 != 0;
                                return Ok(GraphicResult::Value(input));
                            }
                        }
                        self.displayed = fade_step(&from, &target, step)?;
                        self.dib_palette = self.displayed;
                        host.present(&self.frame()?)?;
                        host.wait_until(
                            start.wrapping_add(u32::from(step) * schedule.interval_ms()),
                        )?;
                    }
                }
                // The native helper submits the completed palette once more.
                host.present(&self.frame()?)?;
                self.frozen = *variant & 1 != 0;
                Ok(GraphicResult::Value(0))
            }
            (b"CE", &[sx, sy, w, h, dx, dy, effect, _, interrupt]) => {
                if !(1..=4).contains(&effect) {
                    self.unavailable_effect = Some(effect);
                    return Ok(GraphicResult::Value(0));
                }
                let schedule =
                    RevealSchedule::new(effect, rect(sx, sy, w, h), i32::from(dx), i32::from(dy))?;
                let start = host.ticks();
                for index in 0..schedule.steps() {
                    let step = schedule.step(index).ok_or(Error::Bounds("reveal step"))?;
                    for copy in step.copies.into_iter().flatten() {
                        self.surface.copy(copy.source, copy.x, copy.y, None)?;
                    }
                    if !self.frozen {
                        let mut regions = [Rect::default(); 2];
                        let mut count = 0;
                        for copy in step.copies.into_iter().flatten() {
                            regions[count] =
                                Rect::new(copy.x, copy.y, copy.source.width, copy.source.height);
                            count += 1;
                        }
                        host.present_regions(
                            &self.surface,
                            &self.displayed,
                            self.viewport,
                            &regions[..count],
                        )?;
                    } else {
                        host.capture_source(&self.surface, &self.dib_palette, self.viewport)?;
                    }
                    if !step.final_copy {
                        let deadline = start.wrapping_add(step.wait_until_ms);
                        let input = if effect >= 3 && interrupt != 0 {
                            host.wait_until_or_input(deadline)?
                        } else {
                            let input = if interrupt != 0 { host.input()? } else { 0 };
                            if input == 0 && effect >= 3 {
                                host.wait_until(deadline)?;
                            }
                            input
                        };
                        if input != 0 {
                            return Ok(GraphicResult::Value(input));
                        }
                    }
                }
                Ok(GraphicResult::Value(0))
            }
            _ => Err(Error::Unsupported("animated command or argument shape")),
        }
    }

    #[allow(clippy::match_ref_pats)]
    pub fn command(
        &mut self,
        opcode: Opcode,
        values: &[u16],
        mut image: impl FnMut(u16) -> Result<Option<IndexedImage>, Error>,
    ) -> Result<GraphicResult, Error> {
        match (opcode.bytes(), values) {
            (b"WW", &[w, h, 8]) => {
                let surface = Surface::new(u32::from(w), u32::from(h))?;
                let saved = Surface::new(u32::from(w), u32::from(h))?;
                self.surface = surface;
                self.saved = saved;
            }
            (b"WV", &[x, y, w, h]) => {
                let rect = rect(x, y, w, h);
                if w == 0
                    || h == 0
                    || u32::from(x) + u32::from(w) > self.surface.width()
                    // 0x4194FF compares against the DIB height, scratch rows included.
                    || u32::from(y) + u32::from(h) > self.surface.allocated_height()
                {
                    return Err(Error::Bounds("viewport"));
                }
                self.viewport = rect;
            }
            ([b'J', mode @ 0..=3], &[x, y]) => {
                let value = (*mode & 1 != 0, i32::from(x), i32::from(y));
                if *mode < 2 {
                    self.next_position = Some(value);
                } else {
                    self.position = Some(value);
                }
            }
            (b"J\x04", &[]) => self.position = None,
            (b"G\0", &[id]) => {
                if self.load(id, None, &mut image)? {
                    return Ok(GraphicResult::ImageLoaded(id));
                }
            }
            (b"G\x01", &[id, key]) => {
                if self.load(id, Some(key as u8), &mut image)? {
                    return Ok(GraphicResult::ImageLoaded(id));
                }
            }
            (b"PC", &[mask]) => self.palette_control = mask & 7,
            ([b'P', mode @ (b'F' | b'W'), variant @ 0..=3], values) => {
                // 0x41D0CB/0x41D200 keep only the low byte of each argument.
                let (duration, _) = match values {
                    &[duration] if *variant < 2 => (duration as u8, 0),
                    &[duration, interrupt] if *variant >= 2 => (duration as u8, interrupt as u8),
                    _ => return Err(Error::Bounds("fade arguments")),
                };
                let target = if *variant & 1 == 0 {
                    self.logical
                } else if *mode == b'F' {
                    [[0; 3]; 256]
                } else {
                    [[255; 3]; 256]
                };
                self.displayed = if duration == 0 {
                    let mut palette = target;
                    palette[255] = self.displayed[255];
                    palette
                } else {
                    fade_step(&self.displayed, &target, 8)?
                };
                self.dib_palette = self.displayed;
                self.frozen = *variant & 1 != 0;
                return Ok(GraphicResult::Value(0));
            }
            (b"CF", &[x, y, w, h, c]) => self.surface.fill(rect(x, y, w, h), self.color(c)?),
            (b"CB", &[x, y, w, h, c]) => self.surface.border(rect(x, y, w, h), self.color(c)?),
            (b"CC", &[sx, sy, w, h, dx, dy]) => {
                self.surface
                    .copy(rect(sx, sy, w, h), i32::from(dx), i32::from(dy), None)?
            }
            (b"CS", &[sx, sy, w, h, dx, dy, key]) => self.surface.copy(
                rect(sx, sy, w, h),
                i32::from(dx),
                i32::from(dy),
                Some(key as u8),
            )?,
            (b"CE", &[sx, sy, w, h, dx, dy, effect @ 1..=4, _, _]) => {
                let source = rect(sx, sy, w, h);
                let destination = rect(dx, dy, w, h);
                if overlaps(source, destination) {
                    return Err(Error::Unsupported("overlapping animated copy"));
                }
                let _ = effect;
                self.surface
                    .copy(source, i32::from(dx), i32::from(dy), None)?;
                return Ok(GraphicResult::Value(0));
            }
            (b"CE", &[_, _, _, _, _, _, effect, _, _]) => {
                self.unavailable_effect = Some(effect);
                return Ok(GraphicResult::Value(0));
            }
            (b"EC", &[0]) => self.surface.fill(self.viewport, self.color(0)?),
            (b"B\x01", &[slot, x, y, w, h, save]) => {
                *window(&mut self.choice_windows, slot)? = Window {
                    rect: rect(x, y, w, h),
                    save: save != 0,
                    border: false,
                };
            }
            (b"B\x02", &[slot, border, _, _, _, _]) => {
                self.choice = *window(&mut self.choice_windows, slot)?;
                self.choice.border = border != 0;
            }
            (b"B\x03", &[slot, x, y, w, h, save]) => {
                *window(&mut self.windows, slot)? = Window {
                    rect: rect(x, y, w, h),
                    save: save != 0,
                    border: false,
                };
            }
            (b"B\x04", &[slot, border, _, _, clear, temporary]) => {
                let selected_window = window(&mut self.windows, slot)?;
                if temporary == 0 {
                    selected_window.border = border != 0;
                }
                let selected = *selected_window;
                if temporary != 0 {
                    self.restore(expand(selected.rect, selected.border)?)?;
                } else {
                    self.message = selected;
                    if selected.save {
                        self.save(expand(selected.rect, selected.border)?)?;
                    }
                    self.clear_message(clear == 0)?;
                }
            }
            (b"ZC", &[1, c]) => self.text_color = c as u8,
            (b"ZC", &[2, c]) => self.choice_color = c as u8,
            (b"ZC", &[3, c]) => self.choice_border = c as u8,
            (b"ZC", &[4, c]) => self.choice_background = c as u8,
            (b"ZC", &[5, c]) => self.text_border = c as u8,
            (b"ZC", &[6, c]) => self.text_background = c as u8,
            (b"ZC", &[7, c]) => self.wait_color = c as u8,
            (b"ZM", &[size]) if font::SIZES.contains(&size) => self.text_size = size,
            (b"ZS", &[size]) if font::SIZES.contains(&size) => self.choice_size = size,
            (b"ZE", &[erase]) => self.erase_after_menu = erase != 0,
            (b"ZF", &[fixed]) => self.fixed_menu_height = fixed != 0,
            (b"Y", &[1, keep]) => self.clear_message(keep == 0)?,
            (b"A", &[]) => {
                self.clear_message(true)?;
                return Ok(GraphicResult::Stub);
            }
            // These affect timing, diagnostics or input rather than settled pixels.
            (b"ZL" | b"ZH" | b"ZW" | b"ZD\0" | b"ZD\x01" | b"ZG" | b"MT", _) => {
                return Ok(GraphicResult::Stub);
            }
            _ => return Err(Error::Unsupported("command or argument shape")),
        }
        Ok(GraphicResult::Done)
    }

    fn load(
        &mut self,
        id: u16,
        key: Option<u8>,
        image: &mut impl FnMut(u16) -> Result<Option<IndexedImage>, Error>,
    ) -> Result<bool, Error> {
        let position = self.next_position.take().or(self.position);
        if id == 0 {
            return Ok(false);
        }
        let Some(image) = image(id)? else {
            if !self.missing_images.contains(&id) {
                self.missing_images
                    .try_reserve(1)
                    .map_err(|_| Error::Allocation)?;
                self.missing_images.push(id);
            }
            return Ok(false);
        };
        if self.palette_control & 2 != 0 {
            for index in 10..=245 {
                if image.header.palette_mask & (1 << (index / 16)) != 0 && key != Some(index as u8)
                {
                    let rgb = image.palette[index];
                    self.logical[index] = [rgb.red, rgb.green, rgb.blue];
                    self.dib_palette[index] = self.logical[index];
                }
            }
            if !self.frozen {
                self.displayed = self.logical;
            }
        }
        if self.palette_control & 1 != 0 {
            let (x, y) = match position {
                Some((false, x, y)) => (x, y),
                Some((true, x, y)) => (
                    image
                        .header
                        .x
                        .checked_add(x)
                        .ok_or(Error::Bounds("image x"))?,
                    image
                        .header
                        .y
                        .checked_add(y)
                        .ok_or(Error::Bounds("image y"))?,
                ),
                None => (image.header.x, image.header.y),
            };
            self.surface.image(&image, x, y, key)?;
        }
        Ok(true)
    }

    pub fn text(&mut self, draw: &TextDraw) -> Result<(), Error> {
        self.paint(
            i32::from(draw.x),
            i32::from(draw.y) + 2,
            self.text_size,
            self.text_color,
            &draw.bytes,
        )
    }

    fn paint(&mut self, x: i32, y: i32, size: u16, color: u8, bytes: &[u8]) -> Result<(), Error> {
        let color = self.color(u16::from(color))?;
        if self.font.is_none() {
            self.font = Some(font::Font::with_face(&self.font_face)?);
        }
        let width = self.surface.width;
        let height = self.surface.height;
        self.font.as_mut().ok_or(Error::Bounds("font"))?.paint(
            &mut self.surface.pixels[..width as usize * height as usize],
            width,
            height,
            &self.dib_palette,
            x,
            y,
            size,
            color,
            bytes,
        )?;
        Ok(())
    }

    pub fn clear_message(&mut self, fill: bool) -> Result<(), Error> {
        if fill {
            self.surface.fill(
                self.message.rect,
                self.color(u16::from(self.text_background))?,
            );
        }
        if self.message.border {
            self.window_border(self.message.rect, self.text_border, self.text_background)?;
        }
        Ok(())
    }

    /// EC9D's 16x16 MSB-first bitmap uses raw DIB indices, not GDI colours.
    pub fn wait_marker(&mut self, bitmap: &[u8; 32]) {
        let x = self.message.rect.x + self.message.rect.width as i32 - 17;
        let y = self.message.rect.y + self.message.rect.height as i32 - 17;
        for row in 0..16 {
            for column in 0..16 {
                if bitmap[row * 2 + column / 8] & (0x80 >> (column % 8)) != 0 {
                    self.surface.fill(
                        Rect::new(x + column as i32, y + row as i32, 1, 1),
                        self.wait_color,
                    );
                }
            }
        }
    }

    pub fn menu(&mut self, options: &[ChoiceOption]) -> Result<(), Error> {
        if options.is_empty() || options.len() > 15 {
            return Err(Error::Bounds("menu option count"));
        }
        let mut region = self.choice.rect;
        if !self.fixed_menu_height {
            region.height = (options.len() as u32)
                .checked_mul(u32::from(self.choice_size) + 4)
                .and_then(|height| height.checked_add(1))
                .ok_or(Error::Bounds("menu height"))?;
        }
        let saved = expand(region, self.choice.border)?;
        self.save(saved)?;
        self.menu_region = Some(saved);
        self.surface
            .fill(region, self.color(u16::from(self.choice_background))?);
        if self.choice.border {
            self.window_border(region, self.choice_border, self.choice_background)?;
        }
        for (index, option) in options.iter().enumerate() {
            let y = region.y + index as i32 * (i32::from(self.choice_size) + 4) + 2;
            self.paint(
                region.x,
                y,
                self.choice_size,
                self.choice_color,
                &option.bytes,
            )?;
        }
        Ok(())
    }

    /// Add the two native outlines around the option under the pointer.
    pub fn highlight(&mut self, option: usize) -> Result<(), Error> {
        self.option_outline(option, self.choice_border)
    }

    pub fn menu_geometry(&self) -> (Rect, u16) {
        (self.choice.rect, self.choice_size + 4)
    }
    pub fn fixed_menu_height(&self) -> bool {
        self.fixed_menu_height
    }

    /// Erase the old outlines with the menu background before drawing new ones.
    pub fn set_highlight(
        &mut self,
        previous: Option<usize>,
        next: Option<usize>,
    ) -> Result<(), Error> {
        if let Some(option) = previous {
            self.option_outline(option, self.choice_background)?;
        }
        if let Some(option) = next {
            self.highlight(option)?;
        }
        Ok(())
    }

    fn option_outline(&mut self, option: usize, color: u8) -> Result<(), Error> {
        if option >= 15 || self.menu_region.is_none() {
            return Err(Error::Bounds("highlight"));
        }
        let top = self.choice.rect.y + option as i32 * (i32::from(self.choice_size) + 4);
        self.surface.border(
            Rect::new(
                self.choice.rect.x - 1,
                top - 1,
                self.choice.rect.width + 2,
                u32::from(self.choice_size) + 5,
            ),
            self.color(u16::from(color))?,
        );
        self.surface.border(
            Rect::new(
                self.choice.rect.x,
                top,
                self.choice.rect.width,
                u32::from(self.choice_size) + 3,
            ),
            self.color(u16::from(color))?,
        );
        Ok(())
    }

    pub fn menu_closed(&mut self) -> Result<(), Error> {
        if let Some(region) = self.menu_region.take() {
            self.restore(region)?;
        }
        if self.erase_after_menu {
            self.clear_message(true)?;
        }
        Ok(())
    }

    fn window_border(&mut self, rect: Rect, foreground: u8, background: u8) -> Result<(), Error> {
        for (distance, index) in [
            (7, background),
            (6, foreground),
            (5, foreground),
            (4, background),
            (3, foreground),
            (2, background),
            (1, background),
        ] {
            let outside = Rect::new(
                rect.x
                    .checked_sub(distance)
                    .ok_or(Error::Bounds("window border"))?,
                rect.y
                    .checked_sub(distance)
                    .ok_or(Error::Bounds("window border"))?,
                rect.width + 2 * distance as u32,
                rect.height + 2 * distance as u32,
            );
            self.surface.border(outside, self.color(u16::from(index))?);
        }
        Ok(())
    }

    fn save(&mut self, rect: Rect) -> Result<(), Error> {
        transfer(&self.surface, &mut self.saved, rect)
    }
    fn restore(&mut self, rect: Rect) -> Result<(), Error> {
        transfer(&self.saved, &mut self.surface, rect)
    }

    fn color(&self, value: u16) -> Result<u8, Error> {
        let index = if value as u8 == 255 { 246 } else { value as u8 };
        let rgb = self.displayed[usize::from(index)];
        self.dib_palette
            .iter()
            .position(|color| *color == rgb)
            .map(|index| index as u8)
            .ok_or(Error::Unsupported(
                "palette translation without an exact colour",
            ))
    }
}

fn rect(x: u16, y: u16, width: u16, height: u16) -> Rect {
    Rect::new(
        i32::from(x),
        i32::from(y),
        u32::from(width),
        u32::from(height),
    )
}
fn window(windows: &mut [Window; 100], slot: u16) -> Result<&mut Window, Error> {
    windows
        .get_mut(usize::from(
            slot.checked_sub(1).ok_or(Error::Bounds("window slot"))?,
        ))
        .ok_or(Error::Bounds("window slot"))
}
fn expand(rect: Rect, border: bool) -> Result<Rect, Error> {
    if !border {
        return Ok(rect);
    }
    Ok(Rect::new(
        rect.x.checked_sub(7).ok_or(Error::Bounds("window x"))?,
        rect.y.checked_sub(7).ok_or(Error::Bounds("window y"))?,
        rect.width
            .checked_add(14)
            .ok_or(Error::Bounds("window width"))?,
        rect.height
            .checked_add(14)
            .ok_or(Error::Bounds("window height"))?,
    ))
}
fn overlaps(a: Rect, b: Rect) -> bool {
    i64::from(a.x) < i64::from(b.x) + i64::from(b.width)
        && i64::from(b.x) < i64::from(a.x) + i64::from(a.width)
        && i64::from(a.y) < i64::from(b.y) + i64::from(b.height)
        && i64::from(b.y) < i64::from(a.y) + i64::from(a.height)
}
fn transfer(source: &Surface, destination: &mut Surface, rect: Rect) -> Result<(), Error> {
    let x = i64::from(rect.x).max(0).min(i64::from(source.width));
    let y = i64::from(rect.y).max(0).min(i64::from(source.height));
    let right = (i64::from(rect.x) + i64::from(rect.width))
        .max(0)
        .min(i64::from(source.width));
    let bottom = (i64::from(rect.y) + i64::from(rect.height))
        .max(0)
        .min(i64::from(source.height));
    if right <= x || bottom <= y {
        return Ok(());
    }
    let region = Rect::new(x as i32, y as i32, (right - x) as u32, (bottom - y) as u32);
    let bytes = source.region(region)?;
    for (row, bytes) in bytes.chunks_exact(region.width as usize).enumerate() {
        let at = (region.y as usize + row) * destination.width as usize + region.x as usize;
        let end = at
            .checked_add(bytes.len())
            .ok_or(Error::Bounds("saved window"))?;
        destination
            .pixels
            .get_mut(at..end)
            .ok_or(Error::Bounds("saved window"))?
            .copy_from_slice(bytes);
    }
    Ok(())
}
