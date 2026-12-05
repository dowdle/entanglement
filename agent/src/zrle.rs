//! ZRLE encoding (RFC 6143 §7.7.6): the rectangle is cut into 64×64 tiles,
//! each sent as one colour, a small palette (packed or run-length) or raw
//! pixels, whichever is smallest; everything goes through one zlib stream
//! that lasts as long as the connection.

use flate2::{Compress, Compression, FlushCompress};

use crate::frame::Frame;
use crate::pixel::{CPixel, PixelFormat};

const TILE: usize = 64;

pub struct Encoder {
    zlib: Compress,
    tile: Vec<u32>,
    raw: Vec<u8>,
}

impl Encoder {
    pub fn new() -> Encoder {
        // Low compression levels keep the latency down; desktops compress
        // well even so.
        Encoder { zlib: Compress::new(Compression::new(3), true), tile: Vec::new(), raw: Vec::new() }
    }

    /// Appends the ZRLE data of one rectangle (length + zlib data) to `out`.
    pub fn encode(&mut self, f: &Frame, (x, y, w, h): (usize, usize, usize, usize), pf: &PixelFormat, out: &mut Vec<u8>) {
        let cp = pf.cpixel();
        self.raw.clear();
        let mut ty = y;
        while ty < y + h {
            let th = TILE.min(y + h - ty);
            let mut tx = x;
            while tx < x + w {
                let tw = TILE.min(x + w - tx);
                self.tile.clear();
                for row in ty..ty + th {
                    self.tile.extend_from_slice(&f.row(row)[tx..tx + tw]);
                }
                encode_tile(&self.tile, tw, th, pf, cp, &mut self.raw);
                tx += tw;
            }
            ty += th;
        }
        let start = out.len();
        out.extend_from_slice(&[0; 4]);
        compress(&mut self.zlib, &self.raw, out);
        let len = (out.len() - start - 4) as u32;
        out[start..start + 4].copy_from_slice(&len.to_be_bytes());
    }
}

fn compress(z: &mut Compress, mut input: &[u8], out: &mut Vec<u8>) {
    loop {
        out.reserve(input.len() / 2 + 1024);
        let before_in = z.total_in();
        z.compress_vec(input, out, FlushCompress::Sync).expect("zlib");
        input = &input[(z.total_in() - before_in) as usize..];
        // Done when all input is taken and the flush fitted.
        if input.is_empty() && out.len() < out.capacity() {
            break;
        }
    }
}

fn encode_tile(px: &[u32], w: usize, h: usize, pf: &PixelFormat, cp: CPixel, out: &mut Vec<u8>) {
    // Palette of up to 127 colours (the most palette RLE allows), and runs.
    let mut palette: Vec<u32> = Vec::with_capacity(16);
    let mut runs = 0usize;
    let mut prev = None;
    for &p in px {
        if prev != Some(p) {
            runs += 1;
            prev = Some(p);
        }
        if palette.len() <= 127 && !palette.contains(&p) {
            palette.push(p);
        }
    }
    let bpp = match cp {
        CPixel::Three(_) => 3,
        CPixel::Full => pf.bytes_per_pixel(),
    };

    if palette.len() == 1 {
        out.push(1);
        pf.put_cpixel(cp, palette[0], out);
        return;
    }
    let raw_size = w * h * bpp;
    let n = palette.len();
    let packed_size = if n <= 16 {
        let bits = match n {
            2 => 1,
            3..=4 => 2,
            _ => 4,
        };
        n * bpp + h * (w * bits).div_ceil(8)
    } else {
        usize::MAX
    };
    // A run costs an index byte plus its length (most are short).
    let rle_size = if n <= 127 { n * bpp + runs * 2 } else { usize::MAX };

    let index = |p: u32| palette.iter().position(|&c| c == p).unwrap() as u8;
    if packed_size <= rle_size && packed_size < raw_size {
        out.push(n as u8);
        for &c in &palette {
            pf.put_cpixel(cp, c, out);
        }
        let bits = match n {
            2 => 1,
            3..=4 => 2,
            _ => 4,
        };
        for row in px.chunks(w) {
            let mut byte = 0u8;
            let mut used = 0;
            for &p in row {
                byte |= index(p) << (8 - bits - used);
                used += bits;
                if used == 8 {
                    out.push(byte);
                    byte = 0;
                    used = 0;
                }
            }
            if used > 0 {
                out.push(byte);
            }
        }
    } else if rle_size < raw_size {
        out.push(128 + n as u8);
        for &c in &palette {
            pf.put_cpixel(cp, c, out);
        }
        let mut i = 0;
        while i < px.len() {
            let p = px[i];
            let mut len = 1;
            while i + len < px.len() && px[i + len] == p {
                len += 1;
            }
            let idx = index(p);
            if len == 1 {
                out.push(idx);
            } else {
                out.push(idx | 128);
                let mut rest = len - 1;
                while rest >= 255 {
                    out.push(255);
                    rest -= 255;
                }
                out.push(rest as u8);
            }
            i += len;
        }
    } else {
        out.push(0);
        for &p in px {
            pf.put_cpixel(cp, p, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Decompress, FlushDecompress};

    fn frame(w: usize, h: usize, f: impl Fn(usize, usize) -> u32) -> Frame {
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                pixels.push(f(x, y));
            }
        }
        Frame { width: w, height: h, pixels, serial: 1 }
    }

    /// A small ZRLE decoder for 3-byte CPIXELs, to check the encoder.
    fn decode(data: &[u8], w: usize, h: usize, z: &mut Decompress) -> Vec<u32> {
        let len = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
        let mut raw = Vec::with_capacity(w * h * 4 + 1024);
        z.decompress_vec(&data[4..4 + len], &mut raw, FlushDecompress::Sync).unwrap();
        let mut out = vec![0u32; w * h];
        let mut pos = 0;
        let cpix = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], 0]);
        for ty in (0..h).step_by(TILE) {
            for tx in (0..w).step_by(TILE) {
                let (tw, th) = (TILE.min(w - tx), TILE.min(h - ty));
                let mut tile = Vec::with_capacity(tw * th);
                let sub = raw[pos];
                pos += 1;
                match sub {
                    0 => {
                        for _ in 0..tw * th {
                            tile.push(cpix(&raw[pos..]));
                            pos += 3;
                        }
                    }
                    1 => {
                        let c = cpix(&raw[pos..]);
                        pos += 3;
                        tile.resize(tw * th, c);
                    }
                    2..=16 => {
                        let n = sub as usize;
                        let pal: Vec<u32> = (0..n).map(|i| cpix(&raw[pos + 3 * i..])).collect();
                        pos += 3 * n;
                        let bits = if n == 2 { 1 } else if n <= 4 { 2 } else { 4 };
                        for _ in 0..th {
                            let mut used = 8;
                            let mut byte = 0;
                            for _ in 0..tw {
                                if used == 8 {
                                    byte = raw[pos];
                                    pos += 1;
                                    used = 0;
                                }
                                tile.push(pal[((byte >> (8 - bits - used)) & ((1 << bits) - 1)) as usize]);
                                used += bits;
                            }
                        }
                    }
                    130..=255 => {
                        let n = sub as usize - 128;
                        let pal: Vec<u32> = (0..n).map(|i| cpix(&raw[pos + 3 * i..])).collect();
                        pos += 3 * n;
                        while tile.len() < tw * th {
                            let idx = raw[pos];
                            pos += 1;
                            let mut len = 1;
                            if idx & 128 != 0 {
                                loop {
                                    let b = raw[pos] as usize;
                                    pos += 1;
                                    len += b;
                                    if b != 255 {
                                        break;
                                    }
                                }
                            }
                            for _ in 0..len {
                                tile.push(pal[(idx & 127) as usize]);
                            }
                        }
                    }
                    s => panic!("unexpected subencoding {s}"),
                }
                for (i, p) in tile.into_iter().enumerate() {
                    out[(ty + i / tw) * w + tx + i % tw] = p;
                }
            }
        }
        out
    }

    #[test]
    fn round_trips_every_kind_of_tile() {
        // 200×150: solid, two-colour stripes, a few colours, a gradient
        // (raw), and partial tiles at the right and bottom edges.
        let f = frame(200, 150, |x, y| match (x / 64, y / 64) {
            (0, 0) => 0x00336699,
            (1, 0) => if (x + y) % 2 == 0 { 0x00ffffff } else { 0x00000000 },
            (2, 0) => [0x00ff0000, 0x0000ff00, 0x000000ff, 0x00ffff00, 0x00123456][(x / 3 + y) % 5],
            (0, 1) => if x < 20 { 0x00aa0000 } else { 0x0000aa00 },
            _ => ((x * 7 + y * 13) as u32 * 0x010203) & 0x00ffffff,
        });
        let mut enc = Encoder::new();
        let mut dec = Decompress::new(true);
        let mut out = vec![];
        enc.encode(&f, (0, 0, 200, 150), &PixelFormat::NATIVE, &mut out);
        assert_eq!(decode(&out, 200, 150, &mut dec), f.pixels);
        // The same stream keeps going for the next update.
        let mut out2 = vec![];
        enc.encode(&f, (0, 0, 200, 150), &PixelFormat::NATIVE, &mut out2);
        assert_eq!(decode(&out2, 200, 150, &mut dec), f.pixels);
        assert!(out.len() < 200 * 150 * 3 / 2, "compressed to {} bytes", out.len());
    }

    #[test]
    fn long_runs() {
        let f = frame(64, 64, |x, y| if y < 10 || (y == 10 && x < 3) { 0x00010203 } else { 0x00040506 });
        let mut out = vec![];
        Encoder::new().encode(&f, (0, 0, 64, 64), &PixelFormat::NATIVE, &mut out);
        assert_eq!(decode(&out, 64, 64, &mut Decompress::new(true)), f.pixels);
    }
}
