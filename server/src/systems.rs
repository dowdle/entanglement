//! What Entanglement supports, and what this server offers.
//!
//! - [`Supported`]: the list of supported systems, from
//!   data/supported-systems.conf (built in). The client and the web page
//!   show it; a test checks the User's Guide against it.
//! - [`ServerInfo`]: the server checks itself (its system, Entanglement's
//!   version, which desktops can be used and why not). It only reads a few
//!   files, so it is quick enough to do on every connection.
//!   `entanglement-connect --server-info` prints it for the client, the web
//!   server offers only the desktops that can be used, and
//!   `entanglement-session` refuses the others with the same reason.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;
use std::path::Path;

use crate::{Config, Desktop, parse_keys};

// ------------------------------------------------------------ supported systems

/// data/supported-systems.conf, as built in.
pub const SUPPORTED_FILE: &str = include_str!("../../data/supported-systems.conf");

/// Lists of supported systems: (section title, [(name, details)]).
#[derive(Clone, Debug, PartialEq)]
pub struct Supported(pub Vec<(String, Vec<(String, String)>)>);

impl Supported {
    /// The built-in list.
    pub fn get() -> Supported {
        Supported::parse(SUPPORTED_FILE)
    }

    pub fn parse(text: &str) -> Supported {
        let mut sections: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(title) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                sections.push((title.trim().to_string(), Vec::new()));
            } else if let Some(s) = sections.last_mut() {
                let (name, details) = line.split_once(": ").unwrap_or((line, ""));
                s.1.push((name.trim().to_string(), details.trim().to_string()));
            }
        }
        Supported(sections)
    }

    /// As Markdown, for the User's Guide.
    pub fn markdown(&self) -> String {
        let mut out = String::new();
        for (title, items) in &self.0 {
            out.push_str(&format!("**{title}**\n\n"));
            for (name, details) in items {
                if details.is_empty() {
                    out.push_str(&format!("- {name}\n"));
                } else {
                    out.push_str(&format!("- {name}: {details}\n"));
                }
            }
            out.push('\n');
        }
        out.trim_end().to_string() + "\n"
    }
}

// ------------------------------------------------------------ this server

/// Whether a desktop can be used on this server.
#[derive(Clone, Debug, PartialEq)]
pub struct DesktopInfo {
    pub desktop: Desktop,
    pub installed: bool,
    /// Its version, when it can be told cheaply (KDE Plasma's).
    pub version: String,
    pub usable: bool,
    /// Why it cannot be used, or what it needs ("" when nothing).
    pub note: String,
}

/// What this server offers (`entanglement-connect --server-info`).
#[derive(Clone, Debug, PartialEq)]
pub struct ServerInfo {
    /// Entanglement's version on the server.
    pub version: String,
    /// The server's system (`PRETTY_NAME` in /etc/os-release).
    pub system: String,
    /// The desktop of new sessions when none is asked for.
    pub default: Desktop,
    pub desktops: Vec<DesktopInfo>,
    /// H.264 video: "yes" (a software encoder), "maybe" (only hardware
    /// encoders, which need hardware that can do it) or "no".
    pub h264: String,
    /// Web access's port when it runs (0: it does not).
    pub web_port: u16,
}

const PLASMA_SESSION: &str = "/usr/share/wayland-sessions/plasma.desktop";

/// Plasma's version from its Wayland session file
/// (`X-KDE-PluginInfo-Version=5.27.12`).
pub fn plasma_version_of(desktop_file: &str) -> Option<String> {
    let v = desktop_file.lines().find_map(|l| l.trim().strip_prefix("X-KDE-PluginInfo-Version="))?;
    Some(v.trim().to_string()).filter(|v| !v.is_empty())
}

/// (major, minor) of a version like "6.3.6".
fn major_minor(v: &str) -> Option<(u32, u32)> {
    let mut parts = v.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().and_then(|m| m.parse().ok()).unwrap_or(0);
    Some((major, minor))
}

/// What a desktop's state on a server means, from what was found: whether
/// it is installed and (Plasma) its version.
pub fn judge(desktop: Desktop, installed: bool, version: &str) -> DesktopInfo {
    let (usable, note) = if !installed {
        (false, format!("{} is not installed on this server", desktop.title()))
    } else {
        match (desktop, major_minor(version)) {
            (Desktop::Plasma, Some((m, _))) if m < 6 => (
                false,
                format!(
                    "KDE Plasma {m} cannot be shared (its KWin sends no picture of a screen with no display); Entanglement needs Plasma 6 or GNOME"
                ),
            ),
            (Desktop::Plasma, Some((6, n))) if n < 8 => {
                (true, format!("KDE Plasma {version} needs a graphics card with 3D acceleration on the server"))
            }
            _ => (true, String::new()),
        }
    };
    DesktopInfo { desktop, installed, version: version.to_string(), usable, note }
}

impl DesktopInfo {
    /// This server's desktop, checked now.
    pub fn check(desktop: Desktop) -> DesktopInfo {
        match desktop {
            Desktop::Gnome => judge(desktop, Path::new("/usr/bin/gnome-shell").exists(), ""),
            Desktop::Plasma => {
                let version = fs::read_to_string(PLASMA_SESSION).ok().and_then(|t| plasma_version_of(&t)).unwrap_or_default();
                judge(desktop, Path::new("/usr/bin/startplasma-wayland").exists(), &version)
            }
        }
    }
}

/// Whether one of these GStreamer plugins is installed.
fn gst_plugin(names: &[&str]) -> bool {
    ["/usr/lib64/gstreamer-1.0", "/usr/lib/x86_64-linux-gnu/gstreamer-1.0", "/usr/lib/aarch64-linux-gnu/gstreamer-1.0", "/usr/lib/gstreamer-1.0"]
        .iter()
        .any(|dir| names.iter().any(|n| Path::new(dir).join(n).exists()))
}

/// `PRETTY_NAME` from os-release text.
pub fn pretty_name(os_release: &str) -> String {
    let v = parse_keys(os_release).get("pretty_name").cloned().unwrap_or_default();
    v.trim_matches(['"', '\'']).to_string()
}

impl ServerInfo {
    /// This server, checked now (a few file reads and one systemctl).
    pub fn check() -> ServerInfo {
        let cfg = Config::load();
        let system = fs::read_to_string("/etc/os-release").or_else(|_| fs::read_to_string("/usr/lib/os-release")).unwrap_or_default();
        let h264 = if gst_plugin(&["libgstx264.so", "libgstopenh264.so"]) {
            "yes"
        } else if gst_plugin(&["libgstva.so", "libgstnvcodec.so"]) {
            "maybe"
        } else {
            "no"
        };
        let web = Path::new("/usr/libexec/entanglement-web").exists()
            && std::process::Command::new("systemctl")
                .args(["is-active", "--quiet", "entanglement-web.service"])
                .status()
                .is_ok_and(|s| s.success());
        ServerInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            system: pretty_name(&system),
            default: cfg.desktop,
            desktops: Desktop::ALL.into_iter().map(DesktopInfo::check).collect(),
            h264: h264.into(),
            web_port: if web { cfg.web_port } else { 0 },
        }
    }

    pub fn desktop(&self, d: Desktop) -> Option<&DesktopInfo> {
        self.desktops.iter().find(|i| i.desktop == d)
    }

    /// As text (`key = value` lines); [`ServerInfo::parse`] reads it back.
    pub fn to_text(&self) -> String {
        let mut t = format!("version = {}\nsystem = {}\ndefault = {}\n", self.version, self.system.replace('\n', " "), self.default.name());
        for d in &self.desktops {
            let n = d.desktop.name();
            t.push_str(&format!(
                "{n}.installed = {}\n{n}.version = {}\n{n}.usable = {}\n{n}.note = {}\n",
                d.installed,
                d.version,
                d.usable,
                d.note.replace(['\n', '#'], " ")
            ));
        }
        t.push_str(&format!("h264 = {}\nweb_port = {}\n", self.h264, self.web_port));
        t
    }

    /// Reads [`ServerInfo::to_text`]'s text (None: not a report).
    pub fn parse(text: &str) -> Option<ServerInfo> {
        let k = parse_keys(text);
        let get = |n: &str| k.get(n).cloned().unwrap_or_default();
        let version = k.get("version")?.clone();
        let desktops = Desktop::ALL
            .into_iter()
            .filter(|d| k.contains_key(&format!("{}.usable", d.name())))
            .map(|d| {
                let n = d.name();
                DesktopInfo {
                    desktop: d,
                    installed: get(&format!("{n}.installed")) == "true",
                    version: get(&format!("{n}.version")),
                    usable: get(&format!("{n}.usable")) == "true",
                    note: get(&format!("{n}.note")),
                }
            })
            .collect();
        Some(ServerInfo {
            version,
            system: get("system"),
            default: Desktop::parse(&get("default")).unwrap_or(Desktop::Gnome),
            desktops,
            h264: get("h264"),
            web_port: get("web_port").parse().unwrap_or(0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUIDE: &str = "../docs/USERS-GUIDE.md";
    const START: &str = "<!-- supported systems: from data/supported-systems.conf (cargo test checks it) -->\n";
    const END: &str = "<!-- end of supported systems -->";

    #[test]
    fn supported_list() {
        let s = Supported::get();
        let titles: Vec<&str> = s.0.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(titles, ["Servers", "Desktops on the server", "Client computers", "Web browsers"]);
        assert!(s.0.iter().all(|(_, items)| !items.is_empty() && items.iter().all(|(n, d)| !n.is_empty() && !d.is_empty())));
        let p = Supported::parse("# x\n[A]\nOne: two: three\nBare\n");
        assert_eq!(p.0, vec![("A".to_string(), vec![("One".into(), "two: three".into()), ("Bare".into(), "".into())])]);
        assert_eq!(p.markdown(), "**A**\n\n- One: two: three\n- Bare\n");
    }

    /// The User's Guide shows the same list (UPDATE_GUIDE=1 rewrites it).
    #[test]
    fn guide_matches_the_list() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(GUIDE);
        let guide = fs::read_to_string(&path).unwrap();
        let a = guide.find(START).expect("the guide has no supported-systems block") + START.len();
        let b = a + guide[a..].find(END).expect("the guide's supported-systems block has no end");
        let want = format!("\n{}\n", Supported::get().markdown());
        if guide[a..b] != want {
            if std::env::var_os("UPDATE_GUIDE").is_some() {
                fs::write(&path, format!("{}{want}{}", &guide[..a], &guide[b..])).unwrap();
                return;
            }
            panic!(
                "docs/USERS-GUIDE.md's supported systems differ from data/supported-systems.conf; \
                 run UPDATE_GUIDE=1 cargo test -p entanglement-server to update the guide. It should read:\n{want}"
            );
        }
    }

    #[test]
    fn desktops() {
        assert_eq!(plasma_version_of("[Desktop Entry]\nX-KDE-PluginInfo-Version=5.27.12\n").as_deref(), Some("5.27.12"));
        assert_eq!(plasma_version_of("[Desktop Entry]\n"), None);
        let p5 = judge(Desktop::Plasma, true, "5.27.12");
        assert!(!p5.usable && p5.note.starts_with("KDE Plasma 5 cannot be shared"));
        let p63 = judge(Desktop::Plasma, true, "6.3.6");
        assert!(p63.usable && p63.note.contains("3D acceleration"));
        let p68 = judge(Desktop::Plasma, true, "6.8.4");
        assert!(p68.usable && p68.note.is_empty());
        // Version unknown: trusted.
        assert!(judge(Desktop::Plasma, true, "").usable);
        let none = judge(Desktop::Gnome, false, "");
        assert!(!none.usable && none.note == "GNOME is not installed on this server");
        assert!(judge(Desktop::Gnome, true, "").usable);
    }

    #[test]
    fn report_round_trip() {
        let info = ServerInfo {
            version: "0.1.8".into(),
            system: "AlmaLinux 9.9 (Moss Jungle Cat)".into(),
            default: Desktop::Gnome,
            desktops: vec![judge(Desktop::Gnome, true, ""), judge(Desktop::Plasma, true, "5.27.12")],
            h264: "maybe".into(),
            web_port: 8443,
        };
        assert_eq!(ServerInfo::parse(&info.to_text()), Some(info));
        assert_eq!(ServerInfo::parse("something else\n"), None);
        assert_eq!(pretty_name("NAME=x\nPRETTY_NAME=\"Fedora Linux 45 (Cloud Edition)\"\n"), "Fedora Linux 45 (Cloud Edition)");
    }
}
