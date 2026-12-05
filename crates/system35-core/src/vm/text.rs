use super::{ErrorKind, Location};

#[derive(Clone, Copy, Default)]
struct Rect {
    left: u16,
    top: u16,
    right: u16,
    bottom: u16,
}

impl Rect {
    fn dimensions(left: u16, top: u16, width: u16, height: u16) -> Self {
        Self {
            left,
            top,
            right: left.wrapping_add(width).wrapping_sub(1),
            bottom: top.wrapping_add(height).wrapping_sub(1),
        }
    }
    fn contains(self, x: u16, y: u16) -> bool {
        self.left <= x && x <= self.right && self.top <= y && y <= self.bottom
    }
}

pub(super) struct Text {
    windows: [Rect; 100],
    region: Rect,
    viewport: Rect,
    pub window: u16,
    pub x: u16,
    pub y: u16,
    pub font: u16,
    pub line_spacing: u16,
    pub compact: bool,
    pub bytes: Vec<u8>,
    pub origin: Option<Location>,
}

impl Text {
    pub fn new() -> Self {
        // Initialized DATA: region 0x4382bc, cursor 0x437b90, font 0x4358ba.
        Self {
            windows: [Rect::default(); 100],
            region: Rect {
                left: 16,
                top: 300,
                right: 623,
                bottom: 392,
            },
            viewport: Rect::dimensions(0, 0, 640, 400),
            window: 0,
            x: 16,
            y: 300,
            font: 16,
            line_spacing: 2,
            compact: true,
            bytes: Vec::new(),
            origin: None,
        }
    }

    pub fn append(&mut self, location: Location, bytes: &[u8]) -> Result<(), ErrorKind> {
        if bytes.len() > 255 - self.bytes.len() {
            return Err(ErrorKind::Bounds("native message buffer"));
        }
        self.bytes
            .try_reserve_exact(bytes.len())
            .map_err(|_| ErrorKind::Allocation("message buffer"))?;
        self.bytes.extend_from_slice(bytes);
        self.origin.get_or_insert(location);
        Ok(())
    }

    pub fn define(
        &mut self,
        slot: u16,
        left: u16,
        top: u16,
        width: u16,
        height: u16,
    ) -> Result<(), ErrorKind> {
        let slot = slot
            .checked_sub(1)
            .ok_or(ErrorKind::Bounds("text window"))?;
        *self
            .windows
            .get_mut(usize::from(slot))
            .ok_or(ErrorKind::Bounds("text window"))? = Rect::dimensions(left, top, width, height);
        Ok(())
    }

    pub fn select(&mut self, slot: u16) -> Result<(), ErrorKind> {
        let index = slot
            .checked_sub(1)
            .ok_or(ErrorKind::Bounds("text window"))?;
        self.region = *self
            .windows
            .get(usize::from(index))
            .ok_or(ErrorKind::Bounds("text window"))?;
        self.window = slot;
        self.clear();
        Ok(())
    }

    pub fn viewport(&mut self, left: u16, top: u16, width: u16, height: u16) {
        self.viewport = Rect::dimensions(left, top, width, height);
    }

    pub fn clear(&mut self) {
        self.x = self.region.left;
        self.y = self.region.top.wrapping_add(self.line_spacing);
    }

    pub fn newline(&mut self) {
        self.x = self.region.left;
        self.y = self
            .y
            .wrapping_add(self.font)
            .wrapping_add(self.line_spacing);
        if u32::from(self.y) + u32::from(self.line_spacing) > u32::from(self.region.bottom) {
            self.clear();
        }
    }

    pub fn visible(&self) -> bool {
        self.region.contains(self.x, self.y) && self.viewport.contains(self.x, self.y)
    }

    pub fn advance(&mut self, bytes: &[u8]) {
        let mut index = 0;
        while index < bytes.len() {
            let lead = matches!(bytes[index], 0x80..=0x9f | 0xe0..=0xff);
            index += if lead && index + 1 < bytes.len() {
                2
            } else {
                1
            };
            self.x = self.x.wrapping_add(self.font);
        }
    }

    pub fn take(&mut self) -> Result<(Location, Vec<u8>), ErrorKind> {
        let location = self.origin.take().ok_or(ErrorKind::Operand)?;
        Ok((location, std::mem::take(&mut self.bytes)))
    }
}
