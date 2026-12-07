//! The newest picture of the session's screen, shared between the capture
//! thread (which replaces it) and the VNC clients (which wait for changes),
//! and the pointer: the desktop gives its picture and place apart from the
//! screen, so viewers can draw it themselves without lag.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// One screen picture: pixels as `0x00RRGGBB`, row after row.
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
    /// Goes up by one with every new frame.
    pub serial: u64,
}

impl Frame {
    /// A black picture.
    pub fn blank(width: usize, height: usize) -> Frame {
        Frame { width, height, pixels: vec![0; width * height], serial: 0 }
    }

    pub fn row(&self, y: usize) -> &[u32] {
        &self.pixels[y * self.width..(y + 1) * self.width]
    }
}

/// The pointer's picture.
#[derive(PartialEq)]
pub struct CursorShape {
    pub width: usize,
    pub height: usize,
    /// The pixel that points.
    pub hot_x: usize,
    pub hot_y: usize,
    /// R, G, B, A, with the colours already multiplied by alpha.
    pub rgba: Vec<u8>,
}

/// Where the pointer is and what it looks like.
#[derive(Clone, Default)]
pub struct Pointer {
    pub shape: Option<Arc<CursorShape>>,
    /// Goes up when the shape changes.
    pub shape_serial: u64,
    /// The pointing pixel on the screen.
    pub x: i32,
    pub y: i32,
    /// Goes up with every change.
    pub serial: u64,
}

impl Pointer {
    /// Draws the pointer into a copy of `frame` (for viewers that cannot
    /// draw it themselves).
    pub fn draw_into(&self, frame: &Frame) -> Frame {
        let mut pixels = frame.pixels.clone();
        if let Some(c) = &self.shape {
            let (x0, y0) = (self.x - c.hot_x as i32, self.y - c.hot_y as i32);
            for cy in 0..c.height {
                let y = y0 + cy as i32;
                if y < 0 || y >= frame.height as i32 {
                    continue;
                }
                for cx in 0..c.width {
                    let x = x0 + cx as i32;
                    if x < 0 || x >= frame.width as i32 {
                        continue;
                    }
                    let s = &c.rgba[(cy * c.width + cx) * 4..][..4];
                    if s[3] == 0 {
                        continue;
                    }
                    let d = &mut pixels[y as usize * frame.width + x as usize];
                    let keep = 255 - s[3] as u32;
                    let mix = |src: u8, shift: u32| ((src as u32 + ((*d >> shift) & 0xff) * keep / 255).min(255)) << shift;
                    *d = mix(s[0], 16) | mix(s[1], 8) | mix(s[2], 0);
                }
            }
        }
        Frame { width: frame.width, height: frame.height, pixels, serial: frame.serial }
    }
}

/// Called with the new width and height when the screen's size changes.
type SizeHook = Box<dyn Fn(usize, usize) + Send + Sync>;

#[derive(Default)]
pub struct Frames {
    latest: Mutex<Option<Arc<Frame>>>,
    pointer: Mutex<Pointer>,
    changed: Condvar,
    on_size: std::sync::OnceLock<SizeHook>,
}

impl Frames {
    pub fn publish(&self, width: usize, height: usize, pixels: Vec<u32>) {
        let mut latest = self.latest.lock().unwrap();
        let resized = latest.as_ref().is_none_or(|f| (f.width, f.height) != (width, height));
        let serial = latest.as_ref().map_or(1, |f| f.serial + 1);
        *latest = Some(Arc::new(Frame { width, height, pixels, serial }));
        self.changed.notify_all();
        drop(latest);
        if resized && let Some(hook) = self.on_size.get() {
            hook(width, height);
        }
    }

    /// Calls `hook` now with the current size (if there is a frame) and
    /// again whenever the size changes. Only the first hook set counts.
    pub fn on_size(&self, hook: impl Fn(usize, usize) + Send + Sync + 'static) {
        let current = self.latest().map(|f| (f.width, f.height));
        if self.on_size.set(Box::new(hook)).is_ok()
            && let (Some((w, h)), Some(hook)) = (current, self.on_size.get())
        {
            hook(w, h);
        }
    }

    pub fn latest(&self) -> Option<Arc<Frame>> {
        self.latest.lock().unwrap().clone()
    }

    /// Waits until there is a frame newer than `serial`, the pointer
    /// changes, someone calls `nudge`, or `timeout` passes. Callers look again at what changed.
    pub fn wait(&self, serial: u64, timeout: Duration) {
        let guard = self.latest.lock().unwrap();
        if guard.as_ref().is_some_and(|f| f.serial > serial) {
            return;
        }
        let _ = self.changed.wait_timeout(guard, timeout).unwrap();
    }

    pub fn pointer(&self) -> Pointer {
        self.pointer.lock().unwrap().clone()
    }

    /// The pointer moved to `x`, `y`; `shape`: it also looks different.
    pub fn move_pointer(&self, x: i32, y: i32, shape: Option<CursorShape>) {
        let mut p = self.pointer.lock().unwrap();
        let shape = shape.filter(|s| p.shape.as_deref() != Some(s));
        if (p.x, p.y) == (x, y) && shape.is_none() {
            return;
        }
        if let Some(s) = shape {
            p.shape = Some(Arc::new(s));
            p.shape_serial += 1;
        }
        (p.x, p.y) = (x, y);
        p.serial += 1;
        drop(p);
        self.changed.notify_all();
    }

    /// Wakes up everyone waiting (for example when a client asked for an update).
    pub fn nudge(&self) {
        self.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_the_pointer() {
        let frame = Frame { width: 4, height: 3, pixels: vec![0x00204060; 12], serial: 7 };
        // 2×1: opaque white, then half-transparent black (premultiplied: 0).
        let shape = CursorShape { width: 2, height: 1, hot_x: 1, hot_y: 0, rgba: vec![255, 255, 255, 255, 0, 0, 0, 128] };
        let p = Pointer { shape: Some(Arc::new(shape)), shape_serial: 1, x: 3, y: 2, serial: 1 };
        let f = p.draw_into(&frame);
        assert_eq!(f.pixels[2 * 4 + 2], 0x00ffffff);
        assert_eq!(f.pixels[2 * 4 + 3], 0x000f1f2f);
        assert_eq!(f.pixels[0], 0x00204060);
        // Partly off the screen: no panic.
        let p = Pointer { x: 0, y: 0, ..p };
        assert_eq!(p.draw_into(&frame).pixels[0], 0x000f1f2f);
    }
}
