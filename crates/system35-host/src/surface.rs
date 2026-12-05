use crate::Error;
use system35_core::image::IndexedImage;

/// Host allocation limits, independent of a particular image header.
pub const MAX_SIDE: u32 = 8192;
pub const MAX_PIXELS: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

pub struct Surface {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<u8>,
}

impl Surface {
    pub fn new(width: u32, height: u32) -> Result<Self, Error> {
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(Error::Bounds("surface dimensions"));
        }
        let width = (width + 7) & !7;
        let count = u64::from(width) * u64::from(height + 16);
        if count > MAX_PIXELS as u64 {
            return Err(Error::Bounds("surface allocation limit"));
        }
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(count as usize)
            .map_err(|_| Error::Allocation)?;
        pixels.resize(count as usize, 0);
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn pixels(&self) -> &[u8] {
        &self.pixels[..self.width as usize * self.height as usize]
    }

    fn at(&self, x: i64, y: i64) -> Option<usize> {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            None
        } else {
            Some(y as usize * self.width as usize + x as usize)
        }
    }

    pub fn fill(&mut self, rect: Rect, color: u8) {
        let left = i64::from(rect.x).max(0).min(i64::from(self.width));
        let top = i64::from(rect.y).max(0).min(i64::from(self.height));
        let right = (i64::from(rect.x) + i64::from(rect.width))
            .max(0)
            .min(i64::from(self.width));
        let bottom = (i64::from(rect.y) + i64::from(rect.height))
            .max(0)
            .min(i64::from(self.height));
        for y in top..bottom {
            let start = y as usize * self.width as usize;
            if right > left {
                self.pixels[start + left as usize..start + right as usize].fill(color);
            }
        }
    }

    pub fn border(&mut self, rect: Rect, color: u8) {
        if rect.width == 0 || rect.height == 0 {
            return;
        }
        self.fill(Rect::new(rect.x, rect.y, rect.width, 1), color);
        self.fill(Rect::new(rect.x, rect.y, 1, rect.height), color);
        let right = i64::from(rect.x) + i64::from(rect.width) - 1;
        let bottom = i64::from(rect.y) + i64::from(rect.height) - 1;
        if let Ok(x) = i32::try_from(right) {
            self.fill(Rect::new(x, rect.y, 1, rect.height), color);
        }
        if let Ok(y) = i32::try_from(bottom) {
            self.fill(Rect::new(rect.x, y, rect.width, 1), color);
        }
    }

    pub fn image(
        &mut self,
        image: &IndexedImage,
        x: i32,
        y: i32,
        key: Option<u8>,
    ) -> Result<(), Error> {
        let w = image.header.width as usize;
        let h = image.header.height as usize;
        if w.checked_mul(h) != Some(image.pixels.len()) {
            return Err(Error::Bounds("image storage"));
        }
        for row in 0..h {
            for col in 0..w {
                if let Some(at) = self.at(i64::from(x) + col as i64, i64::from(y) + row as i64) {
                    let color = image.pixels[row * w + col];
                    if key != Some(color) {
                        self.pixels[at] = color;
                    }
                }
            }
        }
        Ok(())
    }

    /// GDI BitBlt overlap is a copy; CS instead visits pixels in forward order.
    pub fn copy(&mut self, source: Rect, x: i32, y: i32, key: Option<u8>) -> Result<(), Error> {
        if source.width == 0 || source.height == 0 {
            return Ok(());
        }
        let first_x = 0i64.max(-i64::from(source.x)).max(-i64::from(x));
        let first_y = 0i64.max(-i64::from(source.y)).max(-i64::from(y));
        let last_x = i64::from(source.width)
            .min(i64::from(self.width) - i64::from(source.x))
            .min(i64::from(self.width) - i64::from(x));
        let last_y = i64::from(source.height)
            .min(i64::from(self.height) - i64::from(source.y))
            .min(i64::from(self.height) - i64::from(y));
        if first_x >= last_x || first_y >= last_y {
            return Ok(());
        }
        if let Some(key) = key {
            for row in first_y..last_y {
                for col in first_x..last_x {
                    let src = (i64::from(source.y) + row) as usize * self.width as usize
                        + (i64::from(source.x) + col) as usize;
                    let dst = (i64::from(y) + row) as usize * self.width as usize
                        + (i64::from(x) + col) as usize;
                    if self.pixels[src] != key {
                        self.pixels[dst] = self.pixels[src];
                    }
                }
            }
        } else {
            let count = ((last_x - first_x) * (last_y - first_y)) as usize;
            let mut saved = Vec::new();
            saved
                .try_reserve_exact(count)
                .map_err(|_| Error::Allocation)?;
            for row in first_y..last_y {
                let start = (i64::from(source.y) + row) as usize * self.width as usize
                    + (i64::from(source.x) + first_x) as usize;
                saved.extend_from_slice(&self.pixels[start..start + (last_x - first_x) as usize]);
            }
            for (row, bytes) in saved.chunks_exact((last_x - first_x) as usize).enumerate() {
                let start = (i64::from(y) + first_y + row as i64) as usize * self.width as usize
                    + (i64::from(x) + first_x) as usize;
                self.pixels[start..start + bytes.len()].copy_from_slice(bytes);
            }
        }
        Ok(())
    }

    pub fn region(&self, rect: Rect) -> Result<Vec<u8>, Error> {
        if rect.x < 0
            || rect.y < 0
            || i64::from(rect.x) + i64::from(rect.width) > i64::from(self.width)
            || i64::from(rect.y) + i64::from(rect.height) > i64::from(self.height)
        {
            return Err(Error::Bounds("region"));
        }
        let mut out = Vec::new();
        out.try_reserve_exact(rect.width as usize * rect.height as usize)
            .map_err(|_| Error::Allocation)?;
        for row in 0..rect.height {
            let at = (rect.y as usize + row as usize) * self.width as usize + rect.x as usize;
            out.extend_from_slice(&self.pixels[at..at + rect.width as usize]);
        }
        Ok(out)
    }
}
