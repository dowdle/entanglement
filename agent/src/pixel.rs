//! VNC pixel formats: turning `0x00RRGGBB` pixels into what the viewer
//! asked for.

use anyhow::{Result, bail};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelFormat {
    pub bits_per_pixel: u8,
    pub depth: u8,
    pub big_endian: bool,
    pub true_colour: bool,
    pub red_max: u16,
    pub green_max: u16,
    pub blue_max: u16,
    pub red_shift: u8,
    pub green_shift: u8,
    pub blue_shift: u8,
}

impl PixelFormat {
    /// What the agent offers: 32 bits, little-endian `0x00RRGGBB`, which is
    /// how the frames are stored, so no conversion is needed.
    pub const NATIVE: PixelFormat = PixelFormat {
        bits_per_pixel: 32,
        depth: 24,
        big_endian: false,
        true_colour: true,
        red_max: 255,
        green_max: 255,
        blue_max: 255,
        red_shift: 16,
        green_shift: 8,
        blue_shift: 0,
    };

    pub fn to_bytes(self) -> [u8; 16] {
        let mut b = [0u8; 16];
        b[0] = self.bits_per_pixel;
        b[1] = self.depth;
        b[2] = self.big_endian as u8;
        b[3] = self.true_colour as u8;
        b[4..6].copy_from_slice(&self.red_max.to_be_bytes());
        b[6..8].copy_from_slice(&self.green_max.to_be_bytes());
        b[8..10].copy_from_slice(&self.blue_max.to_be_bytes());
        b[10] = self.red_shift;
        b[11] = self.green_shift;
        b[12] = self.blue_shift;
        b
    }

    pub fn from_bytes(b: &[u8; 16]) -> Result<PixelFormat> {
        let f = PixelFormat {
            bits_per_pixel: b[0],
            depth: b[1],
            big_endian: b[2] != 0,
            true_colour: b[3] != 0,
            red_max: u16::from_be_bytes([b[4], b[5]]),
            green_max: u16::from_be_bytes([b[6], b[7]]),
            blue_max: u16::from_be_bytes([b[8], b[9]]),
            red_shift: b[10],
            green_shift: b[11],
            blue_shift: b[12],
        };
        if !matches!(f.bits_per_pixel, 8 | 16 | 32) {
            bail!("unsupported pixel size {} bits", f.bits_per_pixel);
        }
        if !f.true_colour {
            bail!("colour-map pixel formats are not supported");
        }
        Ok(f)
    }

    pub fn bytes_per_pixel(&self) -> usize {
        self.bits_per_pixel as usize / 8
    }

    /// The pixel value in this format.
    #[inline]
    pub fn value(&self, rgb: u32) -> u32 {
        if *self == Self::NATIVE {
            return rgb & 0x00ff_ffff;
        }
        let scale = |c: u32, max: u16| (c * max as u32 + 127) / 255;
        let r = scale((rgb >> 16) & 0xff, self.red_max);
        let g = scale((rgb >> 8) & 0xff, self.green_max);
        let b = scale(rgb & 0xff, self.blue_max);
        (r << self.red_shift) | (g << self.green_shift) | (b << self.blue_shift)
    }

    /// Appends one pixel as the viewer expects it.
    #[inline]
    pub fn put(&self, rgb: u32, out: &mut Vec<u8>) {
        let v = self.value(rgb);
        match (self.bits_per_pixel, self.big_endian) {
            (32, false) => out.extend_from_slice(&v.to_le_bytes()),
            (32, true) => out.extend_from_slice(&v.to_be_bytes()),
            (16, false) => out.extend_from_slice(&(v as u16).to_le_bytes()),
            (16, true) => out.extend_from_slice(&(v as u16).to_be_bytes()),
            _ => out.push(v as u8),
        }
    }

    /// ZRLE's compact pixel ("CPIXEL"): 3 bytes instead of 4 when a 32-bit
    /// pixel's colour fits in three of them.
    pub fn cpixel(&self) -> CPixel {
        if self.bits_per_pixel != 32 || self.depth > 24 {
            return CPixel::Full;
        }
        let used = ((self.red_max as u32) << self.red_shift)
            | ((self.green_max as u32) << self.green_shift)
            | ((self.blue_max as u32) << self.blue_shift);
        let low = used < 1 << 24;
        let high = used & 0xff == 0;
        // Which 3 of the 4 bytes as sent carry the colour.
        match (low, high, self.big_endian) {
            (true, _, false) => CPixel::Three(0),
            (true, _, true) => CPixel::Three(1),
            (false, true, false) => CPixel::Three(1),
            (false, true, true) => CPixel::Three(0),
            _ => CPixel::Full,
        }
    }

    #[inline]
    pub fn put_cpixel(&self, c: CPixel, rgb: u32, out: &mut Vec<u8>) {
        match c {
            CPixel::Full => self.put(rgb, out),
            CPixel::Three(skip) => {
                let v = self.value(rgb);
                let b = if self.big_endian { v.to_be_bytes() } else { v.to_le_bytes() };
                out.extend_from_slice(&b[skip..skip + 3]);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CPixel {
    Full,
    /// Three bytes, starting at this index of the four.
    Three(usize),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_round_trip() {
        let f = PixelFormat::from_bytes(&PixelFormat::NATIVE.to_bytes()).unwrap();
        assert_eq!(f, PixelFormat::NATIVE);
        let mut out = vec![];
        f.put(0x00112233, &mut out);
        assert_eq!(out, [0x33, 0x22, 0x11, 0x00]);
        assert_eq!(f.cpixel(), CPixel::Three(0));
        out.clear();
        f.put_cpixel(f.cpixel(), 0x00112233, &mut out);
        assert_eq!(out, [0x33, 0x22, 0x11]);
    }

    #[test]
    fn rgb565_big_endian() {
        let f = PixelFormat {
            bits_per_pixel: 16,
            depth: 16,
            big_endian: true,
            true_colour: true,
            red_max: 31,
            green_max: 63,
            blue_max: 31,
            red_shift: 11,
            green_shift: 5,
            blue_shift: 0,
        };
        let mut out = vec![];
        f.put(0x00ffffff, &mut out);
        assert_eq!(out, [0xff, 0xff]);
        out.clear();
        f.put(0x00ff0000, &mut out);
        assert_eq!(out, [0xf8, 0x00]);
        assert_eq!(f.cpixel(), CPixel::Full);
    }

    #[test]
    fn bgr233() {
        // TigerVNC's lowest-bandwidth format: 8 bits, b:2 g:3 r:3.
        let f = PixelFormat {
            bits_per_pixel: 8,
            depth: 8,
            big_endian: false,
            true_colour: true,
            red_max: 7,
            green_max: 7,
            blue_max: 3,
            red_shift: 0,
            green_shift: 3,
            blue_shift: 6,
        };
        let mut out = vec![];
        f.put(0x00ffffff, &mut out);
        assert_eq!(out, [0xff]);
    }

    #[test]
    fn colour_in_the_high_bytes() {
        // red<<24 green<<16 blue<<8, little-endian: the colour is in bytes 1..4.
        let mut f = PixelFormat::NATIVE;
        f.red_shift = 24;
        f.green_shift = 16;
        f.blue_shift = 8;
        assert_eq!(f.cpixel(), CPixel::Three(1));
        let mut out = vec![];
        f.put_cpixel(f.cpixel(), 0x00112233, &mut out);
        assert_eq!(out, [0x33, 0x22, 0x11]);
    }
}
