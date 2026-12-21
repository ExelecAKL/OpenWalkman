//! Real-time Sony MDR (v1 & v2) headset session over Bluetooth RFCOMM (Windows & Android).
//! Supports persistent live NTFY push (instant physical button & multi-device sync),
//! capability-driven fast initial sync (`CONNECT_GET_SUPPORT_FUNCTION`), optimistic setting
//! writes across all supported Sony headsets, and Sony Sound Connect's Noise Canceling Optimizer.

use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows_sys::{
    core::GUID,
    Win32::{Devices::Bluetooth::*, Networking::WinSock::*},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OptCapability {
    V2PersonalBarometric,
    V2Personal,
    V2Barometric,
    V1 { personal: bool, barometric: bool },
}

impl OptCapability {
    pub fn mode_byte(self) -> u8 {
        match self {
            Self::V2PersonalBarometric => 0x00,
            Self::V2Personal => 0x01,
            Self::V2Barometric => 0x02,
            Self::V1 { .. } => 0x01,
        }
    }

    pub fn supports_personal(self) -> bool {
        match self {
            Self::V2PersonalBarometric | Self::V2Personal => true,
            Self::V2Barometric => false,
            Self::V1 { personal, .. } => personal,
        }
    }

    pub fn supports_barometric(self) -> bool {
        match self {
            Self::V2PersonalBarometric | Self::V2Barometric => true,
            Self::V2Personal => false,
            Self::V1 { barometric, .. } => barometric,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OptimizerStatus {
    Idle,
    InProgressPersonal,
    InProgressBarometric,
    Optimizing,
    OptimizerEnd,
}

impl OptimizerStatus {
    pub fn from_byte(b: u8) -> Option<Self> {
        match b {
            0x00 => Some(Self::Idle),
            0x01 => Some(Self::InProgressPersonal),
            0x02 => Some(Self::InProgressBarometric),
            0x10 => Some(Self::Optimizing),
            0x11 => Some(Self::OptimizerEnd),
            _ => None,
        }
    }

    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::InProgressPersonal | Self::InProgressBarometric | Self::Optimizing
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NcOptimizerInfo {
    pub capability: OptCapability,
    pub enabled: bool,
    pub status: OptimizerStatus,
    pub personal_measured: Option<bool>,
    pub barometric_atm: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct Headset {
    pub model: String,
    pub color: u8,
    #[allow(dead_code)]
    address: u64,
    pub battery: String,
    pub single_battery_only: bool,
    pub dsee: Option<bool>,
    pub quality: Option<bool>,
    pub touch: Option<bool>,
    pub multipoint: Option<bool>,
    pub auto_off: Option<bool>,
    pub codec: Option<&'static str>,
    pub effect: Option<(&'static str, u8)>,
    pub cradle: Option<u8>,
    pub speak: Option<bool>,
    pub wear: Option<bool>,
    pub noise: Option<Noise>,
    pub optimizer: Option<NcOptimizerInfo>,
    pub ncasm_kind: u8,
    pub amb_voice: u8,
    pub amb_level: u8,
    pub quality_kind: u8,
    pub dsee_kind: u8,
    pub speak_kind: u8,
    pub auto_off_kind: u8,
}

fn model_is_tws(model: &str) -> bool {
    let u = model.to_ascii_uppercase();
    u.starts_with("WF-")
        || u.starts_with("WF ")
        || u.contains("LINKBUDS")
        || u.contains("INZONE BUDS")
}

fn model_is_single_battery_headset(model: &str) -> bool {
    let u = model.to_ascii_uppercase();
    !model_is_tws(model)
        && (u.starts_with("WH-")
            || u.starts_with("MDR-")
            || u.starts_with("WI-")
            || u.contains("ULT WEAR")
            || u.starts_with("INZONE"))
}

impl Headset {
    fn blank(model: String, address: u64) -> Self {
        let single_battery_only = model_is_single_battery_headset(&model);
        Self {
            model,
            color: 0,
            address,
            battery: String::new(),
            single_battery_only,
            dsee: None,
            quality: None,
            touch: None,
            multipoint: None,
            auto_off: None,
            codec: None,
            effect: None,
            cradle: None,
            speak: None,
            wear: None,
            noise: None,
            optimizer: None,
            ncasm_kind: 0x17,
            amb_voice: 0,
            amb_level: 12,
            quality_kind: 0x00,
            dsee_kind: 0x01,
            speak_kind: 0x02,
            auto_off_kind: 0x05,
        }
    }

    /// True for newer Sony flagship models (WH-1000XM5 / WH-1000XM6 / WF-1000XM5)
    /// that use continuous hardware Auto NC Optimizer instead of manual `OPT` triggers.
    pub fn has_auto_nc_optimizer(&self) -> bool {
        if self.optimizer.is_some() || self.noise.is_none() {
            return false;
        }
        let u = self.model.to_ascii_uppercase();
        u.contains("WH-1000XM5") || u.contains("WH-1000XM6") || u.contains("WF-1000XM5")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Noise {
    Cancel,
    Ambient,
    Off,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Setting {
    Dsee(bool),
    Quality(bool),
    Touch(bool),
    Multipoint(bool),
    AutoOff(bool),
    Speak(bool),
    Wear(bool),
    Noise(Noise),
}

impl Setting {
    pub fn apply_optimistic(self, h: &mut Headset) {
        match self {
            Self::Dsee(x) if h.dsee.is_some() => h.dsee = Some(x),
            Self::Quality(x) if h.quality.is_some() => h.quality = Some(x),
            Self::Touch(x) if h.touch.is_some() => h.touch = Some(x),
            Self::Multipoint(x) if h.multipoint.is_some() => h.multipoint = Some(x),
            Self::AutoOff(x) if h.auto_off.is_some() => h.auto_off = Some(x),
            Self::Speak(x) if h.speak.is_some() => h.speak = Some(x),
            Self::Wear(x) if h.wear.is_some() => h.wear = Some(x),
            Self::Noise(x) if h.noise.is_some() => h.noise = Some(x),
            _ => {}
        }
    }

    fn read_query(self, h: &Headset) -> [u8; 2] {
        match self {
            Self::Dsee(_) => [0xe6, h.dsee_kind],
            Self::Quality(_) => [0xe6, h.quality_kind],
            Self::Touch(_) => [0xd6, 0xd1],
            Self::Multipoint(_) => [0xd6, 0xd2],
            Self::AutoOff(_) => [0x26, h.auto_off_kind],
            Self::Speak(_) => [0xf6, h.speak_kind],
            Self::Wear(_) => [0xf6, 0x01],
            Self::Noise(_) => [0x66, h.ncasm_kind],
        }
    }

    fn message(self, h: &Headset) -> Result<Vec<u8>, String> {
        Ok(match self {
            Self::Dsee(enabled) if h.dsee.is_some() => vec![0xe8, h.dsee_kind, enabled as u8],
            Self::Quality(hq) if h.quality.is_some() => {
                vec![0xe8, h.quality_kind, (!hq) as u8]
            }
            Self::Touch(on) if h.touch.is_some() => vec![0xd8, 0xd1, 0, (!on) as u8],
            Self::Multipoint(on) if h.multipoint.is_some() => vec![0xd8, 0xd2, 0, (!on) as u8],
            Self::AutoOff(on) if h.auto_off.is_some() => {
                if h.auto_off_kind == 4 {
                    vec![0x28, 4, if on { 0x00 } else { 0x11 }, 0]
                } else {
                    vec![0x28, 5, if on { 0x10 } else { 0x11 }, 0]
                }
            }
            Self::Speak(on) if h.speak.is_some() => {
                vec![0xf8, h.speak_kind, (!on) as u8, (!on) as u8]
            }
            Self::Wear(on) if h.wear.is_some() => vec![0xf8, 1, (!on) as u8],
            Self::Noise(n) if h.noise.is_some() => {
                let lvl = if n == Noise::Ambient {
                    if h.amb_level == 0 {
                        12
                    } else {
                        h.amb_level.min(20)
                    }
                } else {
                    0
                };
                if h.ncasm_kind == 0x02 {
                    // MDR v1 NCASM_SET_PARAM (WH-1000XM3 / WH-1000XM2 / WI-1000X)
                    let effect = (n != Noise::Off) as u8;
                    let nc_val = if n == Noise::Cancel { 2 } else { 0 };
                    vec![
                        0x68,
                        0x02,
                        effect,
                        2,
                        nc_val,
                        2,
                        h.amb_voice.min(1),
                        lvl,
                    ]
                } else {
                    vec![
                        0x68,
                        h.ncasm_kind,
                        1,
                        (n != Noise::Off) as u8,
                        (n == Noise::Ambient) as u8,
                        if n == Noise::Ambient {
                            h.amb_voice.min(1)
                        } else {
                            0
                        },
                        lvl,
                    ]
                }
            }
            _ => return Err("Setting unavailable on this headset".into()),
        })
    }

    pub fn matches(self, h: &Headset) -> bool {
        match self {
            Self::Touch(x) => h.touch == Some(x),
            Self::Multipoint(x) => h.multipoint == Some(x),
            Self::AutoOff(x) => h.auto_off == Some(x),
            Self::Dsee(x) => h.dsee == Some(x),
            Self::Quality(x) => h.quality == Some(x),
            Self::Wear(x) => h.wear == Some(x),
            Self::Speak(x) => h.speak == Some(x),
            Self::Noise(x) => h.noise == Some(x),
        }
    }
}

/// Verified Sony MDR `OPT_SET_STATUS` (`0x84`) payload (`0x01` = START, `0x00` = CANCEL).
pub fn build_opt_set_status(cap: OptCapability, start: bool) -> [u8; 4] {
    [0x84, cap.mode_byte(), 0x00, u8::from(start)]
}

#[derive(Clone, Debug)]
pub enum OptEvent {
    Phase(OptimizerStatus),
    Measured {
        personal: Option<bool>,
        barometric_atm: Option<f32>,
    },
    Completed(Headset),
    Cancelled,
    Error(String),
}

#[derive(Clone, Debug)]
pub enum SessionCmd {
    SetEndpoint(String),
    Set(Setting),
    StartOpt,
    CancelOpt,
    Refresh,
    Close,
}

#[derive(Clone, Debug)]
pub enum SessionEvent {
    State(Headset),
    WriteFailed {
        headset: Headset,
        reason: String,
    },
    Opt(OptEvent),
    Disconnected(#[allow(dead_code)] String),
}

pub struct HeadsetSession {
    tx: Sender<SessionCmd>,
    rx: Receiver<SessionEvent>,
    endpoint: String,
}

impl HeadsetSession {
    pub fn start(endpoint: String, repaint: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        let initial_ep = endpoint.clone();
        let _ = thread::Builder::new()
            .name("wm-headset-live".into())
            .spawn(move || run_session_worker(initial_ep, cmd_rx, ev_tx, repaint));
        Self {
            tx: cmd_tx,
            rx: ev_rx,
            endpoint,
        }
    }

    pub fn set_endpoint(&mut self, endpoint: String) {
        if self.endpoint != endpoint {
            self.endpoint = endpoint.clone();
            let _ = self.tx.send(SessionCmd::SetEndpoint(endpoint));
        }
    }

    pub fn send_set(&self, setting: Setting) {
        let _ = self.tx.send(SessionCmd::Set(setting));
    }

    pub fn start_optimizer(&self) {
        let _ = self.tx.send(SessionCmd::StartOpt);
    }

    pub fn cancel_optimizer(&self) {
        let _ = self.tx.send(SessionCmd::CancelOpt);
    }

    pub fn refresh(&self) {
        let _ = self.tx.send(SessionCmd::Refresh);
    }

    pub fn try_recv(&self) -> Option<SessionEvent> {
        self.rx.try_recv().ok()
    }
}

impl Drop for HeadsetSession {
    fn drop(&mut self) {
        let _ = self.tx.send(SessionCmd::Close);
    }
}

#[cfg(target_os = "android")]
use crate::android_bt::{connect_headset, linked};

#[cfg(windows)]
fn linked(endpoint: &str) -> Result<(String, u64), String> {
    let search = BLUETOOTH_DEVICE_SEARCH_PARAMS {
        dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
        fReturnConnected: 1,
        ..Default::default()
    };
    let mut d = BLUETOOTH_DEVICE_INFO {
        dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
        ..Default::default()
    };
    let mut hits = Vec::new();
    // Windows fills one fixed-size record on each successful iteration.
    unsafe {
        let find = BluetoothFindFirstDevice(&search, &mut d);
        if !find.is_null() {
            loop {
                let name = String::from_utf16_lossy(
                    &d.szName[..d
                        .szName
                        .iter()
                        .position(|&v| v == 0)
                        .unwrap_or(d.szName.len())],
                )
                .to_ascii_uppercase();
                let is_sony = name.starts_with("WH-")
                    || name.starts_with("WF-")
                    || name.starts_with("WI-")
                    || name.starts_with("MDR-")
                    || name.starts_with("LINKBUDS")
                    || name.starts_with("ULT WEAR")
                    || name.starts_with("INZONE");
                if d.fConnected != 0
                    && d.fAuthenticated != 0
                    && is_sony
                    && endpoint.to_ascii_uppercase().contains(&name)
                {
                    hits.push((name, d.Address.Anonymous.ullLong))
                }
                if BluetoothFindNextDevice(find, &mut d) == 0 {
                    break;
                }
            }
            BluetoothFindDeviceClose(find);
        }
    }
    hits.sort();
    hits.dedup();
    if hits.len() != 1 {
        return Err(String::new());
    }
    Ok(hits.remove(0))
}

#[cfg(windows)]
fn connect_headset(addr: u64) -> Result<std::net::TcpStream, String> {
    use std::os::windows::io::FromRawSocket;
    let services = [
        0x956c7b26_d49a_4ba8_b03f_b17d393cb6e2,
        0x96cc203e_5068_46ad_b32d_e316f5e069ba,
    ];
    for id in services {
        let sa = SOCKADDR_BTH {
            addressFamily: AF_BTH,
            btAddr: addr,
            serviceClassId: GUID::from_u128(id),
            port: u32::MAX,
        };
        unsafe {
            let raw = socket(AF_BTH as i32, SOCK_STREAM, BTHPROTO_RFCOMM as i32);
            if raw == INVALID_SOCKET {
                continue;
            }
            let stream = std::net::TcpStream::from_raw_socket(raw as _);
            if connect(
                raw,
                (&sa as *const SOCKADDR_BTH).cast(),
                std::mem::size_of_val(&sa) as i32,
            ) == 0
            {
                let timeout = Some(Duration::from_millis(450));
                stream
                    .set_read_timeout(timeout)
                    .and_then(|_| stream.set_write_timeout(Some(Duration::from_millis(1200))))
                    .map_err(|e| e.to_string())?;
                return Ok(stream);
            }
        }
    }
    Err("Cannot open Sony controls. Close other headset control apps and retry.".into())
}

trait RfcommStream: Read + Write {
    fn set_timeout(&mut self, timeout: Duration);
}

#[cfg(windows)]
impl RfcommStream for std::net::TcpStream {
    fn set_timeout(&mut self, timeout: Duration) {
        let _ = self.set_read_timeout(Some(timeout));
    }
}

#[cfg(target_os = "android")]
impl RfcommStream for crate::android_bt::Link {
    fn set_timeout(&mut self, timeout: Duration) {
        let _ = self.set_read_timeout(Some(timeout));
    }
}

const DATA: u8 = 0x0c;
const DATA_NO2: u8 = 0x0e;
const ACK: u8 = 1;

fn packet(kind: u8, seq: u8, body: &[u8]) -> Vec<u8> {
    let mut p = vec![0x3e];
    let mut sum = 0u8;
    let mut put = |b: u8| {
        if (0x3c..=0x3e).contains(&b) {
            p.extend([0x3d, b ^ 0x10])
        } else {
            p.push(b)
        }
    };
    for v in [kind, seq]
        .into_iter()
        .chain((body.len() as u32).to_be_bytes())
        .chain(body.iter().copied())
    {
        sum = sum.wrapping_add(v);
        put(v)
    }
    put(sum);
    p.push(0x3c);
    p
}

struct PacketLink<S> {
    stream: S,
    buf: VecDeque<u8>,
    seq: u8,
}

impl<S: Read + Write> PacketLink<S> {
    fn new(stream: S) -> Self {
        Self {
            stream,
            buf: VecDeque::with_capacity(512),
            seq: 0,
        }
    }

    fn next_byte(&mut self) -> io::Result<u8> {
        if let Some(b) = self.buf.pop_front() {
            return Ok(b);
        }
        let mut tmp = [0u8; 256];
        let n = self.stream.read(&mut tmp)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.buf.extend(&tmp[1..n]);
        Ok(tmp[0])
    }

    fn read_packet(&mut self) -> io::Result<(u8, u8, Vec<u8>)> {
        let mut frame = vec![];
        let mut escape = false;
        let mut started = false;
        for _ in 0..8192 {
            let b = self.next_byte()?;
            match b {
                0x3e => {
                    started = true;
                    frame.clear();
                    escape = false;
                }
                _ if !started => continue,
                0x3c => {
                    if !escape && frame.len() >= 7 && frame[1] <= 1 {
                        let check = frame.pop().unwrap();
                        let len = u32::from_be_bytes(frame[2..6].try_into().unwrap()) as usize;
                        if len == frame.len() - 6
                            && frame.iter().copied().fold(0u8, u8::wrapping_add) == check
                        {
                            return Ok((frame[0], frame[1], frame[6..].to_vec()));
                        }
                    }
                    break;
                }
                0x3d if !escape => escape = true,
                v if escape && (0x2c..=0x2e).contains(&v) => {
                    frame.push(v ^ 0x10);
                    escape = false;
                }
                _ if escape => break,
                v => frame.push(v),
            }
        }
        Err(io::ErrorKind::InvalidData.into())
    }

    fn send_ack(&mut self, incoming_seq: u8) -> io::Result<()> {
        self.stream.write_all(&packet(ACK, 1 - incoming_seq, &[]))
    }

    fn send_data(&mut self, body: &[u8]) -> io::Result<u8> {
        let s = self.seq;
        self.seq = 1 - self.seq;
        self.stream.write_all(&packet(DATA, s, body))?;
        Ok(s)
    }

    fn exchange_query(
        &mut self,
        body: &[u8],
        h: &mut Headset,
        timeout: Duration,
    ) -> io::Result<Vec<u8>> {
        let _seq = self.send_data(body)?;
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            match self.read_packet() {
                Ok((kind, n, v)) => {
                    // Always ACK MDR Table 2 (DATA_NO2 = 0x0e) so RFCOMM never stalls,
                    // but NEVER parse Table 2 payloads as Table 1 commands (e.g. Table 2
                    // POWER_NTFY_STATUS 0x25/0x01 is CARING_CHARGE, not L/R battery!).
                    if kind == DATA_NO2 {
                        let _ = self.send_ack(n);
                        continue;
                    }
                    if kind != DATA {
                        continue;
                    }
                    let _ = self.send_ack(n);
                    if v.starts_with(&[body[0].wrapping_add(1), body[1]]) {
                        return Ok(v);
                    }
                    // Also harvest any unsolicited Table 1 NTFY packet arriving mid-query!
                    h.accept_frame(kind, &v);
                }
                Err(e) if is_timeout(&e) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    fn send_and_wait_ack(
        &mut self,
        body: &[u8],
        h: &mut Headset,
        timeout: Duration,
    ) -> io::Result<bool> {
        let sent_seq = self.send_data(body)?;
        let deadline = Instant::now() + timeout;
        let mut acked = false;
        while Instant::now() < deadline {
            match self.read_packet() {
                Ok((kind, n, v)) => {
                    if kind == ACK && n == 1 - sent_seq {
                        acked = true;
                        // Return immediately if we have no buffered NTFY waiting behind the ACK
                        if self.buf.is_empty() {
                            return Ok(true);
                        }
                        continue;
                    }
                    if kind == DATA_NO2 {
                        let _ = self.send_ack(n);
                        if acked && self.buf.is_empty() {
                            return Ok(true);
                        }
                        continue;
                    }
                    if kind == DATA {
                        let _ = self.send_ack(n);
                        h.accept_frame(kind, &v);
                        if acked && self.buf.is_empty() {
                            return Ok(true);
                        }
                    }
                }
                Err(e) if is_timeout(&e) => {
                    if acked {
                        return Ok(true);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(acked)
    }
}

fn is_timeout(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

#[cfg(test)]
fn read_packet(s: &mut impl Read) -> io::Result<(u8, u8, Vec<u8>)> {
    let mut link = PacketLink::new(DummyRw(s));
    link.read_packet()
}

#[cfg(test)]
struct DummyRw<'a, R: Read>(&'a mut R);
#[cfg(test)]
impl<R: Read> Read for DummyRw<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}
#[cfg(test)]
impl<R: Read> Write for DummyRw<'_, R> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn decode_barometric(b: u8) -> Option<f32> {
    if (7..=10).contains(&b) {
        Some(b as f32 / 10.0)
    } else {
        None
    }
}

impl Headset {
    /// Parses only MDR Table 1 (`DATA = 0x0c`) frames; ignores MDR Table 2 (`DATA_NO2 = 0x0e`)
    /// so colliding command IDs (e.g. Table 2 `0x25/0x01` Caring Charge) never corrupt Table 1 state.
    pub fn accept_frame(&mut self, kind: u8, msg: &[u8]) -> bool {
        if kind != DATA {
            return false;
        }
        self.accept(msg)
    }

    pub fn accept(&mut self, msg: &[u8]) -> bool {
        match *msg {
            [0x05, 3, _series, color] => {
                self.color = color;
                true
            }
            // Table 1 Single Battery: legacy BATTERY (0x00, 4B) & BATTERY_WITH_THRESHOLD (0x08, 5B)
            // Verified against Sony Sound Connect v13.4 jn0.a0.a (4B) & jn0.c0.a (5B, thr <= 100).
            [0x23 | 0x25, 0x00, p, chg] if p <= 100 && chg <= 3 => {
                if (1..=100).contains(&p) || (p == 0 && chg == 1) {
                    self.battery = format!("{p}%");
                    true
                } else {
                    false
                }
            }
            [0x23 | 0x25, 0x08, p, chg, thr] if p <= 100 && chg <= 3 && thr <= 100 => {
                if (1..=100).contains(&p) || (p == 0 && chg == 1) {
                    self.battery = format!("{p}%");
                    true
                } else {
                    false
                }
            }
            // Table 1 TWS Left/Right Battery: legacy (0x01, 6B) & WITH_THRESHOLD (0x09, 8B)
            // Verified against Sony Sound Connect v13.4 jn0.h0.a (6B) & jn0.i0.b (8B, l/r thr <= 100).
            [0x23 | 0x25, 0x01, l, l_chg, r, r_chg]
                if !self.single_battery_only
                    && l <= 100
                    && r <= 100
                    && l_chg <= 3
                    && r_chg <= 3 =>
            {
                let l_ok = (1..=100).contains(&l) || (l == 0 && l_chg == 1);
                let r_ok = (1..=100).contains(&r) || (r == 0 && r_chg == 1);
                match (l_ok, r_ok) {
                    (true, true) => {
                        self.battery = format!("L {l}%    R {r}%");
                        true
                    }
                    (true, false) => {
                        self.battery = format!("L {l}%");
                        true
                    }
                    (false, true) => {
                        self.battery = format!("R {r}%");
                        true
                    }
                    (false, false) => false,
                }
            }
            [0x23 | 0x25, 0x09, l, l_chg, r, r_chg, l_thr, r_thr]
                if !self.single_battery_only
                    && l <= 100
                    && r <= 100
                    && l_chg <= 3
                    && r_chg <= 3
                    && l_thr <= 100
                    && r_thr <= 100 =>
            {
                let l_ok = (1..=100).contains(&l) || (l == 0 && l_chg == 1);
                let r_ok = (1..=100).contains(&r) || (r == 0 && r_chg == 1);
                match (l_ok, r_ok) {
                    (true, true) => {
                        self.battery = format!("L {l}%    R {r}%");
                        true
                    }
                    (true, false) => {
                        self.battery = format!("L {l}%");
                        true
                    }
                    (false, true) => {
                        self.battery = format!("R {r}%");
                        true
                    }
                    (false, false) => false,
                }
            }
            // Table 1 TWS Cradle/Case Battery: legacy (0x02, 4B) & WITH_THRESHOLD (0x0a, 5B)
            // Verified against Sony Sound Connect v13.4 jn0.e0 (4B) & jn0.f0 (5B, thr <= 100).
            [0x23 | 0x25, 0x02, v, chg] if !self.single_battery_only && v <= 100 && chg <= 3 => {
                if (1..=100).contains(&v) || (v == 0 && chg == 1) {
                    self.cradle = Some(v);
                } else {
                    self.cradle = None;
                }
                true
            }
            [0x23 | 0x25, 0x0a, v, chg, thr]
                if !self.single_battery_only && v <= 100 && chg <= 3 && thr <= 100 =>
            {
                if (1..=100).contains(&v) || (v == 0 && chg == 1) {
                    self.cradle = Some(v);
                } else {
                    self.cradle = None;
                }
                true
            }
            [0x13 | 0x15, 2, v] => {
                self.codec = match v {
                    1 => Some("SBC"),
                    2 => Some("AAC"),
                    16 => Some("LDAC"),
                    32 => Some("aptX"),
                    33 => Some("aptX HD"),
                    48 => Some("LC3"),
                    _ => None,
                };
                true
            }
            [0x13 | 0x15, 3, t, state] if t < 4 && state < 3 => {
                self.effect = Some((
                    ["DSEE HX", "DSEE", "DSEE Extreme", "DSEE Ultimate"][t as usize],
                    state,
                ));
                true
            }
            [0xd7 | 0xd9, 0xd1, 0, v] if v <= 1 => {
                self.touch = Some(v == 0);
                true
            }
            [0xd7 | 0xd9, 0xd2, 0, v] if v <= 1 => {
                self.multipoint = Some(v == 0);
                true
            }
            [0x27 | 0x29, 5, v, 0] if v == 0x10 || v == 0x11 => {
                self.auto_off_kind = 5;
                self.auto_off = Some(v == 0x10);
                true
            }
            [0x27 | 0x29, 4, v, ..] if v <= 0x11 => {
                self.auto_off_kind = 4;
                self.auto_off = Some(v != 0x11);
                true
            }
            [0xe7 | 0xe9, k @ (1 | 0x0b), n, ..] if n <= 1 => {
                self.dsee_kind = k;
                self.dsee = Some(n == 1);
                true
            }
            [0xe7 | 0xe9, k @ (0 | 2), n, ..] if n <= 1 => {
                self.quality_kind = k;
                self.quality = Some(n == 0);
                true
            }
            [0xf7 | 0xf9, 1, n, ..] if n <= 1 => {
                self.wear = Some(n == 0);
                true
            }
            [0xf7 | 0xf9, k @ (2 | 0x0c), n, _, ..] if n <= 1 => {
                self.speak_kind = k;
                self.speak = Some(n == 0);
                true
            }
            // MDR v2 Ambient Sound Control (RET 0x67 & live push NTFY 0x69)
            [0x67 | 0x69, k @ 0x15..=0x19, _, on, mode, voice, level, ..]
                if on <= 1 && mode <= 1 =>
            {
                self.ncasm_kind = k;
                if voice <= 1 {
                    self.amb_voice = voice;
                }
                if (1..=20).contains(&level) {
                    self.amb_level = level;
                }
                self.noise = Some(if on == 0 {
                    Noise::Off
                } else if mode == 0 {
                    Noise::Cancel
                } else {
                    Noise::Ambient
                });
                true
            }
            // MDR v1 Ambient Sound Control (WH-1000XM3 / WH-1000XM2 / WI-1000X)
            [0x67 | 0x69, 0x02, effect, _nc_type, nc_val, _asm_type, asm_id, asm_lvl, ..]
                if effect <= 1 =>
            {
                self.ncasm_kind = 0x02;
                if asm_id <= 1 {
                    self.amb_voice = asm_id;
                }
                if (1..=20).contains(&asm_lvl) {
                    self.amb_level = asm_lvl;
                }
                self.noise = Some(if effect == 0 {
                    Noise::Off
                } else if nc_val > 0 {
                    Noise::Cancel
                } else {
                    Noise::Ambient
                });
                true
            }
            // Sony NC Optimizer status (OPT_RET_STATUS 0x83 & OPT_NTFY_STATUS 0x85)
            [0x83 | 0x85, mode @ 0..=2, en @ 0..=1, st] => {
                let Some(status) = OptimizerStatus::from_byte(st) else {
                    return false;
                };
                let default_cap = match mode {
                    0 => OptCapability::V2PersonalBarometric,
                    1 => OptCapability::V2Personal,
                    _ => OptCapability::V2Barometric,
                };
                if let Some(opt) = self.optimizer.as_mut() {
                    opt.enabled = en == 0;
                    opt.status = status;
                } else {
                    self.optimizer = Some(NcOptimizerInfo {
                        capability: default_cap,
                        enabled: en == 0,
                        status,
                        personal_measured: None,
                        barometric_atm: None,
                    });
                }
                true
            }
            // Sony NC Optimizer params — MDR v1 6-byte (WH-1000XM3 / XM2)
            [0x87 | 0x89, 0x01, p_type @ 0..=1, p_val, b_type @ 0..=1, b_val] => {
                let cap = OptCapability::V1 {
                    personal: p_type == 1,
                    barometric: b_type == 1,
                };
                let personal = if p_type == 1 {
                    Some(p_val == 1)
                } else {
                    None
                };
                let baro = if b_type == 1 {
                    decode_barometric(b_val)
                } else {
                    None
                };
                if let Some(opt) = self.optimizer.as_mut() {
                    opt.capability = cap;
                    opt.personal_measured = personal;
                    opt.barometric_atm = baro;
                } else {
                    self.optimizer = Some(NcOptimizerInfo {
                        capability: cap,
                        enabled: true,
                        status: OptimizerStatus::Idle,
                        personal_measured: personal,
                        barometric_atm: baro,
                    });
                }
                true
            }
            // Sony NC Optimizer params — MDR v2 Personal + Barometric (4-byte)
            [0x87 | 0x89, 0x00, p_val, b_val] => {
                let personal = Some(p_val == 1);
                let baro = decode_barometric(b_val);
                if let Some(opt) = self.optimizer.as_mut() {
                    opt.capability = OptCapability::V2PersonalBarometric;
                    opt.personal_measured = personal;
                    opt.barometric_atm = baro;
                } else {
                    self.optimizer = Some(NcOptimizerInfo {
                        capability: OptCapability::V2PersonalBarometric,
                        enabled: true,
                        status: OptimizerStatus::Idle,
                        personal_measured: personal,
                        barometric_atm: baro,
                    });
                }
                true
            }
            // Sony NC Optimizer params — MDR v2 Personal-only (3-byte)
            [0x87 | 0x89, 0x01, p_val] => {
                let personal = Some(p_val == 1);
                if let Some(opt) = self.optimizer.as_mut() {
                    opt.capability = OptCapability::V2Personal;
                    opt.personal_measured = personal;
                } else {
                    self.optimizer = Some(NcOptimizerInfo {
                        capability: OptCapability::V2Personal,
                        enabled: true,
                        status: OptimizerStatus::Idle,
                        personal_measured: personal,
                        barometric_atm: None,
                    });
                }
                true
            }
            // Sony NC Optimizer params — MDR v2 Barometric-only (3-byte)
            [0x87 | 0x89, 0x02, b_val] => {
                let baro = decode_barometric(b_val);
                if let Some(opt) = self.optimizer.as_mut() {
                    opt.capability = OptCapability::V2Barometric;
                    opt.barometric_atm = baro;
                } else {
                    self.optimizer = Some(NcOptimizerInfo {
                        capability: OptCapability::V2Barometric,
                        enabled: true,
                        status: OptimizerStatus::Idle,
                        personal_measured: None,
                        barometric_atm: baro,
                    });
                }
                true
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SupportFunctions {
    /// MDR v2 (`tm0.l.b.b` / `tm0.l.c` in Sony Sound Connect v13.4):
    /// `[0x07, 0x00, count, func_0, prio_0, ..., func_{n-1}, prio_{n-1}]`
    /// Exact packet length is `3 + count * 2`; odd offsets are priority integers and MUST be skipped.
    V2(Vec<u8>),
    /// MDR v1 (`em0.s2.c` in Sony Sound Connect v13.4):
    /// `[0x07, 0x00, count, func_0, ..., func_{n-1}]`
    /// Exact packet length is `3 + count`; uses MDR v1 `FunctionType` codes (`0x11` single, `0x15` L/R, `0x21` POWER_OFF).
    V1(Vec<u8>),
}

/// Decodes `CONNECT_RET_SUPPORT_FUNCTION` (`[0x07, 0x00, count, ...]`) strictly matching Sony Sound Connect v13.4.
fn parse_support_functions(resp: &[u8]) -> Option<SupportFunctions> {
    if resp.len() < 4 || resp[0] != 0x07 || resp[1] != 0x00 {
        return None;
    }
    let count = resp[2] as usize;
    if count == 0 {
        return None;
    }
    if resp.len() == 3 + count * 2 {
        let mut funcs = Vec::with_capacity(count);
        for i in 0..count {
            let code = resp[3 + i * 2];
            if code != 0x00 {
                funcs.push(code);
            }
        }
        Some(SupportFunctions::V2(funcs))
    } else if resp.len() == 3 + count {
        let funcs = resp[3..3 + count]
            .iter()
            .copied()
            .filter(|&c| c != 0x00)
            .collect();
        Some(SupportFunctions::V1(funcs))
    } else {
        None
    }
}

/// Returns `Some(true)` if the support-function table declares single-battery over-ear/neckband
/// reporting (MDR v2 `0x20`/`0x28`, MDR v1 `0x11`), or `Some(false)` if it declares TWS L/R
/// reporting (MDR v2 `0x21`/`0x29`, MDR v1 `0x15`).
fn support_single_battery(resp: &[u8]) -> Option<bool> {
    match parse_support_functions(resp)? {
        SupportFunctions::V2(funcs) => {
            if funcs.contains(&0x28) || funcs.contains(&0x20) {
                Some(true)
            } else if funcs.contains(&0x29) || funcs.contains(&0x21) {
                Some(false)
            } else {
                None
            }
        }
        SupportFunctions::V1(funcs) => {
            if funcs.contains(&0x11) {
                Some(true)
            } else if funcs.contains(&0x15) {
                Some(false)
            } else {
                None
            }
        }
    }
}

/// Builds the exact MDR v2 query plan from a `CONNECT_RET_SUPPORT_FUNCTION` (`[0x07, 0x00, count, (func, prio)...]`)
/// table so we NEVER waste timeout waiting on unsupported features and NEVER send TWS L/R battery
/// queries to single-battery over-ear/neckband headsets. Returns `None` for MDR v1 tables so
/// `sync_initial` falls through cleanly to the MDR v1 probe sequence.
fn queries_from_support_functions(
    resp: &[u8],
    single_battery_only: bool,
    is_tws: bool,
) -> Option<Vec<[u8; 2]>> {
    let SupportFunctions::V2(funcs) = parse_support_functions(resp)? else {
        return None;
    };
    let has = |code: u8| funcs.contains(&code);

    let mut q = vec![[0x04, 0x03]]; // Model color
    // Table 1 Battery capability matching Sony Sound Connect v13.4 a60.f.a():
    // Single-battery headsets ONLY query BATTERY_WITH_THRESHOLD (0x28 -> 0x08) or BATTERY (0x20 -> 0x00).
    // TWS earbuds query LR_BATTERY_WITH_THRESHOLD (0x29 -> 0x09) or LEFT_RIGHT_BATTERY (0x21 -> 0x01) + cradle.
    if single_battery_only {
        if has(0x28) {
            q.push([0x22, 0x08]);
        } else if has(0x20) {
            q.push([0x22, 0x00]);
        } else {
            q.push([0x22, 0x08]);
            q.push([0x22, 0x00]);
        }
    } else {
        if has(0x29) {
            q.push([0x22, 0x09]);
        } else if has(0x21) {
            q.push([0x22, 0x01]);
        } else if has(0x28) {
            q.push([0x22, 0x08]);
        } else if has(0x20) {
            q.push([0x22, 0x00]);
        } else if is_tws {
            q.push([0x22, 0x09]);
            q.push([0x22, 0x01]);
        } else {
            q.push([0x22, 0x08]);
            q.push([0x22, 0x00]);
        }
        if has(0x2a) {
            q.push([0x22, 0x0a]);
        } else if has(0x22) {
            q.push([0x22, 0x02]);
        } else if is_tws {
            q.push([0x22, 0x0a]);
            q.push([0x22, 0x02]);
        }
    }
    if has(0x12) {
        q.push([0x12, 0x02]);
    }
    if has(0x13) {
        q.push([0x12, 0x03]);
    }
    // NC / Ambient Sound Control variant (XM4/XM5 0x6b->0x17, XM6 0x6d->0x19, etc.)
    for (func_code, inq) in [
        (0x6d, 0x19),
        (0x6c, 0x18),
        (0x6b, 0x17),
        (0x6a, 0x16),
        (0x68, 0x15),
    ] {
        if has(func_code) {
            q.push([0x66, inq]);
            break;
        }
    }
    // DSEE / Upscaling
    if has(0xed) {
        q.push([0xe6, 0x0b]);
    } else if has(0xe2) {
        q.push([0xe6, 0x01]);
    }
    // Bluetooth Connection Quality Priority
    if has(0xe3) {
        q.push([0xe6, 0x02]);
    } else if has(0xe1) {
        q.push([0xe6, 0x00]);
    }
    // Speak-to-Chat (Type 2 or Type 1)
    if has(0xfc) {
        q.push([0xf6, 0x0c]);
    } else if has(0xf2) {
        q.push([0xf6, 0x02]);
    }
    // Pause when removed (Wear detection)
    if has(0xf1) {
        q.push([0xf6, 0x01]);
    }
    // General settings: Touch controls (0xd1) & Multipoint (0xd2)
    if has(0xd1) {
        q.push([0xd6, 0xd1]);
    }
    if has(0xd2) {
        q.push([0xd6, 0xd2]);
    }
    // Auto Power Off
    if has(0x25) {
        q.push([0x26, 0x05]);
    } else if has(0x24) {
        q.push([0x26, 0x04]);
    }
    // NC Optimizer (Personal+Baro 0x80->0x00, Personal 0x81->0x01, Baro 0x82->0x02)
    for (func_code, mode) in [(0x80, 0x00), (0x81, 0x01), (0x82, 0x02)] {
        if has(func_code) {
            q.push([0x82, mode]);
            q.push([0x86, mode]);
            break;
        }
    }
    Some(q)
}

fn sync_initial<S: RfcommStream>(link: &mut PacketLink<S>, h: &mut Headset) -> io::Result<()> {
    link.stream.set_timeout(Duration::from_millis(380));
    let is_tws = model_is_tws(&h.model);
    let known_single = model_is_single_battery_headset(&h.model);

    // Step 1: Fast capability discovery (1 single 15ms packet on all MDR v2 Sony headsets!)
    if let Ok(support_resp) = link.exchange_query(&[0x06, 0x00], h, Duration::from_millis(420)) {
        // Known over-ear/neckband models stay single_battery_only=true and known TWS models
        // stay single_battery_only=false; only unknown Sony models adopt the table's battery mode.
        if !known_single && !is_tws {
            if let Some(single) = support_single_battery(&support_resp) {
                h.single_battery_only = single;
            }
        }
        if let Some(queries) =
            queries_from_support_functions(&support_resp, h.single_battery_only, is_tws)
        {
            for q in queries {
                if let Ok(v) = link.exchange_query(&q, h, Duration::from_millis(450)) {
                    h.accept(&v);
                }
            }
            // Fallback battery probe if the advertised battery command timed out or used the alternate variant
            if h.battery.is_empty() {
                let probes: &[[u8; 2]] = if h.single_battery_only {
                    &[[0x22, 0x08], [0x22, 0x00]]
                } else {
                    &[[0x22, 0x09], [0x22, 0x01]]
                };
                for q in probes {
                    if let Ok(v) = link.exchange_query(q, h, Duration::from_millis(300)) {
                        if h.accept(&v) && !h.battery.is_empty() {
                            break;
                        }
                    }
                }
            }
            // Fallback probe for 0x66/0x17 if support table used a newer NC variant byte
            if h.noise.is_none() {
                for inq in [0x17u8, 0x19, 0x16, 0x15] {
                    if let Ok(v) = link.exchange_query(&[0x66, inq], h, Duration::from_millis(300)) {
                        if h.accept(&v) {
                            break;
                        }
                    }
                }
            }
            return Ok(());
        }
    }

    // Step 2: MDR v1 / fallback fast probe list (e.g., WH-1000XM3 / WH-1000XM2 / WI-1000X)
    let mut base = vec![
        [0x04, 0x03],
        [0x12, 0x02],
        [0x12, 0x03],
        [0xe6, 0x01],
        [0xe6, 0x00],
        [0xf6, 0x02],
        [0xf6, 0x01],
        [0xd6, 0xd1],
        [0xd6, 0xd2],
        [0x26, 0x05],
    ];
    for q in base.drain(..) {
        if let Ok(v) = link.exchange_query(&q, h, Duration::from_millis(320)) {
            h.accept(&v);
        }
    }
    let bat_probes: &[[u8; 2]] = if is_tws {
        &[[0x22, 0x09], [0x22, 0x01]]
    } else {
        &[[0x22, 0x08], [0x22, 0x00]]
    };
    for q in bat_probes {
        if let Ok(v) = link.exchange_query(q, h, Duration::from_millis(320)) {
            if h.accept(&v) && !h.battery.is_empty() {
                break;
            }
        }
    }
    if is_tws {
        for q in [[0x22, 0x0a], [0x22, 0x02]] {
            if let Ok(v) = link.exchange_query(&q, h, Duration::from_millis(320)) {
                if h.accept(&v) && h.cradle.is_some() {
                    break;
                }
            }
        }
    }
    // Probe NC/ASM (v2 0x17, 0x19, then v1 0x02 — short-circuit on first hit)
    for inq in [0x17u8, 0x19, 0x02] {
        if let Ok(v) = link.exchange_query(&[0x66, inq], h, Duration::from_millis(320)) {
            if h.accept(&v) {
                break;
            }
        }
    }
    // Probe NC Optimizer (0x00 Personal+Baro, 0x01 Personal/v1, 0x02 Baro — short-circuit on hit)
    for mode in [0x00u8, 0x01, 0x02] {
        if let Ok(v) = link.exchange_query(&[0x82, mode], h, Duration::from_millis(300)) {
            if h.accept(&v) {
                if let Ok(p) = link.exchange_query(&[0x86, mode], h, Duration::from_millis(300)) {
                    h.accept(&p);
                }
                break;
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
struct Wsa;
#[cfg(windows)]
impl Drop for Wsa {
    fn drop(&mut self) {
        unsafe {
            WSACleanup();
        }
    }
}

fn run_session_worker(
    mut endpoint: String,
    cmd_rx: Receiver<SessionCmd>,
    ev_tx: Sender<SessionEvent>,
    repaint: Arc<dyn Fn() + Send + Sync>,
) {
    #[cfg(windows)]
    let _wsa = {
        let init = unsafe { WSAStartup(0x202, &mut WSADATA::default()) };
        if init != 0 {
            let _ = ev_tx.send(SessionEvent::Disconnected(
                "Bluetooth transport unavailable".into(),
            ));
            repaint();
            return;
        }
        Wsa
    };

    let mut retry_delay = Duration::from_millis(1200);

    'outer: loop {
        // Drain any control commands queued while disconnected
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                SessionCmd::Close => return,
                SessionCmd::SetEndpoint(ep) => {
                    endpoint = ep;
                    retry_delay = Duration::from_millis(600);
                }
                SessionCmd::Refresh => {
                    retry_delay = Duration::from_millis(400);
                }
                _ => {}
            }
        }

        let resolved_ep = if endpoint.is_empty() {
            crate::playback::default_device()
        } else {
            endpoint.clone()
        };

        let (model, address) = match linked(&resolved_ep) {
            Ok(pair) => pair,
            Err(err) => {
                let _ = ev_tx.send(SessionEvent::Disconnected(err));
                repaint();
                // Wait for retry_delay or wake immediately on Refresh/SetEndpoint/Close
                match cmd_rx.recv_timeout(retry_delay) {
                    Ok(SessionCmd::Close) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Ok(SessionCmd::SetEndpoint(ep)) => {
                        endpoint = ep;
                        retry_delay = Duration::from_millis(400);
                    }
                    Ok(SessionCmd::Refresh) => {
                        retry_delay = Duration::from_millis(400);
                    }
                    _ => {
                        retry_delay = (retry_delay + Duration::from_millis(800))
                            .min(Duration::from_secs(4));
                    }
                }
                continue;
            }
        };

        let stream = match connect_headset(address) {
            Ok(s) => s,
            Err(err) => {
                let _ = ev_tx.send(SessionEvent::Disconnected(err));
                repaint();
                match cmd_rx.recv_timeout(retry_delay) {
                    Ok(SessionCmd::Close) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Ok(SessionCmd::SetEndpoint(ep)) => {
                        endpoint = ep;
                        retry_delay = Duration::from_millis(500);
                    }
                    Ok(SessionCmd::Refresh) => {
                        retry_delay = Duration::from_millis(500);
                    }
                    _ => {
                        retry_delay = (retry_delay + Duration::from_secs(1))
                            .min(Duration::from_secs(5));
                    }
                }
                continue;
            }
        };

        retry_delay = Duration::from_millis(1200);
        let mut link = PacketLink::new(stream);
        let mut h = Headset::blank(model, address);

        if sync_initial(&mut link, &mut h).is_err() {
            continue;
        }
        let has_any = h.codec.is_some()
            || !h.battery.is_empty()
            || h.dsee.is_some()
            || h.noise.is_some()
            || h.quality.is_some()
            || h.speak.is_some()
            || h.wear.is_some()
            || h.optimizer.is_some();
        if !has_any {
            let _ = ev_tx.send(SessionEvent::Disconnected(
                "Headset did not report supported controls.".into(),
            ));
            repaint();
            match cmd_rx.recv_timeout(Duration::from_secs(4)) {
                Ok(SessionCmd::Close) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Ok(SessionCmd::SetEndpoint(ep)) => endpoint = ep,
                _ => {}
            }
            continue;
        }

        let _ = ev_tx.send(SessionEvent::State(h.clone()));
        repaint();

        // Enter ultra-responsive live loop (40ms read poll -> <100ms NTFY physical button relay!)
        link.stream.set_timeout(Duration::from_millis(40));
        let mut opt_active = false;
        let mut opt_started = Instant::now();
        let mut opt_saw_active_phase = false;

        loop {
            // 1. Drain all pending outgoing UI commands immediately over the open RFCOMM link
            loop {
                match cmd_rx.try_recv() {
                    Ok(SessionCmd::Close) => {
                        if opt_active {
                            if let Some(opt) = &h.optimizer {
                                let cancel = build_opt_set_status(opt.capability, false);
                                let _ = link.send_data(&cancel);
                            }
                        }
                        return;
                    }
                    Ok(SessionCmd::SetEndpoint(ep)) => {
                        if ep != endpoint {
                            endpoint = ep;
                            continue 'outer;
                        }
                    }
                    Ok(SessionCmd::Refresh) => {
                        if !opt_active {
                            if sync_initial(&mut link, &mut h).is_err() {
                                continue 'outer;
                            }
                            link.stream.set_timeout(Duration::from_millis(40));
                            let _ = ev_tx.send(SessionEvent::State(h.clone()));
                            repaint();
                        }
                    }
                    Ok(SessionCmd::Set(setting)) => {
                        let msg = match setting.message(&h) {
                            Ok(m) => m,
                            Err(reason) => {
                                let _ = ev_tx.send(SessionEvent::WriteFailed {
                                    headset: h.clone(),
                                    reason,
                                });
                                repaint();
                                continue;
                            }
                        };
                        link.stream.set_timeout(Duration::from_millis(120));
                        let ack_res =
                            link.send_and_wait_ack(&msg, &mut h, Duration::from_millis(750));
                        match ack_res {
                            Ok(true) => {
                                // Apply locally right away; if the headset didn't already push NTFY,
                                // do one fast targeted confirmation read so state is always exact.
                                if !setting.matches(&h) {
                                    let q = setting.read_query(&h);
                                    if let Ok(v) = link.exchange_query(
                                        &q,
                                        &mut h,
                                        Duration::from_millis(260),
                                    ) {
                                        h.accept(&v);
                                    } else {
                                        setting.apply_optimistic(&mut h);
                                    }
                                }
                                let _ = ev_tx.send(SessionEvent::State(h.clone()));
                                repaint();
                            }
                            Ok(false) => {
                                let _ = ev_tx.send(SessionEvent::WriteFailed {
                                    headset: h.clone(),
                                    reason: "Headset did not confirm setting.".into(),
                                });
                                repaint();
                            }
                            Err(_) => {
                                continue 'outer;
                            }
                        }
                        link.stream.set_timeout(Duration::from_millis(40));
                    }
                    Ok(SessionCmd::StartOpt) => {
                        let Some(cap) = h.optimizer.as_ref().map(|o| o.capability) else {
                            let _ = ev_tx.send(SessionEvent::Opt(OptEvent::Error(
                                "Noise Canceling Optimizer is not supported on this headset."
                                    .into(),
                            )));
                            repaint();
                            continue;
                        };
                        let start_msg = build_opt_set_status(cap, true);
                        link.stream.set_timeout(Duration::from_millis(150));
                        match link.send_and_wait_ack(&start_msg, &mut h, Duration::from_millis(900))
                        {
                            Ok(true) => {
                                opt_active = true;
                                opt_started = Instant::now();
                                opt_saw_active_phase = false;
                                let first_phase = if cap.supports_personal() {
                                    OptimizerStatus::InProgressPersonal
                                } else {
                                    OptimizerStatus::InProgressBarometric
                                };
                                let _ = ev_tx.send(SessionEvent::Opt(OptEvent::Phase(first_phase)));
                                repaint();
                            }
                            Ok(false) => {
                                let _ = ev_tx.send(SessionEvent::Opt(OptEvent::Error(
                                    "Headset did not start calibration. Ensure Noise Canceling is on."
                                        .into(),
                                )));
                                repaint();
                            }
                            Err(_) => continue 'outer,
                        }
                        link.stream.set_timeout(Duration::from_millis(40));
                    }
                    Ok(SessionCmd::CancelOpt) => {
                        if opt_active {
                            if let Some(cap) = h.optimizer.as_ref().map(|o| o.capability) {
                                let cancel_msg = build_opt_set_status(cap, false);
                                link.stream.set_timeout(Duration::from_millis(120));
                                let _ = link.send_and_wait_ack(
                                    &cancel_msg,
                                    &mut h,
                                    Duration::from_millis(500),
                                );
                                link.stream.set_timeout(Duration::from_millis(40));
                            }
                            opt_active = false;
                            let _ = ev_tx.send(SessionEvent::Opt(OptEvent::Cancelled));
                            repaint();
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => return,
                }
            }

            // 2. Listen for live unsolicited MDR NTFY push packets (physical NC/AMB button,
            //    battery %, codec, Speak-to-Chat, Multipoint, Touch, NC Optimizer phases!)
            match link.read_packet() {
                Ok((kind, n, payload)) => {
                    if kind == DATA_NO2 {
                        // ACK Table 2 packets to keep RFCOMM healthy, but isolate from Table 1 state.
                        let _ = link.send_ack(n);
                        continue;
                    }
                    if kind == DATA {
                        let _ = link.send_ack(n);
                        let cmd_byte = payload.first().copied().unwrap_or(0);
                        let changed = h.accept_frame(kind, &payload);

                        if opt_active {
                            if matches!(cmd_byte, 0x83 | 0x85) {
                                if let Some(opt) = h.optimizer.as_ref() {
                                    let st = opt.status;
                                    if st.is_active() {
                                        opt_saw_active_phase = true;
                                        let _ = ev_tx.send(SessionEvent::Opt(OptEvent::Phase(st)));
                                        repaint();
                                    } else if st == OptimizerStatus::OptimizerEnd
                                        || (st == OptimizerStatus::Idle
                                            && (opt_saw_active_phase
                                                || opt_started.elapsed()
                                                    > Duration::from_secs(2)))
                                    {
                                        let mode = opt.capability.mode_byte();
                                        link.stream.set_timeout(Duration::from_millis(260));
                                        if let Ok(p) = link.exchange_query(
                                            &[0x86, mode],
                                            &mut h,
                                            Duration::from_millis(350),
                                        ) {
                                            h.accept(&p);
                                        }
                                        link.stream.set_timeout(Duration::from_millis(40));
                                        opt_active = false;
                                        let _ = ev_tx
                                            .send(SessionEvent::Opt(OptEvent::Completed(h.clone())));
                                        let _ = ev_tx.send(SessionEvent::State(h.clone()));
                                        repaint();
                                        continue;
                                    }
                                }
                            } else if matches!(cmd_byte, 0x87 | 0x89) {
                                if let Some(opt) = h.optimizer.as_ref() {
                                    let _ = ev_tx.send(SessionEvent::Opt(OptEvent::Measured {
                                        personal: opt.personal_measured,
                                        barometric_atm: opt.barometric_atm,
                                    }));
                                    repaint();
                                }
                            }
                        }

                        if changed {
                            let _ = ev_tx.send(SessionEvent::State(h.clone()));
                            repaint();
                        }
                    }
                }
                Err(e) if is_timeout(&e) => {
                    // Timeout after 35s if calibration never completed
                    if opt_active && opt_started.elapsed() > Duration::from_secs(35) {
                        opt_active = false;
                        let _ = ev_tx.send(SessionEvent::Opt(OptEvent::Error(
                            "Calibration timed out. Keep headphones worn and retry.".into(),
                        )));
                        repaint();
                    }
                }
                Err(_) => {
                    if opt_active {
                        let _ = ev_tx.send(SessionEvent::Opt(OptEvent::Error(
                            "Headset connection dropped during calibration.".into(),
                        )));
                        repaint();
                    }
                    continue 'outer;
                }
            }
        }
    }
}

pub fn demo() -> Headset {
    Headset {
        model: "WH-1000XM4".into(),
        address: 0,
        color: 0,
        battery: "82%".into(),
        single_battery_only: true,
        dsee: Some(true),
        quality: Some(true),
        noise: Some(Noise::Cancel),
        speak: Some(false),
        wear: Some(true),
        auto_off: Some(false),
        touch: Some(true),
        multipoint: Some(false),
        codec: Some("LDAC"),
        effect: Some(("DSEE Extreme", 1)),
        cradle: None,
        optimizer: Some(NcOptimizerInfo {
            capability: OptCapability::V2PersonalBarometric,
            enabled: true,
            status: OptimizerStatus::Idle,
            personal_measured: Some(true),
            barometric_atm: Some(1.0),
        }),
        ncasm_kind: 0x17,
        amb_voice: 0,
        amb_level: 12,
        quality_kind: 0x00,
        dsee_kind: 0x01,
        speak_kind: 0x02,
        auto_off_kind: 0x05,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framed_status() {
        let data = [0xe7, 1, 1, 0x3c, 0x3d, 0x3e];
        let mut bytes = packet(DATA, 0, &data);
        assert_eq!(
            read_packet(&mut &bytes[..]).unwrap(),
            (DATA, 0, data.to_vec())
        );
        bytes[8] ^= 1;
        assert!(read_packet(&mut &bytes[..]).is_err());
        assert_eq!(packet(ACK, 1, &[]), [0x3e, 1, 1, 0, 0, 0, 0, 2, 0x3c]);
    }

    #[test]
    fn reported_controls_and_live_ntfy_push() {
        let mut h = Headset::blank("WH-1000XM5".into(), 0);
        assert!(Setting::Dsee(true).message(&h).is_err());
        assert!(h.accept(&[0x05, 3, 1, 0x03]));
        assert_eq!(h.color, 3);
        assert!(h.accept(&[0xe7, 0, 0]));
        assert_eq!(h.codec, None);
        // Live NTFY codec & DSEE push (0x15)
        assert!(h.accept(&[0x15, 2, 16]));
        assert_eq!(h.codec, Some("LDAC"));
        assert!(h.accept(&[0x15, 3, 2, 1]));
        assert_eq!(h.effect, Some(("DSEE Extreme", 1)));
        // Live NTFY DSEE, Speak-to-Chat Type 2, Touch, Multipoint, Battery
        assert!(h.accept(&[0xe9, 1, 0]));
        assert!(Setting::Dsee(false).matches(&h));
        assert_eq!(Setting::Dsee(true).message(&h).unwrap(), [0xe8, 1, 1]);
        assert!(h.accept(&[0xf9, 0x0c, 0, 0]));
        assert_eq!(h.speak, Some(true));
        assert_eq!(Setting::Speak(false).message(&h).unwrap(), [0xf8, 0x0c, 1, 1]);
        assert!(h.accept(&[0xd9, 0xd1, 0, 1]));
        assert_eq!(h.touch, Some(false));
        assert!(h.accept(&[0xd9, 0xd2, 0, 0]));
        assert_eq!(h.multipoint, Some(true));
        // Over-ear WH-1000XM5 reports single battery via BATTERY_WITH_THRESHOLD (0x08)
        assert!(h.accept(&[0x25, 0x08, 84, 0, 20]));
        assert_eq!(h.battery, "84%");
        // Over-ear WH-1000XM5 must reject L/R payloads and never render "L 0% R 64%"
        assert!(!h.accept(&[0x25, 0x01, 0, 0, 64, 0]));
        assert_eq!(h.battery, "84%");
        // Live NTFY physical NC/AMB button push (0x69) preserves ambient level 16 & voice 1
        assert!(h.accept(&[0x69, 0x17, 1, 1, 1, 1, 16]));
        assert_eq!(h.noise, Some(Noise::Ambient));
        assert_eq!(h.amb_voice, 1);
        assert_eq!(h.amb_level, 16);
        assert_eq!(
            Setting::Noise(Noise::Ambient).message(&h).unwrap(),
            [0x68, 0x17, 1, 1, 1, 1, 16]
        );
        assert!(h.has_auto_nc_optimizer());
    }

    #[test]
    fn nc_optimizer_mdr_v2_and_v1_decoding_and_framing() {
        // MDR v2 Personal + Barometric (WH-1000XM4)
        let mut xm4 = Headset::blank("WH-1000XM4".into(), 0);
        assert!(xm4.accept(&[0x83, 0x00, 0x00, 0x00]));
        assert!(xm4.accept(&[0x87, 0x00, 0x01, 0x09]));
        let opt = xm4.optimizer.as_ref().unwrap();
        assert_eq!(opt.capability, OptCapability::V2PersonalBarometric);
        assert!(opt.enabled);
        assert_eq!(opt.status, OptimizerStatus::Idle);
        assert_eq!(opt.personal_measured, Some(true));
        assert_eq!(opt.barometric_atm, Some(0.9));
        assert_eq!(
            build_opt_set_status(opt.capability, true),
            [0x84, 0x00, 0x00, 0x01]
        );
        assert_eq!(
            build_opt_set_status(opt.capability, false),
            [0x84, 0x00, 0x00, 0x00]
        );
        // Live phase NTFY transitions
        assert!(xm4.accept(&[0x85, 0x00, 0x00, 0x01]));
        assert_eq!(xm4.optimizer.as_ref().unwrap().status, OptimizerStatus::InProgressPersonal);
        assert!(xm4.accept(&[0x85, 0x00, 0x00, 0x02]));
        assert_eq!(xm4.optimizer.as_ref().unwrap().status, OptimizerStatus::InProgressBarometric);
        assert!(xm4.accept(&[0x85, 0x00, 0x00, 0x10]));
        assert_eq!(xm4.optimizer.as_ref().unwrap().status, OptimizerStatus::Optimizing);
        assert!(xm4.accept(&[0x89, 0x00, 0x01, 0x0A]));
        assert_eq!(xm4.optimizer.as_ref().unwrap().barometric_atm, Some(1.0));
        assert!(xm4.accept(&[0x85, 0x00, 0x00, 0x11]));
        assert_eq!(xm4.optimizer.as_ref().unwrap().status, OptimizerStatus::OptimizerEnd);

        // MDR v1 6-byte (WH-1000XM3)
        let mut xm3 = Headset::blank("WH-1000XM3".into(), 0);
        assert!(xm3.accept(&[0x83, 0x01, 0x00, 0x00]));
        assert!(xm3.accept(&[0x87, 0x01, 0x01, 0x01, 0x01, 0x07]));
        let opt3 = xm3.optimizer.as_ref().unwrap();
        assert_eq!(
            opt3.capability,
            OptCapability::V1 {
                personal: true,
                barometric: true
            }
        );
        assert_eq!(opt3.personal_measured, Some(true));
        assert_eq!(opt3.barometric_atm, Some(0.7));
        assert_eq!(
            build_opt_set_status(opt3.capability, true),
            [0x84, 0x01, 0x00, 0x01]
        );

        // MDR v2 Personal-only & Barometric-only
        let mut p_only = Headset::blank("WH-H910N".into(), 0);
        assert!(p_only.accept(&[0x87, 0x01, 0x01]));
        assert_eq!(p_only.optimizer.as_ref().unwrap().capability, OptCapability::V2Personal);
        assert_eq!(p_only.optimizer.as_ref().unwrap().personal_measured, Some(true));

        let mut b_only = Headset::blank("WI-1000XM2".into(), 0);
        assert!(b_only.accept(&[0x87, 0x02, 0x08]));
        assert_eq!(b_only.optimizer.as_ref().unwrap().capability, OptCapability::V2Barometric);
        assert_eq!(b_only.optimizer.as_ref().unwrap().barometric_atm, Some(0.8));
    }

    #[test]
    fn support_function_builds_exact_targeted_queries() {
        // Real MDR v2 CONNECT_RET_SUPPORT_FUNCTION layout (tm0.l.c): 2 bytes per entry (FunctionType, priority)
        let pairs: &[(u8, u8)] = &[
            (0x20, 0x01),
            (0x12, 0x02),
            (0x13, 0x03),
            (0x6b, 0x04),
            (0xe2, 0x05),
            (0xe3, 0x06),
            (0xfc, 0x07),
            (0xf1, 0x08),
            (0xd1, 0x09),
            (0x80, 0x0a),
        ];
        let mut resp = vec![0x07, 0x00, pairs.len() as u8];
        for &(f, p) in pairs {
            resp.push(f);
            resp.push(p);
        }
        let q = queries_from_support_functions(&resp, true, false).unwrap();
        assert!(q.contains(&[0x22, 0x00]));
        assert!(q.contains(&[0x66, 0x17]));
        assert!(q.contains(&[0xe6, 0x01]));
        assert!(q.contains(&[0xe6, 0x02]));
        assert!(q.contains(&[0xf6, 0x0c]));
        assert!(q.contains(&[0xf6, 0x01]));
        assert!(q.contains(&[0xd6, 0xd1]));
        assert!(!q.contains(&[0xd6, 0xd2])); // Not supported -> zero wasted timeout!
        assert!(q.contains(&[0x82, 0x00]));
        assert!(q.contains(&[0x86, 0x00]));
    }

    #[test]
    fn xm5_mdr_v2_two_byte_stride_never_misreads_priority_as_lr_battery() {
        // Reproduce the exact real-world WH-1000XM5 bug:
        // 44 supported functions whose priority bytes run 0x01..=0x2c — explicitly containing
        // priority byte 0x21 (33) and 0x29 (41), which previously matched LEFT_RIGHT_BATTERY (0x21)
        // and LR_BATTERY_WITH_THRESHOLD (0x29) when parsed at 1-byte stride!
        let mut resp = vec![0x07, 0x00, 44];
        let mut funcs = vec![
            0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x18, 0x19, 0x23, 0x25, 0x27, 0x28, 0x2c,
            0x30, 0x32, 0x50, 0x51, 0x53, 0x6b, 0x70, 0x71, 0x90, 0x93, 0xa1, 0xa2, 0xb0, 0xb1,
            0xc1, 0xc2, 0xd1, 0xd2, 0xe2, 0xe3, 0xe4, 0xe5, 0xed, 0xf1, 0xf3, 0xf4, 0xf6, 0xf9,
            0xfc, 0xfd,
        ];
        assert_eq!(funcs.len(), 44);
        assert!(!funcs.contains(&0x21));
        assert!(!funcs.contains(&0x29));
        for (idx, f) in funcs.drain(..).enumerate() {
            resp.push(f);
            resp.push((idx + 1) as u8); // priority 33 = 0x21, priority 41 = 0x29!
        }

        // Must decode as single battery (0x28), NEVER TWS L/R, and discover late-table controls!
        assert_eq!(support_single_battery(&resp), Some(true));
        let q = queries_from_support_functions(&resp, true, false).unwrap();
        assert!(q.contains(&[0x22, 0x08]));
        assert!(!q.contains(&[0x22, 0x01]));
        assert!(!q.contains(&[0x22, 0x09]));
        // Late-table functions past entry 22 MUST NOT be truncated!
        assert!(q.contains(&[0xd6, 0xd1]));
        assert!(q.contains(&[0xd6, 0xd2]));
        assert!(q.contains(&[0xe6, 0x0b]));
        assert!(q.contains(&[0xf6, 0x0c]));
        assert!(q.contains(&[0xf6, 0x01]));
    }

    #[test]
    fn mdr_v1_support_function_power_off_0x21_never_triggers_lr_battery() {
        // MDR v1 (WH-1000XM3, em0.s2): 1-byte stride where 0x11 = BATTERY_LEVEL and 0x21 = POWER_OFF!
        let xm3_v1 = [0x07, 0x00, 6, 0x11, 0x12, 0x13, 0x21, 0x62, 0x81];
        assert_eq!(support_single_battery(&xm3_v1), Some(true));
        // MDR v1 must return None from v2 query builder so Step 2 runs v1 probes cleanly.
        assert!(queries_from_support_functions(&xm3_v1, true, false).is_none());

        // MDR v1 TWS (WF-1000XM3): 0x15 = LEFT_RIGHT_BATTERY_LEVEL, 0x18 = CRADLE_BATTERY_LEVEL
        let wf3_v1 = [0x07, 0x00, 4, 0x15, 0x18, 0x21, 0x62];
        assert_eq!(support_single_battery(&wf3_v1), Some(false));
    }

    #[test]
    fn table2_isolation_and_universal_battery_decoding() {
        // 1) WH-1000XM5 (over-ear single battery with threshold 0x28 -> [0x22, 0x08]):
        let xm5_support = [0x07, 0x00, 3, 0x28, 0x01, 0x12, 0x21, 0x6b, 0x29];
        assert_eq!(support_single_battery(&xm5_support), Some(true));
        let xm5_q = queries_from_support_functions(&xm5_support, true, false).unwrap();
        assert!(xm5_q.contains(&[0x22, 0x08]));
        assert!(!xm5_q.contains(&[0x22, 0x01]));
        assert!(!xm5_q.contains(&[0x22, 0x09]));

        let mut xm5 = Headset::blank("WH-1000XM5".into(), 0);
        // Exact real-world bug: Table 2 (0x0e) CARING_CHARGE_WITH_THRESHOLD [0x25, 0x01, 0x00, 0x00, 0x40, 0x00]
        // MUST be ignored and NEVER produce "L 0%    R 64%"!
        assert!(!xm5.accept_frame(DATA_NO2, &[0x25, 0x01, 0x00, 0x00, 0x40, 0x00]));
        assert!(xm5.battery.is_empty());
        // Valid Table 1 BATTERY_WITH_THRESHOLD (5 bytes, threshold <= 100)
        assert!(xm5.accept_frame(DATA, &[0x23, 0x08, 80, 0, 20]));
        assert_eq!(xm5.battery, "80%");
        // Threshold > 100 must be rejected per Sound Connect jn0.c0.a
        assert!(!xm5.accept_frame(DATA, &[0x23, 0x08, 42, 0, 255]));
        assert_eq!(xm5.battery, "80%");
        // Valid Table 1 legacy BATTERY (4 bytes)
        assert!(xm5.accept_frame(DATA, &[0x25, 0x00, 68, 1]));
        assert_eq!(xm5.battery, "68%");
        // Malformed charging status byte (> 3) or L/R on headset rejected
        assert!(!xm5.accept_frame(DATA, &[0x25, 0x00, 50, 9]));
        assert!(!xm5.accept_frame(DATA, &[0x25, 0x09, 0, 0, 9, 0, 20, 20]));
        assert!(!xm5.accept_frame(DATA, &[0x25, 0x0a, 95, 0, 20]));
        assert_eq!(xm5.battery, "68%");
        assert_eq!(xm5.cradle, None);

        // 2) WF-1000XM5 (TWS L/R + cradle with threshold 0x29/0x2a -> [0x22, 0x09], [0x22, 0x0a]):
        let wf_support = [0x07, 0x00, 3, 0x29, 0x01, 0x2a, 0x02, 0x6b, 0x03];
        assert_eq!(support_single_battery(&wf_support), Some(false));
        let wf_q = queries_from_support_functions(&wf_support, false, true).unwrap();
        assert!(wf_q.contains(&[0x22, 0x09]));
        assert!(wf_q.contains(&[0x22, 0x0a]));

        let mut wf = Headset::blank("WF-1000XM5".into(), 0);
        assert!(!wf.single_battery_only);
        // Table 2 frame ignored even on TWS!
        assert!(!wf.accept_frame(DATA_NO2, &[0x25, 0x01, 0x00, 0x00, 0x40, 0x00]));
        assert!(wf.battery.is_empty());
        // Both buds connected
        assert!(wf.accept_frame(DATA, &[0x23, 0x09, 88, 0, 91, 0, 20, 20]));
        assert_eq!(wf.battery, "L 88%    R 91%");
        // Invalid threshold (> 100) rejected per Sound Connect jn0.i0.b
        assert!(!wf.accept_frame(DATA, &[0x23, 0x09, 10, 0, 10, 0, 200, 20]));
        assert_eq!(wf.battery, "L 88%    R 91%");
        // Cradle with threshold
        assert!(wf.accept_frame(DATA, &[0x23, 0x0a, 65, 1, 20]));
        assert_eq!(wf.cradle, Some(65));
        // Single-earbud-in-case: Left bud absent (level=0, not charging=0), Right bud active (91%)
        assert!(wf.accept_frame(DATA, &[0x25, 0x09, 0, 0, 91, 0, 20, 20]));
        assert_eq!(wf.battery, "R 91%");
        // Single-earbud-in-case: Right bud absent, Left bud active (82%)
        assert!(wf.accept_frame(DATA, &[0x25, 0x01, 82, 0, 0, 0]));
        assert_eq!(wf.battery, "L 82%");
        // Charging at 0% is still valid on TWS
        assert!(wf.accept_frame(DATA, &[0x25, 0x09, 0, 1, 45, 0, 20, 20]));
        assert_eq!(wf.battery, "L 0%    R 45%");
        // Both buds reporting 0% not charging must NOT blank out a valid reading
        assert!(!wf.accept_frame(DATA, &[0x25, 0x09, 0, 0, 0, 0, 20, 20]));
        assert_eq!(wf.battery, "L 0%    R 45%");
    }
}
