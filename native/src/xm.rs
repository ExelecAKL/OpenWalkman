//! User-initiated Sony headset settings for a connected Windows audio endpoint.
//! Short-lived RFCOMM connections. No pairing, discovery inquiry or arbitrary commands.
use std::{
    io::{self, Read, Write},
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows_sys::{
    core::GUID,
    Win32::{Devices::Bluetooth::*, Networking::WinSock::*},
};

#[derive(Clone, Debug)]
pub struct Headset {
    pub model: String,
    pub color: u8,
    address: u64,
    pub battery: String,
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
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Noise {
    Cancel,
    Ambient,
    Off,
}
#[derive(Clone, Copy)]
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
    fn message(self, h: &Headset) -> Result<Vec<u8>, String> {
        Ok(match self {
            Self::Dsee(enabled) if h.dsee.is_some() => vec![0xe8, 1, enabled as u8],
            Self::Quality(hq) if h.quality.is_some() => vec![0xe8, 0, (!hq) as u8],
            Self::Touch(on) if h.touch.is_some() => vec![0xd8, 0xd1, 0, (!on) as u8],
            Self::Multipoint(on) if h.multipoint.is_some() => vec![0xd8, 0xd2, 0, (!on) as u8],
            Self::AutoOff(on) if h.auto_off.is_some() => {
                vec![0x28, 5, if on { 0x10 } else { 0x11 }, 0]
            }
            Self::Speak(on) if h.speak.is_some() => vec![0xf8, 2, (!on) as u8, (!on) as u8],
            Self::Wear(on) if h.wear.is_some() => vec![0xf8, 1, (!on) as u8],
            Self::Noise(n) if h.noise.is_some() => vec![
                0x68,
                0x17,
                1,
                (n != Noise::Off) as u8,
                (n == Noise::Ambient) as u8,
                0,
                if n == Noise::Ambient { 12 } else { 0 },
            ],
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
    // The standard library's Windows socket handle supports byte-stream I/O
    // and timeouts on connected RFCOMM sockets. No IP connection is made.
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
        // Only pass a locally initialized SOCKADDR_BTH with its actual size.
        // Ownership of a valid socket passes to the stream exactly once.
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
                let timeout = Some(Duration::from_millis(1400));
                stream
                    .set_read_timeout(timeout)
                    .and_then(|_| stream.set_write_timeout(timeout))
                    .map_err(|e| e.to_string())?;
                return Ok(stream);
            }
        }
    }
    Err("Cannot open Sony controls. Close other headset control apps and retry.".into())
}
const DATA: u8 = 0x0c;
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
fn read_packet(s: &mut impl Read) -> io::Result<(u8, u8, Vec<u8>)> {
    let mut buf = vec![];
    let mut escape = false;
    let mut started = false;
    for _ in 0..8192 {
        let mut b = [0];
        s.read_exact(&mut b)?;
        match b[0] {
            0x3e => {
                started = true;
                buf.clear();
                escape = false
            }
            _ if !started => continue,
            0x3c => {
                if !escape && buf.len() >= 7 && buf[1] <= 1 {
                    let check = buf.pop().unwrap();
                    let len = u32::from_be_bytes(buf[2..6].try_into().unwrap()) as usize;
                    if len == buf.len() - 6
                        && buf.iter().copied().fold(0u8, u8::wrapping_add) == check
                    {
                        return Ok((buf[0], buf[1], buf[6..].to_vec()));
                    }
                }
                break;
            }
            0x3d if !escape => escape = true,
            v if escape && (0x2c..=0x2e).contains(&v) => {
                buf.push(v ^ 0x10);
                escape = false
            }
            _ if escape => break,
            v => buf.push(v),
        }
    }
    Err(io::ErrorKind::InvalidData.into())
}
fn exchange(s: &mut (impl Read + Write), seq: u8, body: &[u8], write: bool) -> io::Result<Vec<u8>> {
    s.write_all(&packet(DATA, seq, body))?;
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let (kind, n, v) = read_packet(s)?;
        if kind == ACK && n == 1 - seq && write {
            return Ok(v);
        }
        if kind != DATA && kind != 0x0e {
            continue;
        }
        s.write_all(&packet(ACK, 1 - n, &[]))?;
        if !write && v.starts_with(&[body[0] + 1, body[1]]) {
            return Ok(v);
        }
    }
    Err(io::ErrorKind::TimedOut.into())
}
impl Headset {
    fn accept(&mut self, msg: &[u8]) {
        match *msg {
            [0x05, 3, _series, color] => self.color = color,
            [0x23, 0, p, ..] if p <= 100 => self.battery = format!("{p}%"),
            [0x23, 1, l, _, r, ..] if l <= 100 && r <= 100 => {
                self.battery = format!("L {l}%    R {r}%")
            }
            [0x13, 2, v] => {
                self.codec = match v {
                    1 => Some("SBC"),
                    2 => Some("AAC"),
                    16 => Some("LDAC"),
                    32 => Some("aptX"),
                    33 => Some("aptX HD"),
                    48 => Some("LC3"),
                    _ => None,
                }
            }
            [0x13, 3, t, state] if t < 4 && state < 3 => {
                self.effect = Some((
                    ["DSEE HX", "DSEE", "DSEE Extreme", "DSEE Ultimate"][t as usize],
                    state,
                ))
            }
            [0x23, 2, v, ..] if v <= 100 => self.cradle = Some(v),
            [0xd7, 0xd1, 0, v] if v <= 1 => self.touch = Some(v == 0),
            [0xd7, 0xd2, 0, v] if v <= 1 => self.multipoint = Some(v == 0),
            [0x27, 5, v, 0] if v == 0x10 || v == 0x11 => self.auto_off = Some(v == 0x10),
            [0xe7, 1, n, ..] if n <= 1 => self.dsee = Some(n == 1),
            [0xe7, 0, n, ..] if n <= 1 => self.quality = Some(n == 0),
            [0xf7, 1, n, ..] if n <= 1 => self.wear = Some(n == 0),
            [0xf7, 2, n, _, ..] if n <= 1 => self.speak = Some(n == 0),
            [0x67, 0x17, _, on, mode, _, _, ..] if on <= 1 && mode <= 1 => {
                self.noise = Some(if on == 0 {
                    Noise::Off
                } else if mode == 0 {
                    Noise::Cancel
                } else {
                    Noise::Ambient
                })
            }
            _ => {}
        }
    }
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
pub fn request(endpoint: &str, change: Option<(Headset, Setting)>) -> Result<Headset, String> {
    let (model, address) = linked(endpoint)?;
    #[cfg(windows)]
    let _wsa = {
        let init = unsafe { WSAStartup(0x202, &mut WSADATA::default()) };
        if init != 0 {
            return Err("Bluetooth transport unavailable".into());
        }
        Wsa
    };
    let mut h = Headset {
        model,
        color: 0,
        address,
        battery: String::new(),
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
    };
    if let Some((ref old, action)) = change {
        if old.address != address || old.model != h.model {
            return Err("Output changed. Read the headset again.".into());
        }
        let mut s = connect_headset(address)?;
        exchange(&mut s, 0, &action.message(old)?, true)
            .map_err(|_| "No acknowledgement. Refresh to check the device.")?;
    }
    let mut s = connect_headset(address)?;
    let battery = if h.model.starts_with("WF") { 1 } else { 0 };
    let mut queries = vec![
        [0x22, battery],
        [0x12, 2],
        [0x12, 3],
        [0xe6, 1],
        [0x66, 0x17],
        [0xe6, 0],
        [0xf6, 2],
        [0xf6, 1],
        [0xd6, 0xd1],
        [0xd6, 0xd2],
        [0x26, 5],
        [0x04, 3],
    ];
    if battery == 1 {
        queries.push([0x22, 2]);
    }
    for (i, q) in queries.iter().enumerate() {
        if let Ok(v) = exchange(&mut s, (i % 2) as u8, q, false) {
            h.accept(&v)
        }
    }
    if h.codec.is_none()
        && h.battery.is_empty()
        && h.dsee.is_none()
        && h.noise.is_none()
        && h.quality.is_none()
        && h.speak.is_none()
        && h.wear.is_none()
    {
        return Err("Headset did not report supported controls.".into());
    }
    Ok(h)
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
    fn reported_controls_only() {
        let mut h = Headset {
            model: "WH-1000XM5".into(),
            address: 0,
            color: 0,
            battery: String::new(),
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
        };
        assert!(Setting::Dsee(true).message(&h).is_err());
        h.accept(&[0x05, 3, 1, 0x03]);
        assert_eq!(h.color, 3);
        h.accept(&[0xe7, 0, 0]);
        assert_eq!(h.codec, None);
        h.accept(&[0x13, 2, 16]);
        assert_eq!(h.codec, Some("LDAC"));
        h.accept(&[0x13, 2, 0]);
        assert_eq!(h.codec, None);
        h.accept(&[0x13, 3, 2, 2]);
        assert_eq!(h.effect, Some(("DSEE Extreme", 2)));
        h.accept(&[0xe7, 1, 0]);
        assert!(Setting::Dsee(false).matches(&h));
        assert_eq!(Setting::Dsee(true).message(&h).unwrap(), [0xe8, 1, 1]);
        h.accept(&[0x23, 1, 77, 0, 81, 0]);
        assert_eq!(h.battery, "L 77%    R 81%");
        h.accept(&[0x67, 0x17, 1, 1, 1, 0, 12]);
        assert_eq!(h.noise, Some(Noise::Ambient));
    }
}
pub fn demo() -> Headset {
    Headset {
        model: "WH-1000XM6".into(),
        address: 0,
        color: 0,
        battery: "82%".into(),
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
    }
}
