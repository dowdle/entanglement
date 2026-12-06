//! VNC's Extended Clipboard, the client's side: text (UTF-8) both ways,
//! compressed; the old cut text (Latin-1) with servers that lack it.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::io::{Read, Write};

/// The most text taken (either way).
pub const MAX_TEXT: usize = 10 << 20;

pub const TEXT: u32 = 1;
pub const CAPS: u32 = 1 << 24;
pub const REQUEST: u32 = 1 << 25;
pub const PEEK: u32 = 1 << 26;
pub const NOTIFY: u32 = 1 << 27;
pub const PROVIDE: u32 = 1 << 28;
const ACTIONS: u32 = CAPS | REQUEST | PEEK | NOTIFY | PROVIDE;

/// The one action of a message (capabilities list them all).
pub fn action(flags: u32) -> u32 {
    if flags & CAPS != 0 { CAPS } else { flags & ACTIONS }
}

/// An Extended Clipboard message to the server: ClientCutText with the
/// length negated.
pub fn message(flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut m = vec![6, 0, 0, 0];
    m.extend_from_slice(&(-((4 + payload.len()) as i32)).to_be_bytes());
    m.extend_from_slice(&flags.to_be_bytes());
    m.extend_from_slice(payload);
    m
}

/// The client's capabilities: text, all actions.
pub fn caps() -> Vec<u8> {
    message(CAPS | REQUEST | PEEK | NOTIFY | PROVIDE | TEXT, &(MAX_TEXT as u32).to_be_bytes())
}

/// The text, given.
pub fn provide(text: &str) -> Vec<u8> {
    let mut wire = text.replace("\r\n", "\n").replace('\n', "\r\n").into_bytes();
    wire.push(0);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(&(wire.len() as u32).to_be_bytes());
    let _ = z.write_all(&wire);
    message(PROVIDE | TEXT, &z.finish().unwrap_or_default())
}

/// The text in a "provide" message's payload (after the flags).
pub fn read_provide(payload: &[u8]) -> Option<String> {
    let mut z = flate2::read::ZlibDecoder::new(payload).take(MAX_TEXT as u64 + 8);
    let mut len = [0u8; 4];
    z.read_exact(&mut len).ok()?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_TEXT {
        return None;
    }
    let mut wire = vec![0u8; len];
    z.read_exact(&mut wire).ok()?;
    let end = wire.iter().position(|&b| b == 0).unwrap_or(wire.len());
    Some(String::from_utf8_lossy(&wire[..end]).replace("\r\n", "\n"))
}

/// The old ClientCutText: Latin-1 (what does not fit becomes "?").
pub fn cut_text(text: &str) -> Vec<u8> {
    let latin: Vec<u8> = text.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect();
    let mut m = vec![6, 0, 0, 0];
    m.extend_from_slice(&(latin.len() as u32).to_be_bytes());
    m.extend_from_slice(&latin);
    m
}

pub fn from_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let m = provide("a\nb ✓");
        // type, padding, negative length, flags
        assert_eq!(m[0], 6);
        assert_eq!(i32::from_be_bytes(m[4..8].try_into().unwrap()), -((m.len() - 8) as i32));
        assert_eq!(action(u32::from_be_bytes(m[8..12].try_into().unwrap())), PROVIDE);
        assert_eq!(read_provide(&m[12..]).as_deref(), Some("a\nb ✓"));
        assert_eq!(action(CAPS | NOTIFY | PROVIDE | TEXT), CAPS);
        assert_eq!(&cut_text("é✓")[8..], &[0xe9, b'?']);
    }
}
