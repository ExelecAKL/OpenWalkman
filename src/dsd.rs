//! DSF and uncompressed DSDIFF streaming. Read in channel blocks and
//! low-pass the 1-bit stream before decimation to 88.2 kHz PCM.
use serde_json::{json, Value};
use std::io::{Read, Seek, SeekFrom};

pub const PCM: u32 = 88200;
#[derive(Debug, Clone, Copy)]
pub struct Header {
    rate: u32,
    channels: usize,
    block: usize,
    data: u64,
    samples: u64,
    lsb: bool,
}
impl Header {
    pub fn info(&self) -> Value {
        json!({"format":"DSD","container":if self.block==1{"DFF"}else{"DSF"},
            "rate":self.rate,"bits":1,"channels":self.channels,"duration":self.samples as f64/self.rate as f64,
            "hires":true,"pcm":PCM})
    }
    pub fn parse<R: Read + Seek>(file: &mut R) -> Option<Self> {
        let len = file.seek(SeekFrom::End(0)).ok()?;
        file.rewind().ok()?;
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
                Self {
                    rate: le(56),
                    channels,
                    block: 4096,
                    data: 92,
                    samples,
                    lsb: le(60) == 1,
                }
            }
            b"FRM8" if &b[12..16] == b"DSD " => {
                let (mut rate, mut channels, mut pos) = (0, 0, 16u64);
                let (data, bytes) = loop {
                    if pos > len - 12 {
                        return None;
                    }
                    file.seek(SeekFrom::Start(pos)).ok()?;
                    let mut head = [0; 12];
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
                            let mut v = [0; 4];
                            file.read_exact(&mut v).ok()?;
                            rate = u32::from_be_bytes(v);
                        }
                        b"CHNL" if size >= 2 => {
                            let mut v = [0; 2];
                            file.read_exact(&mut v).ok()?;
                            channels = u16::from_be_bytes(v) as usize;
                        }
                        b"DSD " => break (pos, size),
                        b"DST " => return None,
                        _ => {}
                    }
                    pos += size + (size % 2);
                };
                Self {
                    rate,
                    channels,
                    block: 1,
                    data,
                    samples: bytes.checked_div(channels as u64)?.checked_mul(8)?,
                    lsb: false,
                }
            }
            _ => return None,
        };
        (matches!(h.rate, 2822400 | 5644800 | 11289600)
            && matches!(h.channels, 1 | 2)
            && h.samples > 0)
            .then_some(h)
    }
}

// One table per group of eight coefficients. Each entry is the signed
// contribution of one possible DSD byte to a Blackman-windowed sinc.
fn kernel(rate: u32) -> Vec<[f32; 256]> {
    let taps = (rate / PCM) as usize * 24;
    let fc = 30000.0 / rate as f64;
    let mut coeff = Vec::with_capacity(taps);
    for i in 0..taps {
        let x = (i as f64 - (taps - 1) as f64 / 2.) * std::f64::consts::PI;
        let phase = std::f64::consts::TAU * i as f64 / (taps - 1) as f64;
        let window = 0.42 - 0.5 * phase.cos() + 0.08 * (2. * phase).cos();
        coeff.push((2. * fc * x).sin() / x * window);
    }
    let scale = coeff.iter().sum::<f64>();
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

pub struct Dsd<R> {
    h: Header,
    file: R,
    table: Vec<[f32; 256]>,
    history: [Vec<u8>; 2],
    buf: Vec<u8>,
    offset: usize,
    head: usize,
    remaining: u64,
}
impl<R: Read + Seek> Dsd<R> {
    pub fn open(mut file: R, h: Header, start: f64) -> Option<Self> {
        let stride = h.rate as u64 / PCM as u64;
        let frame = ((start * PCM as f64) as u64).min(h.samples / stride);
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
        let table = kernel(h.rate);
        let history = std::array::from_fn(|_| vec![0x69; table.len() * 2]);
        Some(Self {
            file,
            h,
            table,
            history,
            buf,
            offset,
            head: 0,
            remaining: h.samples / stride - frame,
        })
    }
    pub fn decode(&mut self, out: &mut Vec<f32>) -> std::io::Result<()> {
        let n = self.table.len();
        for _ in 0..self.remaining.min(22050) {
            for _ in 0..self.h.rate / PCM / 8 {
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
                out.push(
                    self.table
                        .iter()
                        .zip(samples)
                        .map(|(t, &b)| t[b as usize])
                        .sum(),
                );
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
        for rate in [2822400, 5644800, 11289600] {
            let h = Header {
                rate,
                channels: 2,
                block: 4096,
                data: 0,
                samples: 32768,
                lsb: true,
            };
            let input = Cursor::new(vec![0x69; 8192]);
            let mut dsd = Dsd::open(input, h, 0.001).unwrap();
            let mut buf = vec![];
            dsd.decode(&mut buf).unwrap();
            assert_eq!(buf.len(), (32768 / (rate / PCM) as usize - 88) * 2);
            assert!(buf[60..].iter().all(|v| v.abs() < 0.0001));
        }
    }
    #[test]
    fn rejects_truncated_dsf() {
        let mut b = vec![0; 92];
        b[..4].copy_from_slice(b"DSD ");
        assert!(Header::parse(&mut Cursor::new(b)).is_none());
    }
}
