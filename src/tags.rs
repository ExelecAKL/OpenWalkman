use crate::dsd;
use lofty::{
    config::ParseOptions,
    file::{AudioFile, FileType, TaggedFileExt},
    probe::Probe,
    tag::{Accessor, ItemKey},
};
use serde_json::{json, Value};
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};

fn extract_tag_fields(tag: &lofty::tag::Tag, info: &mut Value, art: &mut Vec<u8>) {
    if let Some(t) = tag.title() {
        info["title"] = json!(t);
    }
    let mut multi_artists: Vec<&str> = Vec::new();
    for a in tag.get_strings(&ItemKey::TrackArtist) {
        let trimmed = a.trim();
        if !trimmed.is_empty()
            && !multi_artists
                .iter()
                .any(|x| x.eq_ignore_ascii_case(trimmed))
        {
            multi_artists.push(trimmed);
        }
    }
    if !multi_artists.is_empty() {
        info["artist"] = json!(multi_artists.join(", "));
    } else if let Some(a) = tag.artist() {
        info["artist"] = json!(a);
    }
    if let Some(al) = tag.album() {
        info["album"] = json!(al);
    }
    if let Some(g) = tag.genre() {
        info["genre"] = json!(g);
    }
    if let Some(l) = tag.get_string(&ItemKey::Lyrics) {
        info["lyrics"] = json!(l);
    }
    if let Some(pic) = tag
        .pictures()
        .first()
        .filter(|p| p.data().len() < 16 * 1024 * 1024)
    {
        art.extend_from_slice(pic.data());
    }
}

pub fn inspect<R: Read + Seek>(source: R, art: &mut Vec<u8>) -> Option<Value> {
    let mut buf = BufReader::with_capacity(128 * 1024, source);
    if let Some(d) = dsd::Header::parse(&mut buf) {
        let mut info = d.info();
        if let Some(offset) = d.metadata_offset() {
            if buf.seek(SeekFrom::Start(offset)).is_ok() {
                let mut id3_bytes = Vec::new();
                if buf.by_ref().take(16 * 1024 * 1024).read_to_end(&mut id3_bytes).is_ok()
                    && id3_bytes.starts_with(b"ID3")
                {
                    if let Ok(tagged) = Probe::with_file_type(Cursor::new(id3_bytes), FileType::Mpeg)
                        .options(ParseOptions::new().read_properties(false))
                        .read()
                    {
                        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
                            extract_tag_fields(tag, &mut info, art);
                        }
                    }
                }
            }
        }
        return Some(info);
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
    let mut info = json!({
        "format": format,
        "rate": p.sample_rate(),
        "bits": p.bit_depth(),
        "bitrate": p.audio_bitrate().or_else(|| p.overall_bitrate()),
        "duration": p.duration().as_secs_f64(),
        "channels": p.channels(),
        "hires": matches!(format, "ALAC" | "WAV" | "FLAC" | "AIFF")
            && ((p.sample_rate().unwrap_or(0) > 48000 && p.bit_depth().unwrap_or(0) >= 16)
                || (p.sample_rate().unwrap_or(0) >= 44100 && p.bit_depth().unwrap_or(0) > 16))
    });
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        extract_tag_fields(tag, &mut info, art);
    }
    Some(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsf_id3v2_metadata_extraction() {
        // Minimal valid stereo DSD64 DSF file (92-byte header + 8192-byte silence block + ID3v2.3 tag)
        let mut id3 = Vec::new();
        // Build TIT2 ("Moonlight") + TPE1 ("Sony Reference") frames
        let mut body = Vec::new();
        for (id, text) in [(b"TIT2", "Moonlight"), (b"TPE1", "Sony Reference")] {
            body.extend_from_slice(id);
            let payload_len = 1 + text.len();
            body.extend_from_slice(&(payload_len as u32).to_be_bytes());
            body.extend_from_slice(&[0, 0]);
            body.push(3); // UTF-8
            body.extend_from_slice(text.as_bytes());
        }
        id3.extend_from_slice(b"ID3");
        id3.extend_from_slice(&[3, 0, 0]); // ID3v2.3.0
        let sz = body.len() as u32;
        id3.extend_from_slice(&[
            ((sz >> 21) & 0x7F) as u8,
            ((sz >> 14) & 0x7F) as u8,
            ((sz >> 7) & 0x7F) as u8,
            (sz & 0x7F) as u8,
        ]);
        id3.extend_from_slice(&body);

        let data_bytes = 8192u64;
        let meta_offset = 92u64 + data_bytes;
        let total_size = meta_offset + id3.len() as u64;

        let mut dsf = vec![0u8; 92];
        dsf[0..4].copy_from_slice(b"DSD ");
        dsf[4..12].copy_from_slice(&28u64.to_le_bytes());
        dsf[12..20].copy_from_slice(&total_size.to_le_bytes());
        dsf[20..28].copy_from_slice(&meta_offset.to_le_bytes());
        dsf[28..32].copy_from_slice(b"fmt ");
        dsf[32..40].copy_from_slice(&52u64.to_le_bytes());
        dsf[40..44].copy_from_slice(&1u32.to_le_bytes()); // format version
        dsf[44..48].copy_from_slice(&0u32.to_le_bytes()); // format id (DSD raw)
        dsf[48..52].copy_from_slice(&2u32.to_le_bytes()); // stereo
        dsf[52..56].copy_from_slice(&2u32.to_le_bytes()); // channel count
        dsf[56..60].copy_from_slice(&2_822_400u32.to_le_bytes()); // DSD64
        dsf[60..64].copy_from_slice(&1u32.to_le_bytes()); // LSB-first
        dsf[64..72].copy_from_slice(&32_768u64.to_le_bytes()); // sample count
        dsf[72..76].copy_from_slice(&4096u32.to_le_bytes()); // block size
        dsf[80..84].copy_from_slice(b"data");
        dsf[84..92].copy_from_slice(&(12 + data_bytes).to_le_bytes());
        dsf.extend(std::iter::repeat_n(0x69u8, data_bytes as usize));
        dsf.extend_from_slice(&id3);

        let mut art = Vec::new();
        let info = inspect(Cursor::new(dsf), &mut art).expect("DSF inspect succeeded");
        assert_eq!(info["format"], "DSD");
        assert_eq!(info["dsd_multiple"], 64);
        assert_eq!(info["dop_rate"], 176_400);
        assert_eq!(info["title"], "Moonlight");
        assert_eq!(info["artist"], "Sony Reference");
    }

    #[test]
    fn id3v24_multi_artist_frames_join_cleanly() {
        // ID3v2.4 TPE1 frame with NUL-separated multi-artist values ("Phil Collins\0Disney")
        let mut body = Vec::new();
        let text = b"Phil Collins\0Disney";
        body.extend_from_slice(b"TPE1");
        let payload_len = 1 + text.len();
        body.extend_from_slice(&(payload_len as u32).to_be_bytes());
        body.extend_from_slice(&[0, 0]);
        body.push(3); // UTF-8
        body.extend_from_slice(text);

        let mut id3 = Vec::new();
        id3.extend_from_slice(b"ID3");
        id3.extend_from_slice(&[4, 0, 0]); // ID3v2.4.0
        let sz = body.len() as u32;
        id3.extend_from_slice(&[
            ((sz >> 21) & 0x7F) as u8,
            ((sz >> 14) & 0x7F) as u8,
            ((sz >> 7) & 0x7F) as u8,
            (sz & 0x7F) as u8,
        ]);
        id3.extend_from_slice(&body);

        let tagged = Probe::with_file_type(Cursor::new(id3), FileType::Mpeg)
            .options(ParseOptions::new().read_properties(false))
            .read()
            .expect("parsed ID3v2.4 tag");
        let tag = tagged.primary_tag().expect("primary tag");
        let mut info = json!({});
        let mut art = Vec::new();
        extract_tag_fields(tag, &mut info, &mut art);
        assert_eq!(info["artist"], "Phil Collins, Disney");
    }
}
