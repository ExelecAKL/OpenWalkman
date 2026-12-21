//! Automatic behind-the-scenes Artist Portrait Fetcher for Walkman v1.5.
//!
//! Exclusively powered by TheAudioDB (`/api/v1/json/123/search.php`) with zero fallback,
//! completely invisible in the UI (zero settings, zero popups, zero user API keys,
//! zero extra Cargo crates — reuses native Windows WinHTTP & Android HttpURLConnection):
//! - Permanent square 384x384 JPEG disk cache under `<data_dir>/artist_cache/`.
//! - Schema v2 7-day negative cache in `index.json` (auto-resets stale v1.5.0 key-2 misses).
//! - Polite 30 req/min rate pacing (`2.1 s` gap only for live network lookups; `0 ms` on cache hit)
//!   with HTTP 429 backoff and zero negative-cache poisoning on transient errors.
//! - Diacritic-folding name matching (`Beyonce` <-> `Beyoncé`, `strArtistAlternate`, `strArtistStripped`).
//! - Immediate `egui::Context::request_repaint()` as each portrait lands.

use crate::updater::{https_get_bytes_status, HttpBytesResult};
use eframe::egui;
use image::imageops::FilterType;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const THEAUDIODB_API_KEY: &str = "123";
const INDEX_SCHEMA_VERSION: u64 = 2;
const NEGATIVE_TTL_SECS: u64 = 7 * 86_400; // 7 days (only for confirmed HTTP 200 misses)
const REQUEST_GAP_MS: u64 = 2_100; // Well within TheAudioDB free tier (30 req/min)
const MAX_IMAGE_BYTES: usize = 3 * 1024 * 1024;
const PORTRAIT_PX: u32 = 384;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Deterministic FNV-1a 64-bit hash for stable cross-platform cache filenames.
fn cache_key_hash(norm: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in norm.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Folds common Latin diacritics so `"Beyonce"` matches `"Beyoncé"`, `"Motley Crue"` matches
/// `"Mötley Crüe"`, etc., while preserving CJK / Kana / Hangul / Cyrillic scripts intact.
fn fold_latin(ch: char) -> &'static str {
    match ch {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'é' | 'è' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'í' | 'ì' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'ú' | 'ù' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'š' | 'ś' | 'ŝ' | 'ş' => "s",
        'ž' | 'ź' | 'ż' => "z",
        'ł' => "l",
        'đ' | 'ð' => "d",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        _ => "",
    }
}

/// Normalizes an artist name for strict identity matching & cache deduplication.
pub fn normalize_artist_key(name: &str) -> String {
    let trimmed = name.trim();
    let lower = trimmed.to_lowercase();
    let no_the = lower.strip_prefix("the ").unwrap_or(&lower);
    let mut out = String::with_capacity(no_the.len());
    let mut last_space = true;
    for ch in no_the.chars() {
        let folded = fold_latin(ch);
        if !folded.is_empty() {
            out.push_str(folded);
            last_space = false;
        } else if ch.is_alphanumeric() {
            out.push(ch);
            last_space = false;
        } else if ch == '&' {
            if !last_space {
                out.push(' ');
            }
            out.push_str("and");
            out.push(' ');
            last_space = true;
        } else if !last_space && (ch.is_whitespace() || matches!(ch, '-' | '_' | '.' | '\'' | ','))
        {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_owned()
}

fn names_match(query: &str, candidate: &str) -> bool {
    let a = normalize_artist_key(query);
    let b = normalize_artist_key(candidate);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let ac: String = a.chars().filter(|c| !c.is_whitespace()).collect();
    let bc: String = b.chars().filter(|c| !c.is_whitespace()).collect();
    !ac.is_empty() && ac == bc
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn normalize_https_url(raw: &str) -> Option<String> {
    let u = raw.trim();
    if u.is_empty() {
        return None;
    }
    let https = if let Some(rest) = u.strip_prefix("http://") {
        format!("https://{rest}")
    } else if u.starts_with("https://") {
        u.to_owned()
    } else {
        return None;
    };
    if https.to_ascii_lowercase().ends_with(".svg") {
        return None;
    }
    Some(https)
}

/// Parses TheAudioDB `/api/v1/json/123/search.php?s=...` JSON and returns the verified
/// square artist thumbnail URL (`strArtistThumb` preferred, then `strArtistWideThumb`,
/// `strArtistClearart`, `strArtistCutout`).
pub fn parse_theaudiodb_portrait_url(body: &str, artist_name: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let rows = v.get("artists")?.as_array()?;
    for row in rows {
        let primary = row.get("strArtist").and_then(Value::as_str).unwrap_or("");
        let stripped = row
            .get("strArtistStripped")
            .and_then(Value::as_str)
            .unwrap_or("");
        let alt = row
            .get("strArtistAlternate")
            .and_then(Value::as_str)
            .unwrap_or("");
        let matched = names_match(artist_name, primary)
            || names_match(artist_name, stripped)
            || alt
                .split([',', ';', '/'])
                .any(|part| names_match(artist_name, part));
        if !matched {
            continue;
        }
        for field in [
            "strArtistThumb",
            "strArtistWideThumb",
            "strArtistClearart",
            "strArtistCutout",
        ] {
            if let Some(raw) = row.get(field).and_then(Value::as_str) {
                if let Some(url) = normalize_https_url(raw) {
                    return Some(url);
                }
            }
        }
    }
    None
}

enum FetchOutcome {
    Hit(Vec<u8>),
    ConfirmedMiss,
    RateLimited,
    TransientErr,
}

fn fetch_theaudiodb_portrait_bytes(artist_name: &str) -> FetchOutcome {
    let adb_url = format!(
        "https://www.theaudiodb.com/api/v1/json/{THEAUDIODB_API_KEY}/search.php?s={}",
        percent_encode(artist_name)
    );
    let raw = match https_get_bytes_status(&adb_url, "application/json", 512 * 1024) {
        HttpBytesResult::Ok(bytes) => bytes,
        HttpBytesResult::HttpStatus(429) => return FetchOutcome::RateLimited,
        HttpBytesResult::HttpStatus(_) | HttpBytesResult::NetworkError(_) => {
            return FetchOutcome::TransientErr;
        }
    };
    let Ok(text) = std::str::from_utf8(&raw) else {
        return FetchOutcome::TransientErr;
    };
    // Guard against HTML/proxy error pages masquerading as 200
    if serde_json::from_str::<Value>(text).is_err() {
        return FetchOutcome::TransientErr;
    }
    let Some(img_url) = parse_theaudiodb_portrait_url(text, artist_name) else {
        return FetchOutcome::ConfirmedMiss;
    };
    match https_get_bytes_status(&img_url, "image/*", MAX_IMAGE_BYTES) {
        HttpBytesResult::Ok(img_bytes) if img_bytes.len() > 1024 => FetchOutcome::Hit(img_bytes),
        HttpBytesResult::HttpStatus(429) => FetchOutcome::RateLimited,
        HttpBytesResult::HttpStatus(404) => FetchOutcome::ConfirmedMiss,
        _ => FetchOutcome::TransientErr,
    }
}

fn save_square_jpeg(raw_bytes: &[u8], dest: &Path) -> bool {
    let Ok(img) = image::load_from_memory(raw_bytes) else {
        return false;
    };
    let (w, h) = (img.width(), img.height());
    if w < 64 || h < 64 {
        return false;
    }
    let side = w.min(h);
    // Keep upper-center bias on tall portraits so faces stay cleanly framed
    let x0 = (w - side) / 2;
    let y0 = if h > w { (h - side) / 5 } else { 0 };
    let cropped = img.crop_imm(x0, y0, side, side);
    let resized = if side != PORTRAIT_PX {
        cropped.resize_exact(PORTRAIT_PX, PORTRAIT_PX, FilterType::Triangle)
    } else {
        cropped
    };
    let rgb = resized.to_rgb8();
    let mut encoded = Vec::with_capacity(32 * 1024);
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut encoded, 86);
    if enc
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .is_err()
    {
        return false;
    }
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = dest.with_extension("tmp");
    if fs::write(&tmp, &encoded).is_ok() {
        fs::rename(&tmp, dest).is_ok()
    } else {
        false
    }
}

fn load_negative_index(path: &Path) -> HashMap<String, u64> {
    let mut map = HashMap::new();
    let Ok(bytes) = fs::read(path) else {
        return map;
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return map;
    };
    // Discard stale pre-schema-2 misses poisoned by TheAudioDB's retired key `2`.
    if v.get("schema").and_then(Value::as_u64) != Some(INDEX_SCHEMA_VERSION) {
        return map;
    }
    if let Some(obj) = v.get("misses").and_then(Value::as_object) {
        let now = now_secs();
        for (k, ts) in obj {
            if let Some(t) = ts.as_u64() {
                if now.saturating_sub(t) < NEGATIVE_TTL_SECS {
                    map.insert(k.clone(), t);
                }
            }
        }
    }
    map
}

fn save_negative_index(path: &Path, misses: &HashMap<String, u64>) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let obj: serde_json::Map<String, Value> = misses
        .iter()
        .map(|(k, &v)| (k.clone(), json!(v)))
        .collect();
    if let Ok(data) = serde_json::to_vec(&json!({
        "schema": INDEX_SCHEMA_VERSION,
        "misses": obj,
    })) {
        let tmp = path.with_extension("tmp");
        if fs::write(&tmp, data).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

pub struct ArtistArt {
    dir: PathBuf,
    known: HashMap<String, Option<PathBuf>>,
    requested: HashSet<String>,
    tx: Option<Sender<(String, String)>>,
    rx: Option<Receiver<(String, Option<PathBuf>)>>,
}

impl ArtistArt {
    pub fn new(data_dir: &Path, ctx: egui::Context) -> Self {
        let dir = data_dir.join("artist_cache");
        let disabled = std::env::var_os("WM_PREVIEW").is_some();
        if disabled {
            return Self {
                dir,
                known: HashMap::new(),
                requested: HashSet::new(),
                tx: None,
                rx: None,
            };
        }
        let (req_tx, req_rx) = mpsc::channel::<(String, String)>();
        let (res_tx, res_rx) = mpsc::channel::<(String, Option<PathBuf>)>();
        let worker_dir = dir.clone();
        let _ = thread::Builder::new()
            .name("wm-artist-art".into())
            .spawn(move || {
                let idx_path = worker_dir.join("index.json");
                let mut misses = load_negative_index(&idx_path);
                while let Ok((key, display_name)) = req_rx.recv() {
                    let file_path = worker_dir.join(format!("{:016x}.jpg", cache_key_hash(&key)));
                    if file_path.is_file() {
                        let _ = res_tx.send((key, Some(file_path)));
                        ctx.request_repaint();
                        continue;
                    }
                    let now = now_secs();
                    if misses
                        .get(&key)
                        .is_some_and(|&ts| now.saturating_sub(ts) < NEGATIVE_TTL_SECS)
                    {
                        let _ = res_tx.send((key, None));
                        continue;
                    }
                    let mut outcome = fetch_theaudiodb_portrait_bytes(&display_name);
                    if matches!(outcome, FetchOutcome::RateLimited) {
                        thread::sleep(Duration::from_secs(4));
                        outcome = fetch_theaudiodb_portrait_bytes(&display_name);
                        if matches!(outcome, FetchOutcome::RateLimited) {
                            thread::sleep(Duration::from_secs(8));
                        }
                    }
                    match outcome {
                        FetchOutcome::Hit(bytes) => {
                            if save_square_jpeg(&bytes, &file_path) {
                                misses.remove(&key);
                                let _ = res_tx.send((key, Some(file_path)));
                                ctx.request_repaint();
                            } else {
                                let _ = res_tx.send((key, None));
                            }
                            thread::sleep(Duration::from_millis(REQUEST_GAP_MS));
                        }
                        FetchOutcome::ConfirmedMiss => {
                            misses.insert(key.clone(), now_secs());
                            save_negative_index(&idx_path, &misses);
                            let _ = res_tx.send((key, None));
                            thread::sleep(Duration::from_millis(REQUEST_GAP_MS));
                        }
                        FetchOutcome::RateLimited | FetchOutcome::TransientErr => {
                            // Never poison the negative cache on offline / 429 / transient errors.
                            let _ = res_tx.send((key, None));
                            thread::sleep(Duration::from_secs(3));
                        }
                    }
                }
            });
        Self {
            dir,
            known: HashMap::new(),
            requested: HashSet::new(),
            tx: Some(req_tx),
            rx: Some(res_rx),
        }
    }

    /// Pumps finished background fetches; returns `true` if a new portrait became ready.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.rx {
            while let Ok((key, path)) = rx.try_recv() {
                if path.is_some() {
                    changed = true;
                }
                self.known.insert(key, path);
            }
        }
        changed
    }

    /// Looks up a cached artist portrait on disk or queues an automatic silent background fetch.
    pub fn portrait_for(&mut self, artist_name: &str) -> Option<PathBuf> {
        let trimmed = artist_name.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("unknown")
            || trimmed.eq_ignore_ascii_case("various artists")
            || trimmed.eq_ignore_ascii_case("choose a music folder")
        {
            return None;
        }
        let key = normalize_artist_key(trimmed);
        if key.len() < 2 {
            return None;
        }
        if let Some(hit) = self.known.get(&key) {
            return hit.clone();
        }
        let candidate = self.dir.join(format!("{:016x}.jpg", cache_key_hash(&key)));
        if candidate.is_file() {
            self.known.insert(key, Some(candidate.clone()));
            return Some(candidate);
        }
        if self.requested.insert(key.clone()) {
            if let Some(tx) = &self.tx {
                let _ = tx.send((key, trimmed.to_owned()));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theaudiodb_parser_matches_exact_diacritics_and_alternates() {
        let json = r#"{
            "artists": [
                {
                    "strArtist": "Phil Collins Tribute",
                    "strArtistAlternate": "",
                    "strArtistThumb": "https://r2.theaudiodb.com/images/wrong.jpg"
                },
                {
                    "strArtist": "Phil Collins",
                    "strArtistAlternate": "Philip David Charles Collins",
                    "strArtistThumb": "http://r2.theaudiodb.com/images/media/artist/thumb/phil.jpg"
                },
                {
                    "strArtist": "Beyoncé",
                    "strArtistAlternate": "Beyonce Knowles",
                    "strArtistThumb": "https://r2.theaudiodb.com/images/media/artist/thumb/beyonce.jpg"
                },
                {
                    "strArtist": "Hall & Oates",
                    "strArtistAlternate": "Daryl Hall & John Oates",
                    "strArtistThumb": "https://r2.theaudiodb.com/images/media/artist/thumb/ho.jpg"
                }
            ]
        }"#;
        assert_eq!(
            parse_theaudiodb_portrait_url(json, "Phil Collins").as_deref(),
            Some("https://r2.theaudiodb.com/images/media/artist/thumb/phil.jpg")
        );
        assert_eq!(
            parse_theaudiodb_portrait_url(json, "Beyonce").as_deref(),
            Some("https://r2.theaudiodb.com/images/media/artist/thumb/beyonce.jpg")
        );
        assert_eq!(
            parse_theaudiodb_portrait_url(json, "Daryl Hall and John Oates").as_deref(),
            Some("https://r2.theaudiodb.com/images/media/artist/thumb/ho.jpg")
        );
        assert_eq!(parse_theaudiodb_portrait_url(json, "MF DOOM"), None);
        assert_eq!(
            parse_theaudiodb_portrait_url(r#"{"artists":null}"#, "Nobody"),
            None
        );
    }

    #[test]
    fn negative_cache_roundtrip_expiry_and_schema_v2_reset() {
        let tmp = std::env::temp_dir().join("wm_artist_art_test_idx_v2.json");
        let _ = fs::remove_file(&tmp);
        // Legacy pre-schema-2 file (from v1.5.0 retired key 2) must be discarded cleanly
        fs::write(&tmp, format!(r#"{{"misses":{{"stale":{}}}}}"#, now_secs())).unwrap();
        assert!(load_negative_index(&tmp).is_empty());

        let mut misses = HashMap::new();
        misses.insert("recent_miss".into(), now_secs());
        misses.insert("expired_miss".into(), 100);
        save_negative_index(&tmp, &misses);
        let loaded = load_negative_index(&tmp);
        assert!(loaded.contains_key("recent_miss"));
        assert!(!loaded.contains_key("expired_miss"));
        let _ = fs::remove_file(&tmp);
    }
}
