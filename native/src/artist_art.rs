//! Automatic behind-the-scenes Artist Portrait Fetcher for Walkman v1.5.
//!
//! Completely invisible in the UI: zero settings, zero popups, zero user API keys,
//! zero extra Cargo crates (reuses native Windows WinHTTP & Android HttpURLConnection):
//! - Permanent square 384x384 JPEG disk cache under `<data_dir>/artist_cache/`.
//! - 14-day negative cache in `index.json` so obscure/offline artists are not re-queried repeatedly.
//! - Tier 1: TheAudioDB public search endpoint (`strArtistThumb` / `strArtistWideThumb`) with
//!   strict normalized artist-name verification.
//! - Tier 2: Wikipedia REST Page Summary API guarded strictly by musical-role keywords.
//! - Offline/preview/miss silently preserves the artist's local album artwork.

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

const NEGATIVE_TTL_SECS: u64 = 14 * 86_400; // 14 days
const REQUEST_GAP_MS: u64 = 350; // Polite spacing for public metadata endpoints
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

/// Normalizes an artist name for strict identity matching & cache deduplication.
pub fn normalize_artist_key(name: &str) -> String {
    let trimmed = name.trim();
    let lower = trimmed.to_lowercase();
    let no_the = lower.strip_prefix("the ").unwrap_or(&lower);
    let mut out = String::with_capacity(no_the.len());
    let mut last_space = true;
    for ch in no_the.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            last_space = false;
        } else if !last_space && (ch.is_whitespace() || matches!(ch, '-' | '_' | '&' | '.' | '\''))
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

/// Parses TheAudioDB `/api/v1/json/2/search.php?s=...` JSON and returns the verified
/// square artist thumbnail URL (`strArtistThumb` preferred, then `strArtistWideThumb`).
pub fn parse_theaudiodb_portrait_url(body: &str, artist_name: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let rows = v.get("artists")?.as_array()?;
    for row in rows {
        let primary = row.get("strArtist").and_then(Value::as_str).unwrap_or("");
        let alt = row
            .get("strArtistAlternate")
            .and_then(Value::as_str)
            .unwrap_or("");
        let matched = names_match(artist_name, primary)
            || alt
                .split([',', ';', '/'])
                .any(|part| names_match(artist_name, part));
        if !matched {
            continue;
        }
        for field in ["strArtistThumb", "strArtistWideThumb", "strArtistClearart"] {
            if let Some(raw) = row.get(field).and_then(Value::as_str) {
                if let Some(url) = normalize_https_url(raw) {
                    return Some(url);
                }
            }
        }
    }
    None
}

/// Parses Wikipedia REST `/page/summary/{title}` JSON and returns the thumbnail URL ONLY
/// when the article description or extract confirms a musical artist/group/composer.
pub fn parse_wikipedia_portrait_url(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    if v.get("type").and_then(Value::as_str) == Some("disambiguation") {
        return None;
    }
    let desc = v
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let extract = v
        .get("extract")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let music_keywords = [
        "singer",
        "musician",
        "band",
        "rapper",
        "composer",
        "songwriter",
        "record producer",
        "vocalist",
        "musical duo",
        "rock duo",
        "pop duo",
        "hip hop",
        "music group",
        "orchestra",
        "pianist",
        "guitarist",
        "disc jockey",
        "dj",
    ];
    let is_music = music_keywords
        .iter()
        .any(|kw| desc.contains(kw) || extract.contains(kw));
    if !is_music {
        return None;
    }
    let url = v
        .pointer("/thumbnail/source")
        .or_else(|| v.pointer("/originalimage/source"))
        .and_then(Value::as_str)?;
    normalize_https_url(url)
}

fn fetch_artist_portrait_bytes(artist_name: &str) -> Result<Option<Vec<u8>>, ()> {
    let mut had_network_ok = false;

    // Tier 1: TheAudioDB public artist lookup (high-res curated artist portraits)
    let adb_url = format!(
        "https://www.theaudiodb.com/api/v1/json/2/search.php?s={}",
        percent_encode(artist_name)
    );
    if let Ok(raw) = crate::updater::https_get_bytes(&adb_url, "application/json", 512 * 1024) {
        had_network_ok = true;
        if let Ok(text) = std::str::from_utf8(&raw) {
            if let Some(img_url) = parse_theaudiodb_portrait_url(text, artist_name) {
                if let Ok(img_bytes) =
                    crate::updater::https_get_bytes(&img_url, "image/*", MAX_IMAGE_BYTES)
                {
                    if img_bytes.len() > 1024 {
                        return Ok(Some(img_bytes));
                    }
                }
            }
        }
    }

    // Tier 2: Wikipedia REST Page Summary API (music-role verified silent fallback)
    let wiki_title = percent_encode(&artist_name.trim().replace(' ', "_"));
    let wiki_url = format!("https://en.wikipedia.org/api/rest_v1/page/summary/{wiki_title}");
    if let Ok(raw) = crate::updater::https_get_bytes(&wiki_url, "application/json", 512 * 1024) {
        had_network_ok = true;
        if let Ok(text) = std::str::from_utf8(&raw) {
            if let Some(img_url) = parse_wikipedia_portrait_url(text) {
                if let Ok(img_bytes) =
                    crate::updater::https_get_bytes(&img_url, "image/*", MAX_IMAGE_BYTES)
                {
                    if img_bytes.len() > 1024 {
                        return Ok(Some(img_bytes));
                    }
                }
            }
        }
    }

    if had_network_ok {
        Ok(None)
    } else {
        Err(())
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
    if let Ok(data) = serde_json::to_vec(&json!({ "misses": obj })) {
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
    pub fn new(data_dir: &Path) -> Self {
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
                let mut consecutive_net_errors = 0u8;
                while let Ok((key, display_name)) = req_rx.recv() {
                    let file_path = worker_dir.join(format!("{:016x}.jpg", cache_key_hash(&key)));
                    if file_path.is_file() {
                        let _ = res_tx.send((key, Some(file_path)));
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
                    if consecutive_net_errors >= 3 {
                        let _ = res_tx.send((key, None));
                        continue;
                    }
                    match fetch_artist_portrait_bytes(&display_name) {
                        Ok(Some(bytes)) => {
                            consecutive_net_errors = 0;
                            if save_square_jpeg(&bytes, &file_path) {
                                misses.remove(&key);
                                let _ = res_tx.send((key, Some(file_path)));
                            } else {
                                let _ = res_tx.send((key, None));
                            }
                        }
                        Ok(None) => {
                            consecutive_net_errors = 0;
                            misses.insert(key.clone(), now_secs());
                            save_negative_index(&idx_path, &misses);
                            let _ = res_tx.send((key, None));
                        }
                        Err(()) => {
                            consecutive_net_errors = consecutive_net_errors.saturating_add(1);
                            let _ = res_tx.send((key, None));
                        }
                    }
                    thread::sleep(Duration::from_millis(REQUEST_GAP_MS));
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
    fn theaudiodb_parser_matches_exact_artist_and_upgrades_http() {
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
                }
            ]
        }"#;
        assert_eq!(
            parse_theaudiodb_portrait_url(json, "Phil Collins").as_deref(),
            Some("https://r2.theaudiodb.com/images/media/artist/thumb/phil.jpg")
        );
        assert_eq!(parse_theaudiodb_portrait_url(json, "MF DOOM"), None);
        assert_eq!(parse_theaudiodb_portrait_url(r#"{"artists":null}"#, "Nobody"), None);
    }

    #[test]
    fn wikipedia_parser_requires_music_role_and_rejects_disambiguation() {
        let musician = r#"{
            "type": "standard",
            "description": "English drummer and singer (born 1951)",
            "thumbnail": { "source": "https://upload.wikimedia.org/phil.jpg" }
        }"#;
        let non_music = r#"{
            "type": "standard",
            "description": "American multinational entertainment conglomerate",
            "thumbnail": { "source": "https://upload.wikimedia.org/castle.jpg" }
        }"#;
        let disambig = r#"{
            "type": "disambiguation",
            "description": "Musician disambiguation",
            "thumbnail": { "source": "https://upload.wikimedia.org/x.jpg" }
        }"#;
        assert_eq!(
            parse_wikipedia_portrait_url(musician).as_deref(),
            Some("https://upload.wikimedia.org/phil.jpg")
        );
        assert_eq!(parse_wikipedia_portrait_url(non_music), None);
        assert_eq!(parse_wikipedia_portrait_url(disambig), None);
    }

    #[test]
    fn negative_cache_roundtrip_and_expiry() {
        let tmp = std::env::temp_dir().join("wm_artist_art_test_idx.json");
        let _ = fs::remove_file(&tmp);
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
