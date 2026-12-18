//! The windows: the login window, and the viewer that shows the remote
//! desktop and sends it the keyboard and the pointer.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc;

use adw::prelude::*;
use gtk::glib::translate::IntoGlib;
use gtk::{gdk, gio, glib};

use crate::connection::{Check, Connection, Event, Target};
use crate::session_content::SessionContent;
use crate::settings::Settings;
use entanglement_server::clipboard as every;

/// (name given to entanglement-connect, name shown)
const DESKTOPS: [(&str, &str); 3] = [("", "Server's default"), ("gnome", "GNOME"), ("plasma", "KDE Plasma")];
/// Keys that can open the viewer's menu (name, X key symbol; 0 = none).
const MENU_KEYS: [(&str, u32); 7] =
    [("F8", 0xffc5), ("F9", 0xffc6), ("F10", 0xffc7), ("F11", 0xffc8), ("F12", 0xffc9), ("Pause", 0xff13), ("None", 0)];

/// The menu key's name as written in MENU_KEYS, whatever its case.
pub fn menu_key_name(name: &str) -> Option<&'static str> {
    MENU_KEYS.iter().map(|k| k.0).find(|k| k.eq_ignore_ascii_case(name))
}

fn menu_key_index(name: &str) -> usize {
    MENU_KEYS.iter().position(|k| k.0.eq_ignore_ascii_case(name)).unwrap_or(0)
}

/// Session scales: the setting's value and its label (the first one
/// follows this computer's screen).
const SCALES: [(&str, &str); 8] = [
    ("auto", "As on this computer"),
    ("100", "100 %"),
    ("125", "125 %"),
    ("150", "150 %"),
    ("175", "175 %"),
    ("200", "200 %"),
    ("250", "250 %"),
    ("300", "300 %"),
];

/// A session scale setting: "auto" or one of the percentages in SCALES
/// ("150", "150%").
pub fn scale_setting(text: &str) -> Option<String> {
    let t = text.trim().trim_end_matches('%').trim().to_ascii_lowercase();
    SCALES.iter().find(|k| k.0 == t).map(|k| k.0.to_string())
}

/// The scale of the screen `w` is on (fractional: 1.25, 1.5, 1.67…), in
/// screen pixels per window pixel.
fn device_scale(w: &impl IsA<gtk::Widget>) -> f64 {
    w.native()
        .and_then(|n| n.surface())
        .map(|s| s.scale())
        .filter(|s| *s > 0.0)
        .unwrap_or_else(|| w.scale_factor().max(1) as f64)
}

struct Login {
    window: adw::ApplicationWindow,
    server: adw::EntryRow,
    user: adw::EntryRow,
    desktop: adw::ComboRow,
    /// The desktops the Desktop row offers (DESKTOPS names): those the
    /// server can run, when it is known.
    desktop_ids: RefCell<Vec<&'static str>>,
    /// The gear in the Server field: what the server offers.
    info: gtk::Button,
    screen: adw::ComboRow,
    menu_key: adw::ComboRow,
    scale: adw::ComboRow,
    status: gtk::Label,
    spinner: gtk::Spinner,
    button: gtk::Button,
    fields: adw::PreferencesGroup,
}

struct Viewer {
    window: adw::ApplicationWindow,
    picture: gtk::Picture,
    popover: gtk::PopoverMenu,
    toasts: adw::ToastOverlay,
    /// The remote screen's size in pixels.
    size: Rc<Cell<(usize, usize)>>,
    /// The picture shown: the next one is built on it, so only the
    /// changed areas are uploaded to the graphics card.
    texture: RefCell<Option<gdk::Texture>>,
    /// The remote pointer's picture and hot spot, and the size it was
    /// last shown at (window pixels per session pixel).
    pointer: RefCell<Option<(gdk::Texture, i32, i32)>>,
    pointer_scale: Cell<f64>,
}

pub struct Ui {
    app: adw::Application,
    login: Login,
    conn: RefCell<Option<Rc<Connection>>>,
    /// A check of the server in progress ("Check Now").
    checking: RefCell<Option<Check>>,
    /// The server dialog while it is open, and its last check's outcome.
    server_dialog: RefCell<Option<adw::ToolbarView>>,
    check_said: RefCell<Option<String>>,
    tx: RefCell<Option<async_channel::Sender<Event>>>,
    viewer: RefCell<Option<Viewer>>,
    /// Which connection the events are for: older ones are ignored.
    id: Cell<u64>,
    /// The session size asked for, and whether the viewer starts full screen.
    asked: Cell<(i32, i32, bool)>,
    /// Passwords asked for this connection (a second one means the first
    /// was wrong).
    passwords: Cell<u32>,
    logging_out: Cell<bool>,
    /// The menu key of this connection (MENU_KEYS index).
    menu_key: Cell<usize>,
    /// The session's screen follows the window (menu, saved).
    resize_session: Cell<bool>,
    /// Play the session's sound.
    sound: Cell<bool>,
    /// Let the session use the microphone.
    microphone: Cell<bool>,
    /// The folder shared with the session, and whether only for reading.
    shared_folder: RefCell<Option<std::path::PathBuf>>,
    read_only: Cell<bool>,
    /// Copy and paste between the session and this computer.
    clipboard: Cell<bool>,
    /// Which copy this computer's clipboard has (goes up with each), and
    /// the last one this connection was told of.
    copy: Cell<u32>,
    copy_sent: Cell<u32>,
    /// The server refused to resize this session for good: stop asking.
    resize_refused: Cell<bool>,
    /// The server takes the keyboard layout; the one it was sent last.
    layout_offered: Cell<bool>,
    layout_sent: RefCell<Option<String>>,
    /// The session's scale in percent (0: as this computer's screen).
    scale: Cell<u16>,
    /// The server takes a scale for the session; the one it was sent last.
    scale_offered: Cell<bool>,
    scale_sent: Cell<u16>,
    /// The connection's quality as the server last said (None: not yet,
    /// or a server that does not tell), and its window while open.
    quality: Cell<Option<crate::quality::Quality>>,
    /// The picture quality (`rfb::PICTURE`'s name; menu, saved).
    picture: RefCell<String>,
    quality_rows: RefCell<Option<Vec<adw::ActionRow>>>,
}

pub fn start(app: &adw::Application, server: Option<String>, menu_key: Option<String>, h264: Option<String>, scale: Option<String>) {
    // Black around the remote screen when the window's shape differs.
    let css = gtk::CssProvider::new();
    // The title bar, when it comes back over the picture in full screen,
    // needs a background of its own.
    css.load_from_string(
        ".remote-screen { background-color: black; }
         .viewer-bar { background-color: @headerbar_bg_color; box-shadow: 0 1px 4px rgba(0, 0, 0, 0.35); }",
    );
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    let mut settings = Settings::load();
    if let Some(k) = menu_key {
        settings.menu_key = k;
    }
    if let Some(h) = h264 {
        settings.h264 = h;
    }
    crate::h264::choose(&settings.h264);
    crate::rfb::set_picture(&settings.picture);
    if let Some(s) = scale {
        settings.scale = s;
    }
    if let Some(s) = server {
        match s.split_once('@') {
            Some((u, h)) => {
                settings.user = u.into();
                settings.server = h.into();
            }
            None => settings.server = s,
        }
    }
    let ui = Rc::new(Ui {
        app: app.clone(),
        login: Login::build(app, &settings),
        conn: RefCell::new(None),
        checking: RefCell::new(None),
        server_dialog: RefCell::new(None),
        check_said: RefCell::new(None),
        tx: RefCell::new(None),
        viewer: RefCell::new(None),
        id: Cell::new(0),
        asked: Cell::new((0, 0, false)),
        passwords: Cell::new(0),
        logging_out: Cell::new(false),
        menu_key: Cell::new(0),
        resize_session: Cell::new(settings.resize_session),
        sound: Cell::new(settings.sound),
        microphone: Cell::new(settings.microphone),
        shared_folder: RefCell::new(Some(settings.shared_folder.clone()).filter(|f| !f.is_empty()).map(Into::into)),
        resize_refused: Cell::new(false),
        read_only: Cell::new(settings.read_only),
        clipboard: Cell::new(settings.clipboard),
        copy: Cell::new(1),
        copy_sent: Cell::new(0),
        layout_offered: Cell::new(false),
        scale: Cell::new(0),
        scale_offered: Cell::new(false),
        scale_sent: Cell::new(0),
        layout_sent: RefCell::new(None),
        quality: Cell::new(None),
        picture: RefCell::new(settings.picture.clone()),
        quality_rows: RefCell::new(None),
    });
    // The session's layout follows when this computer's changes.
    if let Some(kb) = crate::layout::keyboard() {
        let u = ui.clone();
        kb.connect_notify_local(Some("active-layout-index"), move |_, _| u.send_layout());
        let u = ui.clone();
        kb.connect_notify_local(Some("layout-names"), move |_, _| u.send_layout());
    }
    // The client's clipboard goes to the session while its window is the
    // active one (copies made in other applications meanwhile are sent
    // when it becomes active again).
    if let Some(display) = gdk::Display::default() {
        let u = ui.clone();
        display.clipboard().connect_changed(move |_| {
            u.copy.set(u.copy.get().wrapping_add(1));
            u.send_clipboard();
        });
    }
    let u = ui.clone();
    ui.login.button.connect_clicked(move |_| u.connect_clicked());
    let u = ui.clone();
    ui.login.info.connect_clicked(move |_| u.show_server_dialog());
    let supported = gio::SimpleAction::new("supported", None);
    let u = ui.clone();
    supported.connect_activate(move |_, _| u.show_server_dialog());
    ui.login.window.add_action(&supported);
    let u = ui.clone();
    ui.login.server.connect_changed(move |_| u.login.show_server_info());
    ui.login.show_server_info();
    for entry in [&ui.login.server, &ui.login.user] {
        let u = ui.clone();
        entry.connect_entry_activated(move |_| u.connect_clicked());
    }
    ui.login.window.present();
    if settings.server.is_empty() {
        ui.login.server.grab_focus();
    } else {
        ui.login.button.grab_focus();
    }
}

impl Login {
    fn build(app: &adw::Application, s: &Settings) -> Login {
        let window = adw::ApplicationWindow::builder().application(app).title("Entanglement").default_width(460).build();
        let view = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        let menu = gio::Menu::new();
        menu.append(Some("Supported Systems"), Some("win.supported"));
        menu.append(Some("About Entanglement"), Some("win.about"));
        header.pack_end(&gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&menu).tooltip_text("Main Menu").build());
        view.add_top_bar(&header);
        let about = gio::SimpleAction::new("about", None);
        let w = window.clone();
        about.connect_activate(move |_, _| show_about(&w));
        window.add_action(&about);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
        for m in ["top", "bottom", "start", "end"] {
            body.set_property(&format!("margin-{m}"), 24);
        }
        let title = gtk::Label::new(Some("Entanglement"));
        title.add_css_class("title-1");
        let sub = gtk::Label::new(Some("Your desktop on a server, over SSH"));
        sub.add_css_class("dim-label");
        body.append(&logo());
        body.append(&title);
        body.append(&sub);

        let fields = adw::PreferencesGroup::new();
        let server = adw::EntryRow::builder().title("Server").text(&s.server).build();
        let user_name = if s.user.is_empty() { std::env::var("USER").unwrap_or_default() } else { s.user.clone() };
        let user = adw::EntryRow::builder().title("User name").text(&user_name).build();
        let labels: Vec<&str> = DESKTOPS.iter().map(|d| d.1).collect();
        let desktop = adw::ComboRow::builder()
            .title("Desktop")
            .subtitle("For a new session")
            .subtitle_lines(0)
            .model(&gtk::StringList::new(&labels))
            .selected(DESKTOPS.iter().position(|d| d.0 == s.desktop).unwrap_or(0) as u32)
            .build();
        let info = gtk::Button::builder()
            .icon_name("emblem-system-symbolic")
            .valign(gtk::Align::Center)
            .tooltip_text("What this server offers, and the systems Entanglement supports")
            .css_classes(["flat"])
            .build();
        info.update_property(&[gtk::accessible::Property::Label("Server information")]);
        server.add_suffix(&info);
        let screen = adw::ComboRow::builder()
            .title("Screen")
            .model(&gtk::StringList::new(&["Window", "Full screen"]))
            .selected(s.full_screen as u32)
            .build();
        let keys: Vec<&str> = MENU_KEYS.iter().map(|k| k.0).collect();
        let menu_key = adw::ComboRow::builder()
            .title("Menu key")
            .subtitle("Opens the menu in the remote screen")
            .model(&gtk::StringList::new(&keys))
            .selected(menu_key_index(&s.menu_key) as u32)
            .build();
        fields.add(&server);
        fields.add(&user);
        fields.add(&desktop);
        fields.add(&screen);
        let scale_labels: Vec<&str> = SCALES.iter().map(|k| k.1).collect();
        let scale = adw::ComboRow::builder()
            .title("Session scale")
            .subtitle("The size of text and windows in the session")
            .model(&gtk::StringList::new(&scale_labels))
            .selected(SCALES.iter().position(|k| k.0 == s.scale).unwrap_or(0) as u32)
            .build();
        // The scale is under a gear in the Screen row; the row says it.
        let scale_list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        scale_list.append(&scale);
        let scale_box = gtk::Box::builder().margin_top(6).margin_bottom(6).margin_start(6).margin_end(6).width_request(340).build();
        scale_box.append(&scale_list);
        let screen_options = gtk::MenuButton::builder()
            .icon_name("emblem-system-symbolic")
            .valign(gtk::Align::Center)
            .tooltip_text("Session scale: the size of text and windows in the session")
            .css_classes(["flat"])
            .popover(&gtk::Popover::builder().child(&scale_box).build())
            .build();
        screen_options.update_property(&[gtk::accessible::Property::Label("Screen options")]);
        screen.add_suffix(&screen_options);
        let show_scale = {
            let screen = screen.clone();
            move |scale: &adw::ComboRow| {
                let label = SCALES[(scale.selected() as usize).min(SCALES.len() - 1)].1;
                screen.set_subtitle(&format!("Session scale: {label}"));
            }
        };
        show_scale(&scale);
        scale.connect_selected_notify(show_scale);
        fields.add(&menu_key);
        body.append(&fields);

        let button = gtk::Button::with_label("Connect");
        button.add_css_class("suggested-action");
        button.add_css_class("pill");
        button.set_halign(gtk::Align::Center);
        body.append(&button);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_halign(gtk::Align::Center);
        let spinner = gtk::Spinner::new();
        let status = gtk::Label::new(None);
        status.set_wrap(true);
        status.set_justify(gtk::Justification::Center);
        status.set_max_width_chars(50);
        row.append(&spinner);
        row.append(&status);
        body.append(&row);

        view.set_content(Some(&body));
        window.set_content(Some(&view));
        let desktop_ids = RefCell::new(DESKTOPS.iter().map(|d| d.0).collect());
        Login { window, server, user, desktop, desktop_ids, info, screen, menu_key, scale, status, spinner, button, fields }
    }

    /// Offers only the desktops the server in the Server field can run
    /// (as last checked), and which one is missing.
    fn show_server_info(&self) {
        let server = self.server.text().trim().to_string();
        let info = crate::settings::server_info(&server);
        let was = self.desktop_ids.borrow().get(self.desktop.selected() as usize).copied().unwrap_or("");
        let mut ids: Vec<&'static str> = vec![""];
        let mut notes: Vec<String> = Vec::new();
        let mut default_label = "Server's default".to_string();
        match &info {
            None => ids.extend(DESKTOPS.iter().skip(1).map(|d| d.0)),
            Some((i, _)) => {
                for (id, _) in DESKTOPS.iter().skip(1) {
                    let Ok(d) = entanglement_server::Desktop::parse(id) else { continue };
                    match i.desktop(d) {
                        // Why: in the server dialog (the Server row's gear).
                        Some(di) if !di.usable => notes.push(format!("{} is not available on this server", d.title())),
                        Some(_) => ids.push(id),
                        // Not in the report: offered, as before.
                        None => ids.push(id),
                    }
                }
                default_label = format!("Default ({})", i.default.title());
            }
        }
        let labels: Vec<String> = ids
            .iter()
            .map(|id| if id.is_empty() { default_label.clone() } else { DESKTOPS.iter().find(|d| d.0 == *id).map_or("", |d| d.1).to_string() })
            .collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        self.desktop.set_model(Some(&gtk::StringList::new(&labels)));
        self.desktop.set_selected(ids.iter().position(|id| *id == was).unwrap_or(0) as u32);
        *self.desktop_ids.borrow_mut() = ids;
        let mut sub = "For a new session".to_string();
        for n in notes {
            sub.push_str(&format!("\n{n}"));
        }
        self.desktop.set_subtitle(&glib::markup_escape_text(&sub));
    }

    fn busy(&self, busy: bool) {
        self.spinner.set_spinning(busy);
        self.spinner.set_visible(busy);
        self.fields.set_sensitive(!busy);
        self.button.set_label(if busy { "Cancel" } else { "Connect" });
        self.button.set_css_classes(if busy { &["pill"] } else { &["suggested-action", "pill"] });
    }
}

impl Ui {
    fn connect_clicked(self: &Rc<Self>) {
        if self.checking.borrow_mut().take().is_some() {
            self.login.busy(false);
            self.login.status.set_text("");
            return;
        }
        if let Some(c) = self.conn.borrow_mut().take() {
            // Cancel while connecting.
            c.close();
            self.login.busy(false);
            self.login.status.set_text("");
            return;
        }
        self.connect();
    }

    /// The server dialog (the gear in the Server field, or Supported
    /// Systems in the menu).
    fn show_server_dialog(self: &Rc<Self>) {
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        let dialog = adw::Dialog::builder().title("Server and Supported Systems").content_width(520).content_height(640).child(&view).build();
        let u = self.clone();
        dialog.connect_closed(move |_| {
            u.server_dialog.borrow_mut().take();
            u.check_said.borrow_mut().take();
        });
        *self.server_dialog.borrow_mut() = Some(view);
        self.refresh_server_dialog();
        dialog.present(Some(&self.login.window));
    }

    /// Fills the server dialog, when it is open: what the server in the
    /// Server field offers (as last checked, with Check Now), then the
    /// systems Entanglement supports (data/supported-systems.conf).
    fn refresh_server_dialog(self: &Rc<Self>) {
        let Some(view) = self.server_dialog.borrow().clone() else { return };
        let row = |title: &str, sub: &str| {
            let r = adw::ActionRow::builder().title(glib::markup_escape_text(title)).subtitle_lines(0).build();
            if !sub.is_empty() {
                r.set_subtitle(&glib::markup_escape_text(sub));
            }
            r
        };
        let page = adw::PreferencesPage::new();
        let server = self.login.server.text().trim().to_string();
        let checking = self.checking.borrow().is_some();
        let g = adw::PreferencesGroup::new();
        if server.is_empty() {
            g.set_title("This server");
            g.set_description(Some("Enter a server's name to see what it offers."));
        } else {
            g.set_title(&glib::markup_escape_text(&server));
            let check = gtk::Button::builder()
                .label(if checking { "Checking…" } else { "Check Now" })
                .valign(gtk::Align::Center)
                .tooltip_text("Ask the server now what it offers (logs in over SSH)")
                .sensitive(!checking && self.conn.borrow().is_none())
                .build();
            let u = self.clone();
            check.connect_clicked(move |_| u.check_clicked());
            g.set_header_suffix(Some(&check));
            let info = crate::settings::server_info(&server);
            let mut description = match &info {
                Some((_, checked)) => {
                    let when = glib::DateTime::from_unix_local(*checked).ok().and_then(|t| t.format("%e %b %Y, %H:%M").ok());
                    format!("As checked on {}.", when.map(|w| w.trim().to_string()).unwrap_or_default())
                }
                None => "Not checked yet: it is checked each time you connect, or now with Check Now.".into(),
            };
            if let Some(said) = &*self.check_said.borrow() {
                description = format!("{said}\n{description}");
            }
            g.set_description(Some(&glib::markup_escape_text(&description)));
            if let Some((i, _)) = info {
                g.add(&row("System", &i.system));
                g.add(&row("Entanglement", &i.version));
                for d in &i.desktops {
                    let state = match (d.usable, d.version.is_empty()) {
                        (true, true) => "Can be used".to_string(),
                        (true, false) => format!("Can be used ({})", d.version),
                        (false, _) => "Cannot be used".to_string(),
                    };
                    let sub = if d.note.is_empty() { state } else { format!("{state}: {}", d.note) };
                    g.add(&row(d.desktop.title(), &sub));
                }
                g.add(&row("Default desktop", i.default.title()));
                g.add(&row(
                    "H.264 video",
                    match i.h264.as_str() {
                        "yes" => "Yes",
                        "maybe" => "If the server's graphics hardware can encode it",
                        _ => "No: still pictures (ZRLE) only, heavier on slow links",
                    },
                ));
                let web = if i.web_port == 0 { "Off".to_string() } else { format!("On, port {}", i.web_port) };
                g.add(&row("Web access", &web));
            }
        }
        page.add(&g);
        for (title, items) in entanglement_server::systems::Supported::get().0 {
            let g = adw::PreferencesGroup::builder().title(glib::markup_escape_text(&title)).build();
            for (name, details) in items {
                g.add(&row(&name, &details));
            }
            page.add(&g);
        }
        view.set_content(Some(&page));
    }

    /// Asks the server what it offers (its own ssh login).
    fn check_clicked(self: &Rc<Self>) {
        if self.conn.borrow().is_some() || self.checking.borrow().is_some() {
            return;
        }
        let l = &self.login;
        let server = l.server.text().trim().to_string();
        if server.is_empty() {
            return;
        }
        let (tx, rx) = async_channel::unbounded();
        let id = self.id.get() + 1;
        self.id.set(id);
        match Check::start(Target { server, user: l.user.text().trim().to_string() }, tx) {
            Ok(c) => *self.checking.borrow_mut() = Some(c),
            Err(e) => {
                *self.check_said.borrow_mut() = Some(format!("{e:#}"));
                self.refresh_server_dialog();
                return;
            }
        }
        self.passwords.set(0);
        *self.check_said.borrow_mut() = None;
        l.busy(true);
        l.status.set_text("Checking the server…");
        self.refresh_server_dialog();
        let ui = self.clone();
        glib::spawn_future_local(async move {
            while let Ok(ev) = rx.recv().await {
                ui.event(id, ev);
            }
        });
    }

    /// The session size to ask for: the screen the login window is on,
    /// all of it for full screen, or a large window.
    fn session_size(&self, full: bool) -> (i32, i32) {
        let display = gdk::Display::default().expect("a display");
        let monitor = self
            .login
            .window
            .surface()
            .and_then(|s| display.monitor_at_surface(&s))
            .or_else(|| display.monitors().item(0).and_downcast::<gdk::Monitor>());
        // The monitor's own (fractional) scale: its size in screen pixels.
        let (mw, mh, scale) = monitor.map(|m| (m.geometry().width(), m.geometry().height(), m.scale())).unwrap_or((1280, 800, 1.0));
        let px = |n: i32| (n as f64 * scale).round() as i32;
        let (w, h) = if full {
            (px(mw), px(mh))
        } else {
            // Room for the desktop's panels and the window's title bar.
            (px(mw * 9 / 10) / 8 * 8, px(mh * 9 / 10 - 50) / 8 * 8)
        };
        (w.max(320), h.max(200))
    }

    fn connect(self: &Rc<Self>) {
        let l = &self.login;
        let server = l.server.text().trim().to_string();
        if server.is_empty() {
            l.status.set_text("Enter the server's name.");
            l.server.grab_focus();
            return;
        }
        let user = l.user.text().trim().to_string();
        let desktop = l.desktop_ids.borrow().get(l.desktop.selected() as usize).copied().unwrap_or("");
        let full = l.screen.selected() == 1;
        let (w, h) = self.session_size(full);
        self.asked.set((w, h, full));
        let mut args = vec!["--size".to_string(), format!("{w}x{h}")];
        if !desktop.is_empty() {
            args.extend(["--desktop".to_string(), desktop.to_string()]);
        }
        let (tx, rx) = async_channel::unbounded();
        let id = self.id.get() + 1;
        self.id.set(id);
        match Connection::start(
            Target { server: server.clone(), user: user.clone() },
            &args,
            self.sound.get(),
            self.microphone.get(),
            self.shared_folder.borrow().clone(),
            self.read_only.get(),
            tx.clone(),
        ) {
            Ok(c) => *self.conn.borrow_mut() = Some(Rc::new(c)),
            Err(e) => {
                l.status.set_text(&format!("{e:#}"));
                return;
            }
        }
        *self.tx.borrow_mut() = Some(tx);
        self.passwords.set(0);
        self.logging_out.set(false);
        let key = (l.menu_key.selected() as usize).min(MENU_KEYS.len() - 1);
        self.menu_key.set(key);
        let scale = SCALES[(l.scale.selected() as usize).min(SCALES.len() - 1)].0;
        self.scale.set(scale.parse().unwrap_or(0));
        Settings {
            server,
            user,
            desktop: desktop.into(),
            full_screen: full,
            menu_key: MENU_KEYS[key].0.into(),
            resize_session: self.resize_session.get(),
            sound: self.sound.get(),
            microphone: self.microphone.get(),
            shared_folder: self.shared_folder.borrow().as_ref().map(|f| f.display().to_string()).unwrap_or_default(),
            read_only: self.read_only.get(),
            clipboard: self.clipboard.get(),
            h264: crate::h264::choice().into(),
            scale: scale.into(),
            picture: self.picture.borrow().clone(),
        }
        .save();
        self.resize_refused.set(false);
        self.layout_offered.set(false);
        self.scale_offered.set(false);
        self.scale_sent.set(0);
        self.layout_sent.replace(None);
        l.busy(true);
        l.status.set_text("Connecting…");
        let ui = self.clone();
        glib::spawn_future_local(async move {
            while let Ok(ev) = rx.recv().await {
                ui.event(id, ev);
            }
        });
    }

    fn event(self: &Rc<Self>, id: u64, ev: Event) {
        let current = id == self.id.get();
        match ev {
            Event::Ask { reply, .. } if !current => {
                let _ = reply.send(None);
            }
            Event::Ask { prompt, confirm, reply } => self.ask(&prompt, confirm, reply),
            _ if !current => {}
            Event::Status(s) => match &*self.viewer.borrow() {
                Some(v) if s.starts_with("Could not log out") => {
                    self.logging_out.set(false);
                    v.toasts.add_toast(adw::Toast::new(&s));
                }
                Some(v) => v.toasts.add_toast(adw::Toast::new(&s)),
                None => self.login.status.set_text(&s),
            },
            Event::Ready { name } => {
                self.show_viewer(&name);
                // What the server offers, kept for the login window.
                if let (Some(c), Some(tx)) = (&*self.conn.borrow(), &*self.tx.borrow()) {
                    c.check_server(tx.clone());
                }
            }
            Event::ServerInfo { server, result } => {
                let asked = self.checking.borrow_mut().take().is_some();
                if let Ok(report) = &result {
                    crate::settings::save_server_info(&server, report);
                    self.login.show_server_info();
                }
                if asked {
                    self.login.busy(false);
                    self.login.status.set_text("");
                    *self.check_said.borrow_mut() = result.err().map(|e| format!("Could not check the server: {e}"));
                }
                self.refresh_server_dialog();
            }
            Event::Folder(r) => {
                if let Some(v) = &*self.viewer.borrow() {
                    let text = match r {
                        Ok(path) => format!("Your shared folder is at {path} in the session."),
                        Err(why) => format!("The folder is not shared: {why}"),
                    };
                    v.toasts.add_toast(adw::Toast::builder().title(text).timeout(6).build());
                }
            }
            Event::ResizeRefused(status) => {
                // 1: this server does not resize sessions (Plasma, so far).
                if status == 1 && !self.resize_refused.replace(true)
                    && let Some(v) = &*self.viewer.borrow()
                {
                    v.toasts.add_toast(adw::Toast::new("This session keeps its screen size: the picture is scaled to fit the window."));
                }
            }
            Event::Update => {
                if let (Some(v), Some(c)) = (&*self.viewer.borrow(), &*self.conn.borrow()) {
                    v.refresh(c);
                }
            }
            Event::Clipboard { text, formats, offer, peer } => {
                if !self.clipboard.get() {
                    return;
                }
                if let Some(v) = &*self.viewer.borrow() {
                    let cb = v.window.clipboard();
                    match text {
                        Some(t) if formats == every::TEXT => cb.set_text(&t),
                        text => {
                            if let Err(e) = cb.set_content(Some(&SessionContent::new(peer, offer, formats, text))) {
                                eprintln!("clipboard: {e}");
                            }
                        }
                    }
                }
            }
            Event::ClipboardWanted { copy, format, reply } => {
                // Only what the session was told of: not what was copied
                // since, in another application.
                let cb = self.viewer.borrow().as_ref().map(|v| v.window.clipboard());
                if let Some(cb) = cb.filter(|cb| self.clipboard.get() && copy == self.copy.get() && !cb.is_local()) {
                    let ui = self.clone();
                    glib::spawn_future_local(async move {
                        let data = crate::session_content::read(&cb, format).await;
                        let _ = reply.send(data.filter(|_| copy == ui.copy.get()));
                    });
                }
            }
            Event::Cursor(c) => {
                if let Some(v) = &*self.viewer.borrow() {
                    v.set_cursor(&c);
                }
            }
            Event::LayoutOffered => {
                self.layout_offered.set(true);
                self.send_layout();
            }
            // The viewer's tick sends it (it knows the screen's scale).
            Event::ScaleOffered => self.scale_offered.set(true),
            Event::Quality(q) => {
                self.quality.set(Some(q));
                self.show_quality();
            }
            Event::Bell => {
                if let Some(v) = &*self.viewer.borrow() {
                    v.picture.error_bell();
                }
            }
            Event::Closed(reason) => {
                self.conn.borrow_mut().take();
                self.close_viewer(true);
                self.login.busy(false);
                if self.logging_out.get() {
                    self.login.status.set_text("You have logged out.");
                } else if let Some(r) = reason {
                    self.login.status.set_text(&r);
                }
                self.login.window.present();
            }
        }
    }

    /// Tells the server this computer's keyboard layout (when it takes it
    /// and it changed).
    fn send_layout(&self) {
        if !self.layout_offered.get() {
            return;
        }
        let Some(code) = crate::layout::current() else { return };
        if self.layout_sent.borrow().as_deref() == Some(code.as_str()) {
            return;
        }
        if let Some(c) = &*self.conn.borrow() {
            c.set_layout(&code);
            self.layout_sent.replace(Some(code));
        }
    }

    /// Shows ssh's question in the window in front.
    fn ask(self: &Rc<Self>, prompt: &str, confirm: bool, reply: mpsc::Sender<Option<String>>) {
        let parent: gtk::Widget = match &*self.viewer.borrow() {
            Some(v) => v.window.clone().upcast(),
            None => self.login.window.clone().upcast(),
        };
        let new_host = prompt.contains("authenticity of host");
        let heading = if new_host {
            "Unknown server"
        } else if confirm {
            "Confirm"
        } else {
            "Password"
        };
        let body = if new_host {
            // ssh's own question is about typing yes or no.
            let text = prompt.split("Are you sure you want to continue connecting").next().unwrap_or(prompt).trim_end();
            format!("{text}\n\nTrust it only if this is the server's fingerprint (its administrator can tell you). It is remembered for the next connections.")
        } else if !confirm {
            let n = self.passwords.get();
            self.passwords.set(n + 1);
            if n > 0 { format!("That was not accepted: try again.\n\n{prompt}") } else { prompt.to_string() }
        } else {
            prompt.to_string()
        };
        let dlg = adw::AlertDialog::new(Some(heading), Some(&body));
        dlg.add_response("cancel", "Cancel");
        dlg.add_response("ok", if new_host { "Trust and connect" } else if confirm { "Yes" } else { "Log in" });
        dlg.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        dlg.set_default_response(Some("ok"));
        dlg.set_close_response("cancel");
        let entry = gtk::PasswordEntry::new();
        if !confirm {
            entry.set_show_peek_icon(true);
            entry.set_activates_default(true);
            dlg.set_extra_child(Some(&entry));
        }
        let reply = Cell::new(Some(reply));
        let answer_yes = prompt.contains("(yes/no");
        let e = entry.clone();
        dlg.connect_response(None, move |_, r| {
            let answer = match (r, confirm) {
                ("ok", true) => Some(if answer_yes { "yes".to_string() } else { String::new() }),
                ("ok", false) => Some(e.text().to_string()),
                _ => None,
            };
            if let Some(reply) = reply.take() {
                let _ = reply.send(answer);
            }
        });
        dlg.present(Some(&parent));
        if !confirm {
            entry.grab_focus();
        }
    }

    /// Shares `folder` with the session (and from now on), or stops.
    fn share_folder(&self, folder: Option<std::path::PathBuf>) {
        let mut s = Settings::load();
        s.shared_folder = folder.as_ref().map(|f| f.display().to_string()).unwrap_or_default();
        s.save();
        *self.shared_folder.borrow_mut() = folder.clone();
        let (Some(c), Some(tx)) = (self.conn.borrow().clone(), self.tx.borrow().clone()) else { return };
        let sharing = folder.is_some();
        c.set_folder(folder, &tx);
        if let Some(v) = &*self.viewer.borrow() {
            if !sharing {
                v.toasts.add_toast(adw::Toast::new("The folder is no longer shared."));
            } else if !c.can_share() {
                v.toasts.add_toast(adw::Toast::new("This server does not take shared folders (turned off, or sshfs is missing)."));
            }
        }
    }

    fn disconnect(self: &Rc<Self>) {
        if let Some(c) = self.conn.borrow_mut().take() {
            c.close();
        }
        self.close_viewer(true);
        self.login.busy(false);
        self.login.status.set_text("Disconnected. Your session goes on on the server: connect again to return to it.");
        self.login.window.present();
    }

    /// Sends the client's clipboard to the session if the viewer is the
    /// active window: its text, and word of the other formats there are.
    fn send_clipboard(&self) {
        let Some(window) = self.viewer.borrow().as_ref().map(|v| v.window.clone()) else { return };
        let Some(conn) = self.conn.borrow().clone() else { return };
        let cb = window.clipboard();
        // Set from the session's text.
        if !window.is_active() || cb.is_local() || !self.clipboard.get() {
            return;
        }
        let copy = self.copy.get();
        let formats = crate::session_content::formats(&cb);
        if self.copy_sent.replace(copy) == copy || formats == 0 {
            return;
        }
        if formats & every::TEXT == 0 {
            return conn.copy(copy, None, formats);
        }
        cb.read_text_async(gio::Cancellable::NONE, move |r| {
            conn.copy(copy, r.ok().flatten().map(|t| t.to_string()), formats);
        });
    }

    /// The connection is over: of what the session copied, this computer's
    /// clipboard keeps the text and what has been fetched.
    fn keep_copied(&self, cb: &gdk::Clipboard) {
        if let Some(c) = cb.content().and_downcast::<SessionContent>() {
            let _ = cb.set_content(c.kept().as_ref());
        }
    }

    fn close_viewer(&self, destroy: bool) {
        // (Taken first: changing the clipboard below looks for the viewer.)
        let viewer = self.viewer.borrow_mut().take();
        if let Some(v) = viewer {
            self.copy_sent.set(0);
            self.keep_copied(&v.window.clipboard());
            v.popover.unparent();
            if destroy {
                v.window.destroy();
            }
        }
    }

    /// The connection's quality, in its window if that is open.
    fn show_quality(&self) {
        let rows = self.quality_rows.borrow();
        let Some(rows) = &*rows else { return };
        let set = |row: &adw::ActionRow, title: &str, value: &str| {
            row.set_title(&glib::markup_escape_text(title));
            row.set_subtitle(&glib::markup_escape_text(value));
        };
        match self.quality.get() {
            Some(q) => {
                let (word, meaning) = q.verdict();
                set(&rows[0], word, meaning);
                for (row, (title, value)) in rows[1..].iter().zip(q.rows()) {
                    row.set_visible(true);
                    set(row, title, &value);
                }
            }
            None => {
                set(&rows[0], "Not measured", "This server does not measure connections: that needs Entanglement 0.1.11 or newer on the server.");
                rows[1..].iter().for_each(|r| r.set_visible(false));
            }
        }
    }

    fn open_quality(self: &Rc<Self>, parent: &adw::ApplicationWindow) {
        let group = adw::PreferencesGroup::builder()
            .description("Measured by the server every second: the round trip is how long it takes for what you do to reach the session and its answer to come back.")
            .build();
        let rows: Vec<adw::ActionRow> = (0..5).map(|_| adw::ActionRow::builder().subtitle_lines(0).build()).collect();
        rows[1..].iter().for_each(|r| r.add_css_class("property"));
        rows.iter().for_each(|r| group.add(r));
        let page = adw::PreferencesPage::new();
        page.add(&group);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&page));
        let dialog = adw::Dialog::builder().title("Connection Quality").content_width(440).child(&view).build();
        *self.quality_rows.borrow_mut() = Some(rows);
        self.show_quality();
        let ui = self.clone();
        dialog.connect_closed(move |_| {
            ui.quality_rows.borrow_mut().take();
        });
        dialog.present(Some(parent));
    }

    fn show_viewer(self: &Rc<Self>, name: &str) {
        let Some(conn) = self.conn.borrow().clone() else { return };
        self.quality.set(None);
        let (w, h, full) = self.asked.get();
        let scale = device_scale(&self.login.window);
        let window = adw::ApplicationWindow::builder()
            .application(&self.app)
            .title(name)
            .default_width((w as f64 / scale).round() as i32)
            .default_height((h as f64 / scale).round() as i32 + 46)
            .build();
        let picture = gtk::Picture::new();
        // Smaller than the window: shown as it is (sharp), not stretched.
        picture.set_content_fit(gtk::ContentFit::ScaleDown);
        picture.set_can_shrink(true);
        picture.set_focusable(true);
        picture.set_hexpand(true);
        picture.set_vexpand(true);
        // The remote pointer's picture replaces this one once the server
        // sends it.
        picture.set_cursor_from_name(Some("default"));

        let (key_name, key_sym) = MENU_KEYS[self.menu_key.get()];
        let menu = gio::Menu::new();
        menu.append(Some("Full Screen"), Some("win.fullscreen"));
        menu.append(Some("Resize Session with Window"), Some("win.resize-session"));
        menu.append(Some("Play Sound"), Some("win.sound"));
        menu.append(Some("Use Microphone"), Some("win.microphone"));
        menu.append(Some("Share Clipboard"), Some("win.clipboard"));
        let levels = gio::Menu::new();
        for (name, label, _) in crate::rfb::PICTURE {
            levels.append(Some(label), Some(&format!("win.picture::{name}")));
        }
        menu.append_submenu(Some("Picture Quality"), &levels);
        menu.append(Some("Connection Quality"), Some("win.quality"));
        if key_sym != 0 {
            menu.append(Some(&format!("Send {key_name}")), Some("win.send-menu-key"));
        }
        let folders = gio::Menu::new();
        folders.append(Some("Share a Folder…"), Some("win.share-folder"));
        folders.append(Some("Stop Sharing the Folder"), Some("win.unshare-folder"));
        folders.append(Some("Read-Only"), Some("win.read-only"));
        menu.append_section(None, &folders);
        let end = gio::Menu::new();
        end.append(Some("Disconnect"), Some("win.disconnect"));
        end.append(Some("Log Out of the Session…"), Some("win.logout"));
        menu.append_section(None, &end);

        let header = adw::HeaderBar::new();
        header.add_css_class("viewer-bar");
        let hint = if key_sym != 0 { format!("{key_name}: menu") } else { String::new() };
        header.set_title_widget(Some(&adw::WindowTitle::new(name, &hint)));
        let tip = if key_sym != 0 { format!("Menu ({key_name})") } else { "Menu".to_string() };
        let menu_button = gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&menu).tooltip_text(&tip).build();
        menu_button.set_focus_on_click(false);
        let fs_button = gtk::Button::builder().icon_name("view-fullscreen-symbolic").action_name("win.fullscreen").tooltip_text("Full screen").build();
        fs_button.set_focus_on_click(false);
        header.pack_end(&menu_button);
        header.pack_end(&fs_button);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&picture));
        toasts.add_css_class("remote-screen");
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&toasts));
        window.set_content(Some(&toolbar));

        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(&picture);
        popover.set_has_arrow(false);

        let size = Rc::new(Cell::new((0usize, 0usize)));
        self.actions(&window, &conn, key_sym);
        input(&picture, &popover, &window, &conn, &size, key_sym);
        top_edge(&picture, &window, &toolbar, &header, &menu_button);
        self.follow_size(&picture, &conn);

        {
            let (toolbar, fs_button) = (toolbar.clone(), fs_button.clone());
            window.connect_fullscreened_notify(move |w| {
                let fs = w.is_fullscreen();
                // Full screen, the title bar is hidden and comes back over
                // the picture (which keeps its size) at the top edge.
                toolbar.set_extend_content_to_top_edge(fs);
                toolbar.set_reveal_top_bars(!fs);
                fs_button.set_icon_name(if fs { "view-restore-symbolic" } else { "view-fullscreen-symbolic" });
                fs_button.set_tooltip_text(Some(if fs { "Leave full screen" } else { "Full screen" }));
                // Full screen, the desktop's own shortcuts (Super, Alt+Tab)
                // go to the remote desktop.
                if let Some(top) = w.surface().and_downcast::<gdk::Toplevel>() {
                    if fs {
                        top.inhibit_system_shortcuts(None::<&gdk::Event>);
                    } else {
                        top.restore_system_shortcuts();
                    }
                }
            });
        }
        {
            let ui = self.clone();
            window.connect_close_request(move |_| {
                ui.close_viewer(false);
                ui.disconnect();
                glib::Propagation::Proceed
            });
        }

        let u = self.clone();
        window.connect_is_active_notify(move |w| {
            if w.is_active() {
                u.send_clipboard();
            }
        });
        let v = Viewer {
            window: window.clone(),
            picture: picture.clone(),
            popover,
            toasts,
            size,
            texture: RefCell::new(None),
            pointer: RefCell::new(None),
            pointer_scale: Cell::new(0.0),
        };
        v.refresh(&conn);
        *self.viewer.borrow_mut() = Some(v);
        if full {
            window.fullscreen();
        }
        window.present();
        picture.grab_focus();
        self.login.window.set_visible(false);
    }

    fn actions(self: &Rc<Self>, window: &adw::ApplicationWindow, conn: &Rc<Connection>, menu_key: u32) {
        let a = gio::SimpleAction::new("fullscreen", None);
        let w = window.clone();
        a.connect_activate(move |_, _| {
            if w.is_fullscreen() {
                w.unfullscreen();
            } else {
                w.fullscreen();
            }
        });
        window.add_action(&a);

        let a = gio::SimpleAction::new_stateful("picture", Some(glib::VariantTy::STRING), &self.picture.borrow().to_variant());
        let ui = self.clone();
        a.connect_activate(move |a, v| {
            let Some(name) = v.and_then(|v| v.get::<String>()) else { return };
            a.set_state(&name.to_variant());
            if let Some(c) = &*ui.conn.borrow() {
                c.set_picture(&name);
            }
            *ui.picture.borrow_mut() = name.clone();
            let mut s = Settings::load();
            s.picture = name;
            s.save();
        });
        window.add_action(&a);

        let a = gio::SimpleAction::new("quality", None);
        let (ui, w) = (self.clone(), window.clone());
        a.connect_activate(move |_, _| ui.open_quality(&w));
        window.add_action(&a);

        let a = gio::SimpleAction::new("send-menu-key", None);
        let c = conn.clone();
        a.connect_activate(move |_, _| {
            c.key(menu_key, true);
            c.key(menu_key, false);
        });
        window.add_action(&a);

        let a = gio::SimpleAction::new_stateful("resize-session", None, &self.resize_session.get().to_variant());
        let ui = self.clone();
        a.connect_activate(move |a, _| {
            let on = !ui.resize_session.get();
            ui.resize_session.set(on);
            a.set_state(&on.to_variant());
            let mut s = Settings::load();
            s.resize_session = on;
            s.save();
        });
        window.add_action(&a);

        let a = gio::SimpleAction::new_stateful("sound", None, &self.sound.get().to_variant());
        let ui = self.clone();
        a.connect_activate(move |a, _| {
            let on = !ui.sound.get();
            ui.sound.set(on);
            a.set_state(&on.to_variant());
            if let Some(c) = &*ui.conn.borrow() {
                c.set_sound(on);
            }
            let mut s = Settings::load();
            s.sound = on;
            s.save();
        });
        window.add_action(&a);

        let a = gio::SimpleAction::new_stateful("microphone", None, &self.microphone.get().to_variant());
        let ui = self.clone();
        a.connect_activate(move |a, _| {
            let on = !ui.microphone.get();
            ui.microphone.set(on);
            a.set_state(&on.to_variant());
            if let Some(c) = &*ui.conn.borrow() {
                c.set_mic(on);
            }
            let mut s = Settings::load();
            s.microphone = on;
            s.save();
        });
        window.add_action(&a);

        let a = gio::SimpleAction::new_stateful("clipboard", None, &self.clipboard.get().to_variant());
        let ui = self.clone();
        a.connect_activate(move |a, _| {
            let on = !ui.clipboard.get();
            ui.clipboard.set(on);
            a.set_state(&on.to_variant());
            let mut s = Settings::load();
            s.clipboard = on;
            s.save();
            // What this computer copied meanwhile goes now.
            ui.send_clipboard();
        });
        window.add_action(&a);

        let a = gio::SimpleAction::new_stateful("read-only", None, &self.read_only.get().to_variant());
        let ui = self.clone();
        a.connect_activate(move |a, _| {
            let on = !ui.read_only.get();
            ui.read_only.set(on);
            a.set_state(&on.to_variant());
            let mut s = Settings::load();
            s.read_only = on;
            s.save();
            if let (Some(c), Some(tx)) = (ui.conn.borrow().clone(), ui.tx.borrow().clone()) {
                c.set_read_only(on, &tx);
            }
        });
        window.add_action(&a);

        let unshare = gio::SimpleAction::new("unshare-folder", None);
        unshare.set_enabled(self.shared_folder.borrow().is_some());
        let a = gio::SimpleAction::new("share-folder", None);
        let (ui, w, un) = (self.clone(), window.clone(), unshare.clone());
        a.connect_activate(move |_, _| {
            let dialog = gtk::FileDialog::builder().title("Share a Folder with the Session").modal(true).build();
            if let Some(f) = &*ui.shared_folder.borrow() {
                dialog.set_initial_folder(Some(&gio::File::for_path(f)));
            }
            let (ui, un) = (ui.clone(), un.clone());
            dialog.select_folder(Some(&w), gio::Cancellable::NONE, move |r| {
                let Some(path) = r.ok().and_then(|f| f.path()) else { return };
                ui.share_folder(Some(path));
                un.set_enabled(true);
            });
        });
        window.add_action(&a);
        let ui = self.clone();
        unshare.connect_activate(move |a, _| {
            ui.share_folder(None);
            a.set_enabled(false);
        });
        window.add_action(&unshare);

        let a = gio::SimpleAction::new("disconnect", None);
        let ui = self.clone();
        a.connect_activate(move |_, _| ui.disconnect());
        window.add_action(&a);

        let a = gio::SimpleAction::new("logout", None);
        let (ui, c, w) = (self.clone(), conn.clone(), window.clone());
        a.connect_activate(move |_, _| {
            let dlg = adw::AlertDialog::new(
                Some("Log out of the session?"),
                Some("The desktop on the server ends, with the programs running in it. Unsaved work is lost."),
            );
            dlg.add_response("cancel", "Cancel");
            dlg.add_response("logout", "Log Out");
            dlg.set_response_appearance("logout", adw::ResponseAppearance::Destructive);
            dlg.set_close_response("cancel");
            let (ui, c) = (ui.clone(), c.clone());
            dlg.connect_response(Some("logout"), move |_, _| {
                if let Some(tx) = ui.tx.borrow().clone() {
                    ui.logging_out.set(true);
                    c.end_session(tx);
                }
            });
            dlg.present(Some(&w));
        });
        window.add_action(&a);
    }
}

impl Ui {
    /// Asks the server for the picture's size (in screen pixels) once the
    /// window has kept a new size for a moment, so dragging its edge does
    /// not resize the session many times.
    fn follow_size(self: &Rc<Self>, picture: &gtk::Picture, conn: &Rc<Connection>) {
        const SETTLE: std::time::Duration = std::time::Duration::from_millis(400);
        let ui = Rc::downgrade(self);
        let conn = Rc::downgrade(conn);
        let seen = Cell::new(((0, 0), std::time::Instant::now()));
        let asked = Cell::new((0usize, 0usize));
        picture.add_tick_callback(move |p, _| {
            let (Some(ui), Some(conn)) = (ui.upgrade(), conn.upgrade()) else { return glib::ControlFlow::Break };
            if let Some(v) = &*ui.viewer.borrow() {
                v.pointer_follow();
            }
            // Screen pixels: the window's size times the screen's own
            // (maybe fractional) scale.
            let scale = device_scale(p);
            let px = |n: i32| (n.max(0) as f64 * scale).round() as usize;
            let want = (px(p.width()).clamp(320, 8192), px(p.height()).clamp(200, 8192));
            // The session's scale: as this screen's, or as chosen. Sent
            // when it changes (the window moved to another screen).
            if ui.scale_offered.get() {
                let pct = match ui.scale.get() {
                    0 => (scale * 100.0).round().clamp(100.0, 400.0) as u16,
                    p => p,
                };
                if pct != ui.scale_sent.get() {
                    ui.scale_sent.set(pct);
                    if trace() {
                        eprintln!("session scale {pct} % (this screen {} %)", (scale * 1000.0).round() / 10.0);
                    }
                    conn.set_scale(pct);
                }
            }
            if p.width() <= 0 || p.height() <= 0 {
                return glib::ControlFlow::Continue;
            }
            let (last, since) = seen.get();
            if want != last {
                seen.set((want, std::time::Instant::now()));
                return glib::ControlFlow::Continue;
            }
            if since.elapsed() >= SETTLE
                && want != asked.get()
                && ui.resize_session.get()
                && !ui.resize_refused.get()
                && conn.can_resize()
                && want != conn.size()
            {
                asked.set(want);
                if trace() {
                    eprintln!("asking for a {}×{} screen", want.0, want.1);
                }
                conn.request_size(want.0 as u16, want.1 as u16);
            }
            glib::ControlFlow::Continue
        });
    }
}

/// The About dialog: the logo (the app icon), version and licence.
fn show_about(parent: &impl IsA<gtk::Widget>) {
    let about = adw::AboutDialog::builder()
        .application_icon("io.github.dowdle.Entanglement")
        .application_name("Entanglement")
        .version(env!("CARGO_PKG_VERSION"))
        .comments("Your own GNOME or KDE Plasma desktop on a server, over SSH: disconnect, and pick up the same session later from anywhere.")
        .developer_name("The Entanglement developers")
        .license_type(gtk::License::Gpl30)
        .build();
    about.present(Some(parent));
}

/// The logo, 72 pixels: from the icon theme (installed with the client),
/// else the copy built in (running from the source tree; a PNG at twice the
/// size, since GTK itself reads no SVG).
fn logo() -> gtk::Image {
    const NAME: &str = "io.github.dowdle.Entanglement";
    let themed = gdk::Display::default().is_some_and(|d| gtk::IconTheme::for_display(&d).has_icon(NAME));
    // Decoration: the title below it says the name.
    let b = gtk::Image::builder().pixel_size(72).accessible_role(gtk::AccessibleRole::Presentation);
    if !themed {
        let png = glib::Bytes::from_static(include_bytes!("../logo-144.png"));
        if let Ok(t) = gdk::Texture::from_bytes(&png) {
            return b.paintable(&t).build();
        }
    }
    b.icon_name(NAME).build()
}

impl Viewer {
    /// Shows the remote pointer's picture as the pointer over the screen.
    fn set_cursor(&self, c: &crate::rfb::PointerShape) {
        if trace() {
            eprintln!("pointer picture {}×{}, hot spot {},{}", c.width, c.height, c.hot_x, c.hot_y);
        }
        if c.width == 0 || c.height == 0 || c.rgba.chunks(4).all(|p| p[3] == 0) {
            self.pointer.replace(None);
            self.picture.set_cursor_from_name(Some("none"));
            return;
        }
        let bytes = glib::Bytes::from(&c.rgba[..]);
        let texture = gdk::MemoryTexture::new(
            c.width as i32,
            c.height as i32,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &bytes,
            c.width * 4,
        );
        self.pointer.replace(Some((texture.upcast(), c.hot_x as i32, c.hot_y as i32)));
        self.pointer_scale.set(0.0);
        self.pointer_follow();
    }

    /// Window pixels per session pixel: the session's pixels are screen
    /// pixels (1/scale of a window pixel on a HiDPI screen), fewer when
    /// the picture is scaled down to fit the window.
    fn pointer_scale(&self) -> f64 {
        let (sw, sh) = self.size.get();
        let scale = device_scale(&self.picture);
        let (pw, ph) = (self.picture.width(), self.picture.height());
        let mut k = 1.0 / scale;
        if sw > 0 && sh > 0 && pw > 0 && ph > 0 {
            k = k.min(pw as f64 / sw as f64).min(ph as f64 / sh as f64);
        }
        k
    }

    /// Shows the remote pointer at the remote screen's scale (again, when
    /// that changed).
    fn pointer_follow(&self) {
        let k = self.pointer_scale();
        if (k - self.pointer_scale.get()).abs() < 0.01 {
            return;
        }
        self.pointer_scale.set(k);
        let Some((texture, hx, hy)) = self.pointer.borrow().clone() else { return };
        let size = |n: i32| ((n as f64 * k).round() as i32).max(1);
        let (w, h, hx, hy) = (size(texture.width()), size(texture.height()), (hx as f64 * k) as i32, (hy as f64 * k) as i32);
        if trace() {
            eprintln!("pointer shown at {w}×{h} window pixels ({k:.2} per session pixel)");
        }
        // The picture as it is, with the size it covers in window pixels
        // (GTK scales it to the screen).
        let cursor = gdk::Cursor::from_callback(
            move |_, _, _, cw, ch, chx, chy| {
                (*cw, *ch, *chx, *chy) = (w, h, hx, hy);
                // GTK takes the returned texture's reference (transfer
                // full), but gdk4 0.9's binding hands it over without one
                // and drops ours: give GTK a reference of its own, or the
                // texture is freed twice (a crash when the pointer
                // picture changes on a scaled screen).
                std::mem::forget(texture.clone());
                texture.clone()
            },
            None,
        );
        self.picture.set_cursor(cursor.as_ref());
    }

    fn refresh(&self, conn: &Connection) {
        let f = conn.take_frame();
        if f.dirty.is_empty() && self.size.get() == (f.width, f.height) {
            return;
        }
        let b = gdk::MemoryTextureBuilder::new();
        b.set_bytes(Some(&glib::Bytes::from_owned(f.data)));
        b.set_width(f.width as i32);
        b.set_height(f.height as i32);
        b.set_stride(f.width * 4);
        b.set_format(gdk::MemoryFormat::B8g8r8a8);
        let old = self.texture.borrow_mut().take();
        if let Some(old) = old.filter(|t| (t.width() as usize, t.height() as usize) == (f.width, f.height)) {
            let region = gdk::cairo::Region::create();
            for &(x, y, w, h) in &f.dirty {
                let _ = region.union_rectangle(&gdk::cairo::RectangleInt::new(x as i32, y as i32, w as i32, h as i32));
            }
            b.set_update_texture(Some(&old));
            b.set_update_region(Some(&region));
        }
        let texture = b.build();
        self.picture.set_paintable(Some(&texture));
        *self.texture.borrow_mut() = Some(texture);
        self.size.set((f.width, f.height));
    }
}

#[derive(Default)]
struct InputState {
    /// VNC buttons held: bits 0–2 left, middle, right; 7 back
    mask: u8,
    x: u16,
    y: u16,
    /// key code → the key symbol sent when it went down, so the release
    /// matches even if Shift changed in between
    keys: HashMap<u32, u32>,
    scroll: (f64, f64),
}

/// ENTANGLEMENT_TRACE=1 logs pointer positions and keys.
pub fn trace() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var_os("ENTANGLEMENT_TRACE").is_some())
}

/// Full screen, the pointer resting at the top edge of the screen brings
/// the title bar (with the menu and "leave full screen") back over the
/// picture; moving down away from it hides it again. Works when no key is
/// free for the menu, as inside another remote desktop.
fn top_edge(picture: &gtk::Picture, window: &adw::ApplicationWindow, toolbar: &adw::ToolbarView, header: &adw::HeaderBar, menu: &gtk::MenuButton) {
    let at_edge = Rc::new(Cell::new(false));
    let (win, tb, hd, mb) = (window.downgrade(), toolbar.downgrade(), header.downgrade(), menu.downgrade());
    let motion = gtk::EventControllerMotion::new();
    motion.connect_motion(move |_, _, y| {
        let (Some(win), Some(tb), Some(hd), Some(mb)) = (win.upgrade(), tb.upgrade(), hd.upgrade(), mb.upgrade()) else { return };
        if trace() {
            eprintln!("top edge: y {y} full screen {} revealed {}", win.is_fullscreen(), tb.reveals_top_bars());
        }
        if !win.is_fullscreen() {
            return;
        }
        // The top few pixels: the very top row may not reach the window.
        if y < 4.0 {
            if !at_edge.replace(true) {
                // A short rest at the edge, so reaching for the remote
                // desktop's own top bar does not cover it at once.
                let (at_edge, win, tb) = (at_edge.clone(), win.downgrade(), tb.downgrade());
                glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
                    if let (true, Some(win), Some(tb)) = (at_edge.get(), win.upgrade(), tb.upgrade())
                        && win.is_fullscreen()
                    {
                        tb.set_reveal_top_bars(true);
                    }
                });
            }
            return;
        }
        at_edge.set(false);
        if tb.reveals_top_bars() && y > hd.height() as f64 + 48.0 && !mb.is_active() {
            tb.set_reveal_top_bars(false);
        }
    });
    picture.add_controller(motion);
}

/// The keyboard and pointer of the viewer, sent to the server.
fn input(
    picture: &gtk::Picture,
    popover: &gtk::PopoverMenu,
    window: &adw::ApplicationWindow,
    conn: &Rc<Connection>,
    size: &Rc<Cell<(usize, usize)>>,
    menu_key: u32,
) {
    let state = Rc::new(RefCell::new(InputState::default()));
    // Widget coordinates → remote screen pixels, allowing for the scaling
    // and the bars around the picture.
    let to_screen = {
        let (pic, size) = (picture.downgrade(), size.clone());
        move |x: f64, y: f64| -> (u16, u16) {
            let (fw, fh) = size.get();
            let Some(p) = pic.upgrade() else { return (0, 0) };
            if fw == 0 || fh == 0 {
                return (0, 0);
            }
            let (ww, wh) = (p.width() as f64, p.height() as f64);
            // As GTK draws it: one remote pixel per window unit, or less
            // when it does not fit.
            let s = (ww / fw as f64).min(wh / fh as f64).min(1.0);
            let (ox, oy) = ((ww - fw as f64 * s) / 2.0, (wh - fh as f64 * s) / 2.0);
            let sx = ((x - ox) / s).clamp(0.0, fw as f64 - 1.0);
            let sy = ((y - oy) / s).clamp(0.0, fh as f64 - 1.0);
            if trace() {
                eprintln!("pointer: {x:.0},{y:.0} in {ww}×{wh} → {sx:.0},{sy:.0} of {fw}×{fh}");
            }
            (sx as u16, sy as u16)
        }
    };
    let to_screen = Rc::new(to_screen);

    let motion = gtk::EventControllerMotion::new();
    {
        let (st, c, ts) = (state.clone(), conn.clone(), to_screen.clone());
        motion.connect_motion(move |_, x, y| {
            let mut s = st.borrow_mut();
            (s.x, s.y) = ts(x, y);
            c.pointer(s.mask, s.x, s.y);
        });
    }
    picture.add_controller(motion);

    let click = gtk::GestureClick::new();
    click.set_button(0);
    let bit = |b: u32| match b {
        1 => 1u8,
        2 => 2,
        3 => 4,
        8 => 128,
        _ => 0,
    };
    {
        let (st, c, ts, pic) = (state.clone(), conn.clone(), to_screen.clone(), picture.downgrade());
        click.connect_pressed(move |g, _, x, y| {
            if let Some(p) = pic.upgrade() {
                p.grab_focus();
            }
            let mut s = st.borrow_mut();
            (s.x, s.y) = ts(x, y);
            s.mask |= bit(g.current_button());
            c.pointer(s.mask, s.x, s.y);
        });
    }
    {
        let (st, c) = (state.clone(), conn.clone());
        click.connect_released(move |g, _, _, _| {
            let mut s = st.borrow_mut();
            s.mask &= !bit(g.current_button());
            c.pointer(s.mask, s.x, s.y);
        });
    }
    picture.add_controller(click);

    // DISCRETE: whole wheel clicks (a touchpad's movement adds up to them).
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE);
    {
        let (st, c) = (state.clone(), conn.clone());
        scroll.connect_scroll(move |_, dx, dy| {
            let mut s = st.borrow_mut();
            s.scroll.0 += dx;
            s.scroll.1 += dy;
            // VNC wheel buttons 4–7: up, down, left, right.
            let mut clicks = Vec::new();
            while s.scroll.1 <= -1.0 {
                clicks.push(8u8);
                s.scroll.1 += 1.0;
            }
            while s.scroll.1 >= 1.0 {
                clicks.push(16);
                s.scroll.1 -= 1.0;
            }
            while s.scroll.0 <= -1.0 {
                clicks.push(32);
                s.scroll.0 += 1.0;
            }
            while s.scroll.0 >= 1.0 {
                clicks.push(64);
                s.scroll.0 -= 1.0;
            }
            for b in clicks {
                c.pointer(s.mask | b, s.x, s.y);
                c.pointer(s.mask, s.x, s.y);
            }
            glib::Propagation::Stop
        });
    }
    picture.add_controller(scroll);

    let keys = gtk::EventControllerKey::new();
    {
        let (st, c, pop, pic) = (state.clone(), conn.clone(), popover.downgrade(), picture.downgrade());
        keys.connect_key_pressed(move |_, keyval, keycode, mods| {
            let sym = keyval.into_glib();
            let plain = !mods.intersects(
                gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK,
            );
            if menu_key != 0 && sym == menu_key && plain {
                if let (Some(pop), Some(p)) = (pop.upgrade(), pic.upgrade()) {
                    pop.set_pointing_to(Some(&gdk::Rectangle::new(p.width() / 2, 0, 1, 1)));
                    pop.popup();
                }
                return glib::Propagation::Stop;
            }
            if sym == 0 || sym == 0xffffff {
                return glib::Propagation::Stop;
            }
            st.borrow_mut().keys.insert(keycode, sym);
            c.key(sym, true);
            glib::Propagation::Stop
        });
    }
    {
        let (st, c) = (state.clone(), conn.clone());
        keys.connect_key_released(move |_, keyval, keycode, _| {
            let sym = st.borrow_mut().keys.remove(&keycode);
            if let Some(sym) = sym.or_else(|| Some(keyval.into_glib()).filter(|&s| s != menu_key || menu_key == 0)) {
                c.key(sym, false);
            }
        });
    }
    picture.add_controller(keys);

    // Leaving the window lets go of everything held, so no key stays down
    // on the server.
    let (st, c) = (state, conn.clone());
    window.connect_is_active_notify(move |w| {
        if w.is_active() {
            return;
        }
        let mut s = st.borrow_mut();
        for (_, sym) in s.keys.drain() {
            c.key(sym, false);
        }
        if s.mask != 0 {
            s.mask = 0;
            c.pointer(0, s.x, s.y);
        }
    });
}
