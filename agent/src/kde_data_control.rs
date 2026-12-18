// KWin's clipboard protocol, included by `kde` once for each of its two
// names: `ext_data_control_v1` and the older, otherwise identical
// `zwlr_data_control_v1` (KWin before 6.4, for one). The including module
// names the protocol's types (DcManager, DcDevice, DcOffer, DcSource and
// their modules dc_device, dc_offer, dc_source).
//
// SPDX-License-Identifier: GPL-3.0-or-later

use std::sync::{Arc, Mutex};

use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle};

use super::{OWN_TYPE, State};
use crate::clipboard::{self, Clipboard, Desktop, Source, TEXT, read_pipe};

impl Dispatch<DcDevice, ()> for State {
    fn event(s: &mut Self, _: &DcDevice, ev: dc_device::Event, _: &(), conn: &Connection, _: &QueueHandle<Self>) {
        match ev {
            dc_device::Event::Selection { id } => {
                use wayland_client::Proxy;
                if let Some(old) = s.offer.take() {
                    old();
                }
                let Some(offer) = id else { return };
                let types = offer.data::<Mutex<Vec<String>>>().map(|m| m.lock().unwrap().clone()).unwrap_or_default();
                if crate::trace() {
                    eprintln!("clipboard: the session's selection has {types:?}");
                }
                let offer = Arc::new(KdeOffer { offer: Mutex::new(Some(offer)), conn: conn.clone() });
                let (formats, text) = clipboard::formats(&types);
                if let (true, Some(clip), false) = (formats != 0, &s.clipboard, types.iter().any(|t| t == OWN_TYPE)) {
                    copied(offer.clone(), formats, text, clip.clone());
                }
                // The protocol wants it gone when the next one comes.
                s.offer = Some(Box::new(move || {
                    if let Some(o) = offer.offer.lock().unwrap().take() {
                        o.destroy();
                    }
                }));
            }
            dc_device::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, DcDevice, [
        dc_device::EVT_DATA_OFFER_OPCODE => (DcOffer, Mutex::new(Vec::new())),
    ]);
}

/// What was copied in the session, while it is the selection.
struct KdeOffer {
    offer: Mutex<Option<DcOffer>>,
    conn: Connection,
}

impl KdeOffer {
    fn read(&self, mime: &str, format: u8) -> Option<Vec<u8>> {
        use std::os::fd::AsFd;
        let (r, w) = std::io::pipe().ok()?;
        self.offer.lock().unwrap().as_ref()?.receive(mime.into(), w.as_fd());
        let _ = self.conn.flush();
        drop(w);
        read_pipe(r.into(), format)
    }
}

impl Source for KdeOffer {
    fn give(&self, format: u8, to: &mut dyn std::io::Write) -> bool {
        self.read(clipboard::mime(format), format).is_some_and(|d| to.write_all(&d).is_ok())
    }
}

/// Takes the selection's text in a thread of its own (the application
/// that has it may be slow, or be this agent); the rest when it is pasted.
fn copied(offer: Arc<KdeOffer>, mut formats: u8, text: Option<&'static str>, clip: Arc<Clipboard>) {
    std::thread::spawn(move || {
        let text = text.and_then(|mime| offer.read(mime, TEXT)).map(|t| String::from_utf8_lossy(&t).into_owned());
        if text.is_none() {
            formats &= !TEXT;
        }
        // The application has closed, or something else was copied
        // meanwhile: only the text is left.
        if offer.offer.lock().unwrap().is_none() {
            formats &= TEXT;
        }
        if formats != 0 {
            clip.session_offers(text, formats, Some(offer.clone()));
        }
    });
}

impl Dispatch<DcOffer, Mutex<Vec<String>>> for State {
    fn event(_: &mut Self, _: &DcOffer, ev: dc_offer::Event, types: &Mutex<Vec<String>>, _: &Connection, _: &QueueHandle<Self>) {
        if let dc_offer::Event::Offer { mime_type } = ev {
            types.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<DcSource, ()> for State {
    fn event(s: &mut Self, source: &DcSource, ev: dc_source::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            // An application pastes what a viewer copied.
            dc_source::Event::Send { mime_type, fd } => {
                let (Some(clip), Some(format)) = (s.clipboard.clone(), clipboard::format_of(&mime_type)) else { return };
                std::thread::spawn(move || clip.paste(format, &mut std::fs::File::from(fd)));
            }
            dc_source::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

/// Puts a viewer's copies on Plasma's clipboard: a data source that gives
/// them when an application pastes.
pub(super) struct KdeClipboard {
    conn: Connection,
    manager: DcManager,
    device: DcDevice,
    qh: QueueHandle<State>,
}

impl KdeClipboard {
    pub(super) fn new(manager: DcManager, seat: &WlSeat, conn: &Connection, qh: &QueueHandle<State>) -> KdeClipboard {
        let device = manager.get_data_device(seat, qh, ());
        KdeClipboard { conn: conn.clone(), manager, device, qh: qh.clone() }
    }
}

impl Dispatch<DcManager, ()> for State {
    fn event(_: &mut Self, _: &DcManager, _: <DcManager as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Desktop for KdeClipboard {
    fn set(&self, formats: u8) {
        if formats == 0 {
            self.device.set_selection(None);
        } else {
            let source = self.manager.create_data_source(&self.qh, ());
            for t in clipboard::types(formats).iter().chain([&OWN_TYPE]) {
                source.offer(t.to_string());
            }
            self.device.set_selection(Some(&source));
        }
        if let Err(e) = self.conn.flush() {
            eprintln!("clipboard: {e}");
        }
    }
}
