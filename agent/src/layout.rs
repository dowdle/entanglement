//! The session's keyboard layout follows the viewer's: VNC sends key
//! symbols, and GNOME and KWin type only those the session's layout has
//! (a spare key cannot be given another symbol: neither takes a keymap
//! from a client). So the viewer's layout (XKB, "de" or "fr+azerty") is
//! put first in the user's own list of layouts (GNOME's input sources,
//! Plasma's kxkbrc) and made the current one, for as long as the session
//! runs: the first change writes a script that puts the user's settings
//! back, which entanglement-session runs when the session ends.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use anyhow::{Context, Result, bail};

/// Where the undo script goes: beside the agent's socket.
pub fn undo_script(socket: &Path) -> PathBuf {
    socket.with_file_name("layout-undo.sh")
}

/// "de", "fr+azerty": an XKB layout, with a variant after "+".
pub fn valid(layout: &str) -> bool {
    !layout.is_empty()
        && layout.len() <= 64
        && layout.split('+').count() <= 2
        && layout.split('+').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}

pub struct Follower {
    kde: bool,
    undo: PathBuf,
    /// The layout last made current.
    current: Mutex<Option<String>>,
}

impl Follower {
    pub fn new(kde: bool, socket: &Path) -> Follower {
        Follower { kde, undo: undo_script(socket), current: Mutex::new(None) }
    }

    /// Makes `layout` the session's current one (unless it is already).
    pub fn follow(&self, layout: &str) {
        if !valid(layout) {
            eprintln!("keyboard layout: the viewer sent a bad layout name");
            return;
        }
        let mut current = self.current.lock().unwrap();
        if current.as_deref() == Some(layout) {
            return;
        }
        let r = if self.kde { self.kde(layout) } else { self.gnome(layout) };
        match r {
            Ok(()) => {
                eprintln!("keyboard layout: {layout}, as the viewer's");
                *current = Some(layout.to_string());
            }
            Err(e) => eprintln!("keyboard layout {layout}: {e:#}"),
        }
    }

    /// Writes the undo script, once (it keeps the user's own settings).
    fn save_undo(&self, script: &str) -> Result<()> {
        if self.undo.exists() {
            return Ok(());
        }
        std::fs::write(&self.undo, script).with_context(|| format!("could not write {}", self.undo.display()))
    }

    fn gnome(&self, layout: &str) -> Result<()> {
        const SCHEMA: &str = "org.gnome.desktop.input-sources";
        let mut undo = String::new();
        for key in ["sources", "mru-sources"] {
            // Set by the user (dconf has it) or the default.
            let own = output("dconf", &["read", &format!("/org/gnome/desktop/input-sources/{key}")])?;
            if own.trim().is_empty() {
                undo += &format!("gsettings reset {SCHEMA} {key}\n");
            } else {
                undo += &format!("gsettings set {SCHEMA} {key} {}\n", quote(own.trim()));
            }
        }
        self.save_undo(&undo)?;
        let mine = ("xkb".to_string(), layout.to_string());
        for key in ["sources", "mru-sources"] {
            let mut list = vec![mine.clone()];
            list.extend(parse_sources(&output("gsettings", &["get", SCHEMA, key])?).into_iter().filter(|s| *s != mine));
            run("gsettings", &["set", SCHEMA, key, &format_sources(&list)])?;
        }
        Ok(())
    }

    fn kde(&self, layout: &str) -> Result<()> {
        const UNSET: &str = "\u{1}unset";
        let read = |key: &str| output("kreadconfig6", &["--file", "kxkbrc", "--group", "Layout", "--key", key, "--default", UNSET]);
        let keys = ["Use", "LayoutList", "VariantList", "DisplayNames"];
        let old: Vec<String> = keys.iter().map(|k| read(k).map(|v| v.trim_end_matches('\n').to_string())).collect::<Result<_>>()?;
        let mut undo = String::new();
        for (k, v) in keys.iter().zip(&old) {
            if v == UNSET {
                undo += &format!("kwriteconfig6 --notify --file kxkbrc --group Layout --key {k} --delete\n");
            } else {
                undo += &format!("kwriteconfig6 --notify --file kxkbrc --group Layout --key {k} {}\n", quote(v));
            }
        }
        self.save_undo(&undo)?;

        let field = |v: &String| if v == UNSET { String::new() } else { v.clone() };
        let (use_, layouts, variants, names) = (field(&old[0]), field(&old[1]), field(&old[2]), field(&old[3]));
        let (l, v) = layout.split_once('+').unwrap_or((layout, ""));
        // Plasma's lists, by position; without "Use" Plasma ignores them.
        let mut list: Vec<(String, String, String)> = Vec::new();
        if use_ == "true" && !layouts.is_empty() {
            let at = |s: &str, i: usize| s.split(',').nth(i).unwrap_or("").to_string();
            for (i, ol) in layouts.split(',').enumerate() {
                list.push((ol.to_string(), at(&variants, i), at(&names, i)));
            }
        }
        list.retain(|(ol, ov, _)| !(ol == l && ov == v));
        list.insert(0, (l.to_string(), v.to_string(), String::new()));
        let join = |f: fn(&(String, String, String)) -> &String| list.iter().map(f).cloned().collect::<Vec<_>>().join(",");
        let write = |key: &str, value: &str| run("kwriteconfig6", &["--notify", "--file", "kxkbrc", "--group", "Layout", "--key", key, value]);
        write("Use", "true")?;
        write("LayoutList", &join(|e| &e.0))?;
        write("VariantList", &join(|e| &e.1))?;
        write("DisplayNames", &join(|e| &e.2))?;
        // KWin rereads the file when told it changed (--notify: KConfig's
        // D-Bus notice, sent only for a real change), and then keeps the
        // layout of the same position: the first is made current.
        std::thread::sleep(std::time::Duration::from_millis(300));
        run("dbus-send", &["--session", "--type=method_call", "--dest=org.kde.keyboard", "/Layouts", "org.kde.KeyboardLayouts.setLayout", "uint32:0"])
    }
}

/// GSettings' a(ss): "[('xkb', 'us'), ('ibus', 'anthy')]" or "@a(ss) []".
fn parse_sources(text: &str) -> Vec<(String, String)> {
    let parts: Vec<&str> = text.split('\'').collect();
    // Quoted strings are the odd pieces; they come in pairs.
    let strings: Vec<String> = parts.iter().skip(1).step_by(2).map(|s| s.to_string()).collect();
    strings.as_chunks::<2>().0.iter().map(|[t, id]| (t.clone(), id.clone())).collect()
}

fn format_sources(list: &[(String, String)]) -> String {
    let items: Vec<String> = list.iter().map(|(t, id)| format!("('{t}', '{id}')")).collect();
    format!("[{}]", items.join(", "))
}

/// For sh: 'text', with ' written as '\''.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn output(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().with_context(|| format!("could not run {program}"))?;
    if !out.status.success() {
        bail!("{program} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn run(program: &str, args: &[&str]) -> Result<()> {
    output(program, args).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for ok in ["us", "de", "fr+azerty", "gb+extd", "ch+fr_nodeadkeys", "ara+mac-phonetic"] {
            assert!(valid(ok), "{ok}");
        }
        for bad in ["", "us;rm", "de+", "+x", "a+b+c", "us de", "x'y", &"a".repeat(65)] {
            assert!(!valid(bad), "{bad}");
        }
    }

    #[test]
    fn sources() {
        let list = parse_sources("[('xkb', 'us'), ('ibus', 'anthy')]\n");
        assert_eq!(list, vec![("xkb".into(), "us".into()), ("ibus".into(), "anthy".into())]);
        assert!(parse_sources("@a(ss) []\n").is_empty());
        assert_eq!(format_sources(&list), "[('xkb', 'us'), ('ibus', 'anthy')]");
        assert_eq!(quote("[('xkb', 'us')]"), r"'[('\''xkb'\'', '\''us'\'')]'");
    }
}
