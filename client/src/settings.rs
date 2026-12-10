//! The login window's last choices, in ~/.config/entanglement/client.conf.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::path::PathBuf;

#[derive(Clone)]
pub struct Settings {
    pub server: String,
    pub user: String,
    /// "", "gnome" or "plasma" ("" = the server's default)
    pub desktop: String,
    pub full_screen: bool,
    /// The key that opens the viewer's menu: "F8".."F12", "Pause" or "None"
    pub menu_key: String,
    /// The session's screen follows the viewer window's size.
    pub resize_session: bool,
    /// Play the session's sound.
    pub sound: bool,
    /// Let the session use the microphone (off unless chosen).
    pub microphone: bool,
    /// The folder shared with the session ("": none).
    pub shared_folder: String,
    /// The session may only read the shared folder.
    pub read_only: bool,
    /// Copy and paste between the session and this computer.
    pub clipboard: bool,
    /// The H.264 decoder: "auto", "software", "off" or a GStreamer element.
    pub h264: String,
    /// The session's scale: "auto" (this computer's) or a percentage.
    pub scale: String,
    /// The picture quality: "auto", "best", "balanced" or "less".
    pub picture: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            server: String::new(),
            user: String::new(),
            desktop: String::new(),
            full_screen: false,
            menu_key: String::new(),
            resize_session: true,
            sound: true,
            microphone: false,
            shared_folder: String::new(),
            read_only: false,
            clipboard: true,
            h264: "auto".into(),
            scale: "auto".into(),
            picture: "auto".into(),
        }
    }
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
                "resize_session" => s.resize_session = v != "false",
                "sound" => s.sound = v != "false",
                "microphone" => s.microphone = v == "true",
                "shared_folder" => s.shared_folder = v,
                "read_only" => s.read_only = v == "true",
                "clipboard" => s.clipboard = v != "false",
                "h264" if crate::h264::valid_choice(&v) => s.h264 = v,
                "picture" if crate::rfb::PICTURE.iter().any(|p| p.0 == v) => s.picture = v,
                "scale" => s.scale = crate::ui::scale_setting(&v).unwrap_or_else(|| "auto".into()),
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
                "server = {}\nuser = {}\ndesktop = {}\nfull_screen = {}\nmenu_key = {}\nresize_session = {}\nsound = {}\nmicrophone = {}\nshared_folder = {}\nread_only = {}\nclipboard = {}\nh264 = {}\nscale = {}\npicture = {}\n",
                self.server,
                self.user,
                self.desktop,
                self.full_screen,
                self.menu_key,
                self.resize_session,
                self.sound,
                self.microphone,
                self.shared_folder.replace('\n', ""),
                self.read_only,
                self.clipboard,
                self.h264,
                self.scale,
                self.picture
            ),
        );
    }
}

// ------------------------------------------------------------ what servers offer

/// ~/.config/entanglement/servers/SERVER: the last `--server-info` report
/// of each server connected to (or checked), with when it was made.
fn server_file(server: &str) -> Option<PathBuf> {
    let name: String = server.trim().to_lowercase().chars().map(|c| if c == '/' || c.is_control() { '_' } else { c }).collect();
    if name.is_empty() || name.starts_with('.') {
        return None;
    }
    Some(file()?.parent()?.join("servers").join(name))
}

/// The server's last report and when it was made (seconds since 1970).
pub fn server_info(server: &str) -> Option<(entanglement_server::systems::ServerInfo, i64)> {
    let text = std::fs::read_to_string(server_file(server)?).ok()?;
    let checked = text.lines().find_map(|l| l.strip_prefix("checked = ")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    Some((entanglement_server::systems::ServerInfo::parse(&text)?, checked))
}

/// Keeps the server's report (made now).
pub fn save_server_info(server: &str, report: &str) {
    let Some(f) = server_file(server) else { return };
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let _ = std::fs::write(f, format!("checked = {now}\n{report}"));
}
