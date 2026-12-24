use crate::dsd;
use lofty::{
    config::ParseOptions,
    file::{AudioFile, FileType, TaggedFileExt},
    probe::Probe,
    tag::{Accessor, ItemKey, TagType},
};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{BufReader, Cursor, Read, Seek, SeekFrom},
    path::Path,
};

fn tag_type_label(t: TagType) -> &'static str {
    match t {
        TagType::Ape => "APEv2",
        TagType::Id3v1 => "ID3v1",
        TagType::Id3v2 => "ID3v2",
        TagType::Mp4Ilst => "MP4 iTunes",
        TagType::VorbisComments => "Vorbis Comments",
        TagType::RiffInfo => "RIFF INFO",
        TagType::AiffText => "AIFF Text",
        _ => "Embedded Tag",
    }
}

fn push_unique_joined(tag: &lofty::tag::Tag, key: &ItemKey) -> Option<String> {
    let mut vals: Vec<&str> = Vec::new();
    for v in tag.get_strings(key) {
        let trimmed = v.trim();
        if !trimmed.is_empty() && !vals.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
            vals.push(trimmed);
        }
    }
    (!vals.is_empty()).then(|| vals.join(", "))
}

/// Ranks embedded lyrics by synchronization richness so enhanced/synced tags always win
/// over plain unsynced lyrics when both exist in the same audio file.
fn lyrics_richness(s: &str) -> u8 {
    let has_word = s.contains('<') && s.contains('>') && s.contains(':');
    let has_line = s.contains('[') && s.contains(']') && s.contains(':');
    if has_word && has_line {
        3
    } else if has_word {
        3
    } else if has_line {
        2
    } else {
        1
    }
}

fn first_non_empty(tag: &lofty::tag::Tag, keys: &[ItemKey]) -> Option<String> {
    for k in keys {
        if let Some(s) = tag.get_string(k).map(str::trim).filter(|s| !s.is_empty()) {
            return Some(s.to_owned());
        }
    }
    None
}

fn parse_year_num(raw: &str) -> Option<u32> {
    let digits: String = raw
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.len() >= 4 {
        let y = digits[..4].parse::<u32>().ok()?;
        if (1850..=2150).contains(&y) {
            return Some(y);
        }
    }
    None
}

fn extract_tag_fields(tag: &lofty::tag::Tag, info: &mut Value, art: &mut Vec<u8>) {
    info["tag_type"] = json!(tag_type_label(tag.tag_type()));
    if let Some(t) = tag.title() {
        info["title"] = json!(t);
    }
    if let Some(joined) = push_unique_joined(tag, &ItemKey::TrackArtist) {
        info["artist"] = json!(joined);
    } else if let Some(a) = tag.artist() {
        info["artist"] = json!(a);
    }
    if let Some(aa) = push_unique_joined(tag, &ItemKey::AlbumArtist) {
        info["album_artist"] = json!(aa);
    }
    if let Some(al) = tag.album() {
        info["album"] = json!(al);
    }
    if let Some(g) = push_unique_joined(tag, &ItemKey::Genre).or_else(|| tag.genre().map(|s| s.into_owned())) {
        info["genre"] = json!(g);
    }
    if let Some(c) = push_unique_joined(tag, &ItemKey::Composer) {
        info["composer"] = json!(c);
    }
    if let Some(cond) = push_unique_joined(tag, &ItemKey::Conductor) {
        info["conductor"] = json!(cond);
    }
    if let Some(lyr) = push_unique_joined(tag, &ItemKey::Lyricist) {
        info["lyricist"] = json!(lyr);
    }
    if let Some(prod) = push_unique_joined(tag, &ItemKey::Producer) {
        info["producer"] = json!(prod);
    }
    if let Some(eng) = push_unique_joined(tag, &ItemKey::Engineer)
        .or_else(|| push_unique_joined(tag, &ItemKey::MixEngineer))
    {
        info["engineer"] = json!(eng);
    }
    if let Some(lbl) = first_non_empty(tag, &[ItemKey::Label, ItemKey::Publisher]) {
        info["label"] = json!(lbl);
    }
    if let Some(n) = tag.track() {
        info["track_number"] = json!(n);
    }
    if let Some(n) = tag.track_total() {
        info["track_total"] = json!(n);
    }
    if let Some(n) = tag.disk() {
        info["disc_number"] = json!(n);
    }
    if let Some(n) = tag.disk_total() {
        info["disc_total"] = json!(n);
    }
    if let Some(date) = first_non_empty(
        tag,
        &[
            ItemKey::ReleaseDate,
            ItemKey::RecordingDate,
            ItemKey::OriginalReleaseDate,
            ItemKey::Year,
        ],
    ) {
        if let Some(y) = parse_year_num(&date) {
            info["year"] = json!(y);
        }
        info["date"] = json!(date);
    } else if let Some(y) = tag.year() {
        if (1850..=2150).contains(&y) {
            info["year"] = json!(y);
            info["date"] = json!(y.to_string());
        }
    }
    if let Some(bpm) = first_non_empty(tag, &[ItemKey::Bpm, ItemKey::IntegerBpm]) {
        info["bpm"] = json!(bpm);
    }
    if let Some(isrc) = first_non_empty(tag, &[ItemKey::Isrc]) {
        info["isrc"] = json!(isrc);
    }
    if let Some(cat) = first_non_empty(tag, &[ItemKey::CatalogNumber]) {
        info["catalog_number"] = json!(cat);
    }
    if let Some(bc) = first_non_empty(tag, &[ItemKey::Barcode]) {
        info["barcode"] = json!(bc);
    }
    if let Some(cr) = first_non_empty(tag, &[ItemKey::CopyrightMessage]) {
        info["copyright"] = json!(cr);
    }
    if let Some(enc) = first_non_empty(tag, &[ItemKey::EncoderSoftware, ItemKey::EncoderSettings]) {
        info["encoder"] = json!(enc);
    }
    if let Some(mood) = first_non_empty(tag, &[ItemKey::Mood]) {
        info["mood"] = json!(mood);
    }
    if let Some(lang) = first_non_empty(tag, &[ItemKey::Language]) {
        info["language"] = json!(lang);
    }
    if let Some(cmt) = tag
        .comment()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| first_non_empty(tag, &[ItemKey::Comment]))
    {
        info["comment"] = json!(cmt);
    }
    if let Some(rg_tg) = first_non_empty(tag, &[ItemKey::ReplayGainTrackGain]) {
        info["rg_track_gain"] = json!(rg_tg);
    }
    if let Some(rg_tp) = first_non_empty(tag, &[ItemKey::ReplayGainTrackPeak]) {
        info["rg_track_peak"] = json!(rg_tp);
    }
    if let Some(rg_ag) = first_non_empty(tag, &[ItemKey::ReplayGainAlbumGain]) {
        info["rg_album_gain"] = json!(rg_ag);
    }
    if let Some(rg_ap) = first_non_empty(tag, &[ItemKey::ReplayGainAlbumPeak]) {
        info["rg_album_peak"] = json!(rg_ap);
    }
    // Check custom/unknown keys (e.g. Vorbis/ID3 TXXX DYNAMIC RANGE / DR / VENDOR / SYNCEDLYRICS / ELRC)
    let mut best_lyrics: Option<(u8, String)> = tag
        .get_string(&ItemKey::Lyrics)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| (lyrics_richness(s), s.to_owned()));
    for item in tag.items() {
        if let Some(val) = item.value().text().map(str::trim).filter(|s| !s.is_empty()) {
            let is_lyric_key = matches!(item.key(), ItemKey::Lyrics)
                || matches!(item.key(), ItemKey::Unknown(k) if {
                    let ku = k.to_ascii_uppercase();
                    matches!(
                        ku.as_str(),
                        "LYRICS"
                            | "SYNCEDLYRICS"
                            | "SYNCED_LYRICS"
                            | "SYNCED LYRICS"
                            | "ELRC"
                            | "LRC"
                            | "LYRICS_ENHANCED"
                            | "UNSYNCEDLYRICS"
                            | "UNSYNCED LYRICS"
                            | "UNSYNCED_LYRICS"
                            | "LYRICS:SYNCED"
                    ) || ku.starts_with("LYRICS:")
                        || ku.ends_with("LYRICS")
                });
            if is_lyric_key {
                let rank = lyrics_richness(val);
                if best_lyrics.as_ref().is_none_or(|(r, _)| rank > *r) {
                    best_lyrics = Some((rank, val.to_owned()));
                }
            }
        }
        if let ItemKey::Unknown(k) = item.key() {
            let ku = k.to_ascii_uppercase();
            if let Some(val) = item.value().text().map(str::trim).filter(|s| !s.is_empty()) {
                if (ku == "DYNAMIC RANGE" || ku == "DR" || ku == "ALBUM DYNAMIC RANGE")
                    && info.get("dynamic_range").is_none()
                {
                    info["dynamic_range"] = json!(val);
                } else if ku == "REPLAYGAIN_TRACK_GAIN" && info.get("rg_track_gain").is_none() {
                    info["rg_track_gain"] = json!(val);
                } else if ku == "REPLAYGAIN_ALBUM_GAIN" && info.get("rg_album_gain").is_none() {
                    info["rg_album_gain"] = json!(val);
                } else if (ku == "ENCODER" || ku == "ENCODEDBY" || ku == "ENCODED_BY")
                    && info.get("encoder").is_none()
                {
                    info["encoder"] = json!(val);
                }
            }
        }
    }
    if let Some((_, l)) = best_lyrics {
        info["lyrics"] = json!(l);
    }
    if let Some(pic) = tag
        .pictures()
        .first()
        .filter(|p| p.data().len() < 16 * 1024 * 1024)
    {
        info["art_bytes"] = json!(pic.data().len() as u64);
        if let Some(mime) = pic.mime_type() {
            info["art_mime"] = json!(mime.as_str());
        }
        art.extend_from_slice(pic.data());
    }
}

pub fn inspect<R: Read + Seek>(source: R, art: &mut Vec<u8>) -> Option<Value> {
    let mut buf = BufReader::with_capacity(128 * 1024, source);
    let file_size = buf.seek(SeekFrom::End(0)).ok();
    buf.rewind().ok()?;
    if let Some(d) = dsd::Header::parse(&mut buf) {
        let mut info = d.info();
        if let Some(sz) = file_size {
            info["file_size"] = json!(sz);
        }
        if let Some(rate) = info["rate"].as_f64() {
            let ch = info["channels"].as_u64().unwrap_or(2) as f64;
            info["bitrate"] = json!(((rate * ch) / 1000.0).round() as u64);
        }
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
    let duration = p.duration().as_secs_f64();
    let bitrate = p.audio_bitrate().or_else(|| p.overall_bitrate()).or_else(|| {
        let sz = file_size?;
        (duration > 0.5).then(|| ((sz as f64 * 8.0) / (duration * 1000.0)).round() as u32)
    });
    let mut info = json!({
        "format": format,
        "rate": p.sample_rate(),
        "bits": p.bit_depth(),
        "bitrate": bitrate,
        "duration": duration,
        "channels": p.channels(),
        "file_size": file_size,
        "hires": matches!(format, "ALAC" | "WAV" | "FLAC" | "AIFF")
            && ((p.sample_rate().unwrap_or(0) > 48000 && p.bit_depth().unwrap_or(0) >= 16)
                || (p.sample_rate().unwrap_or(0) >= 44100 && p.bit_depth().unwrap_or(0) > 16))
    });
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        extract_tag_fields(tag, &mut info, art);
    }
    // Harvest secondary tags (e.g. ID3v1 fallback or APE alongside ID3v2) without overwriting primary fields
    for tag in file.tags() {
        if info.get("tag_type").is_none() {
            info["tag_type"] = json!(tag_type_label(tag.tag_type()));
        }
    }
    Some(info)
}

/// Inspects a file path on disk to retrieve full embedded metadata on demand
/// (used by Song Information so already-cached libraries immediately show deep tags).
pub fn inspect_path(path: &Path) -> Option<Value> {
    let f = File::open(path).ok()?;
    let mut art = Vec::new();
    let mut info = inspect(f, &mut art)?;
    if info.get("file_size").and_then(|v| v.as_u64()).is_none() {
        if let Ok(meta) = std::fs::metadata(path) {
            info["file_size"] = json!(meta.len());
        }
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

    #[test]
    fn deep_id3v2_metadata_extracts_extended_fields() {
        let mut body = Vec::new();
        for (id, text) in [
            (b"TIT2", "You'll Be in My Heart"),
            (b"TPE1", "Niki"),
            (b"TPE2", "NIKI"),
            (b"TALB", "You'll Be In My Heart"),
            (b"TCOM", "Phil Collins"),
            (b"TPUB", "88rising"),
            (b"TSRC", "USZZZ2400001"),
            (b"TRCK", "3/12"),
            (b"TPOS", "1/2"),
            (b"TDRC", "2024-09-14"),
            (b"TBPM", "104"),
            (b"TSSE", "Lavf60.16.100"),
        ] {
            body.extend_from_slice(id);
            let payload_len = 1 + text.len();
            body.extend_from_slice(&(payload_len as u32).to_be_bytes());
            body.extend_from_slice(&[0, 0]);
            body.push(3); // UTF-8
            body.extend_from_slice(text.as_bytes());
        }
        let mut id3 = Vec::new();
        id3.extend_from_slice(b"ID3");
        id3.extend_from_slice(&[4, 0, 0]);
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
        assert_eq!(info["album_artist"], "NIKI");
        assert_eq!(info["composer"], "Phil Collins");
        assert_eq!(info["label"], "88rising");
        assert_eq!(info["isrc"], "USZZZ2400001");
        assert_eq!(info["track_number"], 3);
        assert_eq!(info["track_total"], 12);
        assert_eq!(info["disc_number"], 1);
        assert_eq!(info["disc_total"], 2);
        assert_eq!(info["year"], 2024);
        assert_eq!(info["date"], "2024-09-14");
        assert_eq!(info["bpm"], "104");
        assert_eq!(info["encoder"], "Lavf60.16.100");
        assert_eq!(info["tag_type"], "ID3v2");
    }
}
