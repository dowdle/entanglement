//! Keyboard and pointer input from viewers, sent on to the desktop.
//! Each desktop has its own way in: see `gnome.rs` (and later KWin).

/// Linux input button codes.
pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;
pub const BTN_SIDE: u32 = 0x113;

pub enum Axis {
    Vertical,
    Horizontal,
}

pub trait Input: Send + Sync {
    /// Pointer to a position on the screen (in frame pixels).
    fn pointer_to(&self, x: f64, y: f64);
    fn button(&self, button: u32, pressed: bool);
    /// Wheel clicks: positive is down or right.
    fn scroll(&self, axis: Axis, steps: i32);
    /// An X keysym, as VNC sends them.
    fn key(&self, keysym: u32, pressed: bool);
}

/// Turns VNC's pointer messages (a button mask and a position) into
/// separate motion, button and wheel events, and remembers what is held
/// down so it can be let go when the viewer disconnects.
#[derive(Default)]
pub struct VncInput {
    mask: u8,
    pos: Option<(u16, u16)>,
    keys: Vec<u32>,
}

impl VncInput {
    pub fn pointer(&mut self, input: &dyn Input, mask: u8, x: u16, y: u16) {
        if self.pos != Some((x, y)) {
            input.pointer_to(x as f64, y as f64);
            self.pos = Some((x, y));
        }
        let pressed = mask & !self.mask;
        let released = self.mask & !mask;
        for (bit, button) in [(0, BTN_LEFT), (1, BTN_MIDDLE), (2, BTN_RIGHT), (7, BTN_SIDE)] {
            if pressed & (1 << bit) != 0 {
                input.button(button, true);
            }
            if released & (1 << bit) != 0 {
                input.button(button, false);
            }
        }
        // Bits 3–6 are the wheel: one step per press.
        for (bit, axis, steps) in [(3, 0, -1), (4, 0, 1), (5, 1, -1), (6, 1, 1)] {
            if pressed & (1 << bit) != 0 {
                input.scroll(if axis == 0 { Axis::Vertical } else { Axis::Horizontal }, steps);
            }
        }
        self.mask = mask;
    }

    pub fn key(&mut self, input: &dyn Input, keysym: u32, down: bool) {
        let keysym = classic_keysym(keysym);
        if down {
            if !self.keys.contains(&keysym) {
                self.keys.push(keysym);
            }
        } else {
            self.keys.retain(|&k| k != keysym);
        }
        input.key(keysym, down);
    }

    /// Lets go of every key and button still held (the viewer went away).
    pub fn release_all(&mut self, input: &dyn Input) {
        for k in std::mem::take(&mut self.keys) {
            input.key(k, false);
        }
        for (bit, button) in [(0, BTN_LEFT), (1, BTN_MIDDLE), (2, BTN_RIGHT), (7, BTN_SIDE)] {
            if self.mask & (1 << bit) != 0 {
                input.button(button, false);
            }
        }
        self.mask = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Log(Mutex<Vec<String>>);
    impl Input for Log {
        fn pointer_to(&self, x: f64, y: f64) {
            self.0.lock().unwrap().push(format!("move {x} {y}"));
        }
        fn button(&self, b: u32, p: bool) {
            self.0.lock().unwrap().push(format!("button {b:#x} {p}"));
        }
        fn scroll(&self, a: Axis, s: i32) {
            self.0.lock().unwrap().push(format!("scroll {} {s}", matches!(a, Axis::Vertical)));
        }
        fn key(&self, k: u32, p: bool) {
            self.0.lock().unwrap().push(format!("key {k:#x} {p}"));
        }
    }

    #[test]
    fn clicks_wheel_and_release() {
        let log = Log::default();
        let mut v = VncInput::default();
        v.pointer(&log, 0, 10, 20);
        v.pointer(&log, 1, 10, 20); // left down
        v.pointer(&log, 0, 10, 20); // left up
        v.pointer(&log, 8, 10, 20); // wheel up
        v.pointer(&log, 0, 10, 20);
        v.key(&log, 0xffe1, true); // Shift held
        v.pointer(&log, 4, 11, 20); // right down while moving
        v.release_all(&log);
        assert_eq!(
            *log.0.lock().unwrap(),
            [
                "move 10 20",
                "button 0x110 true",
                "button 0x110 false",
                "scroll true -1",
                "key 0xffe1 true",
                "move 11 20",
                "button 0x111 true",
                "key 0xffe1 false",
                "button 0x111 false",
            ]
        );
    }
}

/// A Unicode key symbol (0x1000000 + code point) as the classic one for
/// the same character when there is one (EuroSign 0x20ac for €): layouts
/// name their keys' symbols the classic way, and GNOME and the key table
/// look them up as they are.
pub fn classic_keysym(keysym: u32) -> u32 {
    if keysym & 0xff00_0000 != 0x0100_0000 {
        return keysym;
    }
    let code_point = keysym & 0x00ff_ffff;
    // Older libxkbcommon (1.0, on Enterprise Linux 9) answers the
    // deprecated Euro 0x13a4 for €, which layouts do not use.
    if code_point == 0x20ac {
        return 0x20ac;
    }
    let classic = xkbcommon::xkb::utf32_to_keysym(code_point).raw();
    if classic == 0 { keysym } else { classic }
}

#[cfg(test)]
mod keysym_tests {
    use super::classic_keysym;

    #[test]
    fn unicode_keysyms() {
        assert_eq!(classic_keysym(0x0100_20ac), 0x20ac); // €
        assert_eq!(classic_keysym(0x0100_00fc), 0xfc); // ü
        assert_eq!(classic_keysym(0x0100_0151), 0x1f5); // ő (odoubleacute)
        assert_eq!(classic_keysym(0x0100_2603), 0x0100_2603); // ☃: none
        assert_eq!(classic_keysym(0x61), 0x61);
    }
}
