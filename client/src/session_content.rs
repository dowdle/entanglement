//! What the session copied, on this computer's clipboard: its text is here
//! already; formatted text and pictures are fetched from the session when
//! an application (or the desktop's clipboard manager) asks for them.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::cell::OnceCell;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use entanglement_server::clipboard::{self as rich, HTML, PNG, Peer, TEXT};
use gtk::gdk::subclass::prelude::*;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};

/// The types text is offered as, best first.
const TEXT_TYPES: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

struct Copied {
    from: Arc<rich::Copied>,
    formats: u8,
    text: Option<String>,
}

/// Passes what is written on to the main loop.
struct Pieces(async_channel::Sender<Vec<u8>>);

impl std::io::Write for Pieces {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.send_blocking(data.to_vec()).map_err(|_| std::io::ErrorKind::BrokenPipe)?;
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SessionContent {
        pub(super) copied: OnceCell<Copied>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SessionContent {
        const NAME: &'static str = "EntanglementSessionContent";
        type Type = super::SessionContent;
        type ParentType = gdk::ContentProvider;
    }

    impl ObjectImpl for SessionContent {}

    impl ContentProviderImpl for SessionContent {
        fn formats(&self) -> gdk::ContentFormats {
            let mut b = gdk::ContentFormatsBuilder::new();
            let formats = self.copied.get().map_or(0, |c| c.formats);
            for t in TEXT_TYPES.into_iter().filter(|_| formats & TEXT != 0) {
                b = b.add_mime_type(t);
            }
            for f in [HTML, PNG].into_iter().filter(|f| formats & f != 0) {
                b = b.add_mime_type(rich::mime(f));
            }
            b.build()
        }

        fn write_mime_type_future(
            &self,
            mime_type: &str,
            stream: &gio::OutputStream,
            priority: glib::Priority,
        ) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>> + 'static>> {
            let (format, stream, content) = (rich::format_of(mime_type), stream.clone(), self.obj().clone());
            Box::pin(async move {
                let failed = |m: &str| glib::Error::new(gio::IOErrorEnum::Failed, m);
                let (Some(format), Some(c)) = (format, content.imp().copied.get()) else {
                    return Err(failed("the session did not copy that"));
                };
                if format == TEXT {
                    let text = c.text.clone().unwrap_or_default();
                    return stream.write_all_future(text.into_bytes(), priority).await.map(|_| ()).map_err(|e| e.1);
                }
                let (to, pieces) = async_channel::bounded::<Vec<u8>>(8);
                let from = c.from.clone();
                let fetched = gio::spawn_blocking(move || from.give(format, &mut Pieces(to)));
                while let Ok(d) = pieces.recv().await {
                    stream.write_all_future(d, priority).await.map_err(|e| e.1)?;
                }
                match fetched.await {
                    Ok(true) => Ok(()),
                    _ => Err(failed("the session did not give it")),
                }
            })
        }
    }
}

glib::wrapper! {
    pub struct SessionContent(ObjectSubclass<imp::SessionContent>) @extends gdk::ContentProvider;
}

impl SessionContent {
    pub fn new(peer: Arc<Peer>, offer: u32, formats: u8, text: Option<String>) -> SessionContent {
        Self::with(Copied { from: Arc::new(rich::Copied::new(peer, offer)), formats, text })
    }

    fn with(copied: Copied) -> SessionContent {
        let c: SessionContent = glib::Object::new();
        let _ = c.imp().copied.set(copied);
        c
    }

    /// What is left of it without the connection: the text and what has
    /// been fetched. None if that is nothing.
    pub fn kept(&self) -> Option<SessionContent> {
        let c = self.imp().copied.get()?;
        let formats = c.formats & (TEXT | c.from.here());
        (formats != 0).then(|| Self::with(Copied { from: c.from.clone(), formats, text: c.text.clone() }))
    }
}

/// The formats there are on this computer's clipboard.
pub fn formats(clipboard: &gdk::Clipboard) -> u8 {
    let f = clipboard.formats();
    let has = |yes: bool, format: u8| if yes { format } else { 0 };
    // What GTK can make text or a picture of counts too (a JPEG).
    let made = f.clone().union_deserialize_types();
    has(made.contains_type(String::static_type()), TEXT)
        | has(f.contain_mime_type(rich::mime(HTML)), HTML)
        | has(f.contain_mime_type(rich::mime(PNG)) || made.contains_type(gdk::Texture::static_type()), PNG)
}

/// Reads formatted text or a picture from this computer's clipboard (a
/// picture of another kind becomes PNG). None: it cannot be read, or is
/// too much.
pub async fn read(clipboard: &gdk::Clipboard, format: u8) -> Option<Vec<u8>> {
    let mime = rich::mime(format);
    if !clipboard.formats().contain_mime_type(mime) {
        let texture = clipboard.read_texture_future().await.ok()??;
        let png = gio::spawn_blocking(move || texture.save_to_png_bytes().to_vec()).await.ok()?;
        return Some(png).filter(|p| p.len() <= rich::limit(format));
    }
    let (stream, _) = clipboard.read_future(&[mime], glib::Priority::DEFAULT).await.ok()?;
    let mut all = Vec::new();
    loop {
        let b = stream.read_bytes_future(256 << 10, glib::Priority::DEFAULT).await.ok()?;
        if b.is_empty() {
            return Some(all);
        }
        all.extend_from_slice(&b);
        if all.len() > rich::limit(format) {
            eprintln!("clipboard: more than {} MB of {mime}: not sent", rich::limit(format) >> 20);
            return None;
        }
    }
}
