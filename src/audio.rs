use crate::dsd;
use serde_json::{json, Value};
use std::io::{BufReader, ErrorKind, Read, Seek, SeekFrom};
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{Decoder, DecoderOptions, CODEC_TYPE_MP1, CODEC_TYPE_MP2, CODEC_TYPE_MP3},
    errors::Error,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::{MediaSource, MediaSourceStream},
    probe::Hint,
    units::{Time, TimeBase},
};

/// Seekable, thread-safe byte stream used for both local files and bit-perfect LAN streaming.
pub trait ReadSeek: Read + Seek + Send + Sync {}
impl<T: Read + Seek + Send + Sync> ReadSeek for T {}

/// Thin `symphonia::core::io::MediaSource` adapter around any `Box<dyn ReadSeek>`.
pub struct SeekableMedia {
    inner: Box<dyn ReadSeek>,
    len: Option<u64>,
}

impl SeekableMedia {
    pub fn new(inner: Box<dyn ReadSeek>, len: Option<u64>) -> Self {
        Self { inner, len }
    }
}

impl Read for SeekableMedia {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl Seek for SeekableMedia {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

impl MediaSource for SeekableMedia {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}

/// Maximum consecutive corrupt/reservoir-starved packets skipped before surfacing a real decode error.
const MAX_CONSECUTIVE_DECODE_ERRORS: usize = 64;

/// Preroll window (seconds) before target seek timestamp on MPEG Layer I/II/III streams so the
/// MP3 bit reservoir (`main_data_begin`) naturally primes without `mpa: invalid main_data offset`.
const MPEG_SEEK_PREROLL_SECS: f64 = 0.18;

pub enum Stream {
    Dsd(dsd::Dsd<BufReader<Box<dyn MediaSource>>>),
    Audio {
        reader: Box<dyn FormatReader>,
        decoder: Box<dyn Decoder>,
        id: u32,
        rate: u32,
        channels: usize,
        is_mpeg: bool,
        time_base: Option<TimeBase>,
        skip: usize,
        decoded_any: bool,
        scratch: Option<SampleBuffer<f32>>,
    },
}

fn time_to_secs(t: Time) -> f64 {
    t.seconds as f64 + t.frac
}

fn packet_skip_frames(dur: u64, time_base: Option<TimeBase>, rate: u32) -> usize {
    if dur == 0 {
        return 0;
    }
    if let Some(tb) = time_base {
        (time_to_secs(tb.calc_time(dur)) * rate as f64).round() as usize
    } else {
        dur as usize
    }
}

impl Stream {
    pub fn new(source: impl MediaSource + 'static, start: f64) -> Result<(Self, Value), String> {
        Self::new_with_dsd_pcm(source, start, dsd::PCM, 0.0)
    }

    pub fn new_with_dsd_pcm(
        mut source: impl MediaSource + 'static,
        start: f64,
        dsd_pcm_rate: u32,
        dsd_gain_db: f32,
    ) -> Result<(Self, Value), String> {
        if let Some(h) = dsd::Header::parse(&mut source) {
            let reader =
                BufReader::with_capacity(256 * 1024, Box::new(source) as Box<dyn MediaSource>);
            let mut info = h.info();
            let stream = dsd::Dsd::open_at_rate(reader, h, start, dsd_pcm_rate, dsd_gain_db)
                .ok_or("Invalid DSD stream")?;
            info["pcm"] = stream.pcm_rate().into();
            return Ok((Self::Dsd(stream), info));
        }
        source.rewind().map_err(|e| e.to_string())?;
        let stream = MediaSourceStream::new(Box::new(source), Default::default());
        let fmt_opts = FormatOptions {
            enable_gapless: true,
            ..Default::default()
        };
        let mut reader = symphonia::default::get_probe()
            .format(&Hint::new(), stream, &fmt_opts, &Default::default())
            .map_err(|_| "Unsupported audio format")?
            .format;
        let track = reader.default_track().ok_or("No audio track")?;
        let id = track.id;
        let params = track.codec_params.clone();
        let is_mpeg = matches!(
            params.codec,
            CODEC_TYPE_MP1 | CODEC_TYPE_MP2 | CODEC_TYPE_MP3
        );
        let time_base = params.time_base;
        let mut decoder = symphonia::default::get_codecs()
            .make(&params, &DecoderOptions::default())
            .map_err(|_| "Decoder unavailable")?;
        let rate = params.sample_rate.ok_or("Missing sample rate")?;
        let channels = params.channels.ok_or("Unknown channels")?.count();
        if !(1..=2).contains(&channels) || !(8000..=384000).contains(&rate) {
            return Err("Use a mono or stereo source at 8–384 kHz".into());
        }
        let mut skip = 0usize;
        if start > 0. {
            let seek_target = if is_mpeg {
                (start - MPEG_SEEK_PREROLL_SECS).max(0.0)
            } else {
                start
            };
            let req = SeekTo::Time {
                time: Time::from(seek_target),
                track_id: Some(id),
            };
            let pos = reader
                .seek(SeekMode::Accurate, req)
                .or_else(|_| {
                    reader.seek(
                        SeekMode::Coarse,
                        SeekTo::Time {
                            time: Time::from(seek_target),
                            track_id: Some(id),
                        },
                    )
                })
                .map_err(|_| "Cannot seek in this file")?;
            decoder.reset();
            skip = if let Some(tb) = time_base {
                let actual_sec = time_to_secs(tb.calc_time(pos.actual_ts));
                ((start - actual_sec).max(0.0) * rate as f64).round() as usize
            } else {
                let extra = if is_mpeg {
                    ((start - seek_target).max(0.0) * rate as f64).round() as usize
                } else {
                    0
                };
                pos.required_ts.saturating_sub(pos.actual_ts) as usize + extra
            };
        }
        Ok((
            Self::Audio {
                reader,
                decoder,
                id,
                rate,
                channels,
                is_mpeg,
                time_base,
                skip,
                decoded_any: false,
                scratch: None,
            },
            json!({"pcm": rate, "channels": channels}),
        ))
    }

    pub fn rate(&self) -> u32 {
        match self {
            Self::Dsd(s) => s.pcm_rate(),
            Self::Audio { rate, .. } => *rate,
        }
    }

    pub fn channels(&self) -> usize {
        match self {
            Self::Dsd(s) => s.channels(),
            Self::Audio { channels, .. } => *channels,
        }
    }

    /// Fast in-place seek without re-opening or re-probing the audio container.
    /// Used by real-time TPS-L2 cassette Cue/Review scrubbing and instant seek transitions.
    pub fn seek(&mut self, start: f64) -> Result<(), String> {
        let start = start.max(0.0);
        match self {
            Self::Dsd(s) => s.seek(start).map_err(|e| e.to_string()),
            Self::Audio {
                reader,
                decoder,
                id,
                rate,
                is_mpeg,
                time_base,
                skip,
                ..
            } => {
                let seek_target = if *is_mpeg && start > 0.0 {
                    (start - MPEG_SEEK_PREROLL_SECS).max(0.0)
                } else {
                    start
                };
                let pos = reader
                    .seek(
                        SeekMode::Accurate,
                        SeekTo::Time {
                            time: Time::from(seek_target),
                            track_id: Some(*id),
                        },
                    )
                    .or_else(|_| {
                        reader.seek(
                            SeekMode::Coarse,
                            SeekTo::Time {
                                time: Time::from(seek_target),
                                track_id: Some(*id),
                            },
                        )
                    })
                    .map_err(|_| "Cannot seek in this file".to_owned())?;
                decoder.reset();
                *skip = if start <= 0.0 {
                    0
                } else if let Some(tb) = *time_base {
                    let actual_sec = time_to_secs(tb.calc_time(pos.actual_ts));
                    ((start - actual_sec).max(0.0) * *rate as f64).round() as usize
                } else {
                    let extra = if *is_mpeg {
                        ((start - seek_target).max(0.0) * *rate as f64).round() as usize
                    } else {
                        0
                    };
                    pos.required_ts.saturating_sub(pos.actual_ts) as usize + extra
                };
                Ok(())
            }
        }
    }

    pub fn decode(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
        let default_frames = match self {
            Self::Dsd(s) => (s.pcm_rate() as usize / 4).max(4096),
            Self::Audio { rate, .. } => (*rate as usize / 16).max(1024),
        };
        self.decode_frames(out, default_frames)
    }

    pub fn decode_frames(&mut self, out: &mut Vec<f32>, max_frames: usize) -> Result<(), String> {
        match self {
            Self::Dsd(stream) => stream
                .decode_frames(out, max_frames)
                .map_err(|e| e.to_string()),
            Self::Audio {
                reader,
                decoder,
                id,
                rate,
                channels,
                is_mpeg: _,
                time_base,
                skip,
                decoded_any,
                scratch,
            } => {
                let target_samples = max_frames.max(256).saturating_mul(*channels);
                let mut consecutive_errors = 0usize;
                while out.len() < target_samples {
                    let packet = match reader.next_packet() {
                        Ok(p) => p,
                        Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
                        Err(Error::ResetRequired) => {
                            decoder.reset();
                            continue;
                        }
                        Err(Error::DecodeError(msg)) => {
                            consecutive_errors += 1;
                            if consecutive_errors >= MAX_CONSECUTIVE_DECODE_ERRORS {
                                if *decoded_any {
                                    break;
                                }
                                return Err(format!("malformed stream: {msg}"));
                            }
                            continue;
                        }
                        Err(Error::IoError(e)) => {
                            if *decoded_any || !out.is_empty() {
                                break;
                            }
                            return Err(e.to_string());
                        }
                        Err(e) => return Err(e.to_string()),
                    };
                    if packet.track_id() != *id {
                        continue;
                    }
                    let audio = match decoder.decode(&packet) {
                        Ok(a) => a,
                        Err(Error::DecodeError(msg)) => {
                            // MP3 bit-reservoir underflow (`mpa: invalid main_data offset`) on seek,
                            // post-header splice, or isolated damaged frame: skip cleanly so the
                            // reservoir refills on subsequent frames instead of aborting playback.
                            if *skip > 0 {
                                let skipped = packet_skip_frames(packet.dur(), *time_base, *rate);
                                *skip = skip.saturating_sub(skipped);
                            }
                            consecutive_errors += 1;
                            if consecutive_errors >= MAX_CONSECUTIVE_DECODE_ERRORS {
                                if *decoded_any {
                                    break;
                                }
                                return Err(format!("malformed stream: {msg}"));
                            }
                            continue;
                        }
                        Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => {
                            consecutive_errors += 1;
                            if consecutive_errors >= MAX_CONSECUTIVE_DECODE_ERRORS {
                                break;
                            }
                            continue;
                        }
                        Err(Error::ResetRequired) => {
                            decoder.reset();
                            continue;
                        }
                        Err(e) => return Err(e.to_string()),
                    };
                    if audio.spec().rate != *rate || audio.spec().channels.count() != *channels {
                        consecutive_errors += 1;
                        if consecutive_errors >= MAX_CONSECUTIVE_DECODE_ERRORS {
                            return Err("Format changed".into());
                        }
                        continue;
                    }
                    consecutive_errors = 0;
                    *decoded_any = true;
                    let needed_frames = audio.capacity();
                    let needed_samples = needed_frames.saturating_mul(*channels);
                    let reuse = scratch
                        .as_ref()
                        .is_some_and(|b| b.capacity() >= needed_samples);
                    if !reuse {
                        *scratch = Some(SampleBuffer::<f32>::new(
                            needed_frames as u64,
                            *audio.spec(),
                        ));
                    }
                    let buf = scratch.as_mut().unwrap();
                    buf.copy_interleaved_ref(audio);
                    let drop = (*skip).min(buf.samples().len() / *channels);
                    *skip -= drop;
                    out.extend_from_slice(&buf.samples()[drop * *channels..]);
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Builds a valid MPEG-1 Layer III (44.1 kHz, 128 kbps, stereo, 417 bytes/frame) frame.
    /// `main_data_begin` sets the 9-bit MP3 bit-reservoir back-pointer in side info.
    /// `gr0_ch0_part2_3` sets Granule 0 Channel 0's 12-bit `part2_3_length` (bits 20..32 of side info).
    fn make_mp3_frame(main_data_begin: u16, gr0_ch0_part2_3: u16) -> Vec<u8> {
        // Header: 0xFF 0xFB (MPEG1 Layer III, no CRC), 0x90 (128 kbps, 44.1 kHz, no pad), 0x00 (Stereo)
        let mut frame = vec![0u8; 417];
        frame[0] = 0xFF;
        frame[1] = 0xFB;
        frame[2] = 0x90;
        frame[3] = 0x00;
        // Side info starts at byte 4; first 9 bits (0..9) are `main_data_begin`.
        frame[4] = ((main_data_begin >> 1) & 0xFF) as u8;
        frame[5] = ((main_data_begin & 1) << 7) as u8;
        // Granule 0, Channel 0 `part2_3_length` occupies side-info bits 20..32 (low nibble of byte 6 + byte 7).
        let p23 = gr0_ch0_part2_3 & 0x0FFF;
        frame[6] |= ((p23 >> 8) & 0x0F) as u8;
        frame[7] = (p23 & 0xFF) as u8;
        frame
    }

    #[test]
    fn mp3_recovers_from_invalid_main_data_offset_and_decodes_audio() {
        // Frame 0 has main_data_begin = 10 (underflow = 80 bits) and gr0 part2_3_length = 4095,
        // placing Granule 1's byte_index (501) past main_data.len() (381) — the exact real-world
        // condition that triggers Symphonia's `Error::DecodeError("mpa: invalid main_data offset")`.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&make_mp3_frame(10, 4095));
        for _ in 0..16 {
            bytes.extend_from_slice(&make_mp3_frame(0, 0));
        }

        // First verify raw Symphonia actually rejects Frame 0 with `invalid main_data offset`
        // so this test is guaranteed to exercise the exact real-world bug.
        {
            let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes.clone())), Default::default());
            let mut probe = symphonia::default::get_probe()
                .format(&Hint::new(), mss, &FormatOptions::default(), &Default::default())
                .unwrap()
                .format;
            let params = probe.default_track().unwrap().codec_params.clone();
            let mut raw_dec = symphonia::default::get_codecs()
                .make(&params, &DecoderOptions::default())
                .unwrap();
            let pkt0 = probe.next_packet().unwrap();
            let err = raw_dec.decode(&pkt0).err().expect("Frame 0 must trigger mpa error");
            assert!(
                err.to_string().contains("invalid main_data offset"),
                "Unexpected error: {err}"
            );
        }

        // Now verify our resilient Stream recovers seamlessly and decodes valid stereo PCM!
        let (mut stream, info) = Stream::new(Cursor::new(bytes), 0.0).unwrap();
        assert_eq!(info["pcm"], 44100);
        assert_eq!(info["channels"], 2);
        let mut total = Vec::new();
        let mut chunk = Vec::new();
        loop {
            chunk.clear();
            stream.decode(&mut chunk).unwrap();
            if chunk.is_empty() {
                break;
            }
            total.extend_from_slice(&chunk);
        }
        assert!(
            total.len() >= 1152 * 2 * 15,
            "Expected decoded MP3 PCM frames across reusable decode slices, got {}",
            total.len()
        );
    }

    #[test]
    fn mp3_seek_with_reservoir_preroll_succeeds_without_malformed_error() {
        let mut bytes = Vec::new();
        // Clean frames interspersed with non-zero reservoir pointers; seeking mid-track uses preroll.
        bytes.extend_from_slice(&make_mp3_frame(0, 0));
        for i in 0..40 {
            let bad = i == 19; // Simulate reservoir-damaged frame right around 0.5s seek boundary
            bytes.extend_from_slice(&make_mp3_frame(if bad { 10 } else { 120 }, if bad { 4095 } else { 0 }));
        }
        // Seek into the middle (~0.5s) where frames have non-zero reservoir & a bad boundary frame
        let (mut stream, info) = Stream::new(Cursor::new(bytes), 0.5).unwrap();
        assert_eq!(info["pcm"], 44100);
        let mut out = Vec::new();
        stream.decode(&mut out).unwrap();
        assert!(!out.is_empty(), "Expected audio samples after MP3 seek with preroll");
    }

    #[test]
    fn corrupt_mp3_stream_respects_consecutive_error_guard() {
        // 80 consecutive frames triggering `mpa: invalid main_data offset` with ZERO valid frames
        // must fail cleanly once MAX_CONSECUTIVE_DECODE_ERRORS is reached.
        let mut bytes = Vec::new();
        for _ in 0..80 {
            bytes.extend_from_slice(&make_mp3_frame(10, 4095));
        }
        let (mut stream, _) = Stream::new(Cursor::new(bytes), 0.0).unwrap();
        let mut out = Vec::new();
        let res = stream.decode(&mut out);
        assert!(res.is_err(), "Expected error after exceeding consecutive decode error guard");
        assert!(res.unwrap_err().contains("invalid main_data offset"));
    }

    #[test]
    fn in_place_seek_supports_forward_and_reverse_cue_hops() {
        let mut bytes = Vec::new();
        for _ in 0..80 {
            bytes.extend_from_slice(&make_mp3_frame(0, 0));
        }
        let (mut stream, _) = Stream::new(Cursor::new(bytes), 0.0).unwrap();
        assert_eq!(stream.rate(), 44100);
        assert_eq!(stream.channels(), 2);
        let mut buf = Vec::new();
        for target in [0.6, 1.2, 0.3, 0.0] {
            stream.seek(target).unwrap();
            buf.clear();
            stream.decode_frames(&mut buf, 2048).unwrap();
            assert!(!buf.is_empty(), "Expected audio after in-place seek to {target}s");
        }
    }

    #[test]
    fn seekable_media_wrapper_decodes_and_seeks_identically() {
        let mut bytes = Vec::new();
        for _ in 0..40 {
            bytes.extend_from_slice(&make_mp3_frame(0, 0));
        }
        let len = bytes.len() as u64;
        let media = SeekableMedia::new(Box::new(Cursor::new(bytes.clone())), Some(len));
        let (mut wrapped, _) = Stream::new(media, 0.25).unwrap();
        let (mut direct, _) = Stream::new(Cursor::new(bytes), 0.25).unwrap();
        let (mut a, mut b) = (Vec::new(), Vec::new());
        wrapped.decode_frames(&mut a, 2048).unwrap();
        direct.decode_frames(&mut b, 2048).unwrap();
        assert!(!a.is_empty());
        assert_eq!(a, b);
    }
}
