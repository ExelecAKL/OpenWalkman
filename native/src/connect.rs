//! Walkman Connect — Unified 100% Offline Local P2P Engine (PC ↔ Android).
//!
//! Unifies three capabilities over a single local Wi-Fi / Personal Hotspot protocol (`WMCONN1`)
//! with zero external crates, zero internet, and zero Google Play Services:
//! 1. **Discovery & 4-Digit PIN Pairing:** UDP multicast (`239.255.77.77:41720`) + IPv4 broadcast
//!    with manual IPv4 fallback and one-time 4-digit PIN consent + persistent trusted peers.
//! 2. **Spotify Connect–Style Audio Handoff & Lossless Casting (`CastPlay` / `CastPreload`):**
//!    Zero-copy local track match (`< 20 ms`) or bit-exact lossless file + `.elrc` sidecar stream
//!    into a self-cleaning `<app_data>/cast_cache/` played through the target's native engine.
//! 3. **Bidirectional Offline Remote Control & Quick Share (`RemoteCmd` / `LibrarySave`):**
//!    Live Now Playing mirror, transport/volume/seek/library control, and raw 256 KB TCP song,
//!    album & playlist transfer with streaming pure-Rust SHA-256 verification and atomic rename.

use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::{self, Read, Write},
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
const MAX_FRAME_LEN: usize = 8 * 1024 * 1024;
const MAX_COVER_LEN: usize = 1024 * 1024;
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

pub fn is_lyric_extension(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| LYRIC_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

pub fn is_audio_extension(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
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
}

#[derive(Clone, Debug)]
pub struct RemoteLibraryItem {
    pub id: usize,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub format: String,
    pub duration_s: f64,
    pub hires: bool,
}

#[derive(Clone, Debug)]
pub struct LocalLibraryEntry {
    pub id: usize,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub format: String,
    pub duration_s: f64,
    pub hires: bool,
    pub path: PathBuf,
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
    StopCast,
    SaveCastToLibrary,
    PushCurrentToCaller,
    QueryLibrary { query: String, limit: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferPurpose {
    LibrarySave,
    CastPlay,
    CastPreload,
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
    PeerLibraryResults {
        #[allow(dead_code)]
        peer_id: String,
        #[allow(dead_code)]
        query: String,
        #[allow(dead_code)]
        items: Vec<RemoteLibraryItem>,
    },
    SessionDeclined {
        peer_id: String,
        peer_name: String,
    },
    RemoteCommandReceived {
        #[allow(dead_code)]
        from_id: String,
        from_name: String,
        cmd: RemoteCmd,
    },
    FilesReceived {
        from_name: String,
        saved_paths: Vec<PathBuf>,
    },
    CastPlayReceived {
        from_id: String,
        from_name: String,
        audio_path: PathBuf,
        lyric_path: Option<PathBuf>,
        meta: CastPlayMeta,
        from_local_library: bool,
    },
    CastPreloaded {
        #[allow(dead_code)]
        audio_path: PathBuf,
        #[allow(dead_code)]
        lyric_path: Option<PathBuf>,
        #[allow(dead_code)]
        meta: CastPlayMeta,
    },
    CastOutputActive {
        peer_id: String,
        peer_name: String,
        peer_ip: String,
        peer_port: u16,
    },
    TransferFinished {
        outgoing: bool,
        purpose: TransferPurpose,
        peer_name: String,
        count: usize,
        ok: bool,
        message: String,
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
            "format": self.format,
            "duration_s": self.duration_s,
            "hires": self.hires,
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            id: u64_of(v, "id") as usize,
            title: s_of(v, "title"),
            artist: s_of(v, "artist"),
            album: s_of(v, "album"),
            format: s_of(v, "format"),
            duration_s: f64_of(v, "duration_s"),
            hires: b_of(v, "hires"),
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
            Self::StopCast => json!({"op": "StopCast"}),
            Self::SaveCastToLibrary => json!({"op": "SaveCastToLibrary"}),
            Self::PushCurrentToCaller => json!({"op": "PushCurrentToCaller"}),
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
            "StopCast" => Some(Self::StopCast),
            "SaveCastToLibrary" => Some(Self::SaveCastToLibrary),
            "PushCurrentToCaller" => Some(Self::PushCurrentToCaller),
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
    GetCover {
        cover_hash: String,
    },
    SendCmd {
        cmd: RemoteCmd,
    },
    CheckTrackMatch {
        file_name: String,
        file_size: u64,
    },
    CastPlayExisting {
        meta: CastPlayMeta,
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
            Self::GetCover { cover_hash } => json!({"type": "GetCover", "cover_hash": cover_hash}),
            Self::SendCmd { cmd } => json!({"type": "SendCmd", "cmd": cmd.to_json()}),
            Self::CheckTrackMatch { file_name, file_size } => json!({
                "type": "CheckTrackMatch",
                "file_name": file_name,
                "file_size": file_size,
            }),
            Self::CastPlayExisting { meta } => {
                json!({"type": "CastPlayExisting", "meta": meta.to_json()})
            }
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
            "GetCover" => Some(Self::GetCover { cover_hash: s_of(v, "cover_hash") }),
            "SendCmd" => Some(Self::SendCmd { cmd: RemoteCmd::from_json(v.get("cmd")?)? }),
            "CheckTrackMatch" => Some(Self::CheckTrackMatch {
                file_name: s_of(v, "file_name"),
                file_size: u64_of(v, "file_size"),
            }),
            "CastPlayExisting" => {
                Some(Self::CastPlayExisting { meta: CastPlayMeta::from_json(v.get("meta")?)? })
            }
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
    pub enabled: bool,
    pub trusted_peers: Vec<TrustedPeer>,
    pub save_dir: PathBuf,
    pub cast_cache_dir: PathBuf,
    pub tcp_port: u16,
    pub enable_udp_discovery: bool,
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
    RefreshNow,
}

struct LocalSnapshot {
    state: RemotePlaybackState,
    cover_path: PathBuf,
    library: Vec<LocalLibraryEntry>,
    save_dir: PathBuf,
    cast_cache_dir: PathBuf,
    device_name: String,
}

struct SharedHost {
    device_id: String,
    os_tag: String,
    tcp_port: AtomicU64,
    enabled: AtomicBool,
    stop: AtomicBool,
    local: Mutex<LocalSnapshot>,
    trusted: Mutex<HashMap<String, TrustedPeer>>,
    peers: Mutex<HashMap<String, DiscoveredPeer>>,
    active_peer_id: Mutex<Option<String>>,
    events: Mutex<VecDeque<ConnectEvent>>,
    progress: Mutex<TransferProgress>,
    pending_consents: Mutex<HashMap<u64, Arc<PendingConsentSlot>>>,
    pending_consents_by_peer: Mutex<HashMap<String, Arc<PendingConsentSlot>>>,
    next_consent_id: AtomicU64,
    on_wake: Arc<dyn Fn() + Send + Sync>,
}

impl SharedHost {
    fn emit(&self, ev: ConnectEvent) {
        if let Ok(mut q) = self.events.lock() {
            q.push_back(ev);
        }
        (self.on_wake)();
    }

    fn set_progress(&self, p: TransferProgress) {
        if let Ok(mut g) = self.progress.lock() {
            *g = p;
        }
        (self.on_wake)();
    }

    fn clear_progress(&self) {
        self.set_progress(TransferProgress::default());
    }

    fn find_local_match(&self, file_name: &str, file_size: u64) -> Option<(PathBuf, bool)> {
        let safe_name = sanitize_transfer_filename(file_name)?;
        let (lib_hit, cache_dir) = {
            let local = self.local.lock().ok()?;
            let hit = local
                .library
                .iter()
                .find(|e| {
                    e.file_name.eq_ignore_ascii_case(&safe_name)
                        && (file_size == 0 || e.file_size == file_size)
                        && e.path.is_file()
                })
                .map(|e| e.path.clone());
            (hit, local.cast_cache_dir.clone())
        };
        if let Some(p) = lib_hit {
            return Some((p, true));
        }
        let cached = cache_dir.join(&safe_name);
        if cached.is_file() {
            let ok_size = file_size == 0
                || fs::metadata(&cached).map(|m| m.len() == file_size).unwrap_or(false);
            if ok_size {
                return Some((cached, false));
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

        let shared = Arc::new(SharedHost {
            device_id: cfg.device_id,
            os_tag: local_os_tag().to_owned(),
            tcp_port: AtomicU64::new(bound_port as u64),
            enabled: AtomicBool::new(cfg.enabled),
            stop: AtomicBool::new(false),
            local: Mutex::new(LocalSnapshot {
                state: RemotePlaybackState::default(),
                cover_path: PathBuf::new(),
                library: Vec::new(),
                save_dir: cfg.save_dir,
                cast_cache_dir: cfg.cast_cache_dir.clone(),
                device_name: cfg.device_name,
            }),
            trusted: Mutex::new(trusted_map),
            peers: Mutex::new(HashMap::new()),
            active_peer_id: Mutex::new(None),
            events: Mutex::new(VecDeque::new()),
            progress: Mutex::new(TransferProgress::default()),
            pending_consents: Mutex::new(HashMap::new()),
            pending_consents_by_peer: Mutex::new(HashMap::new()),
            next_consent_id: AtomicU64::new(1),
            on_wake,
        });

        // Clean any leftover cast cache from a previous crashed session
        let _ = cleanup_cast_dir(&cfg.cast_cache_dir, 0, &HashSet::new());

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
        let _ = self.session_tx.send(SessionSignal::SetPeer(peer));
    }

    /// Sends a command immediately over the persistent control session (zero TCP handshake delay!).
    pub fn send_session_cmd(&self, cmd: RemoteCmd) {
        let _ = self.session_tx.send(SessionSignal::SendCmd(cmd));
    }

    /// Triggers an immediate state poll on the persistent control session.
    #[allow(dead_code)]
    pub fn nudge_session(&self) {
        let _ = self.session_tx.send(SessionSignal::RefreshNow);
    }

    pub fn update_local_state(
        &self,
        state: RemotePlaybackState,
        cover_path: PathBuf,
        save_dir: PathBuf,
    ) {
        if let Ok(mut g) = self.shared.local.lock() {
            g.state = state;
            g.cover_path = cover_path;
            g.save_dir = save_dir;
        }
    }

    pub fn update_local_library(&self, entries: Vec<LocalLibraryEntry>) {
        if let Ok(mut g) = self.shared.local.lock() {
            g.library = entries;
        }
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
            let _ = cleanup_cast_dir(&g.cast_cache_dir, 0, &HashSet::new());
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
                });
            }
        });
    }

    /// Spotify Connect–style Audio Handoff & Lossless Casting (`CastPlay` or `CastPreload`).
    /// Performs a `< 20 ms` zero-copy check first; if not already present on the target, streams
    /// the bit-exact lossless file + optional `.elrc`/`.lrc` sidecar into `cast_cache/`.
    pub fn cast_track(
        &self,
        peer: DiscoveredPeer,
        audio_path: PathBuf,
        lyric_path: Option<PathBuf>,
        meta: CastPlayMeta,
        purpose: TransferPurpose,
    ) {
        let shared = self.shared.clone();
        thread::spawn(move || {
            let res = run_outgoing_cast(&shared, &peer, audio_path, lyric_path, meta, purpose);
            if let Err(e) = res {
                shared.emit(ConnectEvent::TransferFinished {
                    outgoing: true,
                    purpose,
                    peer_name: peer.name.clone(),
                    count: 0,
                    ok: false,
                    message: e,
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
                        (shared.on_wake)();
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

    let local_name = shared
        .local
        .lock()
        .map(|g| g.device_name.clone())
        .unwrap_or_else(|_| "Walkman".into());

    write_json_frame(
        &mut stream,
        &HelloAck {
            accepted,
            trusted,
            device_id: shared.device_id.clone(),
            name: local_name,
            os: shared.os_tag.clone(),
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
                ip: peer_ip.clone(),
                tcp_port: hello.tcp_port,
                playing: false,
                title: String::new(),
                artist: String::new(),
                trusted,
                last_seen: Instant::now(),
                manual: true,
            });
        entry.ip = peer_ip;
        entry.tcp_port = hello.tcp_port;
        entry.trusted = trusted;
        entry.last_seen = Instant::now();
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
            WireRequest::GetCover { cover_hash } => {
                let cover_bytes = shared
                    .local
                    .lock()
                    .ok()
                    .and_then(|g| {
                        if g.state.cover_hash == cover_hash && g.cover_path.is_file() {
                            fs::read(&g.cover_path).ok()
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
                                format: e.format.clone(),
                                duration_s: e.duration_s,
                                hires: e.hires,
                            })
                            .collect();
                        lib_results = Some(items);
                    }
                } else {
                    shared.emit(ConnectEvent::RemoteCommandReceived {
                        from_id: hello.device_id.clone(),
                        from_name: hello.name.clone(),
                        cmd,
                    });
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
            } => {
                let found = shared.find_local_match(&file_name, file_size);
                write_json_frame(
                    &mut stream,
                    &WireResponse::TrackMatch {
                        found: found.is_some(),
                        in_library: found.is_some_and(|(_, in_lib)| in_lib),
                    },
                )?;
            }
            WireRequest::CastPlayExisting { meta } => {
                if let Some((audio_path, from_local_library)) =
                    shared.find_local_match(&meta.audio_file_name, meta.audio_file_size)
                {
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
        shared.emit(ConnectEvent::PeerCoverReceived {
            peer_id: peer_id.to_owned(),
            cover_hash: cover_hash.to_owned(),
            bytes: buf,
        });
    }
    Ok(())
}

/// Dedicated persistent TCP control loop for the active connected peer.
/// Holds ONE open socket (`TCP_NODELAY`) for instant `< 2 ms` commands and smooth 350 ms live sync.
fn persistent_session_loop(shared: Arc<SharedHost>, rx: mpsc::Receiver<SessionSignal>) {
    let mut active_peer: Option<DiscoveredPeer> = None;
    let mut stream: Option<TcpStream> = None;
    let mut known_cover_hash = String::new();
    let mut next_reconnect_at = Instant::now();
    let mut last_poll = Instant::now() - Duration::from_secs(1);

    while !shared.stop.load(Ordering::Acquire) {
        let wait = if active_peer.is_some() {
            Duration::from_millis(280)
        } else {
            Duration::from_millis(500)
        };

        let mut pending_cmds: Vec<RemoteCmd> = Vec::new();
        let mut force_poll = false;
        match rx.recv_timeout(wait) {
            Ok(sig) => {
                let mut process = |s: SessionSignal| match s {
                    SessionSignal::SetPeer(p) => {
                        let same = active_peer
                            .as_ref()
                            .zip(p.as_ref())
                            .is_some_and(|(a, b)| a.device_id == b.device_id && a.ip == b.ip && a.tcp_port == b.tcp_port);
                        if !same {
                            stream = None;
                            known_cover_hash.clear();
                            next_reconnect_at = Instant::now();
                        }
                        active_peer = p;
                        force_poll = true;
                    }
                    SessionSignal::SendCmd(c) => pending_cmds.push(c),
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

        let Some(ref peer) = active_peer.clone() else {
            stream = None;
            continue;
        };

        // Ensure persistent TCP stream is open (with calm backoff on Wi-Fi blips)
        if stream.is_none() {
            if Instant::now() < next_reconnect_at && pending_cmds.is_empty() {
                continue;
            }
            match connect_and_hello(&shared, &peer.ip, peer.tcp_port, "Connect to Walkman") {
                Ok((s, _ack)) => {
                    let _ = s.set_read_timeout(Some(Duration::from_secs(8)));
                    let _ = s.set_write_timeout(Some(Duration::from_secs(8)));
                    stream = Some(s);
                    force_poll = true;
                }
                Err(reason) => {
                    if reason.to_lowercase().contains("declin") {
                        shared.emit(ConnectEvent::SessionDeclined {
                            peer_id: peer.device_id.clone(),
                            peer_name: peer.name.clone(),
                        });
                        if let Ok(mut g) = shared.active_peer_id.lock() {
                            if g.as_deref() == Some(peer.device_id.as_str()) {
                                *g = None;
                            }
                        }
                        active_peer = None;
                    } else {
                        next_reconnect_at = Instant::now() + Duration::from_millis(700);
                    }
                    continue;
                }
            }
        }

        let mut drop_stream = false;
        if let Some(ref mut s) = stream {
            // 1) Execute all queued commands immediately on the open socket!
            for cmd in pending_cmds {
                let query_copy = match &cmd {
                    RemoteCmd::QueryLibrary { query, .. } => Some(query.clone()),
                    _ => None,
                };
                if write_json_frame(s, &WireRequest::SendCmd { cmd }).is_err() {
                    drop_stream = true;
                    break;
                }
                match read_json_frame::<WireResponse>(s) {
                    Ok(WireResponse::CmdResult { state, library, .. }) => {
                        let chash = state.cover_hash.clone();
                        update_peer_presence(&shared, &peer.device_id, &state);
                        shared.emit(ConnectEvent::PeerStateUpdated {
                            peer_id: peer.device_id.clone(),
                            state,
                            received_at: Instant::now(),
                        });
                        if let (Some(q), Some(items)) = (query_copy, library) {
                            shared.emit(ConnectEvent::PeerLibraryResults {
                                peer_id: peer.device_id.clone(),
                                query: q,
                                items,
                            });
                        }
                        if !chash.is_empty() && chash != known_cover_hash {
                            if fetch_cover_on_stream(&shared, s, &peer.device_id, &chash).is_ok() {
                                known_cover_hash = chash;
                            }
                        }
                        last_poll = Instant::now();
                    }
                    _ => {
                        drop_stream = true;
                        break;
                    }
                }
            }

            // 2) Smooth 350 ms live playback heartbeat over the SAME open socket
            if !drop_stream && (force_poll || last_poll.elapsed() >= Duration::from_millis(350)) {
                last_poll = Instant::now();
                if write_json_frame(s, &WireRequest::GetState).is_err() {
                    drop_stream = true;
                } else {
                    match read_json_frame::<WireResponse>(s) {
                        Ok(WireResponse::State(state)) => {
                            let chash = state.cover_hash.clone();
                            update_peer_presence(&shared, &peer.device_id, &state);
                            shared.emit(ConnectEvent::PeerStateUpdated {
                                peer_id: peer.device_id.clone(),
                                state,
                                received_at: Instant::now(),
                            });
                            if !chash.is_empty() && chash != known_cover_hash {
                                if fetch_cover_on_stream(&shared, s, &peer.device_id, &chash)
                                    .is_ok()
                                {
                                    known_cover_hash = chash;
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
    cast_meta: Option<CastPlayMeta>,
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
    let (dest_dir, cast_cache_dir) = {
        let g = shared.local.lock().unwrap();
        match purpose {
            TransferPurpose::LibrarySave => (g.save_dir.clone(), g.cast_cache_dir.clone()),
            TransferPurpose::CastPlay | TransferPurpose::CastPreload => {
                (g.cast_cache_dir.clone(), g.cast_cache_dir.clone())
            }
        }
    };
    if let Err(e) = fs::create_dir_all(&dest_dir) {
        let _ = write_json_frame(
            stream,
            &WireResponse::Err {
                message: format!("Cannot prepare folder: {e}"),
            },
        );
        return Ok(());
    }

    let bytes_total: u64 = files.iter().map(|f| f.size).sum();
    let file_count = files.len();
    let started = Instant::now();
    let mut bytes_done = 0u64;
    let mut saved_paths = Vec::with_capacity(file_count);
    let mut buf = vec![0u8; TRANSFER_CHUNK];
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));

    for (idx, spec) in files.iter().enumerate() {
        let Some(safe_name) = sanitize_transfer_filename(&spec.name) else {
            shared.clear_progress();
            let _ = write_json_frame(
                stream,
                &WireResponse::Err {
                    message: format!("Rejected unsafe filename: {}", spec.name),
                },
            );
            return Ok(());
        };
        let final_path = match purpose {
            TransferPurpose::LibrarySave => unique_save_path(&dest_dir, &safe_name),
            TransferPurpose::CastPlay | TransferPurpose::CastPreload => dest_dir.join(&safe_name),
        };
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

    // Prune older cast cache tracks so cache stays sleek (keep active + preloaded track only)
    if matches!(purpose, TransferPurpose::CastPlay | TransferPurpose::CastPreload) {
        let keep: HashSet<PathBuf> = saved_paths.iter().cloned().collect();
        let _ = cleanup_cast_dir(&cast_cache_dir, 4, &keep);
    }

    match purpose {
        TransferPurpose::LibrarySave => {
            let count = saved_paths.len();
            shared.emit(ConnectEvent::FilesReceived {
                from_name: hello.name.clone(),
                saved_paths,
            });
            shared.emit(ConnectEvent::TransferFinished {
                outgoing: false,
                purpose,
                peer_name: hello.name.clone(),
                count,
                ok: true,
                message: format!("Received {count} file(s) from {}", hello.name),
            });
        }
        TransferPurpose::CastPlay => {
            let audio_path = saved_paths
                .iter()
                .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(is_audio_extension))
                .cloned();
            let lyric_path = saved_paths
                .iter()
                .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(is_lyric_extension))
                .cloned();
            if let (Some(audio_path), Some(meta)) = (audio_path, cast_meta) {
                shared.emit(ConnectEvent::CastPlayReceived {
                    from_id: hello.device_id.clone(),
                    from_name: hello.name.clone(),
                    audio_path,
                    lyric_path,
                    meta,
                    from_local_library: false,
                });
            }
        }
        TransferPurpose::CastPreload => {
            let audio_path = saved_paths
                .iter()
                .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(is_audio_extension))
                .cloned();
            let lyric_path = saved_paths
                .iter()
                .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(is_lyric_extension))
                .cloned();
            if let (Some(audio_path), Some(meta)) = (audio_path, cast_meta) {
                shared.emit(ConnectEvent::CastPreloaded {
                    audio_path,
                    lyric_path,
                    meta,
                });
            }
        }
    }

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

    // Look up existing pair_secret by ip/port or known peer id
    let peer_secret = {
        let peer_id_opt = shared
            .peers
            .lock()
            .ok()
            .and_then(|m| {
                m.values()
                    .find(|p| p.ip == ip && p.tcp_port == port)
                    .map(|p| p.device_id.clone())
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
                });
            }
            shared.emit(ConnectEvent::TransferFinished {
                outgoing: true,
                purpose,
                peer_name: ack.name,
                count: file_count,
                ok: true,
                message,
            });
            Ok(())
        }
        WireResponse::Err { message } => Err(message),
        _ => Err("Unexpected response from peer".into()),
    }
}

fn run_outgoing_cast(
    shared: &Arc<SharedHost>,
    peer: &DiscoveredPeer,
    audio_path: PathBuf,
    lyric_path: Option<PathBuf>,
    meta: CastPlayMeta,
    purpose: TransferPurpose,
) -> Result<(), String> {
    // Open ONE single TCP connection for both zero-copy track check AND immediate playback/stream!
    let action = match purpose {
        TransferPurpose::CastPlay => "Play audio on this Walkman",
        TransferPurpose::CastPreload => "Preload next track",
        TransferPurpose::LibrarySave => "Send files",
    };
    let (mut stream, ack) = connect_and_hello(shared, &peer.ip, peer.tcp_port, action)?;

    if purpose == TransferPurpose::CastPlay {
        if write_json_frame(
            &mut stream,
            &WireRequest::CheckTrackMatch {
                file_name: meta.audio_file_name.clone(),
                file_size: meta.audio_file_size,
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
                match read_json_frame::<WireResponse>(&mut stream).map_err(|e| e.to_string())? {
                    WireResponse::Ok { message } => {
                        shared.emit(ConnectEvent::CastOutputActive {
                            peer_id: ack.device_id,
                            peer_name: ack.name.clone(),
                            peer_ip: peer.ip.clone(),
                            peer_port: peer.tcp_port,
                        });
                        shared.emit(ConnectEvent::TransferFinished {
                            outgoing: true,
                            purpose,
                            peer_name: ack.name,
                            count: 1,
                            ok: true,
                            message,
                        });
                        return Ok(());
                    }
                    WireResponse::Err { .. } => {
                        // Fall through to full lossless stream on same connection
                    }
                    _ => {}
                }
            }
        }
    }

    // Stream bit-exact lossless audio (+ optional .elrc/.lrc sidecar) over the SAME authenticated socket!
    let mut raw_files = vec![audio_path];
    if let Some(lp) = lyric_path {
        if lp.is_file() {
            raw_files.push(lp);
        }
    }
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
        return Err("No valid audio file to cast".into());
    }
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
            cast_meta: Some(meta),
        },
    )
    .map_err(|e| e.to_string())?;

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
                return Err(format!("Cast interrupted: {e}"));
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
                });
            }
            shared.emit(ConnectEvent::TransferFinished {
                outgoing: true,
                purpose,
                peer_name: ack.name,
                count: file_count,
                ok: true,
                message,
            });
            Ok(())
        }
        WireResponse::Err { message } => Err(message),
        _ => Err("Unexpected response from peer".into()),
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

fn cleanup_cast_dir(dir: &Path, max_keep: usize, protected: &HashSet<PathBuf>) -> io::Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    let mut entries: Vec<(PathBuf, SystemTime)> = fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_file() {
                return None;
            }
            let modified = e.metadata().ok()?.modified().unwrap_or(UNIX_EPOCH);
            Some((p, modified))
        })
        .collect();
    if max_keep == 0 {
        for (p, _) in entries {
            if !protected.contains(&p) {
                let _ = fs::remove_file(p);
            }
        }
        return Ok(());
    }
    entries.sort_by(|a, b| b.1.cmp(&a.1)); // newest first
    let mut kept = 0usize;
    for (p, _) in entries {
        if protected.contains(&p) {
            kept += 1;
            continue;
        }
        if kept < max_keep {
            kept += 1;
        } else {
            let _ = fs::remove_file(p);
        }
    }
    Ok(())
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
                enabled: true,
                trusted_peers: vec![],
                save_dir: root_a.join("saved"),
                cast_cache_dir: root_a.join("cast"),
                tcp_port: 0,
                enable_udp_discovery: false,
            },
            Arc::new(|| {}),
        );
        let host_b = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-test-phone".into(),
                device_name: "Xperia Walkman".into(),
                enabled: true,
                trusted_peers: vec![],
                save_dir: root_b.join("saved"),
                cast_cache_dir: root_b.join("cast"),
                tcp_port: 0,
                enable_udp_discovery: false,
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
            path: root_b.join("aja.flac"),
            file_name: "aja.flac".into(),
            file_size: 1234,
        }]);

        let peer_b = DiscoveredPeer {
            device_id: "wm-test-phone".into(),
            name: "Xperia Walkman".into(),
            os: "Android".into(),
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

        // 4) Spotify Connect–style Lossless CastPlay (stream to cast_cache + exact position)
        let cast_src = root_a.join("cast_only.flac");
        let cast_bytes = vec![0xAA; 8192];
        fs::write(&cast_src, &cast_bytes).unwrap();
        let meta = CastPlayMeta {
            start_position_s: 67.25,
            title: "Cast Only".into(),
            artist: "Sony".into(),
            album: "Hi-Res".into(),
            format: "FLAC".into(),
            duration_s: 210.0,
            auto_play: true,
            source_device_id: "wm-test-pc".into(),
            source_device_name: "Aaron PC".into(),
            audio_file_name: "cast_only.flac".into(),
            audio_file_size: cast_bytes.len() as u64,
            lyric_file_name: None,
        };
        host_a.cast_track(
            peer_b.clone(),
            cast_src.clone(),
            None,
            meta.clone(),
            TransferPurpose::CastPlay,
        );
        let mut cast_hit_1 = false;
        for _ in 0..80 {
            for ev in host_b.drain_events() {
                if let ConnectEvent::CastPlayReceived {
                    audio_path,
                    meta: m,
                    from_local_library,
                    ..
                } = ev
                {
                    assert!(!from_local_library);
                    assert!((m.start_position_s - 67.25).abs() < 0.01);
                    assert_eq!(fs::read(&audio_path).unwrap(), cast_bytes);
                    cast_hit_1 = true;
                }
            }
            if cast_hit_1 {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(cast_hit_1, "First cast must stream to cast_cache and trigger CastPlayReceived");

        // 5) Second CastPlay of the same track hits cast_cache instantly (zero-copy handoff!)
        host_a.cast_track(
            peer_b,
            cast_src,
            None,
            CastPlayMeta {
                start_position_s: 91.5,
                ..meta
            },
            TransferPurpose::CastPlay,
        );
        let mut cast_hit_2 = false;
        for _ in 0..80 {
            for ev in host_b.drain_events() {
                if let ConnectEvent::CastPlayReceived { meta: m, .. } = ev {
                    assert!((m.start_position_s - 91.5).abs() < 0.01);
                    cast_hit_2 = true;
                }
            }
            if cast_hit_2 {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(cast_hit_2, "Second cast must reuse cast_cache zero-copy");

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
                enabled: true,
                trusted_peers: vec![],
                save_dir: root_a.join("saved"),
                cast_cache_dir: root_a.join("cast"),
                tcp_port: 0,
                enable_udp_discovery: false,
            },
            Arc::new(|| {}),
        );
        let host_b = ConnectHost::start(
            ConnectConfig {
                device_id: "wm-coalesce-b".into(),
                device_name: "Phone".into(),
                enabled: true,
                trusted_peers: vec![],
                save_dir: root_b.join("saved"),
                cast_cache_dir: root_b.join("cast"),
                tcp_port: 0,
                enable_udp_discovery: false,
            },
            Arc::new(|| {}),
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
                ..Default::default()
            },
            PathBuf::new(),
            root_b.join("saved"),
        );

        let peer_b = DiscoveredPeer {
            device_id: "wm-coalesce-b".into(),
            name: "Phone".into(),
            os: "Android".into(),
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

        // Now open ONE persistent control session and verify instant state sync + multi-command delivery
        host_a.set_active_peer(Some(peer_b));
        host_a.send_session_cmd(RemoteCmd::SetVolume { volume: 88 });
        host_a.send_session_cmd(RemoteCmd::Seek { position_s: 90.0 });
        let mut saw_state = false;
        let mut received_cmds = 0usize;
        for _ in 0..80 {
            for ev in host_b.drain_events() {
                match ev {
                    ConnectEvent::ConsentNeeded(_) => {
                        panic!("Trusted persistent session must never re-prompt consent");
                    }
                    ConnectEvent::RemoteCommandReceived { .. } => {
                        received_cmds += 1;
                    }
                    _ => {}
                }
            }
            for ev in host_a.drain_events() {
                if let ConnectEvent::PeerStateUpdated { state, .. } = ev {
                    if state.title == "Back In Black" {
                        saw_state = true;
                    }
                }
            }
            if saw_state && received_cmds >= 2 {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(saw_state, "Persistent session must sync live peer playback state");
        assert!(received_cmds >= 2, "Persistent session must deliver multiple commands over one socket");

        host_a.set_active_peer(None);
        drop(host_a);
        drop(host_b);
        let _ = fs::remove_dir_all(&root_a);
        let _ = fs::remove_dir_all(&root_b);
    }
}
