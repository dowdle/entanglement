//! Moving pictures as JPEG (stage 10.4), for viewers that cannot take
//! H.264 but take Tight: noVNC, TigerVNC, and Entanglement's client
//! without an H.264 decoder. Like H.264 it is lossy and only used while
//! much of the screen keeps changing; a lossless picture follows once it
//! stops.
//!
//! Tight's JPEG rectangles: the compression-control byte 0x90, the
//! length in Tight's compact form (1 to 3 bytes, 7 bits each, low ones
//! first), then a JPEG file. Rectangles are at most 2048 pixels wide
//! (some viewers take no wider), so a wider area goes as strips.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use anyhow::{Result, bail};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

use crate::frame::Frame;

pub const ENC_TIGHT: i32 = 7;
/// Tight's compression control for a JPEG rectangle.
const JPEG_CONTROL: u8 = 0x90;
/// The widest rectangle.
pub const MAX_WIDTH: usize = 2048;
/// The longest JPEG the compact length can say (22 bits).
const MAX_LEN: usize = (1 << 22) - 1;

/// How many rectangles an area `w` wide takes.
pub fn strips(w: usize) -> usize {
    w.div_ceil(MAX_WIDTH)
}

/// Tight's compact length.
fn compact_len(n: usize, out: &mut Vec<u8>) {
    out.push((n & 0x7f) as u8 | if n > 0x7f { 0x80 } else { 0 });
    if n > 0x7f {
        out.push(((n >> 7) & 0x7f) as u8 | if n > 0x3fff { 0x80 } else { 0 });
        if n > 0x3fff {
            out.push((n >> 14) as u8);
        }
    }
}

/// The area `x, y, w, h` of `frame` as Tight JPEG rectangles (`strips(w)`
/// of them, headers included) at `quality` (1–100), appended to `out`.
pub fn encode(frame: &Frame, (x, y, w, h): (usize, usize, usize, usize), quality: u8, out: &mut Vec<u8>) -> Result<()> {
    let mut pixels = Vec::new();
    let mut jpeg = Vec::new();
    for sx in (x..x + w).step_by(MAX_WIDTH) {
        let sw = MAX_WIDTH.min(x + w - sx);
        // The pixels are 0x00RRGGBB, little-endian in memory: B, G, R, 0.
        pixels.clear();
        for row in y..y + h {
            for p in &frame.row(row)[sx..sx + sw] {
                pixels.extend_from_slice(&p.to_le_bytes());
            }
        }
        jpeg.clear();
        let mut enc = Encoder::new(&mut jpeg, quality);
        enc.set_sampling_factor(SamplingFactor::F_2_2);
        enc.encode(&pixels, sw as u16, h as u16, ColorType::Bgra)?;
        if jpeg.len() > MAX_LEN {
            bail!("a JPEG picture too large for Tight ({} bytes)", jpeg.len());
        }
        crate::rfb::rect_header(out, sx, y, sw, h, ENC_TIGHT);
        out.push(JPEG_CONTROL);
        compact_len(jpeg.len(), out);
        out.extend_from_slice(&jpeg);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_lengths() {
        let f = |n| {
            let mut v = Vec::new();
            compact_len(n, &mut v);
            v
        };
        assert_eq!(f(5), [5]);
        assert_eq!(f(0x80), [0x80, 1]);
        assert_eq!(f(10000), [0x90, 0x4e]);
        assert_eq!(f(0x4000), [0x80, 0x80, 1]);
    }

    #[test]
    fn strips_of_a_wide_area() {
        let mut f = Frame::blank(2100, 40);
        for (i, p) in f.pixels.iter_mut().enumerate() {
            *p = (i as u32).wrapping_mul(2654435761) & 0xffffff;
        }
        let mut out = Vec::new();
        encode(&f, (10, 4, 2090, 30), 70, &mut out).unwrap();
        assert_eq!(strips(2090), 2);
        // The first rectangle: 2048 wide at x 10, a JPEG after the
        // control byte and length.
        assert_eq!(&out[..12], &[0, 10, 0, 4, 8, 0, 0, 30, 0, 0, 0, 7]);
        assert_eq!(out[12], JPEG_CONTROL);
        let len = (out[13] & 0x7f) as usize | ((out[14] & 0x7f) as usize) << 7 | if out[14] & 0x80 != 0 { (out[15] as usize) << 14 } else { 0 };
        let start = if out[14] & 0x80 != 0 { 16 } else { 15 };
        assert_eq!(&out[start..start + 2], &[0xff, 0xd8]);
        // The second: 42 wide at 2058.
        let second = &out[start + len..];
        assert_eq!(&second[..12], &[8, 10, 0, 4, 0, 42, 0, 30, 0, 0, 0, 7]);
    }
}

#[cfg(test)]
mod speed {
    /// `cargo test --release -p entanglement-agent jpeg_speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn jpeg_speed() {
        let mut f = crate::frame::Frame::blank(1920, 1080);
        for (i, p) in f.pixels.iter_mut().enumerate() {
            let (x, y) = ((i % 1920) as u32, (i / 1920) as u32);
            *p = ((x * 255 / 1920) << 16) | ((y * 255 / 1080) << 8) | ((x ^ y) & 0xff);
        }
        for q in [45, 70, 85] {
            let mut out = Vec::new();
            let t = std::time::Instant::now();
            for _ in 0..10 {
                out.clear();
                super::encode(&f, (0, 0, 1920, 1080), q, &mut out).unwrap();
            }
            println!("quality {q}: {:.1} ms, {} kB", t.elapsed().as_secs_f64() * 100.0, out.len() / 1000);
        }
    }
}
