//! The login window's last choices, in ~/.config/entanglement/client.conf.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::path::PathBuf;

#[derive(Default, Clone)]
pub struct Settings {
    pub server: String,
    pub user: String,
    /// "", "gnome" or "plasma" ("" = the server's default)
    pub desktop: String,
    pub full_screen: bool,
    /// The key that opens the viewer's menu: "F8".."F12", "Pause" or "None"
    pub menu_key: String,
}

fn file() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(config.join("entanglement").join("client.conf"))
}

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings::default();
        let Some(text) = file().and_then(|f| std::fs::read_to_string(f).ok()) else {
            return s;
        };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim().to_string();
            match k.trim() {
                "server" => s.server = v,
                "user" => s.user = v,
                "desktop" => s.desktop = v,
                "full_screen" => s.full_screen = v == "true",
                "menu_key" => s.menu_key = v,
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let Some(f) = file() else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(
            f,
            format!(
                "server = {}\nuser = {}\ndesktop = {}\nfull_screen = {}\nmenu_key = {}\n",
                self.server, self.user, self.desktop, self.full_screen, self.menu_key
            ),
        );
    }
}
