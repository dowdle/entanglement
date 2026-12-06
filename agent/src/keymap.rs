//! VNC sends X key symbols ("a", "A", "Return"); KWin's input takes Linux
//! key codes. The session's keyboard layout (an XKB keymap, which KWin
//! gives every Wayland client) says which key makes which symbol.

use std::collections::HashMap;

use xkbcommon::xkb;

pub struct KeyTable {
    /// key symbol → the keys that type it
    keys: HashMap<u32, Vec<Key>>,
}

/// A key that types a symbol, and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    /// Linux key code
    pub code: u32,
    /// Shift level: 0 plain, 1 Shift, 2 AltGr, 3 AltGr+Shift
    pub level: u32,
    /// Whether Shift changes what this key types (not so for Enter or
    /// the arrows, where Shift must be left alone for shortcuts).
    pub shift_matters: bool,
}

/// XKB key codes are Linux key codes + 8.
const XKB_OFFSET: u32 = 8;

impl KeyTable {
    pub fn from_keymap(keymap: &xkb::Keymap) -> KeyTable {
        let mut keys: HashMap<u32, Vec<Key>> = HashMap::new();
        let (min, max) = (keymap.min_keycode().raw(), keymap.max_keycode().raw());
        for kc in min.max(XKB_OFFSET)..=max {
            let code = xkb::Keycode::new(kc);
            if keymap.num_layouts_for_key(code) == 0 {
                continue;
            }
            let levels = keymap.num_levels_for_key(code, 0);
            let shift_matters =
                levels > 1 && keymap.key_get_syms_by_level(code, 0, 0) != keymap.key_get_syms_by_level(code, 0, 1);
            for level in 0..levels.min(4) {
                for sym in keymap.key_get_syms_by_level(code, 0, level) {
                    let list = keys.entry(sym.raw()).or_default();
                    if !list.iter().any(|k| k.code == kc - XKB_OFFSET) {
                        list.push(Key { code: kc - XKB_OFFSET, level, shift_matters });
                    }
                }
            }
        }
        for list in keys.values_mut() {
            list.sort_by_key(|k| (k.level, k.code));
        }
        KeyTable { keys }
    }

    /// From the text of a keymap (what Wayland's wl_keyboard.keymap sends).
    pub fn from_text(text: String) -> Option<KeyTable> {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let km = xkb::Keymap::new_from_string(&ctx, text, xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS)?;
        Some(KeyTable::from_keymap(&km))
    }

    /// The key to press for `keysym`, preferring one that types it with
    /// Shift as it is now (`shift` held or not).
    pub fn key(&self, keysym: u32, shift: bool) -> Option<Key> {
        let list = self.keys.get(&keysym).or_else(|| {
            // Latin letters: the key is the same whatever the case.
            let other = match keysym {
                0x41..=0x5a => keysym + 0x20,
                0x61..=0x7a => keysym - 0x20,
                _ => return None,
            };
            self.keys.get(&other)
        })?;
        let wanted = if shift { 1 } else { 0 };
        list.iter().find(|k| k.level == wanted).or_else(|| list.first()).copied()
    }

    /// The Linux key code for `keysym` (the first, lowest-level key).
    pub fn code(&self, keysym: u32) -> Option<u32> {
        self.key(keysym, false).map(|k| k.code)
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn us() -> KeyTable {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let km = xkb::Keymap::new_from_names(&ctx, "evdev", "pc105", "us", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS)
            .expect("the US layout (xkeyboard-config) is installed");
        KeyTable::from_keymap(&km)
    }

    #[test]
    fn us_layout() {
        let t = us();
        assert_eq!(t.code(0x61), Some(30)); // a → KEY_A
        assert_eq!(t.code(0x41), Some(30)); // A → KEY_A (with Shift, which VNC sends itself)
        assert_eq!(t.code(0x40), Some(3)); // @ → KEY_2
        assert_eq!(t.code(0x31), Some(2)); // 1 → KEY_1, not the keypad
        assert_eq!(t.code(0xff0d), Some(28)); // Return → KEY_ENTER
        assert_eq!(t.code(0xffeb), Some(125)); // Super_L → KEY_LEFTMETA
        assert_eq!(t.code(0xffe1), Some(42)); // Shift_L → KEY_LEFTSHIFT
        assert_eq!(t.code(0xff1b), Some(1)); // Escape
        assert_eq!(t.code(0x6c1), None); // Cyrillic а is not on a US keyboard
    }

    #[test]
    fn shift_decides_between_keys() {
        let t = us();
        // < is unshifted on the extra ISO key (86) and shifted on comma (51).
        assert_eq!(t.key(0x3c, true), Some(Key { code: 51, level: 1, shift_matters: true }));
        assert_eq!(t.key(0x3c, false), Some(Key { code: 86, level: 0, shift_matters: true }));
        // @ needs Shift even if the viewer did not press it.
        assert_eq!(t.key(0x40, false).map(|k| k.level), Some(1));
        // Shift does not change Enter: it must not be let go for Shift+Enter.
        assert!(!t.key(0xff0d, true).unwrap().shift_matters);
    }

    #[test]
    fn from_keymap_text() {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let km = xkb::Keymap::new_from_names(&ctx, "evdev", "pc105", "de", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS).unwrap();
        let t = KeyTable::from_text(km.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)).unwrap();
        assert_eq!(t.code(0x7a), Some(21)); // German layout: z is where Y is
        assert!(t.len() > 100);
    }
}
