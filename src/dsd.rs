//! DSF and uncompressed DSDIFF streaming:
//! - `RawDsd`: bit-exact 1-bit DSD bitstream reader for Native ASIO DSD and DoP v1.1 (DSD over PCM)
//! - `Dsd`: multi-rate near-DSD Blackman-windowed sinc FIR decimator (352.8 kHz DXD / 176.4 / 88.2 kHz)
//! Supports DSD64 (2.8 MHz), DSD128 (5.6 MHz), DSD256 (11.2 MHz), and DSD512 (22.6 MHz).
use serde_json::{json, Value};
use std::io::{Read, Seek, SeekFrom};

pub const PCM: u32 = 88_200;
pub const DXD: u32 = 352_800;
pub const NEAR_DSD_RATES: [u32; 3] = [352_800, 176_400, 88_200];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    rate: u32,
    channels: usize,
    block: usize,
    data: u64,
    samples: u64,
    lsb: bool,
    metadata_offset: u64,
}

impl Header {
    pub fn rate(&self) -> u32 {
        self.rate
    }
    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn is_dff(&self) -> bool {
        self.block == 1
    }
    pub fn dsd_multiple(&self) -> u16 {
        (self.rate / 44_100) as u16
    }
    /// Exact DoP v1.1 PCM carrier rate (`rate / 16`: 176.4 / 352.8 / 705.6 / 1411.2 kHz).
    pub fn dop_pcm_rate(&self) -> u32 {
        self.rate / 16
    }
    pub fn duration(&self) -> f64 {
        self.samples as f64 / self.rate as f64
    }
    pub fn metadata_offset(&self) -> Option<u64> {
        (self.metadata_offset > 0).then_some(self.metadata_offset)
    }
    pub fn info(&self) -> Value {
        json!({
            "format": "DSD",
            "container": if self.block == 1 { "DFF" } else { "DSF" },
            "rate": self.rate,
            "bits": 1,
            "channels": self.channels,
            "duration": self.duration(),
            "hires": true,
            "pcm": PCM,
            "dsd_multiple": self.dsd_multiple(),
            "dop_rate": self.dop_pcm_rate(),
        })
    }
    pub fn parse<R: Read + Seek>(file: &mut R) -> Option<Self> {
        let len = file.seek(SeekFrom::End(0)).ok()?;
        file.rewind().ok()?;
        if len < 92 {
            return None;
        }
        let mut b = [0u8; 92];
        file.read_exact(&mut b).ok()?;
        let le = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let long = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        let h = match &b[..4] {
            b"DSD "
                if &b[28..32] == b"fmt "
                    && &b[80..84] == b"data"
                    && le(44) == 0
                    && matches!(le(60), 1 | 8)
                    && le(72) == 4096 =>
            {
                let samples = long(64);
                let channels = le(52) as usize;
                let bytes = samples
                    .div_ceil(32768)
                    .checked_mul(4096 * channels as u64)?;
                if bytes > len - 92 || bytes > long(84).checked_sub(12)? {
                    return None;
                }
                let meta_ptr = long(20);
                let metadata_offset = if meta_ptr >= 92 && meta_ptr < len {
                    meta_ptr
                } else {
                    0
                };
                Self {
                    rate: le(56),
                    channels,
                    block: 4096,
                    data: 92,
                    samples,
                    lsb: le(60) == 1,
                    metadata_offset,
                }
            }
            b"FRM8" if &b[12..16] == b"DSD " => {
                let (mut rate, mut channels, mut pos) = (0u32, 0usize, 16u64);
                let mut data_chunk: Option<(u64, u64)> = None;
                let mut id3_offset = 0u64;
                while pos + 12 <= len {
                    file.seek(SeekFrom::Start(pos)).ok()?;
                    let mut head = [0u8; 12];
                    file.read_exact(&mut head).ok()?;
                    let size = u64::from_be_bytes(head[4..].try_into().unwrap());
                    pos += 12;
                    if size > len - pos {
                        return None;
                    }
                    match &head[..4] {
                        b"PROP" if size >= 4 => {
                            pos += 4;
                            continue;
                        }
                        b"FS  " if size == 4 => {
                            let mut v = [0u8; 4];
                            file.read_exact(&mut v).ok()?;
                            rate = u32::from_be_bytes(v);
                        }
                        b"CHNL" if size >= 2 => {
                            let mut v = [0u8; 2];
                            file.read_exact(&mut v).ok()?;
                            channels = u16::from_be_bytes(v) as usize;
                        }
                        b"DSD " => data_chunk = Some((pos, size)),
                        b"DST " => return None,
                        b"ID3 " if size >= 10 => id3_offset = pos,
                        _ => {}
                    }
                    pos += size + (size % 2);
                }
                let (data, bytes) = data_chunk?;
                Self {
                    rate,
                    channels,
                    block: 1,
                    data,
                    samples: bytes.checked_div(channels as u64)?.checked_mul(8)?,
                    lsb: false,
                    metadata_offset: id3_offset,
                }
            }
            _ => return None,
        };
        (matches!(h.rate, 2_822_400 | 5_644_800 | 11_289_600 | 22_579_200)
            && matches!(h.channels, 1 | 2)
            && h.samples > 0)
            .then_some(h)
    }
}

/// Generates pop-free DoP v1.1 wrapped DSD silence (`0x69` alternating 1-bit stream)
/// for DAC lock/unlock transitions without relay pops.
pub fn dop_silence_bytes(
    out_channels: usize,
    container_bytes: usize,
    frames: usize,
    marker_toggle: &mut bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(frames * out_channels * container_bytes);
    for _ in 0..frames {
        let marker = if *marker_toggle { 0xFAu8 } else { 0x05u8 };
        *marker_toggle = !*marker_toggle;
        for _ in 0..out_channels {
            if container_bytes == 4 {
                out.extend_from_slice(&[0x00, 0x69, 0x69, marker]);
            } else {
                out.extend_from_slice(&[0x69, 0x69, marker]);
            }
        }
    }
    out
}

/// Bit-exact 1-bit DSD bitstream reader (zero PCM conversion).
/// Feeds Native ASIO DSD (`read_planar_bytes`) and DoP v1.1 (`read_dop_frames`).
pub struct RawDsd<R> {
    h: Header,
    file: R,
    buf: Vec<u8>,
    offset: usize,
    remaining_bytes: u64,
}

impl<R: Read + Seek> RawDsd<R> {
    pub fn open(mut file: R, h: Header, start: f64) -> Option<Self> {
        let total_bytes = h.samples / 8;
        // Align seek point to an even byte boundary (16 DSD bits = 1 DoP frame)
        let start_byte = (((start.max(0.0) * h.rate as f64) / 16.0) as u64 * 2)
            .min(total_bytes & !1u64);
        let block = h.block as u64;
        file.seek(SeekFrom::Start(
            h.data + (start_byte / block) * block * h.channels as u64,
        ))
        .ok()?;
        let mut buf = vec![0u8; h.channels * h.block];
        let offset = if start_byte % block != 0 {
            file.read_exact(&mut buf).ok()?;
            (start_byte % block) as usize
        } else {
            h.block
        };
        Some(Self {
            h,
            file,
            buf,
            offset,
            remaining_bytes: total_bytes.saturating_sub(start_byte),
        })
    }

    pub fn header(&self) -> Header {
        self.h
    }

    #[inline]
    fn next_byte_pair(&mut self, want_lsb: bool) -> std::io::Result<Option<[u8; 2]>> {
        if self.remaining_bytes == 0 {
            return Ok(None);
        }
        if self.offset == self.h.block {
            self.file.read_exact(&mut self.buf)?;
            self.offset = 0;
        }
        let flip = self.h.lsb != want_lsb;
        let mut out = [0x69u8; 2];
        for ch in 0..self.h.channels {
            let b = self.buf[ch * self.h.block + self.offset];
            out[ch] = if flip { b.reverse_bits() } else { b };
        }
        if self.h.channels == 1 {
            out[1] = out[0];
        }
        self.offset += 1;
        self.remaining_bytes -= 1;
        Ok(Some(out))
    }

    /// Reads up to `max_frames` DoP v1.1 frames (16 untouched DSD bits per channel per frame).
    /// `container_bytes` must be `3` (24-bit LE: `[b1, b0, marker]`) or `4` (24-in-32 LE: `[0x00, b1, b0, marker]`).
    /// Returns the number of PCM carrier frames appended to `out`.
    pub fn read_dop_frames(
        &mut self,
        out_channels: usize,
        container_bytes: usize,
        out: &mut Vec<u8>,
        marker_toggle: &mut bool,
        max_frames: usize,
    ) -> std::io::Result<usize> {
        debug_assert!(matches!(container_bytes, 3 | 4));
        debug_assert!(matches!(out_channels, 1 | 2));
        let avail = (self.remaining_bytes / 2) as usize;
        let count = avail.min(max_frames);
        if count == 0 {
            return Ok(0);
        }
        out.reserve(count * out_channels * container_bytes);
        let mut produced = 0usize;
        for _ in 0..count {
            let Some(b0) = self.next_byte_pair(false)? else {
                break;
            };
            let b1 = self.next_byte_pair(false)?.unwrap_or([0x69, 0x69]);
            let marker = if *marker_toggle { 0xFAu8 } else { 0x05u8 };
            *marker_toggle = !*marker_toggle;
            for ch in 0..out_channels {
                if container_bytes == 4 {
                    out.extend_from_slice(&[0x00, b1[ch], b0[ch], marker]);
                } else {
                    out.extend_from_slice(&[b1[ch], b0[ch], marker]);
                }
            }
            produced += 1;
        }
        Ok(produced)
    }

    /// Reads raw 1-bit DSD bytes per channel for Native ASIO DSD (`ASIOSTDSDInt8MSB1` / `LSB1`).
    /// Returns the number of DSD bytes written into each channel slice (padded with `0x69` silence on partial tail).
    pub fn read_planar_bytes(
        &mut self,
        left: &mut [u8],
        right: &mut [u8],
        lsb_first: bool,
    ) -> std::io::Result<usize> {
        let cap = left.len().min(right.len());
        let mut n = 0usize;
        while n < cap {
            let Some(pair) = self.next_byte_pair(lsb_first)? else {
                break;
            };
            left[n] = pair[0];
            right[n] = pair[1];
            n += 1;
        }
        Ok(n)
    }
}

// One table per group of eight coefficients. Each entry is the signed
// contribution of one possible DSD byte to a 64-bit Blackman-windowed sinc FIR.
fn kernel(rate: u32, pcm_rate: u32, gain_db: f32) -> Vec<[f32; 256]> {
    let stride = (rate / pcm_rate) as usize;
    let min_taps = match pcm_rate {
        352_800 => 384usize * (rate / 2_822_400) as usize,
        176_400 => 512usize * (rate / 2_822_400) as usize,
        _ => stride * 24,
    };
    let taps = (min_taps.clamp(192, 3072) + 7) & !7;
    let cutoff_hz = match pcm_rate {
        352_800 => 48_000.0,
        176_400 => 40_000.0,
        _ => 30_000.0,
    };
    let fc = cutoff_hz / rate as f64;
    let mut coeff = Vec::with_capacity(taps);
    for i in 0..taps {
        let x = (i as f64 - (taps - 1) as f64 / 2.) * std::f64::consts::PI;
        let phase = std::f64::consts::TAU * i as f64 / (taps - 1) as f64;
        let window = 0.42 - 0.5 * phase.cos() + 0.08 * (2. * phase).cos();
        let sinc = if x.abs() < 1e-12 {
            2. * fc
        } else {
            (2. * fc * x).sin() / x
        };
        coeff.push(sinc * window);
    }
    let gain = 10f64.powf(gain_db as f64 / 20.0);
    let scale = coeff.iter().sum::<f64>() / gain;
    coeff
        .chunks_exact(8)
        .map(|c| {
            std::array::from_fn(|byte| {
                c.iter()
                    .enumerate()
                    .map(|(i, &w)| if byte & (128 >> i) == 0 { -w } else { w })
                    .sum::<f64>() as f32
                    / scale as f32
            })
        })
        .collect()
}

/// Smooth soft-knee ceiling above 0.90 so +6 dB SACD calibration never hard-clips hot peaks.
#[inline]
fn protect_peak(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.90 {
        x
    } else {
        x.signum() * (0.90 + 0.09 * ((a - 0.90) / 0.09).tanh())
    }
}

pub struct Dsd<R> {
    h: Header,
    pcm_rate: u32,
    apply_soft_knee: bool,
    file: R,
    table: Vec<[f32; 256]>,
    history: [Vec<u8>; 2],
    buf: Vec<u8>,
    offset: usize,
    head: usize,
    remaining: u64,
}

impl<R: Read + Seek> Dsd<R> {
    pub fn open(file: R, h: Header, start: f64) -> Option<Self> {
        Self::open_at_rate(file, h, start, PCM, 0.0)
    }

    pub fn open_at_rate(
        mut file: R,
        h: Header,
        start: f64,
        pcm_rate: u32,
        gain_db: f32,
    ) -> Option<Self> {
        if pcm_rate == 0 || h.rate % pcm_rate != 0 || (h.rate / pcm_rate) % 8 != 0 {
            return None;
        }
        let stride = h.rate as u64 / pcm_rate as u64;
        let frame = ((start.max(0.0) * pcm_rate as f64) as u64).min(h.samples / stride);
        let byte = frame * stride / 8;
        let block = h.block as u64;
        file.seek(SeekFrom::Start(
            h.data + byte / block * block * h.channels as u64,
        ))
        .ok()?;
        let mut buf = vec![0; h.channels * h.block];
        let offset = if byte % block != 0 {
            file.read_exact(&mut buf).ok()?;
            (byte % block) as usize
        } else {
            h.block
        };
        let table = kernel(h.rate, pcm_rate, gain_db);
        let history = std::array::from_fn(|_| vec![0x69; table.len() * 2]);
        Some(Self {
            file,
            h,
            pcm_rate,
            apply_soft_knee: gain_db > 0.1,
            table,
            history,
            buf,
            offset,
            head: 0,
            remaining: h.samples / stride - frame,
        })
    }

    pub fn pcm_rate(&self) -> u32 {
        self.pcm_rate
    }

    pub fn channels(&self) -> usize {
        self.h.channels
    }

    /// Fast in-place seek without rebuilding the DSD decimation table.
    pub fn seek(&mut self, start: f64) -> std::io::Result<()> {
        let stride = self.h.rate as u64 / self.pcm_rate as u64;
        let frame = ((start.max(0.0) * self.pcm_rate as f64) as u64).min(self.h.samples / stride);
        let byte = frame * stride / 8;
        let block = self.h.block as u64;
        self.file.seek(SeekFrom::Start(
            self.h.data + byte / block * block * self.h.channels as u64,
        ))?;
        self.offset = if byte % block != 0 {
            self.file.read_exact(&mut self.buf)?;
            (byte % block) as usize
        } else {
            self.h.block
        };
        for hist in &mut self.history {
            hist.fill(0x69);
        }
        self.head = 0;
        self.remaining = (self.h.samples / stride).saturating_sub(frame);
        Ok(())
    }

    pub fn decode(&mut self, out: &mut Vec<f32>) -> std::io::Result<()> {
        let chunk = (self.pcm_rate as u64 / 4).max(4096);
        self.decode_frames(out, chunk as usize)
    }

    pub fn decode_frames(&mut self, out: &mut Vec<f32>, max_frames: usize) -> std::io::Result<()> {
        let n = self.table.len();
        let chunk = max_frames.max(1) as u64;
        let bytes_per_pcm = self.h.rate / self.pcm_rate / 8;
        for _ in 0..self.remaining.min(chunk) {
            for _ in 0..bytes_per_pcm {
                if self.offset == self.h.block {
                    self.file.read_exact(&mut self.buf)?;
                    self.offset = 0;
                }
                for ch in 0..self.h.channels {
                    let mut b = self.buf[ch * self.h.block + self.offset];
                    if self.h.lsb {
                        b = b.reverse_bits();
                    }
                    self.history[ch][self.head] = b;
                    self.history[ch][self.head + n] = b;
                }
                self.offset += 1;
                self.head = (self.head + 1) % n;
            }
            for ch in 0..self.h.channels {
                let samples = &self.history[ch][self.head..self.head + n];
                let mut sum: f32 = self
                    .table
                    .iter()
                    .zip(samples)
                    .map(|(t, &b)| t[b as usize])
                    .sum();
                if self.apply_soft_knee {
                    sum = protect_peak(sum);
                }
                out.push(sum);
            }
            self.remaining -= 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn dsd_silence_and_seek() {
        for rate in [2_822_400, 5_644_800, 11_289_600, 22_579_200] {
            let h = Header {
                rate,
                channels: 2,
                block: 4096,
                data: 0,
                samples: 32768,
                lsb: true,
                metadata_offset: 0,
            };
            let input = Cursor::new(vec![0x69; 8192]);
            let mut dsd = Dsd::open(input, h, 0.001).unwrap();
            let mut buf = vec![];
            dsd.decode(&mut buf).unwrap();
            let expected = (32768 / (rate / PCM) as usize - (0.001 * PCM as f64) as usize) * 2;
            assert_eq!(buf.len(), expected);
            if buf.len() > 60 {
                assert!(buf[60..].iter().all(|v| v.abs() < 0.0005));
            }
        }
    }

    #[test]
    fn near_dsd_dxd_multirate_decimation() {
        for target_pcm in NEAR_DSD_RATES {
            let h = Header {
                rate: 2_822_400,
                channels: 2,
                block: 4096,
                data: 0,
                samples: 32768,
                lsb: true,
                metadata_offset: 0,
            };
            let input = Cursor::new(vec![0x69; 8192]);
            let mut dsd = Dsd::open_at_rate(input, h, 0.0, target_pcm, 6.0).unwrap();
            assert_eq!(dsd.pcm_rate(), target_pcm);
            let mut buf = vec![];
            dsd.decode(&mut buf).unwrap();
            assert_eq!(buf.len(), (32768 / (2_822_400 / target_pcm) as usize) * 2);
            assert!(buf.iter().all(|v| v.is_finite() && v.abs() < 0.001));
        }
    }

    #[test]
    fn dop_v11_markers_and_bit_exact_packing() {
        // Test DSF (LSB-first planar blocks): byte 0xA1 reversed -> 0x85, 0x3C reversed -> 0x3C
        let mut block = vec![0u8; 8192];
        // Left channel first 4 bytes
        block[0] = 0b1010_0001; // rev -> 0b1000_0101 (0x85)
        block[1] = 0b0011_1100; // rev -> 0b0011_1100 (0x3C)
        block[2] = 0b1111_0000; // rev -> 0b0000_1111 (0x0F)
        block[3] = 0b0000_0001; // rev -> 0b1000_0000 (0x80)
        // Right channel first 4 bytes
        block[4096] = 0b1100_0000; // rev -> 0b0000_0011 (0x03)
        block[4097] = 0b0101_0101; // rev -> 0b1010_1010 (0xAA)
        block[4098] = 0b0000_1111; // rev -> 0b1111_0000 (0xF0)
        block[4099] = 0b1000_0000; // rev -> 0b0000_0001 (0x01)

        let h = Header {
            rate: 2_822_400,
            channels: 2,
            block: 4096,
            data: 0,
            samples: 32, // 4 bytes = 2 DoP frames
            lsb: true,
            metadata_offset: 0,
        };
        // 24-bit container (3 bytes LE: [b1, b0, marker])
        let mut raw = RawDsd::open(Cursor::new(block.clone()), h, 0.0).unwrap();
        let mut out24 = vec![];
        let mut toggle = false;
        let frames = raw.read_dop_frames(2, 3, &mut out24, &mut toggle, 16).unwrap();
        assert_eq!(frames, 2);
        assert_eq!(
            out24,
            vec![
                // Frame 0 (marker 0x05): L=[b1=0x3C, b0=0x85, 0x05], R=[b1=0xAA, b0=0x03, 0x05]
                0x3C, 0x85, 0x05, 0xAA, 0x03, 0x05,
                // Frame 1 (marker 0xFA): L=[b1=0x80, b0=0x0F, 0xFA], R=[b1=0x01, b0=0xF0, 0xFA]
                0x80, 0x0F, 0xFA, 0x01, 0xF0, 0xFA,
            ]
        );

        // 32-bit padded container (4 bytes LE: [0x00, b1, b0, marker])
        let mut raw32 = RawDsd::open(Cursor::new(block.clone()), h, 0.0).unwrap();
        let mut out32 = vec![];
        let mut toggle32 = false;
        assert_eq!(
            raw32.read_dop_frames(2, 4, &mut out32, &mut toggle32, 16).unwrap(),
            2
        );
        assert_eq!(
            out32,
            vec![
                0x00, 0x3C, 0x85, 0x05, 0x00, 0xAA, 0x03, 0x05,
                0x00, 0x80, 0x0F, 0xFA, 0x00, 0x01, 0xF0, 0xFA,
            ]
        );

        // Planar native ASIO read preserves LSB when requested with zero bit flip
        let mut raw_asio = RawDsd::open(Cursor::new(block), h, 0.0).unwrap();
        let (mut l, mut r) = ([0u8; 4], [0u8; 4]);
        assert_eq!(raw_asio.read_planar_bytes(&mut l, &mut r, true).unwrap(), 4);
        assert_eq!(l, [0b1010_0001, 0b0011_1100, 0b1111_0000, 0b0000_0001]);
        assert_eq!(r, [0b1100_0000, 0b0101_0101, 0b0000_1111, 0b1000_0000]);
    }

    #[test]
    fn rejects_truncated_dsf() {
        let mut b = vec![0; 92];
        b[..4].copy_from_slice(b"DSD ");
        assert!(Header::parse(&mut Cursor::new(b)).is_none());
    }
}
