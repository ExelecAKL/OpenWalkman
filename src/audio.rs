use crate::dsd;
use serde_json::{json, Value};
use std::io::BufReader;
use symphonia::core::{
    audio::SampleBuffer,
    codecs::Decoder,
    errors::Error,
    formats::{FormatReader, SeekMode, SeekTo},
    io::{MediaSource,MediaSourceStream},
    probe::Hint,
    units::Time,
};

pub enum Stream {
    Dsd(dsd::Dsd<BufReader<Box<dyn MediaSource>>>),
    Audio {
        reader: Box<dyn FormatReader>,
        decoder: Box<dyn Decoder>,
        id: u32,
        rate: u32,
        channels: usize,
        skip: usize,
    },
}
impl Stream {
    pub fn new(mut source: impl MediaSource + 'static, start: f64) -> Result<(Self, Value), String> {
        if let Some(h) = dsd::Header::parse(&mut source) {
            let reader = BufReader::with_capacity(256 * 1024, Box::new(source) as Box<dyn MediaSource>);
            return Ok((
                Self::Dsd(dsd::Dsd::open(reader, h, start).ok_or("Invalid DSD stream")?),
                h.info(),
            ));
        }
        source.rewind().map_err(|e| e.to_string())?;
        let stream = MediaSourceStream::new(Box::new(source), Default::default());
        let mut reader = symphonia::default::get_probe()
            .format(
                &Hint::new(),
                stream,
                &Default::default(),
                &Default::default(),
            )
            .map_err(|_| "Unsupported audio format")?
            .format;
        let track = reader.default_track().ok_or("No audio track")?;
        let id = track.id;
        let params = &track.codec_params;
        let decoder = symphonia::default::get_codecs()
            .make(params, &Default::default())
            .map_err(|_| "Decoder unavailable")?;
        let rate = params.sample_rate.ok_or("Missing sample rate")?;
        let channels = params.channels.ok_or("Unknown channels")?.count();
        if !(1..=2).contains(&channels) || !(8000..=384000).contains(&rate) {
            return Err("Use a mono or stereo source at 8–384 kHz".into());
        }
        let mut skip = 0;
        if start > 0. {
            let pos = reader
                .seek(
                    SeekMode::Accurate,
                    SeekTo::Time {
                        time: Time::from(start),
                        track_id: Some(id),
                    },
                )
                .map_err(|_| "Cannot seek in this file")?;
            skip = pos.required_ts.saturating_sub(pos.actual_ts) as usize;
        }
        Ok((
            Self::Audio {
                reader,
                decoder,
                id,
                rate,
                channels,
                skip,
            },
            json!({"pcm":rate,"channels":channels}),
        ))
    }
    pub fn decode(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
        match self {
            Self::Dsd(stream) => stream.decode(out).map_err(|e| e.to_string()),
            Self::Audio {
                reader,
                decoder,
                id,
                rate,
                channels,
                skip,
            } => {
                while out.len() < *rate as usize * *channels / 4 {
                    let packet = match reader.next_packet() {
                        Ok(p) => p,
                        Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                            break
                        }
                        Err(e) => return Err(e.to_string()),
                    };
                    if packet.track_id() != *id {
                        continue;
                    }
                    let audio = decoder.decode(&packet).map_err(|e| e.to_string())?;
                    if audio.spec().rate != *rate || audio.spec().channels.count() != *channels {
                        return Err("Format changed".into());
                    }
                    let mut buf = SampleBuffer::<f32>::new(audio.capacity() as u64, *audio.spec());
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
