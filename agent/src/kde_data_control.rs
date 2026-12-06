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

use super::{OWN_TYPE, State, TEXT_TYPES};
use crate::clipboard::{Clipboard, Desktop, MAX_TEXT};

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
                let mime = TEXT_TYPES.iter().find(|t| types.iter().any(|m| m == *t));
                if let (Some(mime), Some(clip), false) = (mime, &s.clipboard, types.iter().any(|t| t == OWN_TYPE)) {
                    read_offer(&offer, mime, conn, clip.clone());
                }
                s.offer = Some(Box::new(move || offer.destroy()));
            }
            dc_device::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, DcDevice, [
        dc_device::EVT_DATA_OFFER_OPCODE => (DcOffer, Mutex::new(Vec::new())),
    ]);
}

/// Reads the selection's text in a thread of its own (the application
/// that has it may be slow, or be this agent).
fn read_offer(offer: &DcOffer, mime: &str, conn: &Connection, clip: Arc<Clipboard>) {
    use std::io::Read;
    use std::os::fd::AsFd;
    let Ok((mut r, w)) = std::io::pipe() else { return };
    offer.receive(mime.into(), w.as_fd());
    let _ = conn.flush();
    drop(w);
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if (&mut r).take(MAX_TEXT as u64).read_to_end(&mut bytes).is_ok() {
            clip.session_copied(String::from_utf8_lossy(&bytes).into_owned());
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
            // An application pastes the viewer's text.
            dc_source::Event::Send { fd, .. } => {
                let text = s.clipboard.as_ref().and_then(|c| c.current().1);
                std::thread::spawn(move || {
                    use std::io::Write;
                    if let Some(t) = text {
                        let _ = std::fs::File::from(fd).write_all(t.as_bytes());
                    }
                });
            }
            dc_source::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

/// Puts text on Plasma's clipboard: a data source that gives it when an
/// application pastes.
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
    fn set_text(&self, _text: &str) {
        let source = self.manager.create_data_source(&self.qh, ());
        for t in TEXT_TYPES.iter().chain([&OWN_TYPE]) {
            source.offer(t.to_string());
        }
        self.device.set_selection(Some(&source));
        if let Err(e) = self.conn.flush() {
            eprintln!("clipboard: {e}");
        }
    }
}
