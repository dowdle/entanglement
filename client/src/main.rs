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
mod rfb;
mod settings;
mod ui;

use adw::prelude::*;
use gtk::{gio, glib};

const USAGE: &str = "\
Usage: entanglement [--menu-key KEY] [[USER@]SERVER[:PORT]]

Connects to your desktop session on an Entanglement server over SSH,
starting it if needed. ssh's own settings apply (~/.ssh/config, keys, the
SSH agent).

  --menu-key KEY   the key that opens the menu in the remote screen:
                   F8 (the default), F9, F10, F11, F12, Pause or None.
                   Full screen, the pointer resting at the top edge
                   brings back the title bar and its menu too.";

fn main() -> glib::ExitCode {
    // Run by ssh to ask for a password or a new host key.
    if let Some(socket) = std::env::var_os("ENTANGLEMENT_ASKPASS_SOCKET") {
        let prompt = std::env::args().nth(1).unwrap_or_default();
        std::process::exit(connection::askpass_main(&socket, &prompt));
    }
    let args: Vec<String> = std::env::args().collect();
    let mut server = None;
    let mut menu_key = None;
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
            "-h" | "--help" => {
                println!("{USAGE}");
                return glib::ExitCode::SUCCESS;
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
        .application_id("io.github.entanglement.Client")
        // One window per server: several clients may run at once.
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(move |app| {
        // The window icon where the desktop does not take it from the
        // desktop file (X11).
        gtk::Window::set_default_icon_name("io.github.entanglement.Client");
        ui::start(app, server.clone(), menu_key.clone())
    });
    app.run_with_args(&args[..1])
}
