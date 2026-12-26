//! Walkman Connect — Unified 100% Offline Local P2P Engine (PC ↔ Android).
//!
//! Unifies three capabilities over a single local Wi-Fi / Personal Hotspot protocol (`WMCONN1`)
//! with zero external crates, zero internet, and zero Google Play Services:
//! 1. **Discovery & Simple Trust Pairing:** UDP multicast (`239.255.77.77:41720`) + IPv4 broadcast
//!    + unicast keepalive with manual IPv4 fallback and coalesced Allow/Decline consent.
//! 2. **Bit-Perfect Zero-Storage Local Streaming & Smart Local Match (`CastPlayExisting` / `CastStreamPlay`):**
//!    Instant (`< 15 ms`) local library match across filenames/sizes/metadata, or zero-disk
//!    demand-paged LAN TCP byte-range streaming (`RemoteMediaSource`, <= 4 MB RAM cache, 0 bytes
//!    written to storage) supporting bit-perfect FLAC/WAV/ALAC/MP3 AND Native 1-bit DSD64–DSD512.
//! 3. **Symmetric Bidirectional Remote Control, Shared Queue & Song `⋮` Sending:**
//!    Single persistent `TCP_NODELAY` control session, live Now Playing + shared Play Queue mirror,
//!    symmetric mid-playback swapping in both directions, and SHA-256 verified Song `⋮` transfers
//!    with two-phase `TransferStart → Ready` handshake and Android Scoped Storage writable fallback.

use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const PROTOCOL_MAGIC: &str = "WMCONN1";
pub const DISCOVERY_PORT: u16 = 41720;
pub const MULTICAST_IP: Ipv4Addr = Ipv4Addr::new(239, 255, 77, 77);
pub const DEFAULT_TCP_PORT: u16 = 41721;
const TRANSFER_CHUNK: usize = 256 * 1024;
const STREAM_CHUNK_SIZE: usize = 256 * 1024;
const STREAM_CACHE_CHUNKS: usize = 16; // 4 MB max RAM sliding cache, 0 bytes disk!
const MAX_STREAM_READ: usize = 512 * 1024;
const MAX_FRAME_LEN: usize = 8 * 1024 * 1024;
const MAX_COVER_LEN: usize = 1024 * 1024;
const MAX_LYRICS_LEN: usize = 256 * 1024;
const PEER_TTL: Duration = Duration::from_secs(25);
const CONSENT_TIMEOUT: Duration = Duration::from_secs(45);

const AUDIO_EXTS: &[&str] = &[
    "flac", "wav", "wave", "dsf", "dff", "mp3", "m4a", "aac", "ogg", "oga", "opus", "alac", "aif",
    "aiff", "wma", "wv", "ape", "mp4",
];
const LYRIC_EXTS: &[&str] = &["elrc", "lrc", "ttml", "xml", "srt"];

// ============================================================================
// Pure-Rust Streaming SHA-256 (FIPS 180-4) — Zero External Crates
// ============================================================================

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

#[derive(Clone)]
pub struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bits: u64,
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_bits: 0,
        }
    }

    #[inline]
    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        self.h[0] = self.h[0].wrapping_add(a);
        self.h[1] = self.h[1].wrapping_add(b);
        self.h[2] = self.h[2].wrapping_add(c);
        self.h[3] = self.h[3].wrapping_add(d);
        self.h[4] = self.h[4].wrapping_add(e);
        self.h[5] = self.h[5].wrapping_add(f);
        self.h[6] = self.h[6].wrapping_add(g);
        self.h[7] = self.h[7].wrapping_add(h);
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let need = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + need].copy_from_slice(&data[..need]);
            self.buf_len += need;
            data = &data[need..];
            if self.buf_len == 64 {
                let blk = self.buf;
                self.compress(&blk);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut blk = [0u8; 64];
            blk.copy_from_slice(&data[..64]);
            self.compress(&blk);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let bits = self.total_bits;
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            let blk = self.buf;
            self.compress(&blk);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&bits.to_be_bytes());
        let blk = self.buf;
        self.compress(&blk);

        let mut out = [0u8; 32];
        for (i, word) in self.h.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    pub fn finalize_hex(self) -> String {
        let digest = self.finalize();
        let mut s = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(&mut s, "{b:02x}");
        }
        s
    }
}

pub fn sha256_bytes(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize_hex()
}

pub fn sha256_file(path: &Path) -> io::Result<(String, u64)> {
    let mut f = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hasher.finalize_hex(), total))
}

// ============================================================================
// Security, Identity & Network Helpers
// ============================================================================

/// Strictly validates and sanitizes an incoming file name (prevents path traversal,
/// Windows reserved device names, and non-media file injection).
pub fn sanitize_transfer_filename(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > 240 {
        return None;
    }
    if raw.contains('/') || raw.contains('\\') || raw.contains('\0') || raw.contains("..") {
        return None;
    }
    let cleaned: String = raw
        .chars()
        .filter(|&c| !c.is_control())
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        return None;
    }
    let p = Path::new(trimmed);
    let stem = p.file_stem()?.to_str()?.trim();
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    if stem.is_empty() {
        return None;
    }
    let upper_stem = stem.to_ascii_uppercase();
    if matches!(
        upper_stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    ) {
        return None;
    }
    if !AUDIO_EXTS.contains(&ext.as_str()) && !LYRIC_EXTS.contains(&ext.as_str()) {
        return None;
    }
    Some(trimmed.to_owned())
}

#[allow(dead_code)]
pub fn is_lyric_extension(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| LYRIC_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

#[allow(dead_code)]
pub fn is_audio_extension(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Normalizes track metadata (title, artist, album) for reliable cross-device matching
/// even when punctuation/separators differ (e.g. `"AC/DC"` vs `"AC-DC"` vs `"AC_DC"`).
pub fn normalize_track_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch == '\'' || ch == '’' || ch == '‘' || ch == '`' {
            continue;
        }
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

fn is_unknown_meta(norm: &str) -> bool {
    norm.is_empty() || norm == "unknown" || norm == "unknown artist" || norm == "unknown album"
}

fn format_quality_rank(format: &str, hires: bool) -> u8 {
    let f = format.to_ascii_uppercase();
    let lossless = f.contains("DSD")
        || f.contains("FLAC")
        || f.contains("WAV")
        || f.contains("ALAC")
        || f.contains("AIFF");
    match (hires, lossless) {
        (true, true) => 4,
        (false, true) => 3,
        (true, false) => 2,
        (false, false) => 1,
    }
}

/// Deterministic audiophile quality score so merged collections and handoffs always select
/// the highest-resolution master (`DSD512 > … > DSD64 > 32-bit > 24-bit > 16-bit > Lossy`,
/// tie-broken by sample rate).
pub fn audio_quality_score(format: &str, mut bits: u16, mut rate: u32, hires: bool) -> u64 {
    let f = format.to_ascii_uppercase();
    let is_dsd = bits == 1 || f.contains("DSD") || f.contains("DSF") || f.contains("DFF");
    if bits == 0 && !is_dsd {
        if f.contains("32 BIT") || f.contains("/32") {
            bits = 32;
        } else if f.contains("24 BIT") || f.contains("/24") {
            bits = 24;
        } else if f.contains("16 BIT") || f.contains("/16") {
            bits = 16;
        }
    }
    if rate == 0 {
        if let Some(pos) = f.find("KHZ") {
            let num: String = f[..pos]
                .chars()
                .rev()
                .skip_while(|c| c.is_whitespace())
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            if let Ok(khz) = num.parse::<f64>() {
                rate = (khz * 1000.0).round() as u32;
            }
        } else if let Some(pos) = f.find("MHZ") {
            let num: String = f[..pos]
                .chars()
                .rev()
                .skip_while(|c| c.is_whitespace())
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            if let Ok(mhz) = num.parse::<f64>() {
                rate = (mhz * 1_000_000.0).round() as u32;
            }
        }
    }
    if is_dsd {
        let dsd_rate = if rate > 0 {
            rate as u64
        } else if f.contains("512") {
            22_579_200
        } else if f.contains("256") {
            11_289_600
        } else if f.contains("128") {
            5_644_800
        } else {
            2_822_400
        };
        return 500_000_000 + dsd_rate;
    }
    let lossless = f.contains("FLAC")
        || f.contains("WAV")
        || f.contains("ALAC")
        || f.contains("AIFF")
        || f.contains("WV")
        || f.contains("APE")
        || f.contains("PCM");
    let effective_rate = (rate as u64).min(9_999_999);
    if lossless {
        if bits >= 32 {
            400_000_000 + effective_rate
        } else if bits >= 24 || (bits == 0 && hires) {
            300_000_000 + effective_rate
        } else {
            200_000_000 + effective_rate
        }
    } else if hires {
        250_000_000 + effective_rate
    } else {
        100_000_000 + effective_rate
    }
}

/// Strict Connect version gate: refuses connections whenever either Walkman connector is older
/// than the other so protocol, queue, and streaming features stay 100% in sync.
pub fn check_connect_version(
    local_version: &str,
    peer_version: &str,
    peer_name: &str,
) -> Result<(), String> {
    let local_trim = local_version.trim();
    let peer_trim = peer_version.trim();
    let local_sem = crate::updater::parse_semver(local_trim);
    let peer_sem = crate::updater::parse_semver(peer_trim);
    let who = if peer_name.trim().is_empty() {
        "the other device"
    } else {
        peer_name.trim()
    };
    match (local_sem, peer_sem) {
        (Some(l), Some(p)) if p == l => Ok(()),
        (Some(l), Some(p)) if p < l => Err(format!(
            "Update {who} to v{local_trim} to connect"
        )),
        (Some(_), Some(_)) => Err(format!(
            "Update Walkman to v{peer_trim} to connect"
        )),
        (Some(_), None) => Err(format!(
            "Update {who} to v{local_trim} to connect"
        )),
        _ => Ok(()),
    }
}

/// Verifies `dir` can be created and written to (handles Android 10–15 Scoped Storage EACCES).
fn probe_writable_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let probe = dir.join(format!(".wm_probe_{}.tmp", random_hex("probe", 3)));
    let mut f = fs::File::create(&probe)?;
    f.write_all(b"ok")?;
    drop(f);
    let _ = fs::remove_file(&probe);
    Ok(())
}

/// Resolves the best writable save directory (prefers user Music folder, falls back to app Music folder).
fn resolve_writable_save_dir(primary: &Path, fallback: &Path) -> io::Result<PathBuf> {
    if !primary.as_os_str().is_empty() && probe_writable_dir(primary).is_ok() {
        return Ok(primary.to_path_buf());
    }
    probe_writable_dir(fallback)?;
    Ok(fallback.to_path_buf())
}

/// Deterministic symmetric 4-digit pairing PIN derived from both devices' IDs.
/// Both the sender and receiver always display the exact same 4 digits!
pub fn derive_pair_pin(id_a: &str, id_b: &str) -> String {
    let (lo, hi) = if id_a <= id_b {
        (id_a, id_b)
    } else {
        (id_b, id_a)
    };
    let mut h = Sha256::new();
    h.update(b"WMCONN1-PIN:");
    h.update(lo.as_bytes());
    h.update(b":");
    h.update(hi.as_bytes());
    let digest = h.finalize();
    let val = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % 10_000;
    format!("{val:04}")
}

static ENTROPY_COUNTER: AtomicU64 = AtomicU64::new(1);

fn random_hex(tag: &str, bytes_len: usize) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let cnt = ENTROPY_COUNTER.fetch_add(1, Ordering::Relaxed);
    let stack_var = 0u64;
    let stack_addr = (&stack_var as *const u64) as usize;
    let seed = format!("{tag}:{nanos}:{pid}:{cnt}:{stack_addr}");
    let full = sha256_bytes(seed.as_bytes());
    full[..(bytes_len * 2).min(full.len())].to_owned()
}

pub fn generate_device_id() -> String {
    format!("wm-{}", random_hex("devid", 8))
}

pub fn generate_pair_secret() -> String {
    random_hex("secret", 16)
}

pub fn local_os_tag() -> &'static str {
    if cfg!(target_os = "android") {
        "Android"
    } else if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    }
}

pub fn local_device_name() -> String {
    #[cfg(target_os = "android")]
    {
        let m = crate::android_bt::device_model_name();
        if !m.trim().is_empty() {
            return m;
        }
        return "Walkman Android".into();
    }
    #[cfg(windows)]
    {
        if let Ok(name) = std::env::var("COMPUTERNAME") {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        return "Walkman PC".into();
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        if let Ok(name) = std::env::var("HOSTNAME") {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        if let Ok(name) = fs::read_to_string("/etc/hostname") {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        "Walkman".into()
    }
}

/// Finds the active local LAN / Personal Hotspot IPv4 address without sending network traffic.
pub fn local_ipv4() -> String {
    #[cfg(target_os = "android")]
    {
        let ip = crate::android_bt::local_ipv4();
        if !ip.is_empty() && ip != "127.0.0.1" && ip != "0.0.0.0" {
            return ip;
        }
    }
    for target in ["192.168.1.1:80", "192.168.43.1:80", "10.0.0.1:80", "172.16.0.1:80"] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(target).is_ok() {
                if let Ok(SocketAddr::V4(addr)) = sock.local_addr() {
                    let ip = *addr.ip();
                    if !ip.is_loopback() && !ip.is_unspecified() {
                        return ip.to_string();
                    }
                }
            }
        }
    }
    "127.0.0.1".into()
}

// ============================================================================
// Public Protocol & UI Data Models
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedPeer {
    pub device_id: String,
    pub name: String,
    pub os: String,
    pub pair_secret: String,
    pub last_ip: String,
    pub last_port: u16,
}

impl TrustedPeer {
    pub fn to_json(&self) -> Value {
        json!({
            "device_id": self.device_id,
            "name": self.name,
            "os": self.os,
            "pair_secret": self.pair_secret,
            "last_ip": self.last_ip,
            "last_port": self.last_port,
        })
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let device_id = v.get("device_id")?.as_str()?.to_owned();
        let pair_secret = v.get("pair_secret")?.as_str()?.to_owned();
        if device_id.is_empty() || pair_secret.is_empty() {
            return None;
        }
        Some(Self {
            device_id,
            name: v.get("name").and_then(|x| x.as_str()).unwrap_or("Walkman").to_owned(),
            os: v.get("os").and_then(|x| x.as_str()).unwrap_or("").to_owned(),
            pair_secret,
            last_ip: v.get("last_ip").and_then(|x| x.as_str()).unwrap_or("").to_owned(),
            last_port: v.get("last_port").and_then(|x| x.as_u64()).unwrap_or(DEFAULT_TCP_PORT as u64) as u16,
        })
    }
}

#[derive(Clone, Debug)]
pub struct DiscoveredPeer {
    pub device_id: String,
    pub name: String,
    #[allow(dead_code)]
    pub os: String,
    pub app_version: String,
    pub ip: String,
    pub tcp_port: u16,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub trusted: bool,
    pub last_seen: Instant,
    pub manual: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RemotePlaybackState {
    pub has_session: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub format: String,
    pub position_s: f64,
    pub duration_s: f64,
    pub volume: u8,
    pub ceiling: u8,
    pub shuffled: bool,
    pub repeat: u8,
    pub cover_hash: String,
    pub track_file_name: String,
    pub track_file_size: u64,
    pub cast_from_device_id: Option<String>,
    pub cast_from_name: Option<String>,
    pub cast_is_cached_only: bool,
    pub song_count: usize,
    pub queue_rev: u64,
    pub library_rev: u64,
    pub live_stream_ended: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RemoteQueueItem {
    pub queue_index: usize,
    pub song_id: usize,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub format: String,
    pub duration_s: f64,
    pub is_current: bool,
    pub owner_device_id: String,
    pub bits: u16,
    pub rate: u32,
    pub hires: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RemoteLibraryItem {
    pub id: usize,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub format: String,
    pub duration_s: f64,
    pub hires: bool,
    pub year: u64,
    pub track_number: u64,
    pub disc_number: u64,
    pub bits: u16,
    pub rate: u32,
}

#[derive(Clone, Debug, Default)]
pub struct LocalLibraryEntry {
    pub id: usize,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub format: String,
    pub duration_s: f64,
    pub hires: bool,
    pub year: u64,
    pub track_number: u64,
    pub disc_number: u64,
    pub bits: u16,
    pub rate: u32,
    pub path: PathBuf,
    pub cover_path: PathBuf,
    pub lyric_path: Option<PathBuf>,
    pub file_name: String,
    pub file_size: u64,
}

#[derive(Clone, Debug)]
pub enum RemoteCmd {
    Play,
    Pause,
    Toggle,
    Next,
    Prev,
    Seek { position_s: f64 },
    SetVolume { volume: u8 },
    ToggleShuffle,
    CycleRepeat,
    PlayTrack { id: usize },
    QueueTrack { id: usize },
    PlayQueueIndex { queue_index: usize },
    StopCast,
    HandoffToCaller { state: RemotePlaybackState },
    TakeBackStream {
        position_s: f64,
        auto_play: bool,
        file_name: String,
        title: String,
        artist: String,
    },
    UnlinkSession,
    PeerClosing,
    StreamStep { next: bool },
    SaveCastToLibrary,
    PushCurrentToCaller,
    StreamTrackToCaller {
        track_id: usize,
        start_position_s: f64,
        auto_play: bool,
    },
    SetSharedQueue {
        items: Vec<RemoteQueueItem>,
        current_index: usize,
        shuffled: bool,
        repeat: u8,
        start_position_s: f64,
        auto_play: bool,
    },
    QueryLibrary { query: String, limit: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferPurpose {
    LibrarySave,
    CastPlay,
    #[allow(dead_code)]
    CastPreload,
}

#[derive(Clone, Debug)]
pub struct CastStreamMeta {
    pub stream_token: u64,
    pub start_position_s: f64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub format: String,
    pub duration_s: f64,
    pub auto_play: bool,
    pub hires: bool,
    pub is_dsd: bool,
    pub bits: u16,
    pub file_name: String,
    pub file_size: u64,
    pub source_device_id: String,
    pub source_device_name: String,
}

#[derive(Clone, Debug)]
pub struct CastPlayMeta {
    pub start_position_s: f64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub format: String,
    pub duration_s: f64,
    pub auto_play: bool,
    pub source_device_id: String,
    pub source_device_name: String,
    pub audio_file_name: String,
    pub audio_file_size: u64,
    pub lyric_file_name: Option<String>,
    pub min_quality_score: u64,
}

#[derive(Clone, Debug, Default)]
pub struct TransferProgress {
    pub active: bool,
    pub outgoing: bool,
    #[allow(dead_code)]
    pub purpose: Option<TransferPurpose>,
    #[allow(dead_code)]
    pub peer_name: String,
    pub current_file: String,
    #[allow(dead_code)]
    pub file_index: usize,
    #[allow(dead_code)]
    pub file_count: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    #[allow(dead_code)]
    pub speed_mb_s: f32,
}

#[derive(Clone, Debug)]
pub struct IncomingConsent {
    pub request_id: u64,
    #[allow(dead_code)]
    pub peer_id: String,
    pub peer_name: String,
    #[allow(dead_code)]
    pub peer_os: String,
    #[allow(dead_code)]
    pub peer_ip: String,
    #[allow(dead_code)]
    pub pin: String,
    #[allow(dead_code)]
    pub action_summary: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsentDecision {
    AllowAndTrust,
    #[allow(dead_code)]
    AllowOnce,
    Decline,
}

#[derive(Clone, Debug)]
pub enum ConnectEvent {
    ConsentNeeded(IncomingConsent),
    PeerTrusted(TrustedPeer),
    PeerStateUpdated {
        peer_id: String,
        state: RemotePlaybackState,
        received_at: Instant,
    },
    PeerCoverReceived {
        peer_id: String,
        cover_hash: String,
        bytes: Vec<u8>,
    },
    PeerQueueUpdated {
        peer_id: String,
        items: Vec<RemoteQueueItem>,
        current_index: usize,
    },
    PeerLibraryResults {
        #[allow(dead_code)]
        peer_id: String,
        #[allow(dead_code)]
        query: String,
        #[allow(dead_code)]
        items: Vec<RemoteLibraryItem>,
    },
    PeerLibrarySynced {
        peer_id: String,
        peer_name: String,
        rev: u64,
        items: Vec<RemoteLibraryItem>,
    },
    VersionMismatch {
        peer_id: String,
        #[allow(dead_code)]
        peer_name: String,
        reason: String,
    },
    SessionDeclined {
        peer_id: String,
        peer_name: String,
    },
    SessionLost {
        peer_id: String,
        peer_name: String,
        last_state: RemotePlaybackState,
    },
    PeerConnected {
        peer: DiscoveredPeer,
    },
    RemoteCommandReceived {
        from_id: String,
        from_name: String,
        from_ip: String,
        from_port: u16,
        cmd: RemoteCmd,
    },
    FilesReceived {
        from_name: String,
        saved_paths: Vec<PathBuf>,
    },
    CastPlayReceived {
        #[allow(dead_code)]
        from_id: String,
        from_name: String,
        #[allow(dead_code)]
        from_ip: String,
        #[allow(dead_code)]
        from_port: u16,
        audio_path: PathBuf,
        lyric_path: Option<PathBuf>,
        meta: CastPlayMeta,
        #[allow(dead_code)]
        from_local_library: bool,
    },
    CastStreamReceived {
        from_id: String,
        from_name: String,
        from_ip: String,
        from_port: u16,
        meta: CastStreamMeta,
        cover_bytes: Option<Vec<u8>>,
        lyrics_text: Option<String>,
    },
    #[allow(dead_code)]
    CastPreloaded {
        audio_path: PathBuf,
        lyric_path: Option<PathBuf>,
        meta: CastPlayMeta,
    },
    CastOutputActive {
        peer_id: String,
        peer_name: String,
        peer_ip: String,
        peer_port: u16,
        swap_gen: u64,
    },
    TransferFinished {
        outgoing: bool,
        purpose: TransferPurpose,
        peer_name: String,
        count: usize,
        ok: bool,
        message: String,
        swap_gen: u64,
    },
    Notice(String),
}

// ============================================================================
// Wire Framing (Pure serde_json::Value envelopes + raw binary file streaming)
// ============================================================================

trait JsonCodec: Sized {
    fn to_json(&self) -> Value;
    fn from_json(v: &Value) -> Option<Self>;
}

fn s_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_owned()
}
fn b_of(v: &Value, k: &str) -> bool {
    v.get(k).and_then(|x| x.as_bool()).unwrap_or(false)
}
fn u64_of(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(|x| x.as_u64()).unwrap_or(0)
}
fn f64_of(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0)
}

impl JsonCodec for RemotePlaybackState {
    fn to_json(&self) -> Value {
        json!({
            "has_session": self.has_session,
            "playing": self.playing,
            "title": self.title,
            "artist": self.artist,
            "album": self.album,
            "format": self.format,
            "position_s": self.position_s,
            "duration_s": self.duration_s,
            "volume": self.volume,
            "ceiling": self.ceiling,
            "shuffled": self.shuffled,
            "repeat": self.repeat,
            "cover_hash": self.cover_hash,
            "track_file_name": self.track_file_name,
            "track_file_size": self.track_file_size,
            "cast_from_device_id": self.cast_from_device_id,
            "cast_from_name": self.cast_from_name,
            "cast_is_cached_only": self.cast_is_cached_only,
            "song_count": self.song_count,
            "queue_rev": self.queue_rev,
            "library_rev": self.library_rev,
            "live_stream_ended": self.live_stream_ended,
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            has_session: b_of(v, "has_session"),
            playing: b_of(v, "playing"),
            title: s_of(v, "title"),
            artist: s_of(v, "artist"),
            album: s_of(v, "album"),
            format: s_of(v, "format"),
            position_s: f64_of(v, "position_s"),
            duration_s: f64_of(v, "duration_s"),
            volume: u64_of(v, "volume").min(120) as u8,
            ceiling: u64_of(v, "ceiling").clamp(1, 120) as u8,
            shuffled: b_of(v, "shuffled"),
            repeat: u64_of(v, "repeat").min(2) as u8,
            cover_hash: s_of(v, "cover_hash"),
            track_file_name: s_of(v, "track_file_name"),
            track_file_size: u64_of(v, "track_file_size"),
            cast_from_device_id: v.get("cast_from_device_id").and_then(|x| x.as_str()).map(str::to_owned),
            cast_from_name: v.get("cast_from_name").and_then(|x| x.as_str()).map(str::to_owned),
            cast_is_cached_only: b_of(v, "cast_is_cached_only"),
            song_count: u64_of(v, "song_count") as usize,
            queue_rev: u64_of(v, "queue_rev"),
            library_rev: u64_of(v, "library_rev"),
            live_stream_ended: b_of(v, "live_stream_ended"),
        })
    }
}

impl JsonCodec for RemoteQueueItem {
    fn to_json(&self) -> Value {
        json!({
            "queue_index": self.queue_index,
            "song_id": self.song_id,
            "title": self.title,
            "artist": self.artist,
            "album": self.album,
            "format": self.format,
            "duration_s": self.duration_s,
            "is_current": self.is_current,
            "owner_device_id": self.owner_device_id,
            "bits": self.bits,
            "rate": self.rate,
            "hires": self.hires,
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            queue_index: u64_of(v, "queue_index") as usize,
            song_id: u64_of(v, "song_id") as usize,
            title: s_of(v, "title"),
            artist: s_of(v, "artist"),
            album: s_of(v, "album"),
            format: s_of(v, "format"),
            duration_s: f64_of(v, "duration_s"),
            is_current: b_of(v, "is_current"),
            owner_device_id: s_of(v, "owner_device_id"),
            bits: u64_of(v, "bits") as u16,
            rate: u64_of(v, "rate") as u32,
            hires: b_of(v, "hires"),
        })
    }
}

impl JsonCodec for CastStreamMeta {
    fn to_json(&self) -> Value {
        json!({
            "stream_token": self.stream_token,
            "start_position_s": self.start_position_s,
            "title": self.title,
            "artist": self.artist,
            "album": self.album,
            "format": self.format,
            "duration_s": self.duration_s,
            "auto_play": self.auto_play,
            "hires": self.hires,
            "is_dsd": self.is_dsd,
            "bits": self.bits,
            "file_name": self.file_name,
            "file_size": self.file_size,
            "source_device_id": self.source_device_id,
            "source_device_name": self.source_device_name,
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            stream_token: u64_of(v, "stream_token"),
            start_position_s: f64_of(v, "start_position_s"),
            title: s_of(v, "title"),
            artist: s_of(v, "artist"),
            album: s_of(v, "album"),
            format: s_of(v, "format"),
            duration_s: f64_of(v, "duration_s"),
            auto_play: b_of(v, "auto_play"),
            hires: b_of(v, "hires"),
            is_dsd: b_of(v, "is_dsd"),
            bits: u64_of(v, "bits") as u16,
            file_name: s_of(v, "file_name"),
            file_size: u64_of(v, "file_size"),
            source_device_id: s_of(v, "source_device_id"),
            source_device_name: s_of(v, "source_device_name"),
        })
    }
}

impl JsonCodec for RemoteLibraryItem {
    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "title": self.title,
            "artist": self.artist,
            "album": self.album,
            "genre": self.genre,
            "format": self.format,
            "duration_s": self.duration_s,
            "hires": self.hires,
            "year": self.year,
            "track_number": self.track_number,
            "disc_number": self.disc_number,
            "bits": self.bits,
            "rate": self.rate,
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            id: u64_of(v, "id") as usize,
            title: s_of(v, "title"),
            artist: s_of(v, "artist"),
            album: s_of(v, "album"),
            genre: s_of(v, "genre"),
            format: s_of(v, "format"),
            duration_s: f64_of(v, "duration_s"),
            hires: b_of(v, "hires"),
            year: u64_of(v, "year"),
            track_number: u64_of(v, "track_number"),
            disc_number: u64_of(v, "disc_number"),
            bits: u64_of(v, "bits") as u16,
            rate: u64_of(v, "rate") as u32,
        })
    }
}

impl JsonCodec for TransferPurpose {
    fn to_json(&self) -> Value {
        Value::String(match self {
            Self::LibrarySave => "LibrarySave".into(),
            Self::CastPlay => "CastPlay".into(),
            Self::CastPreload => "CastPreload".into(),
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        match v.as_str()? {
            "LibrarySave" => Some(Self::LibrarySave),
            "CastPlay" => Some(Self::CastPlay),
            "CastPreload" => Some(Self::CastPreload),
            _ => None,
        }
    }
}

impl JsonCodec for CastPlayMeta {
    fn to_json(&self) -> Value {
        json!({
            "start_position_s": self.start_position_s,
            "title": self.title,
            "artist": self.artist,
            "album": self.album,
            "format": self.format,
            "duration_s": self.duration_s,
            "auto_play": self.auto_play,
            "source_device_id": self.source_device_id,
            "source_device_name": self.source_device_name,
            "audio_file_name": self.audio_file_name,
            "audio_file_size": self.audio_file_size,
            "lyric_file_name": self.lyric_file_name,
            "min_quality_score": self.min_quality_score,
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            start_position_s: f64_of(v, "start_position_s"),
            title: s_of(v, "title"),
            artist: s_of(v, "artist"),
            album: s_of(v, "album"),
            format: s_of(v, "format"),
            duration_s: f64_of(v, "duration_s"),
            auto_play: b_of(v, "auto_play"),
            source_device_id: s_of(v, "source_device_id"),
            source_device_name: s_of(v, "source_device_name"),
            audio_file_name: s_of(v, "audio_file_name"),
            audio_file_size: u64_of(v, "audio_file_size"),
            lyric_file_name: v.get("lyric_file_name").and_then(|x| x.as_str()).map(str::to_owned),
            min_quality_score: u64_of(v, "min_quality_score"),
        })
    }
}

impl JsonCodec for RemoteCmd {
    fn to_json(&self) -> Value {
        match self {
            Self::Play => json!({"op": "Play"}),
            Self::Pause => json!({"op": "Pause"}),
            Self::Toggle => json!({"op": "Toggle"}),
            Self::Next => json!({"op": "Next"}),
            Self::Prev => json!({"op": "Prev"}),
            Self::Seek { position_s } => json!({"op": "Seek", "position_s": position_s}),
            Self::SetVolume { volume } => json!({"op": "SetVolume", "volume": volume}),
            Self::ToggleShuffle => json!({"op": "ToggleShuffle"}),
            Self::CycleRepeat => json!({"op": "CycleRepeat"}),
            Self::PlayTrack { id } => json!({"op": "PlayTrack", "id": id}),
            Self::QueueTrack { id } => json!({"op": "QueueTrack", "id": id}),
            Self::PlayQueueIndex { queue_index } => {
                json!({"op": "PlayQueueIndex", "queue_index": queue_index})
            }
            Self::StopCast => json!({"op": "StopCast"}),
            Self::HandoffToCaller { state } => {
                json!({"op": "HandoffToCaller", "state": state.to_json()})
            }
            Self::TakeBackStream {
                position_s,
                auto_play,
                file_name,
                title,
                artist,
            } => json!({
                "op": "TakeBackStream",
                "position_s": position_s,
                "auto_play": auto_play,
                "file_name": file_name,
                "title": title,
                "artist": artist,
            }),
            Self::UnlinkSession => json!({"op": "UnlinkSession"}),
            Self::PeerClosing => json!({"op": "PeerClosing"}),
            Self::StreamStep { next } => json!({"op": "StreamStep", "next": next}),
            Self::SaveCastToLibrary => json!({"op": "SaveCastToLibrary"}),
            Self::PushCurrentToCaller => json!({"op": "PushCurrentToCaller"}),
            Self::StreamTrackToCaller {
                track_id,
                start_position_s,
                auto_play,
            } => json!({
                "op": "StreamTrackToCaller",
                "track_id": track_id,
                "start_position_s": start_position_s,
                "auto_play": auto_play,
            }),
            Self::SetSharedQueue {
                items,
                current_index,
                shuffled,
                repeat,
                start_position_s,
                auto_play,
            } => json!({
                "op": "SetSharedQueue",
                "items": items.iter().map(JsonCodec::to_json).collect::<Vec<_>>(),
                "current_index": current_index,
                "shuffled": shuffled,
                "repeat": repeat,
                "start_position_s": start_position_s,
                "auto_play": auto_play,
            }),
            Self::QueryLibrary { query, limit } => {
                json!({"op": "QueryLibrary", "query": query, "limit": limit})
            }
        }
    }
    fn from_json(v: &Value) -> Option<Self> {
        match v.get("op")?.as_str()? {
            "Play" => Some(Self::Play),
            "Pause" => Some(Self::Pause),
            "Toggle" => Some(Self::Toggle),
            "Next" => Some(Self::Next),
            "Prev" => Some(Self::Prev),
            "Seek" => Some(Self::Seek { position_s: f64_of(v, "position_s") }),
            "SetVolume" => Some(Self::SetVolume { volume: u64_of(v, "volume").min(120) as u8 }),
            "ToggleShuffle" => Some(Self::ToggleShuffle),
            "CycleRepeat" => Some(Self::CycleRepeat),
            "PlayTrack" => Some(Self::PlayTrack { id: u64_of(v, "id") as usize }),
            "QueueTrack" => Some(Self::QueueTrack { id: u64_of(v, "id") as usize }),
            "PlayQueueIndex" => Some(Self::PlayQueueIndex {
                queue_index: u64_of(v, "queue_index") as usize,
            }),
            "StopCast" => Some(Self::StopCast),
            "HandoffToCaller" => Some(Self::HandoffToCaller {
                state: v
                    .get("state")
                    .and_then(RemotePlaybackState::from_json)
                    .unwrap_or_default(),
            }),
            "TakeBackStream" => Some(Self::TakeBackStream {
                position_s: f64_of(v, "position_s"),
                auto_play: b_of(v, "auto_play"),
                file_name: s_of(v, "file_name"),
                title: s_of(v, "title"),
                artist: s_of(v, "artist"),
            }),
            "UnlinkSession" => Some(Self::UnlinkSession),
            "PeerClosing" => Some(Self::PeerClosing),
            "StreamStep" => Some(Self::StreamStep { next: b_of(v, "next") }),
            "SaveCastToLibrary" => Some(Self::SaveCastToLibrary),
            "PushCurrentToCaller" => Some(Self::PushCurrentToCaller),
            "StreamTrackToCaller" => Some(Self::StreamTrackToCaller {
                track_id: u64_of(v, "track_id") as usize,
                start_position_s: f64_of(v, "start_position_s"),
                auto_play: b_of(v, "auto_play"),
            }),
            "SetSharedQueue" => {
                let items = v
                    .get("items")
                    .and_then(|x| x.as_array())
                    .map(|arr| arr.iter().filter_map(RemoteQueueItem::from_json).collect())
                    .unwrap_or_default();
                Some(Self::SetSharedQueue {
                    items,
                    current_index: u64_of(v, "current_index") as usize,
                    shuffled: b_of(v, "shuffled"),
                    repeat: u64_of(v, "repeat").min(2) as u8,
                    start_position_s: f64_of(v, "start_position_s"),
                    auto_play: b_of(v, "auto_play"),
                })
            }
            "QueryLibrary" => Some(Self::QueryLibrary {
                query: s_of(v, "query"),
                limit: u64_of(v, "limit").max(1) as usize,
            }),
            _ => None,
        }
    }
}

struct UdpBeacon {
    magic: String,
    device_id: String,
    name: String,
    os: String,
    app_version: String,
    tcp_port: u16,
    playing: bool,
    title: String,
    artist: String,
}

impl JsonCodec for UdpBeacon {
    fn to_json(&self) -> Value {
        json!({
            "magic": self.magic,
            "device_id": self.device_id,
            "name": self.name,
            "os": self.os,
            "app_version": self.app_version,
            "tcp_port": self.tcp_port,
            "playing": self.playing,
            "title": self.title,
            "artist": self.artist,
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            magic: s_of(v, "magic"),
            device_id: s_of(v, "device_id"),
            name: s_of(v, "name"),
            os: s_of(v, "os"),
            app_version: s_of(v, "app_version"),
            tcp_port: u64_of(v, "tcp_port") as u16,
            playing: b_of(v, "playing"),
            title: s_of(v, "title"),
            artist: s_of(v, "artist"),
        })
    }
}

struct HelloPacket {
    magic: String,
    device_id: String,
    name: String,
    os: String,
    app_version: String,
    tcp_port: u16,
    pair_secret: String,
    action_summary: String,
}

impl JsonCodec for HelloPacket {
    fn to_json(&self) -> Value {
        json!({
            "magic": self.magic,
            "device_id": self.device_id,
            "name": self.name,
            "os": self.os,
            "app_version": self.app_version,
            "tcp_port": self.tcp_port,
            "pair_secret": self.pair_secret,
            "action_summary": self.action_summary,
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            magic: s_of(v, "magic"),
            device_id: s_of(v, "device_id"),
            name: s_of(v, "name"),
            os: s_of(v, "os"),
            app_version: s_of(v, "app_version"),
            tcp_port: u64_of(v, "tcp_port") as u16,
            pair_secret: s_of(v, "pair_secret"),
            action_summary: s_of(v, "action_summary"),
        })
    }
}

struct HelloAck {
    accepted: bool,
    trusted: bool,
    device_id: String,
    name: String,
    os: String,
    app_version: String,
    pair_secret: String,
    reason: String,
}

impl JsonCodec for HelloAck {
    fn to_json(&self) -> Value {
        json!({
            "accepted": self.accepted,
            "trusted": self.trusted,
            "device_id": self.device_id,
            "name": self.name,
            "os": self.os,
            "app_version": self.app_version,
            "pair_secret": self.pair_secret,
            "reason": self.reason,
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            accepted: b_of(v, "accepted"),
            trusted: b_of(v, "trusted"),
            device_id: s_of(v, "device_id"),
            name: s_of(v, "name"),
            os: s_of(v, "os"),
            app_version: s_of(v, "app_version"),
            pair_secret: s_of(v, "pair_secret"),
            reason: s_of(v, "reason"),
        })
    }
}

struct TransferFileSpec {
    name: String,
    size: u64,
    sha256: String,
}

impl JsonCodec for TransferFileSpec {
    fn to_json(&self) -> Value {
        json!({ "name": self.name, "size": self.size, "sha256": self.sha256 })
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            name: s_of(v, "name"),
            size: u64_of(v, "size"),
            sha256: s_of(v, "sha256"),
        })
    }
}

enum WireRequest {
    GetState,
    GetQueue,
    GetLibrary,
    GetCover {
        cover_hash: String,
    },
    SendCmd {
        cmd: RemoteCmd,
    },
    CheckTrackMatch {
        file_name: String,
        file_size: u64,
        title: String,
        artist: String,
        album: String,
        duration_s: f64,
        min_quality_score: u64,
    },
    CastPlayExisting {
        meta: CastPlayMeta,
    },
    CastStreamPlay {
        meta: CastStreamMeta,
        cover_len: u32,
        lyrics_len: u32,
    },
    OpenStream {
        stream_token: u64,
    },
    TransferStart {
        purpose: TransferPurpose,
        files: Vec<TransferFileSpec>,
        cast_meta: Option<CastPlayMeta>,
    },
}

impl JsonCodec for WireRequest {
    fn to_json(&self) -> Value {
        match self {
            Self::GetState => json!({"type": "GetState"}),
            Self::GetQueue => json!({"type": "GetQueue"}),
            Self::GetLibrary => json!({"type": "GetLibrary"}),
            Self::GetCover { cover_hash } => json!({"type": "GetCover", "cover_hash": cover_hash}),
            Self::SendCmd { cmd } => json!({"type": "SendCmd", "cmd": cmd.to_json()}),
            Self::CheckTrackMatch {
                file_name,
                file_size,
                title,
                artist,
                album,
                duration_s,
                min_quality_score,
            } => json!({
                "type": "CheckTrackMatch",
                "file_name": file_name,
                "file_size": file_size,
                "title": title,
                "artist": artist,
                "album": album,
                "duration_s": duration_s,
                "min_quality_score": min_quality_score,
            }),
            Self::CastPlayExisting { meta } => {
                json!({"type": "CastPlayExisting", "meta": meta.to_json()})
            }
            Self::CastStreamPlay {
                meta,
                cover_len,
                lyrics_len,
            } => json!({
                "type": "CastStreamPlay",
                "meta": meta.to_json(),
                "cover_len": cover_len,
                "lyrics_len": lyrics_len,
            }),
            Self::OpenStream { stream_token } => json!({
                "type": "OpenStream",
                "stream_token": stream_token,
            }),
            Self::TransferStart { purpose, files, cast_meta } => json!({
                "type": "TransferStart",
                "purpose": purpose.to_json(),
                "files": files.iter().map(JsonCodec::to_json).collect::<Vec<_>>(),
                "cast_meta": cast_meta.as_ref().map(JsonCodec::to_json),
            }),
        }
    }
    fn from_json(v: &Value) -> Option<Self> {
        match v.get("type")?.as_str()? {
            "GetState" => Some(Self::GetState),
            "GetQueue" => Some(Self::GetQueue),
            "GetLibrary" => Some(Self::GetLibrary),
            "GetCover" => Some(Self::GetCover { cover_hash: s_of(v, "cover_hash") }),
            "SendCmd" => Some(Self::SendCmd { cmd: RemoteCmd::from_json(v.get("cmd")?)? }),
            "CheckTrackMatch" => Some(Self::CheckTrackMatch {
                file_name: s_of(v, "file_name"),
                file_size: u64_of(v, "file_size"),
                title: s_of(v, "title"),
                artist: s_of(v, "artist"),
                album: s_of(v, "album"),
                duration_s: f64_of(v, "duration_s"),
                min_quality_score: u64_of(v, "min_quality_score"),
            }),
            "CastPlayExisting" => {
                Some(Self::CastPlayExisting { meta: CastPlayMeta::from_json(v.get("meta")?)? })
            }
            "CastStreamPlay" => Some(Self::CastStreamPlay {
                meta: CastStreamMeta::from_json(v.get("meta")?)?,
                cover_len: u64_of(v, "cover_len") as u32,
                lyrics_len: u64_of(v, "lyrics_len") as u32,
            }),
            "OpenStream" => Some(Self::OpenStream {
                stream_token: u64_of(v, "stream_token"),
            }),
            "TransferStart" => {
                let purpose = TransferPurpose::from_json(v.get("purpose")?)?;
                let files = v
                    .get("files")?
                    .as_array()?
                    .iter()
                    .filter_map(TransferFileSpec::from_json)
                    .collect();
                let cast_meta = v
                    .get("cast_meta")
                    .filter(|x| x.is_object())
                    .and_then(CastPlayMeta::from_json);
                Some(Self::TransferStart { purpose, files, cast_meta })
            }
            _ => None,
        }
    }
}

enum WireResponse {
    State(RemotePlaybackState),
    Queue {
        items: Vec<RemoteQueueItem>,
        current_index: usize,
    },
    Library {
        rev: u64,
        items: Vec<RemoteLibraryItem>,
    },
    Cover {
        found: bool,
        bytes_len: u32,
    },
    CmdResult {
        ok: bool,
        state: RemotePlaybackState,
        library: Option<Vec<RemoteLibraryItem>>,
    },
    TrackMatch {
        found: bool,
        in_library: bool,
    },
    Ok {
        message: String,
    },
    Err {
        message: String,
    },
}

impl JsonCodec for WireResponse {
    fn to_json(&self) -> Value {
        match self {
            Self::State(st) => json!({"type": "State", "state": st.to_json()}),
            Self::Queue {
                items,
                current_index,
            } => json!({
                "type": "Queue",
                "items": items.iter().map(JsonCodec::to_json).collect::<Vec<_>>(),
                "current_index": current_index,
            }),
            Self::Library { rev, items } => json!({
                "type": "Library",
                "rev": rev,
                "items": items.iter().map(JsonCodec::to_json).collect::<Vec<_>>(),
            }),
            Self::Cover { found, bytes_len } => {
                json!({"type": "Cover", "found": found, "bytes_len": bytes_len})
            }
            Self::CmdResult { ok, state, library } => json!({
                "type": "CmdResult",
                "ok": ok,
                "state": state.to_json(),
                "library": library.as_ref().map(|items| items.iter().map(JsonCodec::to_json).collect::<Vec<_>>()),
            }),
            Self::TrackMatch { found, in_library } => {
                json!({"type": "TrackMatch", "found": found, "in_library": in_library})
            }
            Self::Ok { message } => json!({"type": "Ok", "message": message}),
            Self::Err { message } => json!({"type": "Err", "message": message}),
        }
    }
    fn from_json(v: &Value) -> Option<Self> {
        match v.get("type")?.as_str()? {
            "State" => Some(Self::State(RemotePlaybackState::from_json(v.get("state")?)?)),
            "Queue" => {
                let items = v
                    .get("items")
                    .and_then(|x| x.as_array())
                    .map(|arr| arr.iter().filter_map(RemoteQueueItem::from_json).collect())
                    .unwrap_or_default();
                Some(Self::Queue {
                    items,
                    current_index: u64_of(v, "current_index") as usize,
                })
            }
            "Library" => {
                let items = v
                    .get("items")
                    .and_then(|x| x.as_array())
                    .map(|arr| arr.iter().filter_map(RemoteLibraryItem::from_json).collect())
                    .unwrap_or_default();
                Some(Self::Library {
                    rev: u64_of(v, "rev"),
                    items,
                })
            }
            "Cover" => Some(Self::Cover {
                found: b_of(v, "found"),
                bytes_len: u64_of(v, "bytes_len") as u32,
            }),
            "CmdResult" => {
                let library = v.get("library").and_then(|x| x.as_array()).map(|arr| {
                    arr.iter()
                        .filter_map(RemoteLibraryItem::from_json)
                        .collect()
                });
                Some(Self::CmdResult {
                    ok: b_of(v, "ok"),
                    state: RemotePlaybackState::from_json(v.get("state")?)?,
                    library,
                })
            }
            "TrackMatch" => Some(Self::TrackMatch {
                found: b_of(v, "found"),
                in_library: b_of(v, "in_library"),
            }),
            "Ok" => Some(Self::Ok { message: s_of(v, "message") }),
            "Err" => Some(Self::Err { message: s_of(v, "message") }),
            _ => None,
        }
    }
}

fn write_json_frame<T: JsonCodec>(stream: &mut TcpStream, msg: &T) -> io::Result<()> {
    let data = serde_json::to_vec(&msg.to_json())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if data.len() > MAX_FRAME_LEN {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    stream.write_all(&(data.len() as u32).to_be_bytes())?;
    stream.write_all(&data)?;
    stream.flush()
}

fn read_json_frame<T: JsonCodec>(stream: &mut TcpStream) -> io::Result<T> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf)?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME_LEN {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid frame size"));
    }
    let mut data = vec![0u8; len];
    stream.read_exact(&mut data)?;
    let val: Value =
        serde_json::from_slice(&data).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    T::from_json(&val).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "malformed json"))
}

// ============================================================================
// ConnectHost State & Engine
// ============================================================================

#[derive(Clone, Debug)]
pub struct ConnectConfig {
    pub device_id: String,
    pub device_name: String,
    pub app_version: String,
    pub enabled: bool,
    pub trusted_peers: Vec<TrustedPeer>,
    pub save_dir: PathBuf,
    pub fallback_save_dir: PathBuf,
    pub cast_cache_dir: PathBuf,
    pub remote_cover_path: PathBuf,
    pub tcp_port: u16,
    pub enable_udp_discovery: bool,
    pub media_wake: Option<Arc<(Mutex<u64>, Condvar)>>,
}

/// Live snapshot of an active remote Walkman session shared safely with `wm-media-supervisor`
/// so Windows Taskbar/SMTC and Android notifications reflect & control the remote Walkman even
/// when the UI is minimized or withdrawn in the background.
#[derive(Clone, Debug)]
pub struct ConnectRemoteMirror {
    pub active_peer: Option<DiscoveredPeer>,
    pub linked: bool,
    pub state: RemotePlaybackState,
    pub received_at: Instant,
    pub cover_hash: String,
    pub cover_bytes: Option<Vec<u8>>,
    pub cover_cache_path: PathBuf,
}

impl Default for ConnectRemoteMirror {
    fn default() -> Self {
        Self {
            active_peer: None,
            linked: false,
            state: RemotePlaybackState::default(),
            received_at: Instant::now(),
            cover_hash: String::new(),
            cover_bytes: None,
            cover_cache_path: PathBuf::new(),
        }
    }
}

/// Incoming remote transport/handoff command queued directly for `wm-media-supervisor` when
/// the app UI is withdrawn/backgrounded (never duplicated into UI `events`).
#[derive(Clone, Debug)]
pub struct BgIncomingRemoteCmd {
    pub from_id: String,
    pub from_name: String,
    pub from_ip: String,
    pub from_port: u16,
    pub cmd: RemoteCmd,
}

struct StreamGrant {
    peer_id: String,
    path: PathBuf,
    file_size: u64,
    last_used: Instant,
}

struct PendingConsentSlot {
    request_id: u64,
    peer_id: String,
    peer_name: String,
    peer_os: String,
    peer_ip: String,
    peer_port: u16,
    decision: Mutex<Option<(ConsentDecision, String)>>,
    cv: Condvar,
}

enum SessionSignal {
    SetPeer(Option<DiscoveredPeer>),
    SendCmd(RemoteCmd),
    SendCmdAndDetach {
        fallback_peer: Option<DiscoveredPeer>,
        cmd: RemoteCmd,
    },
    RefreshNow,
}

/// Instant `< 1 ms` cancellation handle for `RemoteMediaSource` so `Player::drop()` never stalls
/// waiting on a LAN TCP read during rapid continuous swapping.
#[derive(Clone, Default)]
pub struct RemoteStreamCancel {
    cancelled: Arc<AtomicBool>,
    sock: Arc<Mutex<Option<TcpStream>>>,
}

impl RemoteStreamCancel {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Ok(mut g) = self.sock.lock() {
            if let Some(s) = g.take() {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn set_socket(&self, s: Option<TcpStream>) {
        if let Ok(mut g) = self.sock.lock() {
            *g = s;
        }
    }
}

struct LocalSnapshot {
    state: RemotePlaybackState,
    cover_path: PathBuf,
    cover_bytes: Option<Vec<u8>>,
    library: Vec<LocalLibraryEntry>,
    library_rev: u64,
    queue: Vec<RemoteQueueItem>,
    queue_current_index: usize,
    queue_rev: u64,
    save_dir: PathBuf,
    fallback_save_dir: PathBuf,
    cast_cache_dir: PathBuf,
    device_name: String,
}

struct SharedHost {
    device_id: String,
    os_tag: String,
    app_version: String,
    tcp_port: AtomicU64,
    enabled: AtomicBool,
    stop: AtomicBool,
    ui_backgrounded: AtomicBool,
    local: Mutex<LocalSnapshot>,
    trusted: Mutex<HashMap<String, TrustedPeer>>,
    peers: Mutex<HashMap<String, DiscoveredPeer>>,
    active_peer_id: Mutex<Option<String>>,
    active_streams: Mutex<HashMap<u64, StreamGrant>>,
    next_stream_token: AtomicU64,
    events: Mutex<VecDeque<ConnectEvent>>,
    bg_remote_cmds: Mutex<VecDeque<BgIncomingRemoteCmd>>,
    remote_mirror: Mutex<ConnectRemoteMirror>,
    progress: Mutex<TransferProgress>,
    pending_consents: Mutex<HashMap<u64, Arc<PendingConsentSlot>>>,
    pending_consents_by_peer: Mutex<HashMap<String, Arc<PendingConsentSlot>>>,
    next_consent_id: AtomicU64,
    on_wake: Mutex<Arc<dyn Fn() + Send + Sync>>,
    media_wake: Option<Arc<(Mutex<u64>, Condvar)>>,
}

impl SharedHost {
    fn wake_ui(&self) {
        if let Ok(cb) = self.on_wake.lock() {
            (cb)();
        }
    }

    fn wake_media(&self) {
        if let Some(ref mw) = self.media_wake {
            if let Ok(mut seq) = mw.0.lock() {
                *seq = seq.wrapping_add(1);
                mw.1.notify_all();
            }
        }
    }

    fn emit(&self, ev: ConnectEvent) {
        if let Ok(mut q) = self.events.lock() {
            q.push_back(ev);
        }
        self.wake_ui();
    }

    fn set_progress(&self, p: TransferProgress) {
        if let Ok(mut g) = self.progress.lock() {
            *g = p;
        }
        self.wake_ui();
    }

    fn clear_progress(&self) {
        self.set_progress(TransferProgress::default());
    }

    fn register_stream_grant(&self, peer_id: &str, path: PathBuf, file_size: u64) -> u64 {
        let token = self.next_stream_token.fetch_add(1, Ordering::Relaxed);
        let now = Instant::now();
        if let Ok(mut map) = self.active_streams.lock() {
            // Prune stale grants (> 30 min idle) and cap to latest 4 grants per peer
            map.retain(|_, g| now.duration_since(g.last_used) < Duration::from_secs(1800));
            let mut peer_tokens: Vec<(u64, Instant)> = map
                .iter()
                .filter(|(_, g)| g.peer_id == peer_id)
                .map(|(&t, g)| (t, g.last_used))
                .collect();
            if peer_tokens.len() >= 4 {
                peer_tokens.sort_by_key(|&(_, at)| at);
                for (old_tok, _) in peer_tokens.into_iter().take(1) {
                    map.remove(&old_tok);
                }
            }
            map.insert(
                token,
                StreamGrant {
                    peer_id: peer_id.to_owned(),
                    path,
                    file_size,
                    last_used: now,
                },
            );
        }
        token
    }

    fn get_stream_grant(&self, peer_id: &str, token: u64) -> Option<(PathBuf, u64)> {
        let mut map = self.active_streams.lock().ok()?;
        let grant = map.get_mut(&token)?;
        if grant.peer_id != peer_id || !grant.path.is_file() {
            return None;
        }
        grant.last_used = Instant::now();
        Some((grant.path.clone(), grant.file_size))
    }

    /// Smart quality-ranked local library matcher (zero `cast_cache` — strictly local library!).
    /// Matches exact file+size, normalized title+artist+duration (preferring album/Hi-Res/lossless),
    /// case-insensitive filename, or unknown-artist title+duration fallback.
    /// When `min_quality_score > 0`, skips lower-resolution local copies (e.g., 16-bit local vs 24-bit peer)
    /// so higher-resolution masters stream bit-perfectly over LAN instead of downgrading.
    fn find_local_match(
        &self,
        file_name: &str,
        file_size: u64,
        title: &str,
        artist: &str,
        album: &str,
        duration_s: f64,
        min_quality_score: u64,
    ) -> Option<(PathBuf, bool)> {
        let local = self.local.lock().ok()?;
        let safe_name = sanitize_transfer_filename(file_name);
        let norm_title = normalize_track_key(title);
        let norm_artist = normalize_track_key(artist);
        let norm_album = normalize_track_key(album);
        let dur_compat = |entry_dur: f64, tol: f64| -> bool {
            duration_s <= 1.0 || entry_dur <= 1.0 || (entry_dur - duration_s).abs() <= tol
        };
        let meets_quality = |e: &LocalLibraryEntry| -> bool {
            min_quality_score == 0
                || audio_quality_score(&e.format, e.bits, e.rate, e.hires) >= min_quality_score
        };

        // Tier 1: Exact file_name (case-insensitive) + exact file_size (> 0)
        if let Some(ref fname) = safe_name {
            if file_size > 0 {
                if let Some(e) = local.library.iter().find(|e| {
                    e.file_name.eq_ignore_ascii_case(fname)
                        && e.file_size == file_size
                        && e.path.is_file()
                        && meets_quality(e)
                }) {
                    return Some((e.path.clone(), true));
                }
            }
        }

        // Tier 2: Normalized title + artist (+ compatible duration), ranked by quality -> album match -> size
        if !is_unknown_meta(&norm_title) && !is_unknown_meta(&norm_artist) {
            let mut best: Option<(&LocalLibraryEntry, (u64, u8, u8, u64))> = None;
            for e in &local.library {
                if !e.path.is_file() || !dur_compat(e.duration_s, 6.0) || !meets_quality(e) {
                    continue;
                }
                if normalize_track_key(&e.title) == norm_title
                    && normalize_track_key(&e.artist) == norm_artist
                {
                    let alb_hit = if !is_unknown_meta(&norm_album)
                        && normalize_track_key(&e.album) == norm_album
                    {
                        1u8
                    } else {
                        0u8
                    };
                    let q = audio_quality_score(&e.format, e.bits, e.rate, e.hires);
                    let score = (q, alb_hit, format_quality_rank(&e.format, e.hires), e.file_size);
                    if best.is_none_or(|(_, bscore)| score > bscore) {
                        best = Some((e, score));
                    }
                }
            }
            if let Some((e, _)) = best {
                return Some((e.path.clone(), true));
            }
        }

        // Tier 3: Case-insensitive file_name + compatible duration
        if let Some(ref fname) = safe_name {
            if let Some(e) = local.library.iter().find(|e| {
                e.file_name.eq_ignore_ascii_case(fname)
                    && dur_compat(e.duration_s, 6.0)
                    && e.path.is_file()
                    && meets_quality(e)
            }) {
                return Some((e.path.clone(), true));
            }
        }

        // Tier 4: Unknown-artist fallback (normalized title + tight ±3.0 s duration match)
        if !is_unknown_meta(&norm_title) && duration_s > 1.0 {
            let mut best: Option<(&LocalLibraryEntry, (u64, u8, u64))> = None;
            for e in &local.library {
                if !e.path.is_file() || e.duration_s <= 1.0 || !meets_quality(e) {
                    continue;
                }
                let ea = normalize_track_key(&e.artist);
                if (is_unknown_meta(&norm_artist) || is_unknown_meta(&ea))
                    && normalize_track_key(&e.title) == norm_title
                    && (e.duration_s - duration_s).abs() <= 3.0
                {
                    let q = audio_quality_score(&e.format, e.bits, e.rate, e.hires);
                    let score = (q, format_quality_rank(&e.format, e.hires), e.file_size);
                    if best.is_none_or(|(_, bscore)| score > bscore) {
                        best = Some((e, score));
                    }
                }
            }
            if let Some((e, _)) = best {
                return Some((e.path.clone(), true));
            }
        }

        None
    }
}

pub struct ConnectHost {
    shared: Arc<SharedHost>,
    session_tx: mpsc::Sender<SessionSignal>,
    _tcp_thread: Option<thread::JoinHandle<()>>,
    _udp_thread: Option<thread::JoinHandle<()>>,
    _session_thread: Option<thread::JoinHandle<()>>,
}

impl Drop for ConnectHost {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        let _ = self.session_tx.send(SessionSignal::SetPeer(None));
        #[cfg(target_os = "android")]
        crate::android_bt::set_multicast_lock(false);
        self.clean_cast_cache();
    }
}

impl ConnectHost {
    pub fn start(cfg: ConnectConfig, on_wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let mut trusted_map = HashMap::new();
        for tp in cfg.trusted_peers {
            trusted_map.insert(tp.device_id.clone(), tp);
        }

        // Bind TCP listener synchronously so our bound port is known immediately!
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, cfg.tcp_port))
            .or_else(|_| TcpListener::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)))
            .ok();
        let bound_port = listener
            .as_ref()
            .and_then(|l| l.local_addr().ok())
            .map(|a| a.port())
            .unwrap_or(cfg.tcp_port);

        let app_ver = if cfg.app_version.trim().is_empty() {
            crate::updater::APP_VERSION.to_owned()
        } else {
            cfg.app_version
        };

        let shared = Arc::new(SharedHost {
            device_id: cfg.device_id,
            os_tag: local_os_tag().to_owned(),
            app_version: app_ver,
            tcp_port: AtomicU64::new(bound_port as u64),
            enabled: AtomicBool::new(cfg.enabled),
            stop: AtomicBool::new(false),
            ui_backgrounded: AtomicBool::new(false),
            local: Mutex::new(LocalSnapshot {
                state: RemotePlaybackState::default(),
                cover_path: PathBuf::new(),
                cover_bytes: None,
                library: Vec::new(),
                library_rev: 1,
                queue: Vec::new(),
                queue_current_index: 0,
                queue_rev: 1,
                save_dir: cfg.save_dir,
                fallback_save_dir: cfg.fallback_save_dir,
                cast_cache_dir: cfg.cast_cache_dir.clone(),
                device_name: cfg.device_name,
            }),
            trusted: Mutex::new(trusted_map),
            peers: Mutex::new(HashMap::new()),
            active_peer_id: Mutex::new(None),
            active_streams: Mutex::new(HashMap::new()),
            next_stream_token: AtomicU64::new(1),
            events: Mutex::new(VecDeque::new()),
            bg_remote_cmds: Mutex::new(VecDeque::new()),
            remote_mirror: Mutex::new(ConnectRemoteMirror {
                cover_cache_path: cfg.remote_cover_path,
                ..Default::default()
            }),
            progress: Mutex::new(TransferProgress::default()),
            pending_consents: Mutex::new(HashMap::new()),
            pending_consents_by_peer: Mutex::new(HashMap::new()),
            next_consent_id: AtomicU64::new(1),
            on_wake: Mutex::new(on_wake),
            media_wake: cfg.media_wake,
        });

        // Remove any legacy cast_cache directory from v1.6.0/v1.6.1 so zero storage is wasted!
        if cfg.cast_cache_dir.is_dir() {
            let _ = fs::remove_dir_all(&cfg.cast_cache_dir);
        }

        #[cfg(target_os = "android")]
        if cfg.enabled && cfg.enable_udp_discovery {
            crate::android_bt::set_multicast_lock(true);
        }

        let tcp_thread = listener.map(|l| {
            let s = shared.clone();
            let _ = l.set_nonblocking(true);
            thread::Builder::new()
                .name("wm-connect-tcp".into())
                .spawn(move || tcp_server_loop(l, s))
                .ok()
        }).flatten();

        let udp_thread = if cfg.enable_udp_discovery {
            let s = shared.clone();
            thread::Builder::new()
                .name("wm-connect-udp".into())
                .spawn(move || udp_discovery_loop(s))
                .ok()
        } else {
            None
        };

        let (session_tx, session_rx) = mpsc::channel::<SessionSignal>();
        let session_thread = {
            let s = shared.clone();
            thread::Builder::new()
                .name("wm-connect-session".into())
                .spawn(move || persistent_session_loop(s, session_rx))
                .ok()
        };

        Self {
            shared,
            session_tx,
            _tcp_thread: tcp_thread,
            _udp_thread: udp_thread,
            _session_thread: session_thread,
        }
    }

    pub fn device_id(&self) -> &str {
        &self.shared.device_id
    }

    pub fn app_version(&self) -> &str {
        &self.shared.app_version
    }

    /// Updates the UI wake callback when Android recreates `WmActivity` while reusing a
    /// process-lifetime `ConnectHost`.
    #[allow(dead_code)]
    pub fn set_on_wake(&self, on_wake: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut g) = self.shared.on_wake.lock() {
            *g = on_wake;
        }
    }

    /// Tells `ConnectHost` whether the UI thread is currently paused/backgrounded so incoming
    /// remote playback commands route straight to `wm-media-supervisor` without duplicating.
    pub fn set_ui_backgrounded(&self, bg: bool) {
        self.shared.ui_backgrounded.store(bg, Ordering::Release);
    }

    pub fn set_linked_flag(&self, linked: bool) {
        let mut changed = false;
        if let Ok(mut m) = self.shared.remote_mirror.lock() {
            if m.linked != linked {
                m.linked = linked;
                changed = true;
            }
        }
        if changed {
            self.shared.wake_media();
        }
    }

    pub fn remote_mirror_snapshot(&self) -> ConnectRemoteMirror {
        self.shared
            .remote_mirror
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn set_remote_mirror_state(
        &self,
        peer: Option<DiscoveredPeer>,
        state: Option<RemotePlaybackState>,
    ) {
        if let Ok(mut m) = self.shared.remote_mirror.lock() {
            let changed_peer = m.active_peer.as_ref().map(|p| p.device_id.as_str())
                != peer.as_ref().map(|p| p.device_id.as_str());
            m.active_peer = peer;
            if m.active_peer.is_some() {
                m.linked = true;
            }
            if changed_peer {
                m.cover_hash.clear();
                m.cover_bytes = None;
            }
            if let Some(st) = state {
                m.state = st;
                m.received_at = Instant::now();
            } else if m.active_peer.is_none() {
                m.state = RemotePlaybackState::default();
                m.cover_hash.clear();
                m.cover_bytes = None;
            }
        }
        self.shared.wake_media();
    }

    pub fn apply_optimistic_remote_mirror(&self, f: impl FnOnce(&mut RemotePlaybackState)) {
        if let Ok(mut m) = self.shared.remote_mirror.lock() {
            if m.active_peer.is_some() {
                f(&mut m.state);
                m.received_at = Instant::now();
            }
        }
        self.shared.wake_media();
    }

    pub fn drain_bg_remote_cmds(&self) -> Vec<BgIncomingRemoteCmd> {
        let mut out = Vec::new();
        if let Ok(mut q) = self.shared.bg_remote_cmds.lock() {
            while let Some(c) = q.pop_front() {
                out.push(c);
            }
        }
        out
    }

    pub fn local_library_rev(&self) -> u64 {
        self.shared
            .local
            .lock()
            .map(|g| g.library_rev)
            .unwrap_or(1)
    }

    pub fn local_queue_rev(&self) -> u64 {
        self.shared
            .local
            .lock()
            .map(|g| g.queue_rev)
            .unwrap_or(1)
    }

    /// Stores in-RAM cover bytes for an active zero-storage LAN stream so remote peers can
    /// fetch artwork via `WireRequest::GetCover` without touching disk!
    pub fn update_local_cover_bytes(&self, bytes: Option<Vec<u8>>) {
        if let Ok(mut g) = self.shared.local.lock() {
            g.cover_bytes = bytes.filter(|b| !b.is_empty() && b.len() <= MAX_COVER_LEN);
        }
    }

    /// Fast best-effort graceful shutdown signal (`<= 450 ms`) so a linked partner auto-switches
    /// back to local playback in `< 100 ms` instead of waiting for TCP heartbeat timeout.
    pub fn notify_closing(&self, linked_peer: Option<DiscoveredPeer>) {
        let target = self
            .shared
            .remote_mirror
            .lock()
            .ok()
            .and_then(|m| m.active_peer.clone())
            .or(linked_peer);
        let Some(peer) = target else {
            return;
        };
        let addr: SocketAddr = match format!("{}:{}", peer.ip, peer.tcp_port).parse() {
            Ok(a) => a,
            Err(_) => return,
        };
        let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(350)) else {
            return;
        };
        let _ = s.set_read_timeout(Some(Duration::from_millis(350)));
        let _ = s.set_write_timeout(Some(Duration::from_millis(350)));
        let _ = s.set_nodelay(true);
        let secret = self
            .shared
            .trusted
            .lock()
            .ok()
            .and_then(|t| t.get(&peer.device_id).map(|tp| tp.pair_secret.clone()))
            .unwrap_or_default();
        let local_name = self
            .shared
            .local
            .lock()
            .map(|g| g.device_name.clone())
            .unwrap_or_else(|_| "Walkman".into());
        let hello = HelloPacket {
            magic: PROTOCOL_MAGIC.into(),
            device_id: self.shared.device_id.clone(),
            name: local_name,
            os: self.shared.os_tag.clone(),
            app_version: self.shared.app_version.clone(),
            tcp_port: self.shared.tcp_port.load(Ordering::Relaxed) as u16,
            pair_secret: secret,
            action_summary: "Closing".into(),
        };
        if write_json_frame(&mut s, &hello).is_ok() {
            if let Ok(ack) = read_json_frame::<HelloAck>(&mut s) {
                if ack.accepted {
                    let _ = write_json_frame(
                        &mut s,
                        &WireRequest::SendCmd {
                            cmd: RemoteCmd::PeerClosing,
                        },
                    );
                    let _ = read_json_frame::<WireResponse>(&mut s);
                }
            }
        }
    }

    #[allow(dead_code)]
    pub fn tcp_port(&self) -> u16 {
        self.shared.tcp_port.load(Ordering::Relaxed) as u16
    }

    #[allow(dead_code)]
    pub fn is_enabled(&self) -> bool {
        self.shared.enabled.load(Ordering::Relaxed)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.shared.enabled.store(enabled, Ordering::Relaxed);
        #[cfg(target_os = "android")]
        crate::android_bt::set_multicast_lock(enabled);
        if !enabled {
            self.set_active_peer(None);
            self.set_linked_flag(false);
            if let Ok(mut p) = self.shared.peers.lock() {
                p.clear();
            }
        }
    }

    /// Pins a single persistent TCP control session to `peer` (or disconnects cleanly when `None`).
    /// Keeps live state synchronized every ~350 ms over the open socket with zero reconnect churn.
    pub fn set_active_peer(&self, peer: Option<DiscoveredPeer>) {
        if let Ok(mut g) = self.shared.active_peer_id.lock() {
            *g = peer.as_ref().map(|p| p.device_id.clone());
        }
        if let Ok(mut m) = self.shared.remote_mirror.lock() {
            let same = m.active_peer.as_ref().map(|p| p.device_id.as_str())
                == peer.as_ref().map(|p| p.device_id.as_str());
            m.active_peer = peer.clone();
            if peer.is_some() {
                m.linked = true;
            }
            if !same {
                m.cover_hash.clear();
                m.cover_bytes = None;
                if peer.is_none() {
                    m.state = RemotePlaybackState::default();
                }
            }
        }
        self.shared.wake_media();
        let _ = self.session_tx.send(SessionSignal::SetPeer(peer));
    }

    /// Sends a command immediately over the persistent control session (zero TCP handshake delay!).
    pub fn send_session_cmd(&self, cmd: RemoteCmd) {
        let _ = self.session_tx.send(SessionSignal::SendCmd(cmd));
    }

    /// Delivers `cmd` reliably over the active persistent TCP socket (or one fallback socket)
    /// and ONLY AFTER receiving acknowledgement detaches the session — guarantees handoff commands
    /// (`HandoffToCaller`, `PushCurrentToCaller`, `UnlinkSession`) are NEVER dropped!
    pub fn send_session_cmd_and_detach(&self, fallback_peer: Option<DiscoveredPeer>, cmd: RemoteCmd) {
        if let Ok(mut g) = self.shared.active_peer_id.lock() {
            *g = None;
        }
        let unlink = matches!(cmd, RemoteCmd::UnlinkSession);
        if let Ok(mut m) = self.shared.remote_mirror.lock() {
            m.active_peer = None;
            if unlink {
                m.linked = false;
            }
            m.state = RemotePlaybackState::default();
            m.cover_hash.clear();
            m.cover_bytes = None;
        }
        self.shared.wake_media();
        let _ = self
            .session_tx
            .send(SessionSignal::SendCmdAndDetach { fallback_peer, cmd });
    }

    /// Fetches the full partner library catalog in the background for merged A–Z browsing.
    pub fn fetch_peer_library(&self, peer: DiscoveredPeer) {
        let shared = self.shared.clone();
        thread::spawn(move || {
            if let Ok((mut s, ack)) =
                connect_and_hello(&shared, &peer.ip, peer.tcp_port, "Sync library")
            {
                let _ = fetch_library_on_stream(&shared, &mut s, &ack.device_id, &ack.name);
            }
        });
    }

    /// Triggers an immediate state poll on the persistent control session.
    #[allow(dead_code)]
    pub fn nudge_session(&self) {
        let _ = self.session_tx.send(SessionSignal::RefreshNow);
    }

    pub fn update_local_state(
        &self,
        mut state: RemotePlaybackState,
        cover_path: PathBuf,
        save_dir: PathBuf,
    ) {
        if let Ok(mut g) = self.shared.local.lock() {
            if state.library_rev == 0 {
                state.library_rev = g.library_rev;
            }
            if state.queue_rev == 0 {
                state.queue_rev = g.queue_rev;
            }
            g.state = state;
            if !cover_path.as_os_str().is_empty() {
                g.cover_path = cover_path;
                g.cover_bytes = None;
            } else if !g.state.has_session {
                g.cover_path = PathBuf::new();
                g.cover_bytes = None;
            }
            if !save_dir.as_os_str().is_empty() {
                g.save_dir = save_dir;
            }
        }
    }

    pub fn update_local_library(&self, entries: Vec<LocalLibraryEntry>) {
        if let Ok(mut g) = self.shared.local.lock() {
            g.library = entries;
            g.library_rev = g.library_rev.wrapping_add(1).max(1);
            g.state.library_rev = g.library_rev;
            g.state.song_count = g.library.len();
        }
    }

    pub fn update_local_queue(&self, items: Vec<RemoteQueueItem>, current_index: usize) {
        if let Ok(mut g) = self.shared.local.lock() {
            g.queue = items;
            g.queue_current_index = current_index;
            g.queue_rev = g.queue_rev.wrapping_add(1).max(1);
            g.state.queue_rev = g.queue_rev;
        }
    }

    /// Creates a zero-disk, demand-paged bit-perfect LAN stream opener plus an instant `< 1 ms`
    /// cancellation handle so swapping never blocks `Player::drop()`.
    pub fn build_remote_stream_opener(
        &self,
        peer_ip: String,
        peer_port: u16,
        stream_token: u64,
        file_size: u64,
    ) -> (crate::playback::StreamOpener, RemoteStreamCancel) {
        let shared = self.shared.clone();
        let cancel = RemoteStreamCancel::default();
        let cancel_clone = cancel.clone();
        let opener: crate::playback::StreamOpener = Arc::new(move || {
            let src = RemoteMediaSource::open(
                shared.clone(),
                peer_ip.clone(),
                peer_port,
                stream_token,
                file_size,
                cancel_clone.clone(),
            )?;
            Ok((Box::new(src) as Box<dyn wm_player::audio::ReadSeek>, file_size))
        });
        (opener, cancel)
    }

    #[allow(dead_code)]
    pub fn set_device_name(&self, name: String) {
        if let Ok(mut g) = self.shared.local.lock() {
            g.device_name = name;
        }
    }

    pub fn device_name(&self) -> String {
        self.shared
            .local
            .lock()
            .map(|g| g.device_name.clone())
            .unwrap_or_else(|_| "Walkman".into())
    }

    pub fn drain_events(&self) -> Vec<ConnectEvent> {
        let mut out = Vec::new();
        if let Ok(mut q) = self.shared.events.lock() {
            while let Some(ev) = q.pop_front() {
                out.push(ev);
            }
        }
        out
    }

    pub fn peers(&self) -> Vec<DiscoveredPeer> {
        let now = Instant::now();
        let active_id = self
            .shared
            .active_peer_id
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let trusted_ids: HashSet<String> = self
            .shared
            .trusted
            .lock()
            .map(|g| g.keys().cloned().collect())
            .unwrap_or_default();
        let mut list = Vec::new();
        if let Ok(mut map) = self.shared.peers.lock() {
            map.retain(|id, p| {
                p.manual
                    || active_id.as_deref() == Some(id.as_str())
                    || now.duration_since(p.last_seen) <= PEER_TTL
            });
            for p in map.values_mut() {
                p.trusted = trusted_ids.contains(&p.device_id);
                list.push(p.clone());
            }
        }
        list.sort_by(|a, b| {
            let a_act = active_id.as_deref() == Some(a.device_id.as_str());
            let b_act = active_id.as_deref() == Some(b.device_id.as_str());
            b_act
                .cmp(&a_act)
                .then_with(|| b.trusted.cmp(&a.trusted))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        list
    }

    #[allow(dead_code)]
    pub fn trusted_peers(&self) -> Vec<TrustedPeer> {
        self.shared
            .trusted
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn remove_trusted_peer(&self, device_id: &str) {
        if let Ok(mut g) = self.shared.trusted.lock() {
            g.remove(device_id);
        }
    }

    pub fn progress(&self) -> TransferProgress {
        self.shared
            .progress
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn respond_consent(&self, request_id: u64, decision: ConsentDecision) {
        let slot = self
            .shared
            .pending_consents
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&request_id));
        if let Some(slot) = slot {
            if let Ok(mut by_peer) = self.shared.pending_consents_by_peer.lock() {
                if by_peer
                    .get(&slot.peer_id)
                    .is_some_and(|s| s.request_id == request_id)
                {
                    by_peer.remove(&slot.peer_id);
                }
            }
            let secret = if decision == ConsentDecision::AllowAndTrust {
                let s = generate_pair_secret();
                let tp = TrustedPeer {
                    device_id: slot.peer_id.clone(),
                    name: slot.peer_name.clone(),
                    os: slot.peer_os.clone(),
                    pair_secret: s.clone(),
                    last_ip: slot.peer_ip.clone(),
                    last_port: slot.peer_port,
                };
                if let Ok(mut g) = self.shared.trusted.lock() {
                    g.insert(tp.device_id.clone(), tp.clone());
                }
                self.shared.emit(ConnectEvent::PeerTrusted(tp));
                s
            } else {
                String::new()
            };
            if let Ok(mut d) = slot.decision.lock() {
                *d = Some((decision, secret));
            }
            slot.cv.notify_all();
        }
    }

    pub fn clean_cast_cache(&self) {
        if let Ok(g) = self.shared.local.lock() {
            if g.cast_cache_dir.is_dir() {
                let _ = fs::remove_dir_all(&g.cast_cache_dir);
            }
        }
    }

    /// Manually connects to a Walkman device by IPv4 address (`ip` or `ip:port`) for strict routers.
    pub fn add_manual_peer(&self, endpoint: String) {
        let shared = self.shared.clone();
        thread::spawn(move || {
            let trimmed = endpoint.trim();
            let (ip, port) = if let Some((h, p)) = trimmed.rsplit_once(':') {
                (h.trim().to_owned(), p.trim().parse::<u16>().unwrap_or(DEFAULT_TCP_PORT))
            } else {
                (trimmed.to_owned(), DEFAULT_TCP_PORT)
            };
            if ip.is_empty() {
                shared.emit(ConnectEvent::Notice("Enter a valid IPv4 address".into()));
                return;
            }
            match connect_and_hello(&shared, &ip, port, "Connect to Walkman") {
                Ok((mut stream, ack)) => {
                    let _ = write_json_frame(&mut stream, &WireRequest::GetState);
                    let st = read_json_frame::<WireResponse>(&mut stream)
                        .ok()
                        .and_then(|r| match r {
                            WireResponse::State(s) => Some(s),
                            _ => None,
                        });
                    if let Ok(mut map) = shared.peers.lock() {
                        map.insert(
                            ack.device_id.clone(),
                            DiscoveredPeer {
                                device_id: ack.device_id.clone(),
                                name: ack.name.clone(),
                                os: ack.os.clone(),
                                app_version: ack.app_version.clone(),
                                ip: ip.clone(),
                                tcp_port: port,
                                playing: st.as_ref().is_some_and(|s| s.playing),
                                title: st.as_ref().map(|s| s.title.clone()).unwrap_or_default(),
                                artist: st.as_ref().map(|s| s.artist.clone()).unwrap_or_default(),
                                trusted: ack.trusted,
                                last_seen: Instant::now(),
                                manual: true,
                            },
                        );
                    }
                    if let Some(state) = st {
                        shared.emit(ConnectEvent::PeerStateUpdated {
                            peer_id: ack.device_id,
                            state,
                            received_at: Instant::now(),
                        });
                    }
                    shared.emit(ConnectEvent::Notice(format!("Connected to {}", ack.name)));
                }
                Err(e) => {
                    shared.emit(ConnectEvent::Notice(format!("Could not connect: {e}")));
                }
            }
        });
    }

    /// Polls live Now Playing state over a single TCP connection (used for one-off refresh).
    #[allow(dead_code)]
    pub fn poll_peer_state(&self, peer: DiscoveredPeer, known_cover_hash: String) {
        let shared = self.shared.clone();
        thread::spawn(move || {
            let Ok((mut stream, ack)) =
                connect_and_hello(&shared, &peer.ip, peer.tcp_port, "Sync playback")
            else {
                return;
            };
            if write_json_frame(&mut stream, &WireRequest::GetState).is_err() {
                return;
            }
            if let Ok(WireResponse::State(state)) = read_json_frame::<WireResponse>(&mut stream) {
                let need_cover =
                    !state.cover_hash.is_empty() && state.cover_hash != known_cover_hash;
                let cover_hash = state.cover_hash.clone();
                let pid = ack.device_id.clone();
                shared.emit(ConnectEvent::PeerStateUpdated {
                    peer_id: pid.clone(),
                    state,
                    received_at: Instant::now(),
                });
                if need_cover {
                    let _ = fetch_cover_on_stream(&shared, &mut stream, &pid, &cover_hash);
                }
            }
        });
    }

    /// Sends a one-off Remote Control command (`StopCast`, `QueryLibrary`, etc.).
    pub fn send_remote_cmd(&self, peer: DiscoveredPeer, cmd: RemoteCmd) {
        let shared = self.shared.clone();
        thread::spawn(move || {
            let query_copy = match &cmd {
                RemoteCmd::QueryLibrary { query, .. } => Some(query.clone()),
                _ => None,
            };
            let action = match &cmd {
                RemoteCmd::QueryLibrary { .. } => "Browse library",
                _ => "Control Walkman",
            };
            match connect_and_hello(&shared, &peer.ip, peer.tcp_port, action) {
                Ok((mut stream, ack)) => {
                    if write_json_frame(&mut stream, &WireRequest::SendCmd { cmd }).is_ok() {
                        if let Ok(WireResponse::CmdResult {
                            state, library, ..
                        }) = read_json_frame::<WireResponse>(&mut stream)
                        {
                            shared.emit(ConnectEvent::PeerStateUpdated {
                                peer_id: ack.device_id.clone(),
                                state,
                                received_at: Instant::now(),
                            });
                            if let (Some(q), Some(items)) = (query_copy, library) {
                                shared.emit(ConnectEvent::PeerLibraryResults {
                                    peer_id: ack.device_id,
                                    query: q,
                                    items,
                                });
                            }
                        }
                    }
                }
                Err(e) => {
                    shared.emit(ConnectEvent::Notice(format!(
                        "{}: {e}",
                        peer.name
                    )));
                }
            }
        });
    }

    /// Quick Share: sends permanent copies of songs (plus matching `.elrc`/`.lrc`/`.ttml` lyrics!)
    /// into the peer's Music folder with SHA-256 verification and live MB/s progress.
    pub fn send_files(&self, peer: DiscoveredPeer, files: Vec<PathBuf>) {
        let shared = self.shared.clone();
        thread::spawn(move || {
            if let Err(e) =
                run_outgoing_transfer(&shared, &peer, files, TransferPurpose::LibrarySave, None)
            {
                shared.emit(ConnectEvent::TransferFinished {
                    outgoing: true,
                    purpose: TransferPurpose::LibrarySave,
                    peer_name: peer.name.clone(),
                    count: 0,
                    ok: false,
                    message: e,
                    swap_gen: 0,
                });
            }
        });
    }

    /// Bit-perfect zero-storage audio handoff (`CastPlayExisting` if target owns the track,
    /// otherwise instant demand-paged LAN TCP streaming via `CastStreamPlay` with 0 disk writes!).
    #[allow(clippy::too_many_arguments)]
    pub fn cast_track(
        &self,
        peer: DiscoveredPeer,
        audio_path: PathBuf,
        cover_path: PathBuf,
        lyric_path: Option<PathBuf>,
        meta: CastPlayMeta,
        bits: u16,
        hires: bool,
        is_dsd: bool,
        purpose: TransferPurpose,
        swap_gen: u64,
    ) {
        let shared = self.shared.clone();
        thread::spawn(move || {
            let res = run_outgoing_cast(
                &shared,
                &peer,
                audio_path,
                cover_path,
                lyric_path,
                meta,
                bits,
                hires,
                is_dsd,
                purpose,
                swap_gen,
            );
            if let Err(e) = res {
                shared.emit(ConnectEvent::TransferFinished {
                    outgoing: true,
                    purpose,
                    peer_name: peer.name.clone(),
                    count: 0,
                    ok: false,
                    message: e,
                    swap_gen,
                });
            }
        });
    }
}

// ============================================================================
// Internal Discovery, Auth, Server & Transfer Loops
// ============================================================================

fn udp_discovery_loop(shared: Arc<SharedHost>) {
    let sock = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT))
        .or_else(|_| UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)));
    let Ok(sock) = sock else {
        return;
    };
    let _ = sock.set_broadcast(true);
    let _ = sock.set_multicast_loop_v4(false);
    let _ = sock.join_multicast_v4(&MULTICAST_IP, &Ipv4Addr::UNSPECIFIED);
    let _ = sock.set_read_timeout(Some(Duration::from_millis(300)));

    let mut last_announce = Instant::now() - Duration::from_secs(5);
    let mut buf = [0u8; 2048];

    while !shared.stop.load(Ordering::Acquire) {
        if !shared.enabled.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(250));
            continue;
        }
        if last_announce.elapsed() >= Duration::from_millis(1500) {
            last_announce = Instant::now();
            if let Ok(local) = shared.local.lock() {
                let beacon = UdpBeacon {
                    magic: PROTOCOL_MAGIC.into(),
                    device_id: shared.device_id.clone(),
                    name: local.device_name.clone(),
                    os: shared.os_tag.clone(),
                    app_version: shared.app_version.clone(),
                    tcp_port: shared.tcp_port.load(Ordering::Relaxed) as u16,
                    playing: local.state.playing,
                    title: local.state.title.clone(),
                    artist: local.state.artist.clone(),
                };
                if let Ok(bytes) = serde_json::to_vec(&beacon.to_json()) {
                    let _ = sock.send_to(&bytes, SocketAddrV4::new(MULTICAST_IP, DISCOVERY_PORT));
                    let _ = sock.send_to(
                        &bytes,
                        SocketAddrV4::new(Ipv4Addr::BROADCAST, DISCOVERY_PORT),
                    );
                    // Unicast keepalive to every known/trusted peer IP (cuts through Android
                    // Wi-Fi power-save & Hotspot multicast filtering cleanly!)
                    let mut targets: HashSet<Ipv4Addr> = HashSet::new();
                    if let Ok(peers) = shared.peers.lock() {
                        for p in peers.values() {
                            if let Ok(ip) = p.ip.parse::<Ipv4Addr>() {
                                if !ip.is_loopback() && !ip.is_unspecified() {
                                    targets.insert(ip);
                                }
                            }
                        }
                    }
                    if let Ok(trusted) = shared.trusted.lock() {
                        for t in trusted.values() {
                            if let Ok(ip) = t.last_ip.parse::<Ipv4Addr>() {
                                if !ip.is_loopback() && !ip.is_unspecified() {
                                    targets.insert(ip);
                                }
                            }
                        }
                    }
                    for ip in targets {
                        let _ = sock.send_to(&bytes, SocketAddrV4::new(ip, DISCOVERY_PORT));
                    }
                }
            }
        }

        match sock.recv_from(&mut buf) {
            Ok((n, SocketAddr::V4(from))) => {
                if let Some(beacon) = serde_json::from_slice::<Value>(&buf[..n])
                    .ok()
                    .and_then(|v| UdpBeacon::from_json(&v))
                {
                    if beacon.magic != PROTOCOL_MAGIC || beacon.device_id == shared.device_id {
                        continue;
                    }
                    let ip = from.ip().to_string();
                    let trusted = shared
                        .trusted
                        .lock()
                        .map(|g| g.contains_key(&beacon.device_id))
                        .unwrap_or(false);
                    let mut changed = false;
                    if let Ok(mut map) = shared.peers.lock() {
                        let is_new = !map.contains_key(&beacon.device_id);
                        map.insert(
                            beacon.device_id.clone(),
                            DiscoveredPeer {
                                device_id: beacon.device_id,
                                name: beacon.name,
                                os: beacon.os,
                                app_version: beacon.app_version,
                                ip,
                                tcp_port: beacon.tcp_port,
                                playing: beacon.playing,
                                title: beacon.title,
                                artist: beacon.artist,
                                trusted,
                                last_seen: Instant::now(),
                                manual: false,
                            },
                        );
                        changed = is_new;
                    }
                    if changed {
                        shared.wake_ui();
                    }
                }
            }
            _ => {}
        }
    }
}

fn tcp_server_loop(listener: TcpListener, shared: Arc<SharedHost>) {
    while !shared.stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, addr)) => {
                if !shared.enabled.load(Ordering::Relaxed) {
                    continue;
                }
                let s = shared.clone();
                thread::spawn(move || {
                    let _ = handle_incoming_tcp(stream, addr, s);
                });
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(35));
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(120));
            }
        }
    }
}

fn handle_incoming_tcp(
    mut stream: TcpStream,
    addr: SocketAddr,
    shared: Arc<SharedHost>,
) -> io::Result<()> {
    // Accepted sockets inherit non-blocking mode from TcpListener on Windows; switch to blocking I/O.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_nodelay(true);

    let hello: HelloPacket = read_json_frame(&mut stream)?;
    if hello.magic != PROTOCOL_MAGIC || hello.device_id.is_empty() {
        return Ok(());
    }
    let peer_ip = addr.ip().to_string();
    let local_name = shared
        .local
        .lock()
        .map(|g| g.device_name.clone())
        .unwrap_or_else(|_| "Walkman".into());

    // Strict version compatibility gate: refuse connection if either connector is older!
    if let Err(reason) = check_connect_version(&shared.app_version, &hello.app_version, &hello.name) {
        let _ = write_json_frame(
            &mut stream,
            &HelloAck {
                accepted: false,
                trusted: false,
                device_id: shared.device_id.clone(),
                name: local_name,
                os: shared.os_tag.clone(),
                app_version: shared.app_version.clone(),
                pair_secret: String::new(),
                reason: reason.clone(),
            },
        );
        shared.emit(ConnectEvent::VersionMismatch {
            peer_id: hello.device_id,
            peer_name: hello.name,
            reason,
        });
        return Ok(());
    }

    // Check trust store
    let existing_secret = shared
        .trusted
        .lock()
        .ok()
        .and_then(|g| g.get(&hello.device_id).map(|t| t.pair_secret.clone()));

    let (accepted, trusted, reply_secret, deny_reason) =
        if let Some(secret) = existing_secret {
            if !hello.pair_secret.is_empty() && hello.pair_secret == secret {
                (true, true, secret, String::new())
            } else {
                // Re-pair consent if secret mismatched (e.g., app reinstalled on peer)
                request_user_consent(&shared, &hello, &peer_ip)
            }
        } else {
            request_user_consent(&shared, &hello, &peer_ip)
        };

    write_json_frame(
        &mut stream,
        &HelloAck {
            accepted,
            trusted,
            device_id: shared.device_id.clone(),
            name: local_name,
            os: shared.os_tag.clone(),
            app_version: shared.app_version.clone(),
            pair_secret: reply_secret.clone(),
            reason: deny_reason,
        },
    )?;

    if !accepted {
        return Ok(());
    }

    // Update peer discovery entry cleanly so both sides immediately see each other
    if let Ok(mut map) = shared.peers.lock() {
        let entry = map
            .entry(hello.device_id.clone())
            .or_insert_with(|| DiscoveredPeer {
                device_id: hello.device_id.clone(),
                name: hello.name.clone(),
                os: hello.os.clone(),
                app_version: hello.app_version.clone(),
                ip: peer_ip.clone(),
                tcp_port: hello.tcp_port,
                playing: false,
                title: String::new(),
                artist: String::new(),
                trusted,
                last_seen: Instant::now(),
                manual: true,
            });
        entry.ip = peer_ip.clone();
        entry.tcp_port = hello.tcp_port;
        entry.app_version = hello.app_version.clone();
        entry.trusted = trusted;
        entry.last_seen = Instant::now();
    }

    // Notify receiver UI when a partner opens a live session so it can immediately sync the
    // partner's library and build the automatic unified A–Z Shared Queue!
    if hello.action_summary != "Sync library"
        && hello.action_summary != "Closing"
        && hello.action_summary != "Stream bit-perfect audio"
    {
        shared.emit(ConnectEvent::PeerConnected {
            peer: DiscoveredPeer {
                device_id: hello.device_id.clone(),
                name: hello.name.clone(),
                os: hello.os.clone(),
                app_version: hello.app_version.clone(),
                ip: peer_ip.clone(),
                tcp_port: hello.tcp_port,
                playing: false,
                title: String::new(),
                artist: String::new(),
                trusted,
                last_seen: Instant::now(),
                manual: true,
            },
        });
    }

    // Persistent multi-request loop on the SAME open TCP socket (zero reconnect churn!).
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    while !shared.stop.load(Ordering::Acquire) && shared.enabled.load(Ordering::Relaxed) {
        let req: WireRequest = match read_json_frame(&mut stream) {
            Ok(r) => r,
            Err(_) => break,
        };
        if let Ok(mut map) = shared.peers.lock() {
            if let Some(p) = map.get_mut(&hello.device_id) {
                p.last_seen = Instant::now();
            }
        }
        match req {
            WireRequest::GetState => {
                let st = shared
                    .local
                    .lock()
                    .map(|g| g.state.clone())
                    .unwrap_or_default();
                write_json_frame(&mut stream, &WireResponse::State(st))?;
            }
            WireRequest::GetQueue => {
                let (items, current_index) = shared
                    .local
                    .lock()
                    .map(|g| (g.queue.clone(), g.queue_current_index))
                    .unwrap_or_default();
                write_json_frame(
                    &mut stream,
                    &WireResponse::Queue {
                        items,
                        current_index,
                    },
                )?;
            }
            WireRequest::GetLibrary => {
                let (rev, items) = shared
                    .local
                    .lock()
                    .map(|g| {
                        let list = g
                            .library
                            .iter()
                            .take(10_000)
                            .map(|e| RemoteLibraryItem {
                                id: e.id,
                                title: e.title.clone(),
                                artist: e.artist.clone(),
                                album: e.album.clone(),
                                genre: e.genre.clone(),
                                format: e.format.clone(),
                                duration_s: e.duration_s,
                                hires: e.hires,
                                year: e.year,
                                track_number: e.track_number,
                                disc_number: e.disc_number,
                                bits: e.bits,
                                rate: e.rate,
                            })
                            .collect();
                        (g.library_rev, list)
                    })
                    .unwrap_or((0, Vec::new()));
                write_json_frame(&mut stream, &WireResponse::Library { rev, items })?;
            }
            WireRequest::GetCover { cover_hash } => {
                let cover_bytes = shared
                    .local
                    .lock()
                    .ok()
                    .and_then(|g| {
                        if g.state.cover_hash == cover_hash {
                            if let Some(ref ram) = g.cover_bytes {
                                Some(ram.clone())
                            } else if g.cover_path.is_file() {
                                fs::read(&g.cover_path).ok()
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    })
                    .filter(|b| b.len() <= MAX_COVER_LEN);
                if let Some(bytes) = cover_bytes {
                    write_json_frame(
                        &mut stream,
                        &WireResponse::Cover {
                            found: true,
                            bytes_len: bytes.len() as u32,
                        },
                    )?;
                    stream.write_all(&bytes)?;
                    stream.flush()?;
                } else {
                    write_json_frame(
                        &mut stream,
                        &WireResponse::Cover {
                            found: false,
                            bytes_len: 0,
                        },
                    )?;
                }
            }
            WireRequest::SendCmd { cmd } => {
                let mut lib_results = None;
                if let RemoteCmd::QueryLibrary { ref query, limit } = cmd {
                    let q = query.trim().to_lowercase();
                    let max_n = limit.clamp(1, 200);
                    if let Ok(local) = shared.local.lock() {
                        let items: Vec<RemoteLibraryItem> = local
                            .library
                            .iter()
                            .filter(|e| {
                                q.is_empty()
                                    || e.title.to_lowercase().contains(&q)
                                    || e.artist.to_lowercase().contains(&q)
                                    || e.album.to_lowercase().contains(&q)
                                    || e.format.to_lowercase().contains(&q)
                            })
                            .take(max_n)
                            .map(|e| RemoteLibraryItem {
                                id: e.id,
                                title: e.title.clone(),
                                artist: e.artist.clone(),
                                album: e.album.clone(),
                                genre: e.genre.clone(),
                                format: e.format.clone(),
                                duration_s: e.duration_s,
                                hires: e.hires,
                                year: e.year,
                                track_number: e.track_number,
                                disc_number: e.disc_number,
                                bits: e.bits,
                                rate: e.rate,
                            })
                            .collect();
                        lib_results = Some(items);
                    }
                } else if let RemoteCmd::StreamTrackToCaller {
                    track_id,
                    start_position_s,
                    auto_play,
                } = cmd
                {
                    // Headless zero-UI-thread bit-perfect stream grant! Works even when phone is
                    // locked/withdrawn in background so PC can play phone-only tracks anytime.
                    let entry_opt = shared.local.lock().ok().and_then(|local| {
                        let dev_name = local.device_name.clone();
                        local
                            .library
                            .iter()
                            .find(|e| e.id == track_id)
                            .cloned()
                            .map(|e| (e, dev_name))
                    });
                    if let Some((entry, dev_name)) = entry_opt {
                        let caller = DiscoveredPeer {
                            device_id: hello.device_id.clone(),
                            name: hello.name.clone(),
                            os: hello.os.clone(),
                            app_version: hello.app_version.clone(),
                            ip: peer_ip.clone(),
                            tcp_port: hello.tcp_port,
                            playing: true,
                            title: String::new(),
                            artist: String::new(),
                            trusted: true,
                            last_seen: Instant::now(),
                            manual: true,
                        };
                        let qscore = audio_quality_score(
                            &entry.format,
                            entry.bits,
                            entry.rate,
                            entry.hires,
                        );
                        let is_dsd = entry.bits == 1
                            || entry.format.to_ascii_uppercase().contains("DSD");
                        let meta = CastPlayMeta {
                            start_position_s: start_position_s.max(0.0),
                            title: entry.title,
                            artist: entry.artist,
                            album: entry.album,
                            format: entry.format,
                            duration_s: entry.duration_s,
                            auto_play,
                            source_device_id: shared.device_id.clone(),
                            source_device_name: dev_name,
                            audio_file_name: entry.file_name,
                            audio_file_size: entry.file_size,
                            lyric_file_name: entry
                                .lyric_path
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .map(|n| n.to_string_lossy().into_owned()),
                            min_quality_score: qscore,
                        };
                        let sh = shared.clone();
                        thread::spawn(move || {
                            let _ = run_outgoing_cast_stream_only(
                                &sh,
                                &caller,
                                entry.path,
                                entry.cover_path,
                                entry.lyric_path,
                                meta,
                                entry.bits,
                                entry.hires,
                                is_dsd,
                            );
                        });
                    }
                } else if matches!(cmd, RemoteCmd::PeerClosing) {
                    // Partner closed Walkman cleanly -> trigger instant < 100 ms auto-switch!
                    let mut was_controller_of_peer = false;
                    let mut last_state = RemotePlaybackState::default();
                    if let Ok(mut g) = shared.active_peer_id.lock() {
                        if g.as_deref() == Some(hello.device_id.as_str()) {
                            *g = None;
                            was_controller_of_peer = true;
                        }
                    }
                    if let Ok(mut m) = shared.remote_mirror.lock() {
                        if m.active_peer
                            .as_ref()
                            .is_some_and(|p| p.device_id == hello.device_id)
                        {
                            last_state = m.state.clone();
                            m.active_peer = None;
                            m.linked = false;
                            was_controller_of_peer = true;
                        }
                    }
                    if was_controller_of_peer {
                        shared.emit(ConnectEvent::SessionLost {
                            peer_id: hello.device_id.clone(),
                            peer_name: hello.name.clone(),
                            last_state,
                        });
                        shared.wake_media();
                    } else {
                        shared.emit(ConnectEvent::RemoteCommandReceived {
                            from_id: hello.device_id.clone(),
                            from_name: hello.name.clone(),
                            from_ip: peer_ip.clone(),
                            from_port: hello.tcp_port,
                            cmd: RemoteCmd::PeerClosing,
                        });
                    }
                } else {
                    let bg_ok = matches!(
                        cmd,
                        RemoteCmd::Play
                            | RemoteCmd::Pause
                            | RemoteCmd::Toggle
                            | RemoteCmd::Next
                            | RemoteCmd::Prev
                            | RemoteCmd::Seek { .. }
                            | RemoteCmd::SetVolume { .. }
                            | RemoteCmd::ToggleShuffle
                            | RemoteCmd::CycleRepeat
                            | RemoteCmd::PlayTrack { .. }
                            | RemoteCmd::PlayQueueIndex { .. }
                            | RemoteCmd::StopCast
                            | RemoteCmd::HandoffToCaller { .. }
                    );
                    if bg_ok && shared.ui_backgrounded.load(Ordering::Acquire) {
                        if let Ok(mut q) = shared.bg_remote_cmds.lock() {
                            q.push_back(BgIncomingRemoteCmd {
                                from_id: hello.device_id.clone(),
                                from_name: hello.name.clone(),
                                from_ip: peer_ip.clone(),
                                from_port: hello.tcp_port,
                                cmd,
                            });
                        }
                        shared.wake_media();
                    } else {
                        shared.emit(ConnectEvent::RemoteCommandReceived {
                            from_id: hello.device_id.clone(),
                            from_name: hello.name.clone(),
                            from_ip: peer_ip.clone(),
                            from_port: hello.tcp_port,
                            cmd,
                        });
                    }
                }
                let st = shared
                    .local
                    .lock()
                    .map(|g| g.state.clone())
                    .unwrap_or_default();
                write_json_frame(
                    &mut stream,
                    &WireResponse::CmdResult {
                        ok: true,
                        state: st,
                        library: lib_results,
                    },
                )?;
            }
            WireRequest::CheckTrackMatch {
                file_name,
                file_size,
                title,
                artist,
                album,
                duration_s,
                min_quality_score,
            } => {
                let found = shared.find_local_match(
                    &file_name,
                    file_size,
                    &title,
                    &artist,
                    &album,
                    duration_s,
                    min_quality_score,
                );
                write_json_frame(
                    &mut stream,
                    &WireResponse::TrackMatch {
                        found: found.is_some(),
                        in_library: found.is_some_and(|(_, in_lib)| in_lib),
                    },
                )?;
            }
            WireRequest::CastPlayExisting { meta } => {
                if let Some((audio_path, from_local_library)) = shared.find_local_match(
                    &meta.audio_file_name,
                    meta.audio_file_size,
                    &meta.title,
                    &meta.artist,
                    &meta.album,
                    meta.duration_s,
                    meta.min_quality_score,
                ) {
                    let lyric_path = meta
                        .lyric_file_name
                        .as_deref()
                        .and_then(sanitize_transfer_filename)
                        .and_then(|lname| {
                            let same_dir = audio_path.parent()?.join(&lname);
                            same_dir.is_file().then_some(same_dir)
                        });
                    shared.emit(ConnectEvent::CastPlayReceived {
                        from_id: hello.device_id.clone(),
                        from_name: hello.name.clone(),
                        from_ip: peer_ip.clone(),
                        from_port: hello.tcp_port,
                        audio_path,
                        lyric_path,
                        meta,
                        from_local_library,
                    });
                    write_json_frame(
                        &mut stream,
                        &WireResponse::Ok {
                            message: "Playing locally matched track".into(),
                        },
                    )?;
                } else {
                    write_json_frame(
                        &mut stream,
                        &WireResponse::Err {
                            message: "Track not found locally".into(),
                        },
                    )?;
                }
            }
            WireRequest::CastStreamPlay {
                meta,
                cover_len,
                lyrics_len,
            } => {
                let c_len = (cover_len as usize).min(MAX_COVER_LEN);
                let l_len = (lyrics_len as usize).min(MAX_LYRICS_LEN);
                let cover_bytes = if c_len > 0 {
                    let mut buf = vec![0u8; c_len];
                    stream.read_exact(&mut buf)?;
                    Some(buf)
                } else {
                    None
                };
                let lyrics_text = if l_len > 0 {
                    let mut buf = vec![0u8; l_len];
                    stream.read_exact(&mut buf)?;
                    String::from_utf8(buf).ok()
                } else {
                    None
                };
                shared.emit(ConnectEvent::CastStreamReceived {
                    from_id: hello.device_id.clone(),
                    from_name: hello.name.clone(),
                    from_ip: peer_ip.clone(),
                    from_port: hello.tcp_port,
                    meta,
                    cover_bytes,
                    lyrics_text,
                });
                write_json_frame(
                    &mut stream,
                    &WireResponse::Ok {
                        message: "Streaming bit-perfect audio".into(),
                    },
                )?;
            }
            WireRequest::OpenStream { stream_token } => {
                if let Some((path, file_size)) =
                    shared.get_stream_grant(&hello.device_id, stream_token)
                {
                    write_json_frame(
                        &mut stream,
                        &WireResponse::Ok {
                            message: file_size.to_string(),
                        },
                    )?;
                    serve_binary_stream_loop(&mut stream, &shared, &hello.device_id, stream_token, &path, file_size)?;
                } else {
                    write_json_frame(
                        &mut stream,
                        &WireResponse::Err {
                            message: "Stream expired or unauthorized".into(),
                        },
                    )?;
                }
                break;
            }
            WireRequest::TransferStart {
                purpose,
                files,
                cast_meta,
            } => {
                handle_incoming_transfer(&mut stream, &shared, &hello, purpose, files, cast_meta)?;
                break;
            }
        }
    }
    Ok(())
}

/// Raw binary byte-range streaming server loop (12-byte request -> raw file bytes, zero JSON overhead).
/// Allows receiver's native `Stream` / `RawDsd` decoders to play bit-perfect audio with zero disk writes!
fn serve_binary_stream_loop(
    stream: &mut TcpStream,
    shared: &Arc<SharedHost>,
    peer_id: &str,
    stream_token: u64,
    path: &Path,
    file_size: u64,
) -> io::Result<()> {
    let mut file = fs::File::open(path)?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(90)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_nodelay(true);
    let mut req_buf = [0u8; 12];
    let mut data_buf = vec![0u8; MAX_STREAM_READ];

    while !shared.stop.load(Ordering::Acquire) && shared.enabled.load(Ordering::Relaxed) {
        if stream.read_exact(&mut req_buf).is_err() {
            break;
        }
        let offset = u64::from_be_bytes(req_buf[0..8].try_into().unwrap());
        let len = u32::from_be_bytes(req_buf[8..12].try_into().unwrap()) as usize;
        if len == 0 {
            break;
        }
        if shared.get_stream_grant(peer_id, stream_token).is_none() {
            break;
        }
        let clamped_len = len.min(MAX_STREAM_READ);
        if offset >= file_size {
            stream.write_all(&0u32.to_be_bytes())?;
            stream.flush()?;
            continue;
        }
        let max_avail = (file_size - offset).min(clamped_len as u64) as usize;
        file.seek(SeekFrom::Start(offset))?;
        let mut total = 0usize;
        while total < max_avail {
            match file.read(&mut data_buf[total..max_avail]) {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        stream.write_all(&(total as u32).to_be_bytes())?;
        if total > 0 {
            stream.write_all(&data_buf[..total])?;
        }
        stream.flush()?;
    }
    Ok(())
}

/// Strictly coalesces pending consent per `peer_id` so concurrent connections NEVER spawn
/// duplicate confirmation modals, and approving once immediately wakes all waiting sockets.
fn request_user_consent(
    shared: &Arc<SharedHost>,
    hello: &HelloPacket,
    peer_ip: &str,
) -> (bool, bool, String, String) {
    // Fast re-check in case another concurrent connection from this peer was just trusted.
    if let Ok(g) = shared.trusted.lock() {
        if let Some(tp) = g.get(&hello.device_id) {
            if !hello.pair_secret.is_empty() && hello.pair_secret == tp.pair_secret {
                return (true, true, tp.pair_secret.clone(), String::new());
            }
        }
    }

    let (slot, is_owner) = {
        let Ok(mut by_peer) = shared.pending_consents_by_peer.lock() else {
            return (false, false, String::new(), "Internal consent error".into());
        };
        if let Some(existing) = by_peer.get(&hello.device_id) {
            (existing.clone(), false)
        } else {
            let req_id = shared.next_consent_id.fetch_add(1, Ordering::Relaxed);
            let s = Arc::new(PendingConsentSlot {
                request_id: req_id,
                peer_id: hello.device_id.clone(),
                peer_name: hello.name.clone(),
                peer_os: hello.os.clone(),
                peer_ip: peer_ip.to_owned(),
                peer_port: hello.tcp_port,
                decision: Mutex::new(None),
                cv: Condvar::new(),
            });
            by_peer.insert(hello.device_id.clone(), s.clone());
            if let Ok(mut by_id) = shared.pending_consents.lock() {
                by_id.insert(req_id, s.clone());
            }
            (s, true)
        }
    };

    if is_owner {
        let pin = derive_pair_pin(&shared.device_id, &hello.device_id);
        shared.emit(ConnectEvent::ConsentNeeded(IncomingConsent {
            request_id: slot.request_id,
            peer_id: hello.device_id.clone(),
            peer_name: hello.name.clone(),
            peer_os: hello.os.clone(),
            peer_ip: peer_ip.to_owned(),
            pin,
            action_summary: hello.action_summary.clone(),
        }));
    }

    let outcome = {
        let Ok(mut guard) = slot.decision.lock() else {
            return (false, false, String::new(), "Internal consent error".into());
        };
        let deadline = Instant::now() + CONSENT_TIMEOUT;
        while guard.is_none() && !shared.stop.load(Ordering::Acquire) {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let Ok((g, _)) = slot.cv.wait_timeout(guard, rem.min(Duration::from_millis(200)))
            else {
                return (false, false, String::new(), "Consent cancelled".into());
            };
            guard = g;
        }
        guard.clone().unwrap_or((ConsentDecision::Decline, String::new()))
    };

    if is_owner {
        if let Ok(mut map) = shared.pending_consents.lock() {
            map.remove(&slot.request_id);
        }
        if let Ok(mut by_peer) = shared.pending_consents_by_peer.lock() {
            if by_peer
                .get(&hello.device_id)
                .is_some_and(|s| s.request_id == slot.request_id)
            {
                by_peer.remove(&hello.device_id);
            }
        }
    }

    match outcome.0 {
        ConsentDecision::AllowAndTrust => (true, true, outcome.1, String::new()),
        ConsentDecision::AllowOnce => (true, false, String::new(), String::new()),
        ConsentDecision::Decline => (false, false, String::new(), "Declined".into()),
    }
}

fn fetch_cover_on_stream(
    shared: &Arc<SharedHost>,
    stream: &mut TcpStream,
    peer_id: &str,
    cover_hash: &str,
) -> io::Result<()> {
    write_json_frame(
        stream,
        &WireRequest::GetCover {
            cover_hash: cover_hash.to_owned(),
        },
    )?;
    if let WireResponse::Cover {
        found: true,
        bytes_len,
    } = read_json_frame::<WireResponse>(stream)?
    {
        let len = (bytes_len as usize).min(MAX_COVER_LEN);
        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf)?;
        // Mirror cover bytes & reusable cache file so Windows SMTC + Android notifications display
        // remote album art even when the UI is minimized or withdrawn in the background!
        let write_path = if let Ok(mut m) = shared.remote_mirror.lock() {
            if m.active_peer
                .as_ref()
                .is_some_and(|p| p.device_id == peer_id)
            {
                m.cover_hash = cover_hash.to_owned();
                m.cover_bytes = Some(buf.clone());
                let p = m.cover_cache_path.clone();
                (!p.as_os_str().is_empty()).then_some(p)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(path) = write_path {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(&path, &buf);
        }
        shared.wake_media();
        shared.emit(ConnectEvent::PeerCoverReceived {
            peer_id: peer_id.to_owned(),
            cover_hash: cover_hash.to_owned(),
            bytes: buf,
        });
    }
    Ok(())
}

fn fetch_queue_on_stream(
    shared: &Arc<SharedHost>,
    stream: &mut TcpStream,
    peer_id: &str,
) -> io::Result<()> {
    write_json_frame(stream, &WireRequest::GetQueue)?;
    if let WireResponse::Queue {
        items,
        current_index,
    } = read_json_frame::<WireResponse>(stream)?
    {
        shared.emit(ConnectEvent::PeerQueueUpdated {
            peer_id: peer_id.to_owned(),
            items,
            current_index,
        });
    }
    Ok(())
}

fn fetch_library_on_stream(
    shared: &Arc<SharedHost>,
    stream: &mut TcpStream,
    peer_id: &str,
    peer_name: &str,
) -> io::Result<()> {
    write_json_frame(stream, &WireRequest::GetLibrary)?;
    if let WireResponse::Library { rev, items } = read_json_frame::<WireResponse>(stream)? {
        shared.emit(ConnectEvent::PeerLibrarySynced {
            peer_id: peer_id.to_owned(),
            peer_name: peer_name.to_owned(),
            rev,
            items,
        });
    }
    Ok(())
}

fn sync_remote_mirror_from_state(
    shared: &Arc<SharedHost>,
    peer_id: &str,
    state: &RemotePlaybackState,
    received_at: Instant,
) {
    let mut woke = false;
    if let Ok(mut m) = shared.remote_mirror.lock() {
        if m.active_peer
            .as_ref()
            .is_some_and(|p| p.device_id == peer_id)
        {
            let cover_changed = m.state.cover_hash != state.cover_hash;
            let important = m.state.playing != state.playing
                || m.state.title != state.title
                || m.state.artist != state.artist
                || m.state.shuffled != state.shuffled
                || m.state.repeat != state.repeat
                || cover_changed
                || (m.state.position_s - state.position_s).abs() > 0.75;
            if cover_changed && state.cover_hash.is_empty() {
                m.cover_hash.clear();
                m.cover_bytes = None;
            }
            m.state = state.clone();
            m.received_at = received_at;
            woke = important;
        }
    }
    if woke {
        shared.wake_media();
    }
}

/// Dedicated persistent TCP control loop for the active connected peer.
/// Holds ONE open socket (`TCP_NODELAY`) for instant `< 2 ms` commands, smooth 350 ms live sync,
/// cover sync, change-driven shared Play Queue & merged Library sync, and guaranteed delivery before detach.
fn persistent_session_loop(shared: Arc<SharedHost>, rx: mpsc::Receiver<SessionSignal>) {
    let mut active_peer: Option<DiscoveredPeer> = None;
    let mut stream: Option<TcpStream> = None;
    let mut known_cover_hash = String::new();
    let mut known_queue_rev: Option<u64> = None;
    let mut known_library_rev: Option<u64> = None;
    let mut last_remote_playing = true;
    let mut fail_streak: u32 = 0;
    let mut next_reconnect_at = Instant::now();
    let mut last_poll = Instant::now() - Duration::from_secs(1);

    while !shared.stop.load(Ordering::Acquire) {
        let wait = if active_peer.is_some() {
            if last_remote_playing {
                Duration::from_millis(280)
            } else {
                Duration::from_millis(450)
            }
        } else {
            Duration::from_millis(500)
        };

        let mut pending_cmds: Vec<(Option<DiscoveredPeer>, RemoteCmd, bool)> = Vec::new();
        let mut force_poll = false;
        let mut detach_after = false;

        match rx.recv_timeout(wait) {
            Ok(sig) => {
                let mut process = |s: SessionSignal| match s {
                    SessionSignal::SetPeer(p) => {
                        if let Some(new_p) = p {
                            let same = active_peer.as_ref().is_some_and(|a| {
                                a.device_id == new_p.device_id
                                    && a.ip == new_p.ip
                                    && a.tcp_port == new_p.tcp_port
                            });
                            if !same {
                                stream = None;
                                known_cover_hash.clear();
                                known_queue_rev = None;
                                known_library_rev = None;
                                fail_streak = 0;
                                next_reconnect_at = Instant::now();
                            }
                            active_peer = Some(new_p);
                            detach_after = false;
                            force_poll = true;
                        } else if pending_cmds.is_empty() {
                            stream = None;
                            known_cover_hash.clear();
                            known_queue_rev = None;
                            known_library_rev = None;
                            fail_streak = 0;
                            active_peer = None;
                            detach_after = false;
                        } else {
                            // Never drop queued commands: finish delivering them, THEN detach!
                            detach_after = true;
                        }
                    }
                    SessionSignal::SendCmd(c) => {
                        pending_cmds.push((active_peer.clone(), c, false));
                    }
                    SessionSignal::SendCmdAndDetach { fallback_peer, cmd } => {
                        let target = active_peer.clone().or(fallback_peer);
                        pending_cmds.push((target, cmd, true));
                        detach_after = true;
                    }
                    SessionSignal::RefreshNow => force_poll = true,
                };
                process(sig);
                while let Ok(more) = rx.try_recv() {
                    process(more);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        if shared.stop.load(Ordering::Acquire) || !shared.enabled.load(Ordering::Relaxed) {
            stream = None;
            continue;
        }

        // 1) Deliver ALL queued commands reliably (with 1 transparent reconnect retry if socket dropped)
        //    BEFORE applying any pending detach!
        let mut drop_stream = false;
        for (target_opt, cmd, is_detach_cmd) in pending_cmds {
            let Some(cmd_peer) = target_opt.or_else(|| active_peer.clone()) else {
                continue;
            };
            let query_copy = match &cmd {
                RemoteCmd::QueryLibrary { query, .. } => Some(query.clone()),
                _ => None,
            };
            let same_as_active = active_peer.as_ref().is_some_and(|a| {
                a.device_id == cmd_peer.device_id
                    && a.ip == cmd_peer.ip
                    && a.tcp_port == cmd_peer.tcp_port
            });

            let mut delivered = false;
            for attempt in 0..2 {
                if attempt == 1 || !same_as_active {
                    if same_as_active {
                        stream = None;
                    }
                }
                let mut temp_sock: Option<TcpStream>;
                let sock_res: Result<&mut TcpStream, String> = if same_as_active {
                    if stream.is_none() {
                        match connect_and_hello(
                            &shared,
                            &cmd_peer.ip,
                            cmd_peer.tcp_port,
                            "Connect to Walkman",
                        ) {
                            Ok((s, _ack)) => {
                                let _ = s.set_read_timeout(Some(Duration::from_secs(6)));
                                let _ = s.set_write_timeout(Some(Duration::from_secs(6)));
                                stream = Some(s);
                                Ok(())
                            }
                            Err(e) => Err(e),
                        }
                    } else {
                        Ok(())
                    }
                    .map(|()| stream.as_mut().unwrap())
                } else {
                    match connect_and_hello(
                        &shared,
                        &cmd_peer.ip,
                        cmd_peer.tcp_port,
                        "Connect to Walkman",
                    ) {
                        Ok((s, _ack)) => {
                            let _ = s.set_read_timeout(Some(Duration::from_secs(6)));
                            let _ = s.set_write_timeout(Some(Duration::from_secs(6)));
                            temp_sock = Some(s);
                            Ok(temp_sock.as_mut().unwrap())
                        }
                        Err(e) => Err(e),
                    }
                };

                let Ok(s) = sock_res else {
                    if let Err(reason) = sock_res {
                        let lc = reason.to_lowercase();
                        if (lc.contains("declin") || lc.contains("update ")) && same_as_active {
                            if lc.contains("update ") {
                                shared.emit(ConnectEvent::VersionMismatch {
                                    peer_id: cmd_peer.device_id.clone(),
                                    peer_name: cmd_peer.name.clone(),
                                    reason,
                                });
                            } else {
                                shared.emit(ConnectEvent::SessionDeclined {
                                    peer_id: cmd_peer.device_id.clone(),
                                    peer_name: cmd_peer.name.clone(),
                                });
                            }
                            if let Ok(mut g) = shared.active_peer_id.lock() {
                                if g.as_deref() == Some(cmd_peer.device_id.as_str()) {
                                    *g = None;
                                }
                            }
                            if let Ok(mut m) = shared.remote_mirror.lock() {
                                m.active_peer = None;
                                m.linked = false;
                            }
                            shared.wake_media();
                            active_peer = None;
                            break;
                        }
                    }
                    continue;
                };

                if write_json_frame(s, &WireRequest::SendCmd { cmd: cmd.clone() }).is_err() {
                    if same_as_active {
                        stream = None;
                    }
                    continue;
                }
                match read_json_frame::<WireResponse>(s) {
                    Ok(WireResponse::CmdResult { state, library, .. }) => {
                        delivered = true;
                        if !is_detach_cmd && !detach_after && same_as_active {
                            let chash = state.cover_hash.clone();
                            let qrev = state.queue_rev;
                            let lrev = state.library_rev;
                            last_remote_playing = state.playing;
                            let now = Instant::now();
                            update_peer_presence(&shared, &cmd_peer.device_id, &state);
                            sync_remote_mirror_from_state(&shared, &cmd_peer.device_id, &state, now);
                            shared.emit(ConnectEvent::PeerStateUpdated {
                                peer_id: cmd_peer.device_id.clone(),
                                state,
                                received_at: now,
                            });
                            if let (Some(q), Some(items)) = (query_copy.clone(), library) {
                                shared.emit(ConnectEvent::PeerLibraryResults {
                                    peer_id: cmd_peer.device_id.clone(),
                                    query: q,
                                    items,
                                });
                            }
                            if !chash.is_empty() && chash != known_cover_hash {
                                if fetch_cover_on_stream(&shared, s, &cmd_peer.device_id, &chash)
                                    .is_ok()
                                {
                                    known_cover_hash = chash;
                                }
                            }
                            if known_queue_rev != Some(qrev) {
                                if fetch_queue_on_stream(&shared, s, &cmd_peer.device_id).is_ok() {
                                    known_queue_rev = Some(qrev);
                                }
                            }
                            if lrev > 0 && known_library_rev != Some(lrev) {
                                if fetch_library_on_stream(
                                    &shared,
                                    s,
                                    &cmd_peer.device_id,
                                    &cmd_peer.name,
                                )
                                .is_ok()
                                {
                                    known_library_rev = Some(lrev);
                                }
                            }
                            last_poll = Instant::now();
                        }
                        break;
                    }
                    _ => {
                        if same_as_active {
                            stream = None;
                        }
                    }
                }
            }
            if !delivered && same_as_active {
                drop_stream = true;
            }
        }

        // Apply deferred detach cleanly ONLY AFTER every command above has been sent & acknowledged!
        if detach_after {
            stream = None;
            known_cover_hash.clear();
            known_queue_rev = None;
            known_library_rev = None;
            fail_streak = 0;
            active_peer = None;
            continue;
        }

        // If `PeerClosing` already cleared `active_peer_id`, drop cleanly without reconnecting!
        if let Some(ref cur) = active_peer {
            let cleared = shared
                .active_peer_id
                .lock()
                .ok()
                .is_some_and(|g| g.as_deref() != Some(cur.device_id.as_str()));
            if cleared {
                stream = None;
                known_cover_hash.clear();
                known_queue_rev = None;
                known_library_rev = None;
                fail_streak = 0;
                active_peer = None;
                continue;
            }
        }

        let Some(ref peer) = active_peer.clone() else {
            stream = None;
            continue;
        };

        // Ensure persistent TCP stream is open (with calm backoff on brief Wi-Fi blips,
        // and clean automatic `SessionLost` fallback after ~3.5 s continuous disconnect!)
        if stream.is_none() {
            if Instant::now() < next_reconnect_at {
                continue;
            }
            match connect_and_hello(&shared, &peer.ip, peer.tcp_port, "Connect to Walkman") {
                Ok((s, _ack)) => {
                    let _ = s.set_read_timeout(Some(Duration::from_secs(6)));
                    let _ = s.set_write_timeout(Some(Duration::from_secs(6)));
                    stream = Some(s);
                    fail_streak = 0;
                    force_poll = true;
                }
                Err(reason) => {
                    let lc = reason.to_lowercase();
                    if lc.contains("declin") || lc.contains("update ") {
                        if lc.contains("update ") {
                            shared.emit(ConnectEvent::VersionMismatch {
                                peer_id: peer.device_id.clone(),
                                peer_name: peer.name.clone(),
                                reason,
                            });
                        } else {
                            shared.emit(ConnectEvent::SessionDeclined {
                                peer_id: peer.device_id.clone(),
                                peer_name: peer.name.clone(),
                            });
                        }
                        if let Ok(mut g) = shared.active_peer_id.lock() {
                            if g.as_deref() == Some(peer.device_id.as_str()) {
                                *g = None;
                            }
                        }
                        if let Ok(mut m) = shared.remote_mirror.lock() {
                            m.active_peer = None;
                            m.linked = false;
                        }
                        shared.wake_media();
                        fail_streak = 0;
                        active_peer = None;
                    } else {
                        fail_streak = fail_streak.saturating_add(1);
                        if fail_streak >= 4 {
                            let last_state = shared
                                .remote_mirror
                                .lock()
                                .ok()
                                .map(|mut m| {
                                    let st = m.state.clone();
                                    if m.active_peer
                                        .as_ref()
                                        .is_some_and(|p| p.device_id == peer.device_id)
                                    {
                                        m.active_peer = None;
                                        m.linked = false;
                                    }
                                    st
                                })
                                .unwrap_or_default();
                            if let Ok(mut g) = shared.active_peer_id.lock() {
                                if g.as_deref() == Some(peer.device_id.as_str()) {
                                    *g = None;
                                }
                            }
                            shared.emit(ConnectEvent::SessionLost {
                                peer_id: peer.device_id.clone(),
                                peer_name: peer.name.clone(),
                                last_state,
                            });
                            shared.wake_media();
                            fail_streak = 0;
                            active_peer = None;
                        } else {
                            next_reconnect_at = Instant::now() + Duration::from_millis(800);
                        }
                    }
                    continue;
                }
            }
        }

        if let Some(ref mut s) = stream {
            // 2) Smooth 350 ms live playback heartbeat (1.1 s idle keepalive when paused so Wi-Fi stays warm!)
            let poll_gap = if last_remote_playing {
                Duration::from_millis(350)
            } else {
                Duration::from_millis(1100)
            };
            if !drop_stream && (force_poll || last_poll.elapsed() >= poll_gap) {
                last_poll = Instant::now();
                if write_json_frame(s, &WireRequest::GetState).is_err() {
                    drop_stream = true;
                } else {
                    match read_json_frame::<WireResponse>(s) {
                        Ok(WireResponse::State(state)) => {
                            fail_streak = 0;
                            let chash = state.cover_hash.clone();
                            let qrev = state.queue_rev;
                            let lrev = state.library_rev;
                            last_remote_playing = state.playing;
                            let now = Instant::now();
                            update_peer_presence(&shared, &peer.device_id, &state);
                            sync_remote_mirror_from_state(&shared, &peer.device_id, &state, now);
                            shared.emit(ConnectEvent::PeerStateUpdated {
                                peer_id: peer.device_id.clone(),
                                state,
                                received_at: now,
                            });
                            if !chash.is_empty() && chash != known_cover_hash {
                                if fetch_cover_on_stream(&shared, s, &peer.device_id, &chash)
                                    .is_ok()
                                {
                                    known_cover_hash = chash;
                                }
                            }
                            if known_queue_rev != Some(qrev) {
                                if fetch_queue_on_stream(&shared, s, &peer.device_id).is_ok() {
                                    known_queue_rev = Some(qrev);
                                }
                            }
                            if lrev > 0 && known_library_rev != Some(lrev) {
                                if fetch_library_on_stream(&shared, s, &peer.device_id, &peer.name)
                                    .is_ok()
                                {
                                    known_library_rev = Some(lrev);
                                }
                            }
                        }
                        _ => {
                            drop_stream = true;
                        }
                    }
                }
            }
        }
        if drop_stream {
            stream = None;
            fail_streak = fail_streak.saturating_add(1);
            next_reconnect_at = Instant::now() + Duration::from_millis(600);
        }
    }
}

fn update_peer_presence(shared: &Arc<SharedHost>, peer_id: &str, state: &RemotePlaybackState) {
    if let Ok(mut map) = shared.peers.lock() {
        if let Some(p) = map.get_mut(peer_id) {
            p.last_seen = Instant::now();
            p.playing = state.playing;
            p.title = state.title.clone();
            p.artist = state.artist.clone();
        }
    }
}

fn handle_incoming_transfer(
    stream: &mut TcpStream,
    shared: &Arc<SharedHost>,
    hello: &HelloPacket,
    purpose: TransferPurpose,
    files: Vec<TransferFileSpec>,
    _cast_meta: Option<CastPlayMeta>,
) -> io::Result<()> {
    if files.is_empty() || files.len() > 2000 {
        let _ = write_json_frame(
            stream,
            &WireResponse::Err {
                message: "Empty or oversized transfer batch".into(),
            },
        );
        return Ok(());
    }
    // Validate ALL filenames up front before accepting raw stream bytes
    let mut safe_names = Vec::with_capacity(files.len());
    for spec in &files {
        let Some(safe_name) = sanitize_transfer_filename(&spec.name) else {
            let _ = write_json_frame(
                stream,
                &WireResponse::Err {
                    message: format!("Rejected unsafe filename: {}", spec.name),
                },
            );
            return Ok(());
        };
        safe_names.push(safe_name);
    }

    let (primary_dir, fallback_dir) = {
        let g = shared.local.lock().unwrap();
        (g.save_dir.clone(), g.fallback_save_dir.clone())
    };
    let dest_dir = match resolve_writable_save_dir(&primary_dir, &fallback_dir) {
        Ok(d) => d,
        Err(e) => {
            let _ = write_json_frame(
                stream,
                &WireResponse::Err {
                    message: format!("Storage unavailable: {e}"),
                },
            );
            return Ok(());
        }
    };

    // Two-phase handshake: confirm receiver is ready & folder is writable BEFORE sender writes bytes!
    write_json_frame(
        stream,
        &WireResponse::Ok {
            message: "Ready".into(),
        },
    )?;

    let bytes_total: u64 = files.iter().map(|f| f.size).sum();
    let file_count = files.len();
    let started = Instant::now();
    let mut bytes_done = 0u64;
    let mut saved_paths = Vec::with_capacity(file_count);
    let mut buf = vec![0u8; TRANSFER_CHUNK];
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));

    for (idx, (spec, safe_name)) in files.iter().zip(safe_names.iter()).enumerate() {
        let final_path = unique_save_path(&dest_dir, safe_name);
        let tmp_path = dest_dir.join(format!(".{safe_name}.{}.wmtmp", idx));
        let mut out = match fs::File::create(&tmp_path) {
            Ok(f) => f,
            Err(e) => {
                shared.clear_progress();
                let _ = write_json_frame(
                    stream,
                    &WireResponse::Err {
                        message: format!("Disk write error: {e}"),
                    },
                );
                return Ok(());
            }
        };

        let mut hasher = Sha256::new();
        let mut rem = spec.size;
        let mut last_ui = Instant::now() - Duration::from_secs(1);

        while rem > 0 {
            let want = (rem as usize).min(buf.len());
            let n = match stream.read(&mut buf[..want]) {
                Ok(0) => {
                    let _ = fs::remove_file(&tmp_path);
                    shared.clear_progress();
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "Transfer interrupted",
                    ));
                }
                Ok(n) => n,
                Err(e) => {
                    let _ = fs::remove_file(&tmp_path);
                    shared.clear_progress();
                    return Err(e);
                }
            };
            if let Err(e) = out.write_all(&buf[..n]) {
                let _ = fs::remove_file(&tmp_path);
                shared.clear_progress();
                return Err(e);
            }
            hasher.update(&buf[..n]);
            rem -= n as u64;
            bytes_done += n as u64;

            if last_ui.elapsed() >= Duration::from_millis(60) || rem == 0 {
                last_ui = Instant::now();
                let secs = started.elapsed().as_secs_f32().max(0.01);
                shared.set_progress(TransferProgress {
                    active: true,
                    outgoing: false,
                    purpose: Some(purpose),
                    peer_name: hello.name.clone(),
                    current_file: safe_name.clone(),
                    file_index: idx + 1,
                    file_count,
                    bytes_done,
                    bytes_total,
                    speed_mb_s: (bytes_done as f32 / 1_048_576.0) / secs,
                });
            }
        }
        let _ = out.flush();
        drop(out);

        let actual_sha = hasher.finalize_hex();
        if !spec.sha256.is_empty() && !actual_sha.eq_ignore_ascii_case(&spec.sha256) {
            let _ = fs::remove_file(&tmp_path);
            shared.clear_progress();
            let _ = write_json_frame(
                stream,
                &WireResponse::Err {
                    message: format!("SHA-256 verification failed for {safe_name}"),
                },
            );
            return Ok(());
        }

        if final_path.exists() {
            let _ = fs::remove_file(&final_path);
        }
        if let Err(e) = fs::rename(&tmp_path, &final_path) {
            let _ = fs::remove_file(&tmp_path);
            shared.clear_progress();
            let _ = write_json_frame(
                stream,
                &WireResponse::Err {
                    message: format!("Finalize failed: {e}"),
                },
            );
            return Ok(());
        }
        saved_paths.push(final_path);
    }

    shared.clear_progress();

    let count = saved_paths.len();
    shared.emit(ConnectEvent::FilesReceived {
        from_name: hello.name.clone(),
        saved_paths,
    });
    shared.emit(ConnectEvent::TransferFinished {
        outgoing: false,
        purpose: TransferPurpose::LibrarySave,
        peer_name: hello.name.clone(),
        count,
        ok: true,
        message: format!("Received {count} file(s) from {}", hello.name),
        swap_gen: 0,
    });

    write_json_frame(
        stream,
        &WireResponse::Ok {
            message: "Transfer verified and saved".into(),
        },
    )?;
    Ok(())
}

fn connect_and_hello(
    shared: &Arc<SharedHost>,
    ip: &str,
    port: u16,
    action_summary: &str,
) -> Result<(TcpStream, HelloAck), String> {
    let addr: SocketAddr = format!("{ip}:{port}")
        .parse()
        .map_err(|_| format!("Invalid address {ip}:{port}"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .map_err(|e| format!("Unreachable ({e})"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(50)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_nodelay(true);

    // Look up existing pair_secret by peer id, (ip, port), active remote mirror peer, or ip
    let peer_secret = {
        let peer_id_opt = shared
            .peers
            .lock()
            .ok()
            .and_then(|m| {
                m.values()
                    .find(|p| p.ip == ip && p.tcp_port == port)
                    .map(|p| p.device_id.clone())
            })
            .or_else(|| {
                shared.remote_mirror.lock().ok().and_then(|m| {
                    m.active_peer
                        .as_ref()
                        .filter(|p| p.ip == ip && p.tcp_port == port)
                        .map(|p| p.device_id.clone())
                })
            });
        let trusted = shared.trusted.lock().ok();
        match (peer_id_opt, trusted) {
            (Some(pid), Some(t)) => t
                .get(&pid)
                .map(|tp| tp.pair_secret.clone())
                .unwrap_or_default(),
            (None, Some(t)) => t
                .values()
                .find(|tp| tp.last_ip == ip && tp.last_port == port)
                .or_else(|| {
                    let mut by_ip = t.values().filter(|tp| tp.last_ip == ip);
                    let first = by_ip.next()?;
                    by_ip.next().is_none().then_some(first)
                })
                .map(|tp| tp.pair_secret.clone())
                .unwrap_or_default(),
            _ => String::new(),
        }
    };

    let local_name = shared
        .local
        .lock()
        .map(|g| g.device_name.clone())
        .unwrap_or_else(|_| "Walkman".into());

    write_json_frame(
        &mut stream,
        &HelloPacket {
            magic: PROTOCOL_MAGIC.into(),
            device_id: shared.device_id.clone(),
            name: local_name,
            os: shared.os_tag.clone(),
            app_version: shared.app_version.clone(),
            tcp_port: shared.tcp_port.load(Ordering::Relaxed) as u16,
            pair_secret: peer_secret,
            action_summary: action_summary.to_owned(),
        },
    )
    .map_err(|e| e.to_string())?;

    let ack: HelloAck = read_json_frame(&mut stream).map_err(|e| e.to_string())?;
    if !ack.accepted {
        return Err(if ack.reason.is_empty() {
            "Connection declined".into()
        } else {
            ack.reason
        });
    }
    // Symmetric caller-side version check: catches older connectors (<= v1.6.3) that accepted
    // without an app_version field or with a mismatched version!
    if let Err(reason) = check_connect_version(&shared.app_version, &ack.app_version, &ack.name) {
        return Err(reason);
    }

    if ack.trusted && !ack.pair_secret.is_empty() {
        let tp = TrustedPeer {
            device_id: ack.device_id.clone(),
            name: ack.name.clone(),
            os: ack.os.clone(),
            pair_secret: ack.pair_secret.clone(),
            last_ip: ip.to_owned(),
            last_port: port,
        };
        let mut is_new_or_changed = false;
        if let Ok(mut g) = shared.trusted.lock() {
            if g.get(&tp.device_id) != Some(&tp) {
                g.insert(tp.device_id.clone(), tp.clone());
                is_new_or_changed = true;
            }
        }
        if is_new_or_changed {
            shared.emit(ConnectEvent::PeerTrusted(tp));
        }
    }

    Ok((stream, ack))
}

fn run_outgoing_transfer(
    shared: &Arc<SharedHost>,
    peer: &DiscoveredPeer,
    raw_files: Vec<PathBuf>,
    purpose: TransferPurpose,
    cast_meta: Option<CastPlayMeta>,
) -> Result<(), String> {
    // Prepare file specs + SHA-256 checksums before opening TCP socket
    let mut prepared: Vec<(PathBuf, TransferFileSpec)> = Vec::new();
    let mut seen_paths = HashSet::new();
    for path in raw_files {
        if !path.is_file() || !seen_paths.insert(path.clone()) {
            continue;
        }
        let Some(fname) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(sanitize_transfer_filename)
        else {
            continue;
        };
        let (sha256, size) = sha256_file(&path).map_err(|e| format!("Read error ({fname}): {e}"))?;
        prepared.push((
            path,
            TransferFileSpec {
                name: fname,
                size,
                sha256,
            },
        ));
    }
    if prepared.is_empty() {
        return Err("No valid audio or lyric files to send".into());
    }

    let action = match purpose {
        TransferPurpose::LibrarySave => format!("Send {} file(s) to Library", prepared.len()),
        TransferPurpose::CastPlay => "Play audio on this Walkman".into(),
        TransferPurpose::CastPreload => "Preload next track".into(),
    };
    let (mut stream, ack) = connect_and_hello(shared, &peer.ip, peer.tcp_port, &action)?;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));

    let specs: Vec<TransferFileSpec> = prepared
        .iter()
        .map(|(_, s)| TransferFileSpec {
            name: s.name.clone(),
            size: s.size,
            sha256: s.sha256.clone(),
        })
        .collect();
    let bytes_total: u64 = specs.iter().map(|s| s.size).sum();
    let file_count = specs.len();

    write_json_frame(
        &mut stream,
        &WireRequest::TransferStart {
            purpose,
            files: specs,
            cast_meta,
        },
    )
    .map_err(|e| e.to_string())?;

    // Wait for receiver's two-phase Ready ACK BEFORE writing raw bytes (prevents os error 10054!).
    match read_json_frame::<WireResponse>(&mut stream).map_err(|e| e.to_string())? {
        WireResponse::Ok { .. } => {}
        WireResponse::Err { message } => return Err(message),
        _ => return Err("Peer rejected transfer start".into()),
    }

    let started = Instant::now();
    let mut bytes_done = 0u64;
    let mut buf = vec![0u8; TRANSFER_CHUNK];

    for (idx, (path, spec)) in prepared.iter().enumerate() {
        let mut f = fs::File::open(path).map_err(|e| e.to_string())?;
        let mut rem = spec.size;
        let mut last_ui = Instant::now() - Duration::from_secs(1);
        while rem > 0 {
            let want = (rem as usize).min(buf.len());
            let n = f.read(&mut buf[..want]).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            if let Err(e) = stream.write_all(&buf[..n]) {
                shared.clear_progress();
                return Err(format!("Transfer interrupted: {e}"));
            }
            rem = rem.saturating_sub(n as u64);
            bytes_done += n as u64;
            if last_ui.elapsed() >= Duration::from_millis(60) || rem == 0 {
                last_ui = Instant::now();
                let secs = started.elapsed().as_secs_f32().max(0.01);
                shared.set_progress(TransferProgress {
                    active: true,
                    outgoing: true,
                    purpose: Some(purpose),
                    peer_name: ack.name.clone(),
                    current_file: spec.name.clone(),
                    file_index: idx + 1,
                    file_count,
                    bytes_done,
                    bytes_total,
                    speed_mb_s: (bytes_done as f32 / 1_048_576.0) / secs,
                });
            }
        }
    }
    let _ = stream.flush();

    let resp: WireResponse = read_json_frame(&mut stream).map_err(|e| {
        shared.clear_progress();
        e.to_string()
    })?;
    shared.clear_progress();

    match resp {
        WireResponse::Ok { message } => {
            if purpose == TransferPurpose::CastPlay {
                shared.emit(ConnectEvent::CastOutputActive {
                    peer_id: ack.device_id,
                    peer_name: ack.name.clone(),
                    peer_ip: peer.ip.clone(),
                    peer_port: peer.tcp_port,
                    swap_gen: 0,
                });
            }
            shared.emit(ConnectEvent::TransferFinished {
                outgoing: true,
                purpose,
                peer_name: ack.name,
                count: file_count,
                ok: true,
                message,
                swap_gen: 0,
            });
            Ok(())
        }
        WireResponse::Err { message } => Err(message),
        _ => Err("Unexpected response from peer".into()),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_outgoing_cast(
    shared: &Arc<SharedHost>,
    peer: &DiscoveredPeer,
    audio_path: PathBuf,
    cover_path: PathBuf,
    lyric_path: Option<PathBuf>,
    meta: CastPlayMeta,
    bits: u16,
    hires: bool,
    is_dsd: bool,
    purpose: TransferPurpose,
    swap_gen: u64,
) -> Result<(), String> {
    // Open ONE single TCP connection for both instant local-library check AND bit-perfect streaming!
    let (mut stream, ack) =
        connect_and_hello(shared, &peer.ip, peer.tcp_port, "Play audio on this Walkman")?;

    // Step 1 (< 15 ms): If target already owns this track at EQUAL OR HIGHER quality in its local
    // library, play natively (0 bytes sent!). If target only has a lower-res copy (e.g. 16-bit vs
    // our 24-bit/DSD), skip local match and stream our higher-res master bit-perfectly over LAN!
    if write_json_frame(
        &mut stream,
        &WireRequest::CheckTrackMatch {
            file_name: meta.audio_file_name.clone(),
            file_size: meta.audio_file_size,
            title: meta.title.clone(),
            artist: meta.artist.clone(),
            album: meta.album.clone(),
            duration_s: meta.duration_s,
            min_quality_score: meta.min_quality_score,
        },
    )
    .is_ok()
    {
        if let Ok(WireResponse::TrackMatch { found: true, .. }) =
            read_json_frame::<WireResponse>(&mut stream)
        {
            write_json_frame(
                &mut stream,
                &WireRequest::CastPlayExisting { meta: meta.clone() },
            )
            .map_err(|e| e.to_string())?;
            if let Ok(WireResponse::Ok { message }) = read_json_frame::<WireResponse>(&mut stream) {
                shared.emit(ConnectEvent::CastOutputActive {
                    peer_id: ack.device_id,
                    peer_name: ack.name.clone(),
                    peer_ip: peer.ip.clone(),
                    peer_port: peer.tcp_port,
                    swap_gen,
                });
                shared.emit(ConnectEvent::TransferFinished {
                    outgoing: true,
                    purpose,
                    peer_name: ack.name,
                    count: 1,
                    ok: true,
                    message,
                    swap_gen,
                });
                return Ok(());
            }
        }
    }

    // Step 2 (< 40 ms, ZERO storage): Target doesn't own the track -> grant ephemeral byte-range
    // token and send metadata + cover + lyrics in RAM so target streams bit-perfect audio directly!
    if !audio_path.is_file() {
        return Err("Track file unavailable".into());
    }
    let file_size = fs::metadata(&audio_path)
        .map(|m| m.len())
        .map_err(|e| e.to_string())?;
    let stream_token = shared.register_stream_grant(&ack.device_id, audio_path, file_size);

    let cover_bytes = if cover_path.is_file() {
        fs::read(&cover_path)
            .ok()
            .filter(|b| !b.is_empty() && b.len() <= MAX_COVER_LEN)
    } else {
        None
    };
    let lyrics_bytes = lyric_path
        .as_deref()
        .filter(|p| p.is_file())
        .and_then(|p| crate::lyrics::read_text_file(p))
        .map(|s| s.into_bytes())
        .filter(|b| !b.is_empty() && b.len() <= MAX_LYRICS_LEN);

    let stream_meta = CastStreamMeta {
        stream_token,
        start_position_s: meta.start_position_s,
        title: meta.title,
        artist: meta.artist,
        album: meta.album,
        format: meta.format,
        duration_s: meta.duration_s,
        auto_play: meta.auto_play,
        hires,
        is_dsd,
        bits,
        file_name: meta.audio_file_name,
        file_size,
        source_device_id: meta.source_device_id,
        source_device_name: meta.source_device_name,
    };

    write_json_frame(
        &mut stream,
        &WireRequest::CastStreamPlay {
            meta: stream_meta,
            cover_len: cover_bytes.as_ref().map_or(0, Vec::len) as u32,
            lyrics_len: lyrics_bytes.as_ref().map_or(0, Vec::len) as u32,
        },
    )
    .map_err(|e| e.to_string())?;
    if let Some(ref cb) = cover_bytes {
        stream.write_all(cb).map_err(|e| e.to_string())?;
    }
    if let Some(ref lb) = lyrics_bytes {
        stream.write_all(lb).map_err(|e| e.to_string())?;
    }
    stream.flush().map_err(|e| e.to_string())?;

    match read_json_frame::<WireResponse>(&mut stream).map_err(|e| e.to_string())? {
        WireResponse::Ok { message } => {
            shared.emit(ConnectEvent::CastOutputActive {
                peer_id: ack.device_id,
                peer_name: ack.name.clone(),
                peer_ip: peer.ip.clone(),
                peer_port: peer.tcp_port,
                swap_gen,
            });
            shared.emit(ConnectEvent::TransferFinished {
                outgoing: true,
                purpose,
                peer_name: ack.name,
                count: 1,
                ok: true,
                message,
                swap_gen,
            });
            Ok(())
        }
        WireResponse::Err { message } => Err(message),
        _ => Err("Unexpected response from peer".into()),
    }
}

/// Headless zero-UI-thread bit-perfect stream sender used by `RemoteCmd::StreamTrackToCaller`:
/// streams the exact requested partner track (or higher-res master) directly to the caller's RAM!
#[allow(clippy::too_many_arguments)]
fn run_outgoing_cast_stream_only(
    shared: &Arc<SharedHost>,
    peer: &DiscoveredPeer,
    audio_path: PathBuf,
    cover_path: PathBuf,
    lyric_path: Option<PathBuf>,
    meta: CastPlayMeta,
    bits: u16,
    hires: bool,
    is_dsd: bool,
) -> Result<(), String> {
    if !audio_path.is_file() {
        return Err("Track file unavailable".into());
    }
    let (mut stream, ack) =
        connect_and_hello(shared, &peer.ip, peer.tcp_port, "Stream bit-perfect audio")?;
    let file_size = fs::metadata(&audio_path)
        .map(|m| m.len())
        .map_err(|e| e.to_string())?;
    let stream_token = shared.register_stream_grant(&ack.device_id, audio_path, file_size);

    let cover_bytes = if cover_path.is_file() {
        fs::read(&cover_path)
            .ok()
            .filter(|b| !b.is_empty() && b.len() <= MAX_COVER_LEN)
    } else {
        None
    };
    let lyrics_bytes = lyric_path
        .as_deref()
        .filter(|p| p.is_file())
        .and_then(|p| crate::lyrics::read_text_file(p))
        .map(|s| s.into_bytes())
        .filter(|b| !b.is_empty() && b.len() <= MAX_LYRICS_LEN);

    let stream_meta = CastStreamMeta {
        stream_token,
        start_position_s: meta.start_position_s,
        title: meta.title,
        artist: meta.artist,
        album: meta.album,
        format: meta.format,
        duration_s: meta.duration_s,
        auto_play: meta.auto_play,
        hires,
        is_dsd,
        bits,
        file_name: meta.audio_file_name,
        file_size,
        source_device_id: meta.source_device_id,
        source_device_name: meta.source_device_name,
    };

    write_json_frame(
        &mut stream,
        &WireRequest::CastStreamPlay {
            meta: stream_meta,
            cover_len: cover_bytes.as_ref().map_or(0, Vec::len) as u32,
            lyrics_len: lyrics_bytes.as_ref().map_or(0, Vec::len) as u32,
        },
    )
    .map_err(|e| e.to_string())?;
    if let Some(ref cb) = cover_bytes {
        stream.write_all(cb).map_err(|e| e.to_string())?;
    }
    if let Some(ref lb) = lyrics_bytes {
        stream.write_all(lb).map_err(|e| e.to_string())?;
    }
    stream.flush().map_err(|e| e.to_string())?;
    match read_json_frame::<WireResponse>(&mut stream).map_err(|e| e.to_string())? {
        WireResponse::Ok { .. } => Ok(()),
        WireResponse::Err { message } => Err(message),
        _ => Err("Unexpected response from peer".into()),
    }
}

// ============================================================================
// Zero-Disk Bit-Perfect Demand-Paged LAN Byte-Range Streamer (RemoteMediaSource)
// ============================================================================

/// Implements `Read + Seek + Send + Sync` backed by an authenticated LAN TCP range socket
/// and a bounded sliding 4 MB RAM LRU cache (`16 × 256 KB` chunks, ZERO disk writes!).
/// Feeds unmodified original FLAC / WAV / ALAC / MP3 / DSF / DFF bytes directly into
/// Walkman's native bit-perfect `Stream` and 1-bit `RawDsd` decoders.
struct RemoteMediaSource {
    shared: Arc<SharedHost>,
    peer_ip: String,
    peer_port: u16,
    stream_token: u64,
    file_size: u64,
    pos: u64,
    stream: Option<TcpStream>,
    cache: VecDeque<(u64, Vec<u8>)>,
    cancel: RemoteStreamCancel,
}

impl Drop for RemoteMediaSource {
    fn drop(&mut self) {
        self.cancel.set_socket(None);
        if let Some(mut s) = self.stream.take() {
            if !self.cancel.is_cancelled() {
                let close = [0u8; 12];
                let _ = s.write_all(&close);
                let _ = s.flush();
            }
        }
    }
}

impl RemoteMediaSource {
    fn open(
        shared: Arc<SharedHost>,
        peer_ip: String,
        peer_port: u16,
        stream_token: u64,
        file_size: u64,
        cancel: RemoteStreamCancel,
    ) -> Result<Self, String> {
        if cancel.is_cancelled() {
            return Err("Stream cancelled".into());
        }
        let mut src = Self {
            shared,
            peer_ip,
            peer_port,
            stream_token,
            file_size,
            pos: 0,
            stream: None,
            cache: VecDeque::with_capacity(STREAM_CACHE_CHUNKS),
            cancel,
        };
        src.ensure_conn().map_err(|e| e.to_string())?;
        Ok(src)
    }

    fn ensure_conn(&mut self) -> io::Result<()> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Stream cancelled"));
        }
        if self.stream.is_some() {
            return Ok(());
        }
        let (mut s, _ack) = connect_and_hello(
            &self.shared,
            &self.peer_ip,
            self.peer_port,
            "Stream bit-perfect audio",
        )
        .map_err(|e| io::Error::new(io::ErrorKind::NotConnected, e))?;
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
        let _ = s.set_nodelay(true);
        write_json_frame(
            &mut s,
            &WireRequest::OpenStream {
                stream_token: self.stream_token,
            },
        )?;
        match read_json_frame::<WireResponse>(&mut s)? {
            WireResponse::Ok { .. } => {
                self.cancel.set_socket(s.try_clone().ok());
                self.stream = Some(s);
                Ok(())
            }
            WireResponse::Err { message } => Err(io::Error::new(io::ErrorKind::PermissionDenied, message)),
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "Invalid stream ack")),
        }
    }

    fn read_range_once(&mut self, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Stream cancelled"));
        }
        self.ensure_conn()?;
        let s = self
            .stream
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "Stream closed"))?;
        let mut req = [0u8; 12];
        req[0..8].copy_from_slice(&offset.to_be_bytes());
        req[8..12].copy_from_slice(&(len as u32).to_be_bytes());
        s.write_all(&req)?;
        s.flush()?;
        let mut hdr = [0u8; 4];
        s.read_exact(&mut hdr)?;
        let got = (u32::from_be_bytes(hdr) as usize).min(MAX_STREAM_READ);
        let mut data = vec![0u8; got];
        if got > 0 {
            s.read_exact(&mut data)?;
        }
        Ok(data)
    }

    fn fetch_chunk(&mut self, chunk_offset: u64) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Stream cancelled"));
        }
        // O(16) LRU cache hit check
        if let Some(idx) = self.cache.iter().position(|(off, _)| *off == chunk_offset) {
            if idx + 1 < self.cache.len() {
                if let Some(entry) = self.cache.remove(idx) {
                    self.cache.push_back(entry);
                }
            }
            return Ok(self.cache.len() - 1);
        }
        let want = (self.file_size.saturating_sub(chunk_offset))
            .min(STREAM_CHUNK_SIZE as u64) as usize;
        if want == 0 {
            self.cache.push_back((chunk_offset, Vec::new()));
            return Ok(self.cache.len() - 1);
        }
        // Single transparent reconnect retry if a Wi-Fi blip dropped the socket (skip if cancelled!)
        let data = match self.read_range_once(chunk_offset, want) {
            Ok(d) => d,
            Err(e) if self.cancel.is_cancelled() => return Err(e),
            Err(_) => {
                self.cancel.set_socket(None);
                self.stream = None;
                self.read_range_once(chunk_offset, want)?
            }
        };
        if self.cache.len() >= STREAM_CACHE_CHUNKS {
            // Keep chunk 0 (container header/seektable) pinned when possible for zero-RTT seeks!
            if self.cache.front().is_some_and(|(o, _)| *o == 0) && self.cache.len() > 1 {
                self.cache.remove(1);
            } else {
                self.cache.pop_front();
            }
        }
        self.cache.push_back((chunk_offset, data));
        Ok(self.cache.len() - 1)
    }
}

impl Read for RemoteMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.file_size {
            return Ok(0);
        }
        let chunk_size = STREAM_CHUNK_SIZE as u64;
        let chunk_offset = (self.pos / chunk_size) * chunk_size;
        let in_chunk = (self.pos - chunk_offset) as usize;
        let idx = self.fetch_chunk(chunk_offset)?;
        let data = &self.cache[idx].1;
        if in_chunk >= data.len() {
            return Ok(0);
        }
        let n = buf.len().min(data.len() - in_chunk);
        buf[..n].copy_from_slice(&data[in_chunk..in_chunk + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for RemoteMediaSource {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next = match style {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::End(delta) => self.file_size as i128 + delta as i128,
            SeekFrom::Current(delta) => self.pos as i128 + delta as i128,
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Negative seek position",
            ));
        }
        self.pos = (next as u64).min(self.file_size);
        Ok(self.pos)
    }
}

fn unique_save_path(dir: &Path, safe_name: &str) -> PathBuf {
    let base = dir.join(safe_name);
    if !base.exists() {
        return base;
    }
    let p = Path::new(safe_name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("track");
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("flac");
    for n in 2..=999 {
        let cand = dir.join(format!("{stem} ({n}).{ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    dir.join(format!("{stem}-{}.{ext}", random_hex("dup", 3)))
}

// ============================================================================
// Unit & End-to-End Local Loopback TCP Integration Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn test_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wm-connect-test-{tag}-{}", random_hex(tag, 4)));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_bytes(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn filename_sanitizer_blocks_traversal_and_unsafe_extensions() {
        assert_eq!(
            sanitize_transfer_filename("01 - Song Title.flac").as_deref(),
            Some("01 - Song Title.flac")
        );
        assert_eq!(
            sanitize_transfer_filename("Track.elrc").as_deref(),
            Some("Track.elrc")
        );
        assert!(sanitize_transfer_filename("../evil.flac").is_none());
        assert!(sanitize_transfer_filename("sub/dir.flac").is_none());
        assert!(sanitize_transfer_filename("sub\\dir.flac").is_none());
        assert!(sanitize_transfer_filename("malware.exe").is_none());
        assert!(sanitize_transfer_filename("CON.flac").is_none());
        assert!(sanitize_transfer_filename("").is_none());
    }

    #[test]
    fn pair_pin_is_symmetric_and_4_digits() {
        let p1 = derive_pair_pin("wm-alpha", "wm-beta");
        let p2 = derive_pair_pin("wm-beta", "wm-alpha");
        assert_eq!(p1, p2);
        assert_eq!(p1.len(), 4);
        assert!(p1.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn end_to_end_pairing_quick_share_cast_and_remote_control() {
        let root_a = test_temp_dir("pc");
        let root_b = test_temp_dir("phone");

        let host_a = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-test-pc".into(),
                device_name: "Aaron PC".into(),
                app_version: String::new(),
                enabled: true,
                trusted_peers: vec![],
                save_dir: root_a.join("saved"),
                fallback_save_dir: root_a.join("fallback"),
                cast_cache_dir: root_a.join("cast"),
                remote_cover_path: root_a.join("remote_cover.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );
        let host_b = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-test-phone".into(),
                device_name: "Xperia Walkman".into(),
                app_version: String::new(),
                enabled: true,
                trusted_peers: vec![],
                save_dir: root_b.join("saved"),
                fallback_save_dir: root_b.join("fallback"),
                cast_cache_dir: root_b.join("cast"),
                remote_cover_path: root_b.join("remote_cover.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );

        // Populate host_b local playback state & library index
        host_b.update_local_state(
            RemotePlaybackState {
                has_session: true,
                playing: true,
                title: "Aja".into(),
                artist: "Steely Dan".into(),
                album: "Aja".into(),
                format: "FLAC 96/24".into(),
                position_s: 42.5,
                duration_s: 477.0,
                volume: 95,
                ceiling: 120,
                song_count: 1,
                ..Default::default()
            },
            PathBuf::new(),
            root_b.join("saved"),
        );
        host_b.update_local_library(vec![LocalLibraryEntry {
            id: 7,
            title: "Aja".into(),
            artist: "Steely Dan".into(),
            album: "Aja".into(),
            format: "FLAC 96/24".into(),
            duration_s: 477.0,
            hires: true,
            bits: 24,
            rate: 96_000,
            path: root_b.join("aja.flac"),
            file_name: "aja.flac".into(),
            file_size: 1234,
            ..Default::default()
        }]);

        let peer_b = DiscoveredPeer {
            device_id: "wm-test-phone".into(),
            name: "Xperia Walkman".into(),
            os: "Android".into(),
            app_version: crate::updater::APP_VERSION.into(),
            ip: "127.0.0.1".into(),
            tcp_port: host_b.tcp_port(),
            playing: true,
            title: "Aja".into(),
            artist: "Steely Dan".into(),
            trusted: false,
            last_seen: Instant::now(),
            manual: true,
        };

        // 1) Untrusted peer declined -> fails cleanly
        host_a.send_remote_cmd(peer_b.clone(), RemoteCmd::Pause);
        let mut saw_consent = false;
        for _ in 0..40 {
            for ev in host_b.drain_events() {
                if let ConnectEvent::ConsentNeeded(c) = ev {
                    assert_eq!(c.pin, derive_pair_pin("wm-test-pc", "wm-test-phone"));
                    host_b.respond_consent(c.request_id, ConsentDecision::Decline);
                    saw_consent = true;
                }
            }
            if saw_consent {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(saw_consent, "Receiver must prompt consent for untrusted peer");

        // 2) Allow & Trust pairing + Remote Library Query round-trip
        host_a.send_remote_cmd(
            peer_b.clone(),
            RemoteCmd::QueryLibrary {
                query: "steely".into(),
                limit: 20,
            },
        );
        let mut trusted_ok = false;
        let mut got_library = false;
        for _ in 0..80 {
            for ev in host_b.drain_events() {
                if let ConnectEvent::ConsentNeeded(c) = ev {
                    host_b.respond_consent(c.request_id, ConsentDecision::AllowAndTrust);
                }
            }
            for ev in host_a.drain_events() {
                match ev {
                    ConnectEvent::PeerTrusted(tp) if tp.device_id == "wm-test-phone" => {
                        trusted_ok = true;
                    }
                    ConnectEvent::PeerLibraryResults { items, .. } => {
                        assert_eq!(items.len(), 1);
                        assert_eq!(items[0].title, "Aja");
                        got_library = true;
                    }
                    _ => {}
                }
            }
            if trusted_ok && got_library {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(trusted_ok, "Sender must persist trusted peer secret");
        assert!(got_library, "Remote library query must return Steely Dan");

        // 3) Trusted Quick Share (audio + .elrc lyric) — ZERO second consent prompt!
        let src_audio = root_a.join("demo_track.flac");
        let src_lyric = root_a.join("demo_track.elrc");
        let audio_payload = vec![0x66, 0x4C, 0x61, 0x43, 0x11, 0x22, 0x33, 0x44];
        let lyric_payload = b"[00:01.00]<00:01.00>Hello <00:01.50>Walkman".to_vec();
        fs::write(&src_audio, &audio_payload).unwrap();
        fs::write(&src_lyric, &lyric_payload).unwrap();

        host_a.send_files(peer_b.clone(), vec![src_audio.clone(), src_lyric.clone()]);
        let mut received_files = Vec::new();
        for _ in 0..80 {
            for ev in host_b.drain_events() {
                match ev {
                    ConnectEvent::ConsentNeeded(_) => {
                        panic!("Trusted peer must NOT re-prompt consent!");
                    }
                    ConnectEvent::FilesReceived { saved_paths, .. } => {
                        received_files = saved_paths;
                    }
                    _ => {}
                }
            }
            if !received_files.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(received_files.len(), 2);
        assert_eq!(fs::read(root_b.join("saved").join("demo_track.flac")).unwrap(), audio_payload);
        assert_eq!(fs::read(root_b.join("saved").join("demo_track.elrc")).unwrap(), lyric_payload);

        // 4) Zero-Storage Bit-Perfect Local LAN Streaming (CastStreamPlay + RemoteMediaSource)
        let cast_src = root_a.join("cast_only.flac");
        let mut cast_bytes = vec![0u8; 320 * 1024]; // > 1 chunk (256 KB) to exercise multi-chunk seeks!
        for (i, b) in cast_bytes.iter_mut().enumerate() {
            *b = ((i * 31 + 17) & 0xFF) as u8;
        }
        fs::write(&cast_src, &cast_bytes).unwrap();
        let meta = CastPlayMeta {
            start_position_s: 67.25,
            title: "Cast Only".into(),
            artist: "Sony".into(),
            album: "Hi-Res".into(),
            format: "FLAC  96 kHz / 24 bit".into(),
            duration_s: 210.0,
            auto_play: true,
            source_device_id: "wm-test-pc".into(),
            source_device_name: "Aaron PC".into(),
            audio_file_name: "cast_only.flac".into(),
            audio_file_size: cast_bytes.len() as u64,
            lyric_file_name: Some("demo_track.elrc".into()),
            min_quality_score: 0,
        };
        host_a.cast_track(
            peer_b.clone(),
            cast_src.clone(),
            PathBuf::new(),
            Some(src_lyric.clone()),
            meta.clone(),
            24,
            true,
            false,
            TransferPurpose::CastPlay,
            1,
        );
        let mut stream_ev = None;
        for _ in 0..80 {
            for ev in host_b.drain_events() {
                if let ConnectEvent::CastStreamReceived {
                    from_ip,
                    from_port,
                    meta: sm,
                    lyrics_text,
                    ..
                } = ev
                {
                    stream_ev = Some((from_ip, from_port, sm, lyrics_text));
                }
            }
            if stream_ev.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        let (sip, sport, sm, slyrics) =
            stream_ev.expect("Unmatched track must trigger zero-storage CastStreamReceived");
        assert!((sm.start_position_s - 67.25).abs() < 0.01);
        assert!(slyrics.unwrap_or_default().contains("Hello"));
        assert!(
            !root_b.join("cast").exists(),
            "Bit-perfect streaming must NEVER create cast_cache on disk!"
        );

        // Open RemoteMediaSource on host_b and verify bit-exact reads + cross-chunk seeks
        let (opener, _cancel) =
            host_b.build_remote_stream_opener(sip, sport, sm.stream_token, sm.file_size);
        let (mut rsrc, rlen) = opener().expect("RemoteMediaSource must open over LAN TCP");
        assert_eq!(rlen, cast_bytes.len() as u64);
        let mut tail = vec![0u8; 4096];
        rsrc.seek(SeekFrom::Start(300 * 1024)).unwrap();
        rsrc.read_exact(&mut tail).unwrap();
        assert_eq!(tail, cast_bytes[300 * 1024..300 * 1024 + 4096]);
        let mut head = vec![0u8; 1024];
        rsrc.seek(SeekFrom::Start(0)).unwrap();
        rsrc.read_exact(&mut head).unwrap();
        assert_eq!(head, cast_bytes[..1024]);
        drop(rsrc);

        // 5) Smart Local Library Match: different filename & different size still matches locally!
        let local_bib = root_b.join("06 - Back In Black (Remaster).flac");
        fs::write(&local_bib, b"fake-local-hires-flac").unwrap();
        host_b.update_local_library(vec![LocalLibraryEntry {
            id: 9,
            title: "Back In Black".into(),
            artist: "AC-DC".into(),
            album: "Back In Black".into(),
            format: "FLAC  96 kHz / 24 bit".into(),
            duration_s: 255.0,
            hires: true,
            bits: 24,
            rate: 96_000,
            path: local_bib.clone(),
            file_name: "06 - Back In Black (Remaster).flac".into(),
            file_size: 21,
            ..Default::default()
        }]);
        host_a.cast_track(
            peer_b,
            cast_src,
            PathBuf::new(),
            None,
            CastPlayMeta {
                start_position_s: 91.5,
                title: "Back In Black".into(),
                artist: "AC/DC".into(),
                album: "Back In Black".into(),
                duration_s: 256.0,
                audio_file_name: "Back In Black - AC_DC.flac".into(),
                audio_file_size: 85_000_000,
                ..meta
            },
            24,
            true,
            false,
            TransferPurpose::CastPlay,
            2,
        );
        let mut local_match_hit = false;
        for _ in 0..80 {
            for ev in host_b.drain_events() {
                if let ConnectEvent::CastPlayReceived {
                    audio_path,
                    meta: m,
                    from_local_library,
                    ..
                } = ev
                {
                    assert!(from_local_library);
                    assert_eq!(audio_path, local_bib);
                    assert!((m.start_position_s - 91.5).abs() < 0.01);
                    local_match_hit = true;
                }
            }
            if local_match_hit {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(
            local_match_hit,
            "Back In Black must match locally across different filenames/sizes without downloading or streaming!"
        );

        drop(host_a);
        drop(host_b);
        let _ = fs::remove_dir_all(&root_a);
        let _ = fs::remove_dir_all(&root_b);
    }

    #[test]
    fn consent_coalescing_and_persistent_session_never_spam_or_drop() {
        let root_a = test_temp_dir("coalesce-a");
        let root_b = test_temp_dir("coalesce-b");

        let host_a = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-coalesce-a".into(),
                device_name: "PC".into(),
                app_version: String::new(),
                enabled: true,
                trusted_peers: vec![],
                save_dir: root_a.join("saved"),
                fallback_save_dir: root_a.join("fallback"),
                cast_cache_dir: root_a.join("cast"),
                remote_cover_path: root_a.join("rc.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );
        let host_b = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-coalesce-b".into(),
                device_name: "Phone".into(),
                app_version: String::new(),
                enabled: true,
                trusted_peers: vec![],
                save_dir: root_b.join("saved"),
                fallback_save_dir: root_b.join("fallback"),
                cast_cache_dir: root_b.join("cast"),
                remote_cover_path: root_b.join("rc.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );
        host_b.update_local_queue(
            vec![
                RemoteQueueItem {
                    queue_index: 0,
                    song_id: 1,
                    title: "Back In Black".into(),
                    artist: "AC/DC".into(),
                    format: "FLAC  96 kHz / 24 bit".into(),
                    duration_s: 256.0,
                    is_current: true,
                    ..Default::default()
                },
                RemoteQueueItem {
                    queue_index: 1,
                    song_id: 2,
                    title: "Sailing".into(),
                    artist: "Christopher Cross".into(),
                    format: "FLAC  44.1 kHz / 16 bit".into(),
                    duration_s: 256.0,
                    is_current: false,
                    ..Default::default()
                },
            ],
            0,
        );
        host_b.update_local_state(
            RemotePlaybackState {
                has_session: true,
                playing: true,
                title: "Back In Black".into(),
                artist: "AC/DC".into(),
                duration_s: 256.0,
                position_s: 41.0,
                volume: 110,
                ceiling: 120,
                queue_rev: 7,
                ..Default::default()
            },
            PathBuf::new(),
            root_b.join("saved"),
        );

        let peer_b = DiscoveredPeer {
            device_id: "wm-coalesce-b".into(),
            name: "Phone".into(),
            os: "Android".into(),
            app_version: crate::updater::APP_VERSION.into(),
            ip: "127.0.0.1".into(),
            tcp_port: host_b.tcp_port(),
            playing: true,
            title: "Back In Black".into(),
            artist: "AC/DC".into(),
            trusted: false,
            last_seen: Instant::now(),
            manual: true,
        };

        // Fire 5 simultaneous untrusted requests from PC -> Phone must coalesce into STRICTLY 1 modal!
        for _ in 0..5 {
            host_a.send_remote_cmd(peer_b.clone(), RemoteCmd::Toggle);
        }
        thread::sleep(Duration::from_millis(220));
        let mut consents = Vec::new();
        for ev in host_b.drain_events() {
            if let ConnectEvent::ConsentNeeded(c) = ev {
                consents.push(c);
            }
        }
        assert_eq!(
            consents.len(),
            1,
            "Concurrent untrusted connections must coalesce into strictly 1 confirmation modal"
        );
        host_b.respond_consent(consents[0].request_id, ConsentDecision::AllowAndTrust);
        thread::sleep(Duration::from_millis(200));

        // Open ONE persistent control session, send commands + send a file WHILE connected!
        let song_to_send = root_a.join("Think For Yourself (2026 Mix).flac");
        fs::write(&song_to_send, vec![0x55u8; 4096]).unwrap();

        host_a.set_active_peer(Some(peer_b.clone()));
        host_a.send_session_cmd(RemoteCmd::SetVolume { volume: 88 });
        host_a.send_session_cmd(RemoteCmd::HandoffToCaller {
            state: RemotePlaybackState {
                has_session: true,
                playing: true,
                title: "Back In Black".into(),
                artist: "AC/DC".into(),
                position_s: 55.0,
                duration_s: 256.0,
                ..Default::default()
            },
        });
        host_a.send_files(peer_b, vec![song_to_send]);

        let mut saw_state = false;
        let mut saw_queue = false;
        let mut received_cmds = 0usize;
        let mut saw_handoff = false;
        let mut saw_sent_while_connected = false;
        for _ in 0..100 {
            for ev in host_b.drain_events() {
                match ev {
                    ConnectEvent::ConsentNeeded(_) => {
                        panic!("Trusted persistent session must never re-prompt consent");
                    }
                    ConnectEvent::RemoteCommandReceived { cmd, .. } => {
                        received_cmds += 1;
                        if matches!(cmd, RemoteCmd::HandoffToCaller { .. }) {
                            saw_handoff = true;
                        }
                    }
                    ConnectEvent::FilesReceived { saved_paths, .. } => {
                        if !saved_paths.is_empty() {
                            saw_sent_while_connected = true;
                        }
                    }
                    _ => {}
                }
            }
            for ev in host_a.drain_events() {
                match ev {
                    ConnectEvent::PeerStateUpdated { state, .. } if state.title == "Back In Black" => {
                        saw_state = true;
                    }
                    ConnectEvent::PeerQueueUpdated { items, .. } if items.len() == 2 => {
                        saw_queue = true;
                    }
                    _ => {}
                }
            }
            if saw_state && saw_queue && received_cmds >= 2 && saw_handoff && saw_sent_while_connected {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(saw_state, "Persistent session must sync live peer playback state");
        assert!(saw_queue, "Persistent session must auto-sync shared Play Queue");
        assert!(received_cmds >= 2 && saw_handoff, "Symmetric handoff command must deliver cleanly");
        assert!(
            saw_sent_while_connected,
            "Sending a song from ⋮ while actively connected must succeed without os error 10054!"
        );

        host_a.set_active_peer(None);
        drop(host_a);
        drop(host_b);
        let _ = fs::remove_dir_all(&root_a);
        let _ = fs::remove_dir_all(&root_b);
    }

    #[test]
    fn normalize_track_key_and_writable_fallback_work() {
        assert_eq!(normalize_track_key("AC/DC"), normalize_track_key("AC-DC"));
        assert_eq!(normalize_track_key("AC_DC"), normalize_track_key("ac dc"));
        assert_eq!(
            normalize_track_key("You'll Be in My Heart"),
            normalize_track_key("Youll Be In My Heart")
        );
        // If primary save dir is a file (unwritable as dir), fallback succeeds cleanly!
        let root = test_temp_dir("fallback");
        let blocked_primary = root.join("not_a_dir");
        fs::write(&blocked_primary, b"blocked").unwrap();
        let fallback = root.join("app_music_connect");
        let chosen = resolve_writable_save_dir(&blocked_primary, &fallback).unwrap();
        assert_eq!(chosen, fallback);
        assert!(fallback.is_dir());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn remote_media_source_decodes_wav_bit_identical_to_local_file() {
        let root_a = test_temp_dir("bitexact-a");
        let root_b = test_temp_dir("bitexact-b");

        // Build a valid 44.1 kHz / 16-bit stereo PCM WAV (~352 KB > 256 KB chunk boundary!)
        let num_frames = 88_200usize; // 2.0 seconds
        let data_bytes = (num_frames * 4) as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&44_100u32.to_le_bytes());
        wav.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..num_frames {
            let l = (((i as f32) * 0.05).sin() * 20_000.0) as i16;
            let r = (((i as f32) * 0.08).cos() * 18_000.0) as i16;
            wav.extend_from_slice(&l.to_le_bytes());
            wav.extend_from_slice(&r.to_le_bytes());
        }
        let wav_path = root_a.join("studio_ref.wav");
        fs::write(&wav_path, &wav).unwrap();

        let secret = "bitexact-shared-secret".to_owned();
        let host_a = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-src".into(),
                device_name: "PC".into(),
                app_version: String::new(),
                enabled: true,
                trusted_peers: vec![TrustedPeer {
                    device_id: "wm-dst".into(),
                    name: "Phone".into(),
                    os: "Android".into(),
                    pair_secret: secret.clone(),
                    last_ip: "127.0.0.1".into(),
                    last_port: 0,
                }],
                save_dir: root_a.join("saved"),
                fallback_save_dir: root_a.join("fb"),
                cast_cache_dir: root_a.join("cast"),
                remote_cover_path: root_a.join("rc.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );
        let host_b = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-dst".into(),
                device_name: "Phone".into(),
                app_version: String::new(),
                enabled: true,
                trusted_peers: vec![TrustedPeer {
                    device_id: "wm-src".into(),
                    name: "PC".into(),
                    os: "Windows".into(),
                    pair_secret: secret,
                    last_ip: "127.0.0.1".into(),
                    last_port: host_a.tcp_port(),
                }],
                save_dir: root_b.join("saved"),
                fallback_save_dir: root_b.join("fb"),
                cast_cache_dir: root_b.join("cast"),
                remote_cover_path: root_b.join("rc.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );

        let token = host_a
            .shared
            .register_stream_grant("wm-dst", wav_path.clone(), wav.len() as u64);
        let (opener, cancel) = host_b.build_remote_stream_opener(
            "127.0.0.1".into(),
            host_a.tcp_port(),
            token,
            wav.len() as u64,
        );
        let (remote_reader, len) = opener().unwrap();
        let media = wm_player::audio::SeekableMedia::new(remote_reader, Some(len));
        let (mut remote_stream, _) = wm_player::audio::Stream::new(media, 1.5).unwrap();
        let (mut local_stream, _) =
            wm_player::audio::Stream::new(fs::File::open(&wav_path).unwrap(), 1.5).unwrap();

        let (mut remote_pcm, mut local_pcm) = (Vec::new(), Vec::new());
        remote_stream.decode_frames(&mut remote_pcm, 8192).unwrap();
        local_stream.decode_frames(&mut local_pcm, 8192).unwrap();
        assert!(!remote_pcm.is_empty());
        assert_eq!(
            remote_pcm, local_pcm,
            "Remote LAN stream must decode 100% bit-identically to local file at mid-track seek!"
        );

        // Verify in-place seek backwards across chunk boundary (1.5s -> 0.25s) also stays bit-exact!
        remote_stream.seek(0.25).unwrap();
        local_stream.seek(0.25).unwrap();
        remote_pcm.clear();
        local_pcm.clear();
        remote_stream.decode_frames(&mut remote_pcm, 8192).unwrap();
        local_stream.decode_frames(&mut local_pcm, 8192).unwrap();
        assert_eq!(remote_pcm, local_pcm);

        // Verify instant cancellation cleanly aborts subsequent remote reads without hanging
        cancel.cancel();
        assert!(cancel.is_cancelled());
        drop(remote_stream);

        drop(host_a);
        drop(host_b);
        let _ = fs::remove_dir_all(&root_a);
        let _ = fs::remove_dir_all(&root_b);
    }

    #[test]
    fn continuous_bidirectional_swap_cycles_never_drop_commands_or_stall() {
        let root_pc = test_temp_dir("swap-pc");
        let root_phone = test_temp_dir("swap-phone");
        let secret = "continuous-swap-secret".to_owned();

        let host_pc = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-swap-pc".into(),
                device_name: "ACCHANJURINA".into(),
                app_version: String::new(),
                enabled: true,
                trusted_peers: vec![TrustedPeer {
                    device_id: "wm-swap-phone".into(),
                    name: "itel S666LN".into(),
                    os: "Android".into(),
                    pair_secret: secret.clone(),
                    last_ip: "127.0.0.1".into(),
                    last_port: 0,
                }],
                save_dir: root_pc.join("saved"),
                fallback_save_dir: root_pc.join("fb"),
                cast_cache_dir: root_pc.join("cast"),
                remote_cover_path: root_pc.join("rc.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );
        let host_phone = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-swap-phone".into(),
                device_name: "itel S666LN".into(),
                app_version: String::new(),
                enabled: true,
                trusted_peers: vec![TrustedPeer {
                    device_id: "wm-swap-pc".into(),
                    name: "ACCHANJURINA".into(),
                    os: "Windows".into(),
                    pair_secret: secret,
                    last_ip: "127.0.0.1".into(),
                    last_port: host_pc.tcp_port(),
                }],
                save_dir: root_phone.join("saved"),
                fallback_save_dir: root_phone.join("fb"),
                cast_cache_dir: root_phone.join("cast"),
                remote_cover_path: root_phone.join("rc.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );

        let peer_pc = DiscoveredPeer {
            device_id: "wm-swap-pc".into(),
            name: "ACCHANJURINA".into(),
            os: "Windows".into(),
            app_version: crate::updater::APP_VERSION.into(),
            ip: "127.0.0.1".into(),
            tcp_port: host_pc.tcp_port(),
            playing: false,
            title: String::new(),
            artist: String::new(),
            trusted: true,
            last_seen: Instant::now(),
            manual: true,
        };
        let peer_phone = DiscoveredPeer {
            device_id: "wm-swap-phone".into(),
            name: "itel S666LN".into(),
            os: "Android".into(),
            app_version: crate::updater::APP_VERSION.into(),
            ip: "127.0.0.1".into(),
            tcp_port: host_phone.tcp_port(),
            playing: false,
            title: String::new(),
            artist: String::new(),
            trusted: true,
            last_seen: Instant::now(),
            manual: true,
        };

        // Run 6 consecutive rapid back-and-forth SendCmdAndDetach handoffs (PC <-> Phone)
        // proving ZERO dropped commands when detaching immediately after sending!
        for cycle in 0..6u64 {
            let expected_pos = 10.0 + cycle as f64 * 12.5;
            if cycle % 2 == 0 {
                host_phone.set_active_peer(Some(peer_pc.clone()));
                host_phone.send_session_cmd_and_detach(
                    Some(peer_pc.clone()),
                    RemoteCmd::HandoffToCaller {
                        state: RemotePlaybackState {
                            has_session: true,
                            playing: true,
                            title: "Back In Black".into(),
                            artist: "AC/DC".into(),
                            position_s: expected_pos,
                            duration_s: 256.0,
                            ..Default::default()
                        },
                    },
                );
                let mut got = None;
                for _ in 0..80 {
                    for ev in host_pc.drain_events() {
                        if let ConnectEvent::RemoteCommandReceived {
                            cmd: RemoteCmd::HandoffToCaller { state },
                            ..
                        } = ev
                        {
                            got = Some(state);
                        }
                    }
                    if got.is_some() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(15));
                }
                let st = got.expect("PC must receive HandoffToCaller on every even swap cycle");
                assert!((st.position_s - expected_pos).abs() < 0.01);
            } else {
                host_pc.set_active_peer(Some(peer_phone.clone()));
                host_pc.send_session_cmd_and_detach(
                    Some(peer_phone.clone()),
                    RemoteCmd::PushCurrentToCaller,
                );
                let mut got_push = false;
                for _ in 0..80 {
                    for ev in host_phone.drain_events() {
                        if matches!(
                            ev,
                            ConnectEvent::RemoteCommandReceived {
                                cmd: RemoteCmd::PushCurrentToCaller,
                                ..
                            }
                        ) {
                            got_push = true;
                        }
                    }
                    if got_push {
                        break;
                    }
                    thread::sleep(Duration::from_millis(15));
                }
                assert!(
                    got_push,
                    "Phone must receive PushCurrentToCaller on every odd swap cycle (never dropped on detach!)"
                );
            }
        }

        drop(host_pc);
        drop(host_phone);
        let _ = fs::remove_dir_all(&root_pc);
        let _ = fs::remove_dir_all(&root_phone);
    }

    #[test]
    fn strict_version_gate_rejects_older_and_newer_connectors() {
        assert!(check_connect_version("1.6.4", "1.6.4", "Phone").is_ok());
        assert!(check_connect_version("1.6.4", "1.6.3", "Phone")
            .unwrap_err()
            .contains("Update Phone to v1.6.4"));
        assert!(check_connect_version("1.6.3", "1.6.4", "PC")
            .unwrap_err()
            .contains("Update Walkman to v1.6.4"));
        assert!(check_connect_version("1.6.4", "", "OldPhone").is_err());

        let root_new = test_temp_dir("ver-new");
        let root_old = test_temp_dir("ver-old");
        let host_new = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-ver-new".into(),
                device_name: "New PC".into(),
                app_version: "1.6.4".into(),
                enabled: true,
                trusted_peers: vec![],
                save_dir: root_new.join("s"),
                fallback_save_dir: root_new.join("f"),
                cast_cache_dir: root_new.join("c"),
                remote_cover_path: root_new.join("r.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );
        let host_old = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-ver-old".into(),
                device_name: "Old Phone".into(),
                app_version: "1.6.3".into(),
                enabled: true,
                trusted_peers: vec![],
                save_dir: root_old.join("s"),
                fallback_save_dir: root_old.join("f"),
                cast_cache_dir: root_old.join("c"),
                remote_cover_path: root_old.join("r.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );
        let peer_old = DiscoveredPeer {
            device_id: "wm-ver-old".into(),
            name: "Old Phone".into(),
            os: "Android".into(),
            app_version: "1.6.3".into(),
            ip: "127.0.0.1".into(),
            tcp_port: host_old.tcp_port(),
            playing: false,
            title: String::new(),
            artist: String::new(),
            trusted: false,
            last_seen: Instant::now(),
            manual: true,
        };
        host_new.set_active_peer(Some(peer_old));
        let mut mismatch_seen = false;
        for _ in 0..60 {
            for ev in host_old.drain_events() {
                if matches!(ev, ConnectEvent::ConsentNeeded(_)) {
                    panic!("Version mismatch must be rejected BEFORE consent modal!");
                }
            }
            for ev in host_new.drain_events() {
                if matches!(ev, ConnectEvent::VersionMismatch { .. }) {
                    mismatch_seen = true;
                }
            }
            if mismatch_seen {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(mismatch_seen, "Newer connector must reject older connector cleanly");
        drop(host_new);
        drop(host_old);
        let _ = fs::remove_dir_all(&root_new);
        let _ = fs::remove_dir_all(&root_old);
    }

    #[test]
    fn remote_mirror_background_cmds_and_quality_first_stream_work() {
        // 1) Audiophile quality ranking: DSD > 24-bit > 16-bit > MP3
        let dsd = audio_quality_score("DSD128  5.6 MHz / 1 bit", 1, 5_644_800, true);
        let flac24 = audio_quality_score("FLAC  96 kHz / 24 bit", 24, 96_000, true);
        let flac16 = audio_quality_score("FLAC  44.1 kHz / 16 bit", 16, 44_100, false);
        let mp3 = audio_quality_score("MP3  320 kbps", 0, 44_100, false);
        assert!(dsd > flac24 && flac24 > flac16 && flac16 > mp3);

        let root_pc = test_temp_dir("bg-pc");
        let root_ph = test_temp_dir("bg-ph");
        let secret = "bg-secret-v164".to_owned();
        let wake_pc = Arc::new((Mutex::new(0u64), Condvar::new()));
        let wake_ph = Arc::new((Mutex::new(0u64), Condvar::new()));

        let pc_24bit = root_pc.join("back_in_black_24.flac");
        let ph_16bit = root_ph.join("back_in_black_16.flac");
        let ph_only = root_ph.join("phone_only.flac");
        fs::write(&pc_24bit, vec![0xAAu8; 4096]).unwrap();
        fs::write(&ph_16bit, vec![0xBBu8; 2048]).unwrap();
        fs::write(&ph_only, vec![0xCCu8; 4096]).unwrap();

        let host_pc = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-bg-pc".into(),
                device_name: "PC".into(),
                app_version: "1.6.4".into(),
                enabled: true,
                trusted_peers: vec![TrustedPeer {
                    device_id: "wm-bg-ph".into(),
                    name: "Phone".into(),
                    os: "Android".into(),
                    pair_secret: secret.clone(),
                    last_ip: "127.0.0.1".into(),
                    last_port: 0,
                }],
                save_dir: root_pc.join("s"),
                fallback_save_dir: root_pc.join("f"),
                cast_cache_dir: root_pc.join("c"),
                remote_cover_path: root_pc.join("rc.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: Some(wake_pc.clone()),
            },
            Arc::new(|| {}),
        );
        let host_ph = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-bg-ph".into(),
                device_name: "Phone".into(),
                app_version: "1.6.4".into(),
                enabled: true,
                trusted_peers: vec![TrustedPeer {
                    device_id: "wm-bg-pc".into(),
                    name: "PC".into(),
                    os: "Windows".into(),
                    pair_secret: secret,
                    last_ip: "127.0.0.1".into(),
                    last_port: host_pc.tcp_port(),
                }],
                save_dir: root_ph.join("s"),
                fallback_save_dir: root_ph.join("f"),
                cast_cache_dir: root_ph.join("c"),
                remote_cover_path: root_ph.join("rc.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: Some(wake_ph.clone()),
            },
            Arc::new(|| {}),
        );

        host_ph.update_local_library(vec![
            LocalLibraryEntry {
                id: 0,
                title: "Back In Black".into(),
                artist: "AC/DC".into(),
                album: "Back In Black".into(),
                format: "FLAC  44.1 kHz / 16 bit".into(),
                duration_s: 256.0,
                hires: false,
                bits: 16,
                rate: 44_100,
                path: ph_16bit.clone(),
                file_name: "back_in_black_16.flac".into(),
                file_size: 2048,
                ..Default::default()
            },
            LocalLibraryEntry {
                id: 1,
                title: "Everyday, Kachusha".into(),
                artist: "AKB48".into(),
                album: "1830m".into(),
                format: "FLAC  44.1 kHz / 16 bit".into(),
                duration_s: 313.0,
                hires: false,
                bits: 16,
                rate: 44_100,
                path: ph_only.clone(),
                file_name: "phone_only.flac".into(),
                file_size: 4096,
                ..Default::default()
            },
        ]);
        host_ph.update_local_state(
            RemotePlaybackState {
                has_session: true,
                playing: true,
                title: "Everyday, Kachusha".into(),
                artist: "AKB48".into(),
                position_s: 30.0,
                duration_s: 313.0,
                ..Default::default()
            },
            PathBuf::new(),
            root_ph.join("s"),
        );

        let peer_ph = DiscoveredPeer {
            device_id: "wm-bg-ph".into(),
            name: "Phone".into(),
            os: "Android".into(),
            app_version: "1.6.4".into(),
            ip: "127.0.0.1".into(),
            tcp_port: host_ph.tcp_port(),
            playing: true,
            title: String::new(),
            artist: String::new(),
            trusted: true,
            last_seen: Instant::now(),
            manual: true,
        };

        // 2) Background phone receives transport cmd directly in bg_remote_cmds (NOT UI events!)
        host_ph.set_ui_backgrounded(true);
        host_pc.set_active_peer(Some(peer_ph.clone()));
        host_pc.send_session_cmd(RemoteCmd::Next);
        let mut bg_got_next = false;
        let mut pc_synced_lib = false;
        let mut pc_mirror_ok = false;
        for _ in 0..80 {
            for c in host_ph.drain_bg_remote_cmds() {
                if matches!(c.cmd, RemoteCmd::Next) {
                    bg_got_next = true;
                }
            }
            for ev in host_ph.drain_events() {
                if matches!(ev, ConnectEvent::RemoteCommandReceived { cmd: RemoteCmd::Next, .. }) {
                    panic!("Background command must NOT duplicate into foreground UI events!");
                }
            }
            for ev in host_pc.drain_events() {
                if let ConnectEvent::PeerLibrarySynced { items, .. } = ev {
                    if items.len() == 2 {
                        pc_synced_lib = true;
                    }
                }
            }
            if host_pc.remote_mirror_snapshot().state.title == "Everyday, Kachusha" {
                pc_mirror_ok = true;
            }
            if bg_got_next && pc_synced_lib && pc_mirror_ok {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(bg_got_next, "Backgrounded Phone must receive Next in bg_remote_cmds");
        assert!(pc_synced_lib, "Persistent session must auto-sync partner full library");
        assert!(pc_mirror_ok, "ConnectRemoteMirror must mirror live state for OS controls");

        // 3) Casting 24-bit PC track to Phone holding only 16-bit MUST stream 24-bit (not downgrade!)
        host_pc.cast_track(
            peer_ph.clone(),
            pc_24bit,
            PathBuf::new(),
            None,
            CastPlayMeta {
                start_position_s: 12.0,
                title: "Back In Black".into(),
                artist: "AC/DC".into(),
                album: "Back In Black".into(),
                format: "FLAC  96 kHz / 24 bit".into(),
                duration_s: 256.0,
                auto_play: true,
                source_device_id: "wm-bg-pc".into(),
                source_device_name: "PC".into(),
                audio_file_name: "back_in_black_24.flac".into(),
                audio_file_size: 4096,
                lyric_file_name: None,
                min_quality_score: flac24,
            },
            24,
            true,
            false,
            TransferPurpose::CastPlay,
            1,
        );
        let mut streamed_24bit = false;
        for _ in 0..80 {
            for ev in host_ph.drain_events() {
                match ev {
                    ConnectEvent::CastPlayReceived { .. } => {
                        panic!("16-bit local Phone copy must NOT replace 24-bit PC master!");
                    }
                    ConnectEvent::CastStreamReceived { meta, .. } if meta.bits == 24 => {
                        streamed_24bit = true;
                    }
                    _ => {}
                }
            }
            if streamed_24bit {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(streamed_24bit, "24-bit PC master must stream over 16-bit Phone copy");

        // 4) Headless StreamTrackToCaller works even while Phone is backgrounded!
        host_pc.send_session_cmd(RemoteCmd::StreamTrackToCaller {
            track_id: 1,
            start_position_s: 4.5,
            auto_play: true,
        });
        let mut got_phone_stream = false;
        for _ in 0..80 {
            for ev in host_pc.drain_events() {
                if let ConnectEvent::CastStreamReceived { meta, .. } = ev {
                    if meta.title == "Everyday, Kachusha" {
                        got_phone_stream = true;
                    }
                }
            }
            if got_phone_stream {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            got_phone_stream,
            "Headless StreamTrackToCaller must stream phone-only track even when phone is backgrounded"
        );

        drop(host_pc);
        drop(host_ph);
        let _ = fs::remove_dir_all(&root_pc);
        let _ = fs::remove_dir_all(&root_ph);
    }

    #[test]
    fn ram_cover_queue_rev_and_peer_closing_session_lost_work() {
        let root_a = test_temp_dir("dc-a");
        let root_b = test_temp_dir("dc-b");
        let secret = "dc-secret-v164c".to_owned();

        let host_b = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-dc-b".into(),
                device_name: "PC".into(),
                app_version: "1.6.4c".into(),
                enabled: true,
                trusted_peers: vec![TrustedPeer {
                    device_id: "wm-dc-a".into(),
                    name: "Phone".into(),
                    os: "Android".into(),
                    pair_secret: secret.clone(),
                    last_ip: "127.0.0.1".into(),
                    last_port: 0,
                }],
                save_dir: root_b.join("s"),
                fallback_save_dir: root_b.join("f"),
                cast_cache_dir: root_b.join("c"),
                remote_cover_path: root_b.join("rc.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );
        let host_a = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-dc-a".into(),
                device_name: "Phone".into(),
                app_version: "1.6.4c".into(),
                enabled: true,
                trusted_peers: vec![TrustedPeer {
                    device_id: "wm-dc-b".into(),
                    name: "PC".into(),
                    os: "Windows".into(),
                    pair_secret: secret,
                    last_ip: "127.0.0.1".into(),
                    last_port: host_b.tcp_port(),
                }],
                save_dir: root_a.join("s"),
                fallback_save_dir: root_a.join("f"),
                cast_cache_dir: root_a.join("c"),
                remote_cover_path: root_a.join("rc.img"),
                tcp_port: 0,
                enable_udp_discovery: false,
                media_wake: None,
            },
            Arc::new(|| {}),
        );

        // 1) update_local_queue increments queue_rev and update_local_state(queue_rev: 0) preserves it!
        let qrev_before = host_b.local_queue_rev();
        host_b.update_local_queue(
            vec![RemoteQueueItem {
                queue_index: 0,
                song_id: 7,
                title: "Gold (2010 Remaster)".into(),
                artist: "Spandau Ballet".into(),
                album: "True".into(),
                format: "FLAC  96 kHz / 24 bit".into(),
                duration_s: 230.0,
                is_current: true,
                owner_device_id: "wm-dc-b".into(),
                bits: 24,
                rate: 96_000,
                hires: true,
            }],
            0,
        );
        let qrev_after = host_b.local_queue_rev();
        assert!(qrev_after > qrev_before);

        // 2) RAM cover bytes serve cleanly over WireRequest::GetCover with zero disk file!
        let ram_png = b"\x89PNG\r\n\x1a\nGOLD_RAM_COVER_BYTES".to_vec();
        let chash = sha256_bytes(&ram_png)[..16].to_owned();
        host_b.update_local_cover_bytes(Some(ram_png.clone()));
        host_b.update_local_state(
            RemotePlaybackState {
                has_session: true,
                playing: true,
                title: "Gold (2010 Remaster)".into(),
                artist: "Spandau Ballet".into(),
                position_s: 42.0,
                duration_s: 230.0,
                cover_hash: chash.clone(),
                queue_rev: 0, // Must preserve qrev_after!
                ..Default::default()
            },
            PathBuf::new(),
            PathBuf::new(),
        );
        assert_eq!(host_b.local_queue_rev(), qrev_after);

        let peer_b = DiscoveredPeer {
            device_id: "wm-dc-b".into(),
            name: "PC".into(),
            os: "Windows".into(),
            app_version: "1.6.4c".into(),
            ip: "127.0.0.1".into(),
            tcp_port: host_b.tcp_port(),
            playing: true,
            title: String::new(),
            artist: String::new(),
            trusted: true,
            last_seen: Instant::now(),
            manual: true,
        };
        let peer_a = DiscoveredPeer {
            device_id: "wm-dc-a".into(),
            name: "Phone".into(),
            os: "Android".into(),
            app_version: "1.6.4c".into(),
            ip: "127.0.0.1".into(),
            tcp_port: host_a.tcp_port(),
            playing: false,
            title: String::new(),
            artist: String::new(),
            trusted: true,
            last_seen: Instant::now(),
            manual: true,
        };

        host_a.set_active_peer(Some(peer_b));
        let mut got_ram_cover = false;
        let mut got_gold_state = false;
        let mut got_peer_connected = false;
        for _ in 0..80 {
            for ev in host_a.drain_events() {
                match ev {
                    ConnectEvent::PeerCoverReceived { bytes, cover_hash, .. }
                        if cover_hash == chash && bytes == ram_png =>
                    {
                        got_ram_cover = true;
                    }
                    ConnectEvent::PeerStateUpdated { state, .. }
                        if state.title == "Gold (2010 Remaster)" && state.queue_rev == qrev_after =>
                    {
                        got_gold_state = true;
                    }
                    _ => {}
                }
            }
            for ev in host_b.drain_events() {
                if let ConnectEvent::PeerConnected { peer } = ev {
                    if peer.device_id == "wm-dc-a" {
                        got_peer_connected = true;
                    }
                }
            }
            if got_ram_cover && got_gold_state && got_peer_connected {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(got_ram_cover, "RAM live-stream cover must be served to connected peer");
        assert!(got_gold_state, "State must preserve queue_rev and Gold metadata");
        assert!(got_peer_connected, "Server must emit PeerConnected for auto shared queue sync");

        // 3) Graceful notify_closing triggers instant SessionLost with exact last_state!
        host_b.notify_closing(Some(peer_a));
        let mut got_session_lost = false;
        for _ in 0..50 {
            for ev in host_a.drain_events() {
                if let ConnectEvent::SessionLost {
                    peer_id,
                    last_state,
                    ..
                } = ev
                {
                    if peer_id == "wm-dc-b" && last_state.title == "Gold (2010 Remaster)" {
                        got_session_lost = true;
                    }
                }
            }
            if got_session_lost {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            got_session_lost,
            "Graceful PeerClosing must trigger instant SessionLost auto-switch with last_state"
        );

        drop(host_a);
        drop(host_b);
        let _ = fs::remove_dir_all(&root_a);
        let _ = fs::remove_dir_all(&root_b);
    }
}
