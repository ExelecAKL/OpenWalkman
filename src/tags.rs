use crate::dsd;
use lofty::{
    file::{AudioFile, FileType, TaggedFileExt},
    probe::Probe,
    tag::{Accessor, ItemKey},
};
use serde_json::{json, Value};
use std::io::{BufReader, Read, Seek};

pub fn inspect<R: Read + Seek>(source: R, art: &mut Vec<u8>) -> Option<Value> {
    let mut buf = BufReader::with_capacity(128 * 1024, source);
    if let Some(d) = dsd::Header::parse(&mut buf) {
        return Some(d.info());
    }
    buf.rewind().ok()?;
    let file = Probe::new(buf).guess_file_type().ok()?.read().ok()?;
    let p = file.properties();
    let format = match file.file_type() {
        FileType::Aac => "AAC",
        FileType::Aiff => "AIFF",
        FileType::Flac => "FLAC",
        FileType::Mpeg => "MP3",
        FileType::Mp4 if p.bit_depth().is_some() => "ALAC",
        FileType::Mp4 => "AAC",
        FileType::Wav => "WAV",
        FileType::Vorbis => "Vorbis",
        _ => return None,
    };
    let mut info = json!({"format":format,"rate":p.sample_rate(),"bits":p.bit_depth(),
        "bitrate":p.audio_bitrate().or_else(||p.overall_bitrate()),"duration":p.duration().as_secs_f64(),
        "channels":p.channels(),"hires":matches!(format,"ALAC"|"WAV"|"FLAC"|"AIFF") &&
         ((p.sample_rate().unwrap_or(0)>48000 && p.bit_depth().unwrap_or(0)>=16) ||
         (p.sample_rate().unwrap_or(0)>=44100 && p.bit_depth().unwrap_or(0)>16))});
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        info["title"] = json!(tag.title());
        info["artist"] = json!(tag.artist());
info["album"] = json!(tag.album());
        info["genre"] = json!(tag.genre());
        info["lyrics"] = json!(tag.get_string(&ItemKey::Lyrics));
        if let Some(pic) = tag
            .pictures()
            .first()
            .filter(|p| p.data().len() < 16 * 1024 * 1024)
        {
            art.extend_from_slice(pic.data());
        }
    }
    Some(info)
}
