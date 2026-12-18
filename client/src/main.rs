//! entanglement: the Entanglement client. Logs in to a server over SSH,
//! starts or returns to the user's desktop session there and shows it.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

mod audio;
mod clipboard;
mod files;
mod h264;
mod layout;
mod connection;
mod quality;
mod rfb;
mod session_content;
mod settings;
mod ui;

use adw::prelude::*;
use gtk::{gio, glib};

const USAGE: &str = "\
Usage: entanglement [--menu-key KEY] [--h264 DECODER] [--scale SCALE]
                    [[USER@]SERVER[:PORT]]
       entanglement --report

Connects to your desktop session on an Entanglement server over SSH,
starting it if needed. ssh's own settings apply (~/.ssh/config, keys, the
SSH agent).

  --menu-key KEY   the key that opens the menu in the remote screen:
                   F8 (the default), F9, F10, F11, F12, Pause or None.
                   Full screen, the pointer resting at the top edge
                   brings back the title bar and its menu too.
  --h264 DECODER   how moving pictures are decoded: auto (the default:
                   hardware if there is any, else software), software,
                   off (no H.264; still pictures only) or the name of a
                   GStreamer decoder element, such as vah264dec.
  --scale SCALE    the size of text and windows in the session: auto
                   (the default: as on this computer's screen), 100,
                   125, 150, 175, 200, 250 or 300 (percent).

These are remembered for the next start.

  --report         writes a troubleshooting report (a text file in this
                   folder) about this computer and the client, to send
                   to whoever helps you; it has no passwords or keys.
                   On a server, use: sudo entanglement-admin report";

/// The troubleshooting report's script (also built into entanglement-admin).
const REPORT: &str = include_str!("../../data/report.sh");

fn main() -> glib::ExitCode {
    // Run by ssh to ask for a password or a new host key.
    if let Some(socket) = std::env::var_os("ENTANGLEMENT_ASKPASS_SOCKET") {
        let prompt = std::env::args().nth(1).unwrap_or_default();
        std::process::exit(connection::askpass_main(&socket, &prompt));
    }
    let args: Vec<String> = std::env::args().collect();
    let mut server = None;
    let mut menu_key = None;
    let mut h264 = None;
    let mut scale = None;
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--menu-key" => match it.next().and_then(|k| ui::menu_key_name(k)) {
                Some(k) => menu_key = Some(k.to_string()),
                None => {
                    eprintln!("--menu-key: F8, F9, F10, F11, F12, Pause or None");
                    return glib::ExitCode::FAILURE;
                }
            },
            "--h264" => match it.next().filter(|d| h264::valid_choice(d)) {
                Some(d) => h264 = Some(d.to_string()),
                None => {
                    eprintln!("--h264: auto, software, off or a GStreamer element's name");
                    return glib::ExitCode::FAILURE;
                }
            },
            "--scale" => match it.next().and_then(|s| ui::scale_setting(s)) {
                Some(s) => scale = Some(s),
                None => {
                    eprintln!("--scale: auto, 100, 125, 150, 175, 200, 250 or 300");
                    return glib::ExitCode::FAILURE;
                }
            },
            "-h" | "--help" => {
                println!("{USAGE}");
                return glib::ExitCode::SUCCESS;
            }
            "--report" if args.len() == 2 => {
                let ok = std::process::Command::new("bash")
                    .arg("-c")
                    .arg(REPORT)
                    .arg("entanglement --report")
                    .env("ENT_REPORT_VERSION", env!("CARGO_PKG_VERSION"))
                    .env("ENT_REPORT_COMMAND", "entanglement --report")
                    .status()
                    .is_ok_and(|s| s.success());
                return if ok { glib::ExitCode::SUCCESS } else { glib::ExitCode::FAILURE };
            }
            "--version" => {
                println!("entanglement {}", env!("CARGO_PKG_VERSION"));
                return glib::ExitCode::SUCCESS;
            }
            a if a.starts_with('-') || server.is_some() => {
                eprintln!("{USAGE}");
                return glib::ExitCode::FAILURE;
            }
            a => server = Some(a.to_string()),
        }
    }
    let app = adw::Application::builder()
        .application_id("io.github.dowdle.Entanglement")
        // One window per server: several clients may run at once.
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(move |app| {
        // The window icon where the desktop does not take it from the
        // desktop file (X11).
        gtk::Window::set_default_icon_name("io.github.dowdle.Entanglement");
        ui::start(app, server.clone(), menu_key.clone(), h264.clone(), scale.clone())
    });
    app.run_with_args(&args[..1])
}
