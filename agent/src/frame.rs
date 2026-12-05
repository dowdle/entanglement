//! The newest picture of the session's screen, shared between the capture
//! thread (which replaces it) and the VNC clients (which wait for changes).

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
    pub fn row(&self, y: usize) -> &[u32] {
        &self.pixels[y * self.width..(y + 1) * self.width]
    }
}

#[derive(Default)]
pub struct Frames {
    latest: Mutex<Option<Arc<Frame>>>,
    changed: Condvar,
}

impl Frames {
    pub fn publish(&self, width: usize, height: usize, pixels: Vec<u32>) {
        let mut latest = self.latest.lock().unwrap();
        let serial = latest.as_ref().map_or(1, |f| f.serial + 1);
        *latest = Some(Arc::new(Frame { width, height, pixels, serial }));
        self.changed.notify_all();
    }

    pub fn latest(&self) -> Option<Arc<Frame>> {
        self.latest.lock().unwrap().clone()
    }

    /// Waits until there is a frame newer than `serial`, someone calls
    /// `nudge`, or `timeout` passes. Callers look again at what changed.
    pub fn wait(&self, serial: u64, timeout: Duration) {
        let guard = self.latest.lock().unwrap();
        if guard.as_ref().is_some_and(|f| f.serial > serial) {
            return;
        }
        let _ = self.changed.wait_timeout(guard, timeout).unwrap();
    }

    /// Wakes up everyone waiting (for example when a client asked for an update).
    pub fn nudge(&self) {
        self.changed.notify_all();
    }
}
