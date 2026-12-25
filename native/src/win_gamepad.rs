//! Native Windows PC Sony DualShock 4, DualSense, and DualSense Edge controller engine.
//!
//! - Direct native Sony USB + Bluetooth HID (`hid.dll` + `setupapi.dll`, dynamically loaded,
//!   zero external crates, zero third-party drivers like DS4Windows/Steam required).
//! - Automatic Win32 XInput fallback (`xinput1_4.dll`) ONLY when no direct Sony HID device is
//!   open, so controllers wrapped by DS4Windows / Steam Input work seamlessly with zero duplicates.
//! - Dynamic LED lightbar color sync (USB & Bluetooth with IEEE CRC-32) + subtle micro-haptics.
//! - Strict game-safe focus guard: ignores inputs and suspends all lightbar/rumble output writes
//!   whenever Walkman's desktop window is unfocused or minimized.

use std::{
    ffi::{c_void, CStr},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

pub const SONY_VID: u16 = 0x054C;
pub const PID_DS4_V1: u16 = 0x05C4;
pub const PID_DS4_V2: u16 = 0x09CC;
pub const PID_DS4_ADAPTER: u16 = 0x0BA0;
pub const PID_DUALSENSE: u16 = 0x0CE6;
pub const PID_DUALSENSE_EDGE: u16 = 0x0DF2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControllerModel {
    DualShock4,
    DualSense,
    DualSenseEdge,
    XInputCompat,
}

impl ControllerModel {
    pub fn from_vid_pid(vid: u16, pid: u16) -> Option<Self> {
        if vid != SONY_VID {
            return None;
        }
        match pid {
            PID_DS4_V1 | PID_DS4_V2 | PID_DS4_ADAPTER => Some(Self::DualShock4),
            PID_DUALSENSE => Some(Self::DualSense),
            PID_DUALSENSE_EDGE => Some(Self::DualSenseEdge),
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::DualShock4 => "DualShock 4",
            Self::DualSense => "DualSense",
            Self::DualSenseEdge => "DualSense Edge",
            Self::XInputCompat => "Controller (XInput)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportKind {
    Usb,
    Bluetooth,
    XInput,
}

impl TransportKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Usb => "USB",
            Self::Bluetooth => "Bluetooth",
            Self::XInput => "XInput",
        }
    }
}

/// Digital PlayStation controller button bitmask.
pub mod btn {
    pub const CROSS: u32 = 1 << 0;
    pub const CIRCLE: u32 = 1 << 1;
    pub const SQUARE: u32 = 1 << 2;
    pub const TRIANGLE: u32 = 1 << 3;
    pub const L1: u32 = 1 << 4;
    pub const R1: u32 = 1 << 5;
    pub const L3: u32 = 1 << 6;
    pub const R3: u32 = 1 << 7;
    pub const SHARE: u32 = 1 << 8;
    pub const OPTIONS: u32 = 1 << 9;
    pub const PS: u32 = 1 << 10;
    pub const TOUCHPAD: u32 = 1 << 11;
    pub const DPAD_UP: u32 = 1 << 12;
    pub const DPAD_DOWN: u32 = 1 << 13;
    pub const DPAD_LEFT: u32 = 1 << 14;
    pub const DPAD_RIGHT: u32 = 1 << 15;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GamepadSnapshot {
    pub connected: bool,
    pub model: Option<ControllerModel>,
    pub transport: Option<TransportKind>,
    pub battery_pct: Option<u8>,
    pub charging: bool,
    pub buttons: u32,
    pub lx: f32,
    pub ly: f32,
    pub rx: f32,
    pub ry: f32,
    pub l2: f32,
    pub r2: f32,
}

impl GamepadSnapshot {
    #[inline]
    pub fn any_active_input(&self) -> bool {
        self.buttons != 0
            || self.lx.abs() > 0.25
            || self.ly.abs() > 0.25
            || self.rx.abs() > 0.25
            || self.ry.abs() > 0.25
            || self.l2 > 0.14
            || self.r2 > 0.14
    }

    pub fn status_line(&self) -> String {
        if !self.connected {
            return "Not connected (plug in USB or pair via Bluetooth)".into();
        }
        let name = self
            .model
            .map(ControllerModel::display_name)
            .unwrap_or("Controller");
        let bus = self.transport.map(TransportKind::label).unwrap_or("HID");
        if let Some(pct) = self.battery_pct {
            if self.charging {
                format!("{name} · {bus} · {pct}% (Charging)")
            } else {
                format!("{name} · {bus} · {pct}%")
            }
        } else {
            format!("{name} · {bus} · Connected")
        }
    }
}

/// Applies radial deadzone + smooth normalized rescale to a stick pair in `[-1.0, 1.0]`.
fn apply_radial_deadzone(raw_x: f32, raw_y: f32, deadzone: f32) -> (f32, f32) {
    let mag = (raw_x * raw_x + raw_y * raw_y).sqrt();
    if mag <= deadzone {
        return (0.0, 0.0);
    }
    let norm = ((mag - deadzone) / (1.0 - deadzone)).clamp(0.0, 1.0);
    let scale = norm / mag;
    ((raw_x * scale).clamp(-1.0, 1.0), (raw_y * scale).clamp(-1.0, 1.0))
}

#[inline]
fn u8_axis(v: u8) -> f32 {
    ((v as f32 - 127.5) / 127.5).clamp(-1.0, 1.0)
}

#[inline]
fn decode_hat(nibble: u8) -> u32 {
    match nibble & 0x0F {
        0 => btn::DPAD_UP,
        1 => btn::DPAD_UP | btn::DPAD_RIGHT,
        2 => btn::DPAD_RIGHT,
        3 => btn::DPAD_DOWN | btn::DPAD_RIGHT,
        4 => btn::DPAD_DOWN,
        5 => btn::DPAD_DOWN | btn::DPAD_LEFT,
        6 => btn::DPAD_LEFT,
        7 => btn::DPAD_UP | btn::DPAD_LEFT,
        _ => 0,
    }
}

#[inline]
fn decode_ps_buttons(b0: u8, b1: u8, b2: u8) -> u32 {
    let mut mask = decode_hat(b0 & 0x0F);
    if (b0 & 0x10) != 0 {
        mask |= btn::SQUARE;
    }
    if (b0 & 0x20) != 0 {
        mask |= btn::CROSS;
    }
    if (b0 & 0x40) != 0 {
        mask |= btn::CIRCLE;
    }
    if (b0 & 0x80) != 0 {
        mask |= btn::TRIANGLE;
    }
    if (b1 & 0x01) != 0 {
        mask |= btn::L1;
    }
    if (b1 & 0x02) != 0 {
        mask |= btn::R1;
    }
    if (b1 & 0x10) != 0 {
        mask |= btn::SHARE;
    }
    if (b1 & 0x20) != 0 {
        mask |= btn::OPTIONS;
    }
    if (b1 & 0x40) != 0 {
        mask |= btn::L3;
    }
    if (b1 & 0x80) != 0 {
        mask |= btn::R3;
    }
    if (b2 & 0x01) != 0 {
        mask |= btn::PS;
    }
    if (b2 & 0x02) != 0 {
        mask |= btn::TOUCHPAD;
    }
    mask
}

/// Pure decoder for Sony DualShock 4 HID reports (USB `0x01`, BT Basic `0x01`, BT Full `0x11`).
pub fn parse_ds4_report(data: &[u8], transport: TransportKind) -> Option<GamepadSnapshot> {
    if data.is_empty() {
        return None;
    }
    let off = match data[0] {
        0x01 if data.len() >= 10 => 1usize,
        0x11 if data.len() >= 12 => 3usize,
        _ => return None,
    };
    let (lx, ly) = apply_radial_deadzone(u8_axis(data[off]), u8_axis(data[off + 1]), 0.20);
    let (rx, ry) = apply_radial_deadzone(u8_axis(data[off + 2]), u8_axis(data[off + 3]), 0.22);
    let buttons = decode_ps_buttons(data[off + 4], data[off + 5], data[off + 6]);
    let l2 = data[off + 7] as f32 / 255.0;
    let r2 = data[off + 8] as f32 / 255.0;
    let (battery_pct, charging) = if data.len() > off + 29 {
        let status = data[off + 29];
        let chg = (status & 0x10) != 0;
        let lvl = status & 0x0F;
        let pct = if chg {
            (lvl.saturating_mul(10)).min(100)
        } else {
            ((lvl.saturating_add(1)).saturating_mul(10)).min(100)
        };
        (Some(pct), chg)
    } else {
        (None, false)
    };
    Some(GamepadSnapshot {
        connected: true,
        model: Some(ControllerModel::DualShock4),
        transport: Some(transport),
        battery_pct,
        charging,
        buttons,
        lx,
        ly,
        rx,
        ry,
        l2,
        r2,
    })
}

/// Pure decoder for Sony DualSense & DualSense Edge HID reports
/// (USB `0x01` 64B, BT Basic `0x01` 10B, BT Full `0x31` 78B).
pub fn parse_dualsense_report(
    data: &[u8],
    model: ControllerModel,
    transport: TransportKind,
) -> Option<GamepadSnapshot> {
    if data.is_empty() {
        return None;
    }
    let (lx_b, ly_b, rx_b, ry_b, l2_b, r2_b, b0, b1, b2, bat_opt) = match data[0] {
        // DualSense BT Full report (0x31): payload starts at byte 2 (triggers before buttons)
        0x31 if data.len() >= 12 => {
            let bat = data.get(54).copied();
            (
                data[2], data[3], data[4], data[5], data[6], data[7], data[9], data[10], data[11],
                bat,
            )
        }
        // DualSense USB full report (0x01, 64B): triggers at [5..7], buttons at [8..11]
        0x01 if transport == TransportKind::Usb && data.len() >= 11 => {
            let bat = data.get(53).copied();
            (
                data[1], data[2], data[3], data[4], data[5], data[6], data[8], data[9], data[10],
                bat,
            )
        }
        // DualSense BT Basic report (0x01, 10B): buttons at [5..8], triggers at [8..10]
        0x01 if data.len() >= 10 => (
            data[1], data[2], data[3], data[4], data[8], data[9], data[5], data[6], data[7], None,
        ),
        _ => return None,
    };

    let (lx, ly) = apply_radial_deadzone(u8_axis(lx_b), u8_axis(ly_b), 0.20);
    let (rx, ry) = apply_radial_deadzone(u8_axis(rx_b), u8_axis(ry_b), 0.22);
    let buttons = decode_ps_buttons(b0, b1, b2);
    let l2 = l2_b as f32 / 255.0;
    let r2 = r2_b as f32 / 255.0;
    let (battery_pct, charging) = match bat_opt {
        Some(status) => {
            let level = status & 0x0F;
            let state = (status >> 4) & 0x0F;
            let chg = state == 1;
            let pct = if state == 2 {
                100
            } else {
                (level.min(10).saturating_mul(10) + 5).min(100)
            };
            (Some(pct), chg)
        }
        None => (None, false),
    };

    Some(GamepadSnapshot {
        connected: true,
        model: Some(model),
        transport: Some(transport),
        battery_pct,
        charging,
        buttons,
        lx,
        ly,
        rx,
        ry,
        l2,
        r2,
    })
}

/// Standard IEEE 802.3 CRC-32 seeded with Bluetooth HID header byte `0xA2`
/// required by DualShock 4 (`0x11`) and DualSense (`0x31`) Bluetooth output reports.
pub fn ps_bt_crc32(seed_byte: u8, payload: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in std::iter::once(&seed_byte).chain(payload.iter()) {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Builds a Sony DualShock 4 USB (`0x05`, 32B) or Bluetooth (`0x11`, 78B) lightbar + rumble report.
pub fn build_ds4_output(
    transport: TransportKind,
    rgb: [u8; 3],
    rumble_light: u8,
    rumble_heavy: u8,
) -> Vec<u8> {
    if transport == TransportKind::Bluetooth {
        let mut buf = vec![0u8; 78];
        buf[0] = 0x11;
        buf[1] = 0xC0;
        buf[2] = 0x00;
        buf[3] = 0x07; // Enable rumble + lightbar RGB update
        buf[6] = rumble_light;
        buf[7] = rumble_heavy;
        buf[8] = rgb[0];
        buf[9] = rgb[1];
        buf[10] = rgb[2];
        let crc = ps_bt_crc32(0xA2, &buf[..74]);
        buf[74..78].copy_from_slice(&crc.to_le_bytes());
        buf
    } else {
        let mut buf = vec![0u8; 32];
        buf[0] = 0x05;
        buf[1] = 0xFF;
        buf[4] = rumble_light;
        buf[5] = rumble_heavy;
        buf[6] = rgb[0];
        buf[7] = rgb[1];
        buf[8] = rgb[2];
        buf
    }
}

/// Builds a Sony DualSense / Edge USB (`0x02`, 48B) or Bluetooth (`0x31`, 78B) lightbar + rumble report.
pub fn build_dualsense_output(
    transport: TransportKind,
    rgb: [u8; 3],
    rumble_light: u8,
    rumble_heavy: u8,
) -> Vec<u8> {
    if transport == TransportKind::Bluetooth {
        let mut buf = vec![0u8; 78];
        buf[0] = 0x31;
        buf[1] = 0x02;
        buf[2] = 0x03; // Compatible vibration motors
        buf[3] = 0x04; // Lightbar RGB color
        buf[4] = rumble_light;
        buf[5] = rumble_heavy;
        buf[46] = rgb[0];
        buf[47] = rgb[1];
        buf[48] = rgb[2];
        let crc = ps_bt_crc32(0xA2, &buf[..74]);
        buf[74..78].copy_from_slice(&crc.to_le_bytes());
        buf
    } else {
        let mut buf = vec![0u8; 48];
        buf[0] = 0x02;
        buf[1] = 0x03; // Compatible vibration motors
        buf[2] = 0x04; // Lightbar RGB color
        buf[3] = rumble_light;
        buf[4] = rumble_heavy;
        buf[45] = rgb[0];
        buf[46] = rgb[1];
        buf[47] = rgb[2];
        buf
    }
}

/// Pure XInput state decoder (fallback for DS4Windows / Steam Input virtual controllers).
pub fn parse_xinput_state(
    w_buttons: u16,
    b_left_trigger: u8,
    b_right_trigger: u8,
    s_thumb_lx: i16,
    s_thumb_ly: i16,
    s_thumb_rx: i16,
    s_thumb_ry: i16,
) -> GamepadSnapshot {
    let mut buttons = 0u32;
    if (w_buttons & 0x0001) != 0 {
        buttons |= btn::DPAD_UP;
    }
    if (w_buttons & 0x0002) != 0 {
        buttons |= btn::DPAD_DOWN;
    }
    if (w_buttons & 0x0004) != 0 {
        buttons |= btn::DPAD_LEFT;
    }
    if (w_buttons & 0x0008) != 0 {
        buttons |= btn::DPAD_RIGHT;
    }
    if (w_buttons & 0x0010) != 0 {
        buttons |= btn::OPTIONS;
    }
    if (w_buttons & 0x0020) != 0 {
        buttons |= btn::SHARE;
    }
    if (w_buttons & 0x0040) != 0 {
        buttons |= btn::L3;
    }
    if (w_buttons & 0x0080) != 0 {
        buttons |= btn::R3;
    }
    if (w_buttons & 0x0100) != 0 {
        buttons |= btn::L1;
    }
    if (w_buttons & 0x0200) != 0 {
        buttons |= btn::R1;
    }
    if (w_buttons & 0x1000) != 0 {
        buttons |= btn::CROSS; // A
    }
    if (w_buttons & 0x2000) != 0 {
        buttons |= btn::CIRCLE; // B
    }
    if (w_buttons & 0x4000) != 0 {
        buttons |= btn::SQUARE; // X
    }
    if (w_buttons & 0x8000) != 0 {
        buttons |= btn::TRIANGLE; // Y
    }
    // Invert Y so up == -1.0 matching HID convention!
    let (lx, ly) = apply_radial_deadzone(
        s_thumb_lx as f32 / 32767.0,
        -(s_thumb_ly as f32 / 32767.0),
        0.22,
    );
    let (rx, ry) = apply_radial_deadzone(
        s_thumb_rx as f32 / 32767.0,
        -(s_thumb_ry as f32 / 32767.0),
        0.24,
    );
    GamepadSnapshot {
        connected: true,
        model: Some(ControllerModel::XInputCompat),
        transport: Some(TransportKind::XInput),
        battery_pct: None,
        charging: false,
        buttons,
        lx,
        ly,
        rx,
        ry,
        l2: b_left_trigger as f32 / 255.0,
        r2: b_right_trigger as f32 / 255.0,
    }
}

// ---------------------------------------------------------------------------
// Dynamic Win32 HID + SetupAPI + XInput FFI (Zero new crates, MinGW/MSVC safe)
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct SpDeviceInterfaceData {
    cb_size: u32,
    interface_class_guid: Guid,
    flags: u32,
    reserved: usize,
}

#[repr(C)]
struct HiddAttributes {
    size: u32,
    vendor_id: u16,
    product_id: u16,
    version_number: u16,
}

#[repr(C)]
#[derive(Default)]
struct HidpCaps {
    usage: u16,
    usage_page: u16,
    input_report_byte_length: u16,
    output_report_byte_length: u16,
    feature_report_byte_length: u16,
    reserved: [u16; 17],
    _rest: [u16; 10],
}

#[repr(C)]
#[derive(Default)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    h_event: *mut c_void,
}

#[repr(C)]
#[derive(Default)]
struct XInputGamepad {
    w_buttons: u16,
    b_left_trigger: u8,
    b_right_trigger: u8,
    s_thumb_lx: i16,
    s_thumb_ly: i16,
    s_thumb_rx: i16,
    s_thumb_ry: i16,
}

#[repr(C)]
#[derive(Default)]
struct XInputState {
    dw_packet_number: u32,
    gamepad: XInputGamepad,
}

#[repr(C)]
#[derive(Default)]
struct XInputVibration {
    w_left_motor_speed: u16,
    w_right_motor_speed: u16,
}

const INVALID_HANDLE: *mut c_void = (-1isize) as *mut c_void;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const DIGCF_PRESENT: u32 = 0x0000_0002;
const DIGCF_DEVICEINTERFACE: u32 = 0x0000_0010;
const WAIT_OBJECT_0: u32 = 0;
const ERROR_IO_PENDING: u32 = 997;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        sec: *mut c_void,
        disp: u32,
        flags: u32,
        template: *mut c_void,
    ) -> *mut c_void;
    fn ReadFile(
        file: *mut c_void,
        buf: *mut u8,
        len: u32,
        read: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;
    fn WriteFile(
        file: *mut c_void,
        buf: *const u8,
        len: u32,
        written: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;
    fn CloseHandle(h: *mut c_void) -> i32;
    fn CreateEventW(sec: *mut c_void, manual: i32, init: i32, name: *const u16) -> *mut c_void;
    fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
    fn GetOverlappedResult(
        file: *mut c_void,
        ov: *mut Overlapped,
        transferred: *mut u32,
        wait: i32,
    ) -> i32;
    fn CancelIo(file: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

type HidDGetHidGuidFn = unsafe extern "system" fn(*mut Guid);
type HidDGetAttributesFn = unsafe extern "system" fn(*mut c_void, *mut HiddAttributes) -> u8;
type HidDGetPreparsedDataFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> u8;
type HidDFreePreparsedDataFn = unsafe extern "system" fn(*mut c_void) -> u8;
type HidPGetCapsFn = unsafe extern "system" fn(*mut c_void, *mut HidpCaps) -> i32;
type HidDGetFeatureFn = unsafe extern "system" fn(*mut c_void, *mut u8, u32) -> u8;
type SetupDiGetClassDevsWFn =
    unsafe extern "system" fn(*const Guid, *const u16, *mut c_void, u32) -> *mut c_void;
type SetupDiEnumDeviceInterfacesFn =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *const Guid, u32, *mut SpDeviceInterfaceData) -> i32;
type SetupDiGetDeviceInterfaceDetailWFn = unsafe extern "system" fn(
    *mut c_void,
    *mut SpDeviceInterfaceData,
    *mut u8,
    u32,
    *mut u32,
    *mut c_void,
) -> i32;
type SetupDiDestroyDeviceInfoListFn = unsafe extern "system" fn(*mut c_void) -> i32;
type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;
type XInputSetStateFn = unsafe extern "system" fn(u32, *mut XInputVibration) -> u32;

struct WinGamepadApis {
    hid_guid: Option<HidDGetHidGuidFn>,
    hid_attrs: Option<HidDGetAttributesFn>,
    hid_get_ppd: Option<HidDGetPreparsedDataFn>,
    hid_free_ppd: Option<HidDFreePreparsedDataFn>,
    hid_caps: Option<HidPGetCapsFn>,
    hid_feature: Option<HidDGetFeatureFn>,
    setup_get_devs: Option<SetupDiGetClassDevsWFn>,
    setup_enum: Option<SetupDiEnumDeviceInterfacesFn>,
    setup_detail: Option<SetupDiGetDeviceInterfaceDetailWFn>,
    setup_destroy: Option<SetupDiDestroyDeviceInfoListFn>,
    xinput_get: Option<XInputGetStateFn>,
    xinput_set: Option<XInputSetStateFn>,
}

unsafe impl Send for WinGamepadApis {}
unsafe impl Sync for WinGamepadApis {}

fn utf16_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn apis() -> &'static WinGamepadApis {
    static APIS: OnceLock<WinGamepadApis> = OnceLock::new();
    APIS.get_or_init(|| unsafe {
        let hid = LoadLibraryW(utf16_z("hid.dll").as_ptr());
        let setup = LoadLibraryW(utf16_z("setupapi.dll").as_ptr());
        let mut xinp = LoadLibraryW(utf16_z("xinput1_4.dll").as_ptr());
        if xinp.is_null() {
            xinp = LoadLibraryW(utf16_z("xinput1_3.dll").as_ptr());
        }
        if xinp.is_null() {
            xinp = LoadLibraryW(utf16_z("xinput9_1_0.dll").as_ptr());
        }
        let sym = |m: *mut c_void, n: &CStr| -> *mut c_void {
            if m.is_null() {
                std::ptr::null_mut()
            } else {
                GetProcAddress(m, n.as_ptr().cast())
            }
        };
        macro_rules! load {
            ($m:expr, $n:expr) => {{
                let p = sym($m, $n);
                (!p.is_null()).then(|| std::mem::transmute(p))
            }};
        }
        WinGamepadApis {
            hid_guid: load!(hid, c"HidD_GetHidGuid"),
            hid_attrs: load!(hid, c"HidD_GetAttributes"),
            hid_get_ppd: load!(hid, c"HidD_GetPreparsedData"),
            hid_free_ppd: load!(hid, c"HidD_FreePreparsedData"),
            hid_caps: load!(hid, c"HidP_GetCaps"),
            hid_feature: load!(hid, c"HidD_GetFeature"),
            setup_get_devs: load!(setup, c"SetupDiGetClassDevsW"),
            setup_enum: load!(setup, c"SetupDiEnumDeviceInterfaces"),
            setup_detail: load!(setup, c"SetupDiGetDeviceInterfaceDetailW"),
            setup_destroy: load!(setup, c"SetupDiDestroyDeviceInfoList"),
            xinput_get: load!(xinp, c"XInputGetState"),
            xinput_set: load!(xinp, c"XInputSetState"),
        }
    })
}

struct OpenHidPad {
    handle: *mut c_void,
    read_ev: *mut c_void,
    write_ev: *mut c_void,
    model: ControllerModel,
    transport: TransportKind,
    input_len: usize,
    output_len: usize,
    can_write: bool,
}

impl Drop for OpenHidPad {
    fn drop(&mut self) {
        unsafe {
            if !self.handle.is_null() && self.handle != INVALID_HANDLE {
                let _ = CancelIo(self.handle);
                let _ = CloseHandle(self.handle);
            }
            if !self.read_ev.is_null() {
                let _ = CloseHandle(self.read_ev);
            }
            if !self.write_ev.is_null() {
                let _ = CloseHandle(self.write_ev);
            }
        }
    }
}

unsafe fn open_sony_hid_pad() -> Option<OpenHidPad> {
    let a = apis();
    let (
        Some(hid_guid),
        Some(hid_attrs),
        Some(hid_get_ppd),
        Some(hid_free_ppd),
        Some(hid_caps),
        Some(setup_get_devs),
        Some(setup_enum),
        Some(setup_detail),
        Some(setup_destroy),
    ) = (
        a.hid_guid,
        a.hid_attrs,
        a.hid_get_ppd,
        a.hid_free_ppd,
        a.hid_caps,
        a.setup_get_devs,
        a.setup_enum,
        a.setup_detail,
        a.setup_destroy,
    )
    else {
        return None;
    };

    let mut guid = Guid::default();
    hid_guid(&mut guid);
    let dev_info = setup_get_devs(
        &guid,
        std::ptr::null(),
        std::ptr::null_mut(),
        DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
    );
    if dev_info.is_null() || dev_info == INVALID_HANDLE {
        return None;
    }

    let mut found = None;
    let mut index = 0u32;
    loop {
        let mut iface = SpDeviceInterfaceData {
            cb_size: std::mem::size_of::<SpDeviceInterfaceData>() as u32,
            interface_class_guid: Guid::default(),
            flags: 0,
            reserved: 0,
        };
        if setup_enum(dev_info, std::ptr::null_mut(), &guid, index, &mut iface) == 0 {
            break;
        }
        index += 1;

        let mut req_size = 0u32;
        let _ = setup_detail(
            dev_info,
            &mut iface,
            std::ptr::null_mut(),
            0,
            &mut req_size,
            std::ptr::null_mut(),
        );
        if req_size < 8 || req_size > 4096 {
            continue;
        }
        let mut detail_buf = vec![0u8; req_size as usize];
        // On 64-bit Windows SP_DEVICE_INTERFACE_DETAIL_DATA_W.cbSize == 8 (4-byte u32 + 2-byte wchar + 2 pad).
        let cb: u32 = if std::mem::size_of::<usize>() == 8 { 8 } else { 6 };
        detail_buf[0..4].copy_from_slice(&cb.to_le_bytes());
        if setup_detail(
            dev_info,
            &mut iface,
            detail_buf.as_mut_ptr(),
            req_size,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) == 0
        {
            continue;
        }
        let path_ptr = detail_buf.as_ptr().add(4).cast::<u16>();

        // Open RW first (for lightbar + micro-haptics), falling back to read-only if restricted.
        let mut can_write = true;
        let mut handle = CreateFileW(
            path_ptr,
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            std::ptr::null_mut(),
        );
        if handle.is_null() || handle == INVALID_HANDLE {
            can_write = false;
            handle = CreateFileW(
                path_ptr,
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            );
        }
        if handle.is_null() || handle == INVALID_HANDLE {
            continue;
        }

        let mut attrs = HiddAttributes {
            size: std::mem::size_of::<HiddAttributes>() as u32,
            vendor_id: 0,
            product_id: 0,
            version_number: 0,
        };
        if hid_attrs(handle, &mut attrs) == 0 {
            let _ = CloseHandle(handle);
            continue;
        }
        let Some(model) = ControllerModel::from_vid_pid(attrs.vendor_id, attrs.product_id) else {
            let _ = CloseHandle(handle);
            continue;
        };

        let mut ppd: *mut c_void = std::ptr::null_mut();
        if hid_get_ppd(handle, &mut ppd) == 0 || ppd.is_null() {
            let _ = CloseHandle(handle);
            continue;
        }
        let mut caps = HidpCaps::default();
        let cap_ok = hid_caps(ppd, &mut caps) >= 0;
        let _ = hid_free_ppd(ppd);
        // Strictly match Generic Desktop Gamepad (usage_page = 0x01, usage = 0x05).
        if !cap_ok || caps.usage_page != 0x01 || caps.usage != 0x05 {
            let _ = CloseHandle(handle);
            continue;
        }

        let input_len = (caps.input_report_byte_length as usize).max(64);
        let output_len = caps.output_report_byte_length as usize;
        // Sony Bluetooth HID reports have input length > 64 (78 or 547) vs USB == 64!
        let transport = if caps.input_report_byte_length > 64 {
            TransportKind::Bluetooth
        } else {
            TransportKind::Usb
        };

        // Unlock full Bluetooth input & lightbar reports on DS4 (Feature 0x02) / DualSense (Feature 0x05).
        if transport == TransportKind::Bluetooth {
            if let Some(get_feat) = a.hid_feature {
                let mut fbuf = vec![0u8; (caps.feature_report_byte_length as usize).max(64)];
                fbuf[0] = match model {
                    ControllerModel::DualShock4 => 0x02,
                    _ => 0x05,
                };
                let _ = get_feat(handle, fbuf.as_mut_ptr(), fbuf.len() as u32);
            }
        }

        let read_ev = CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null());
        let write_ev = CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null());
        found = Some(OpenHidPad {
            handle,
            read_ev,
            write_ev,
            model,
            transport,
            input_len,
            output_len,
            can_write,
        });
        break;
    }

    let _ = setup_destroy(dev_info);
    found
}

impl OpenHidPad {
    unsafe fn read_report(&self, buf: &mut [u8], timeout_ms: u32) -> Result<usize, ()> {
        let mut ov = Overlapped {
            h_event: self.read_ev,
            ..Default::default()
        };
        let mut n = 0u32;
        let ok = ReadFile(self.handle, buf.as_mut_ptr(), buf.len() as u32, &mut n, &mut ov);
        if ok != 0 {
            return Ok(n as usize);
        }
        let err = GetLastError();
        if err != ERROR_IO_PENDING {
            return Err(());
        }
        if WaitForSingleObject(self.read_ev, timeout_ms) == WAIT_OBJECT_0 {
            if GetOverlappedResult(self.handle, &mut ov, &mut n, 0) != 0 {
                return Ok(n as usize);
            }
            return Err(());
        }
        let _ = CancelIo(self.handle);
        let _ = GetOverlappedResult(self.handle, &mut ov, &mut n, 1);
        Ok(0)
    }

    unsafe fn write_output(&self, rgb: [u8; 3], light: u8, heavy: u8) {
        if !self.can_write || self.output_len == 0 {
            return;
        }
        let mut pkt = match self.model {
            ControllerModel::DualShock4 => build_ds4_output(self.transport, rgb, light, heavy),
            _ => build_dualsense_output(self.transport, rgb, light, heavy),
        };
        if pkt.len() < self.output_len {
            pkt.resize(self.output_len, 0);
        } else if pkt.len() > self.output_len {
            pkt.truncate(self.output_len);
        }
        let mut ov = Overlapped {
            h_event: self.write_ev,
            ..Default::default()
        };
        let mut written = 0u32;
        let ok = WriteFile(
            self.handle,
            pkt.as_ptr(),
            pkt.len() as u32,
            &mut written,
            &mut ov,
        );
        if ok == 0 && GetLastError() == ERROR_IO_PENDING {
            let _ = WaitForSingleObject(self.write_ev, 12);
            let _ = GetOverlappedResult(self.handle, &mut ov, &mut written, 0);
        }
    }
}

struct SharedState {
    snapshot: Mutex<GamepadSnapshot>,
    focused: AtomicBool,
    lightbar_enabled: AtomicBool,
    haptics_enabled: AtomicBool,
    // Packed RGB: 0x00RRGGBB
    desired_rgb: AtomicU32,
    // Pending micro-rumble pulse strength (0 = none, 1..=255)
    pulse_strength: AtomicU32,
    stop: AtomicBool,
}

/// Process-scoped background Windows DualShock 4 / DualSense + XInput host.
pub struct GamepadHost {
    shared: Arc<SharedState>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for GamepadHost {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

impl GamepadHost {
    pub fn start(lightbar_sync: bool, haptics: bool) -> Self {
        let shared = Arc::new(SharedState {
            snapshot: Mutex::new(GamepadSnapshot::default()),
            focused: AtomicBool::new(false),
            lightbar_enabled: AtomicBool::new(lightbar_sync),
            haptics_enabled: AtomicBool::new(haptics),
            desired_rgb: AtomicU32::new(0x00E5_C486), // Walkman signature gold
            pulse_strength: AtomicU32::new(0),
            stop: AtomicBool::new(false),
        });
        let s = shared.clone();
        let worker = thread::Builder::new()
            .name("wm-gamepad".into())
            .spawn(move || poll_loop(s))
            .ok();
        Self { shared, worker }
    }

    pub fn set_window_focused(&self, focused: bool) {
        self.shared.focused.store(focused, Ordering::Relaxed);
    }

    pub fn set_preferences(&self, lightbar_sync: bool, haptics: bool) {
        self.shared
            .lightbar_enabled
            .store(lightbar_sync, Ordering::Relaxed);
        self.shared
            .haptics_enabled
            .store(haptics, Ordering::Relaxed);
    }

    pub fn set_lightbar_rgb(&self, rgb: [u8; 3]) {
        let packed = ((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | (rgb[2] as u32);
        self.shared.desired_rgb.store(packed, Ordering::Relaxed);
    }

    /// Triggers a subtle, short (~20 ms) tactile DualShock/DualSense micro-pulse.
    pub fn trigger_haptic_tick(&self, strength: u8) {
        if self.shared.focused.load(Ordering::Relaxed)
            && self.shared.haptics_enabled.load(Ordering::Relaxed)
        {
            self.shared
                .pulse_strength
                .store(strength as u32, Ordering::Relaxed);
        }
    }

    pub fn snapshot(&self) -> GamepadSnapshot {
        self.shared
            .snapshot
            .lock()
            .map(|g| *g)
            .unwrap_or_default()
    }
}

fn poll_loop(shared: Arc<SharedState>) {
    let mut hid_pad: Option<OpenHidPad> = None;
    let mut xinput_slot: Option<u32> = None;
    let mut last_scan = Instant::now() - Duration::from_secs(5);
    let mut last_rgb_sent = u32::MAX;
    let mut last_out_at = Instant::now() - Duration::from_secs(1);
    let mut rumble_until: Option<Instant> = None;
    let mut was_focused = false;
    let mut read_buf = vec![0u8; 547];

    while !shared.stop.load(Ordering::Acquire) {
        let focused = shared.focused.load(Ordering::Relaxed);

        // Hot-plug discovery every ~1.5 s when disconnected (zero CPU spam!)
        if hid_pad.is_none() && last_scan.elapsed() >= Duration::from_millis(1500) {
            last_scan = Instant::now();
            hid_pad = unsafe { open_sony_hid_pad() };
            if hid_pad.is_some() {
                xinput_slot = None;
                last_rgb_sent = u32::MAX;
            }
        }

        if let Some(ref pad) = hid_pad {
            if read_buf.len() < pad.input_len {
                read_buf.resize(pad.input_len, 0);
            }
            match unsafe { pad.read_report(&mut read_buf[..pad.input_len], 12) } {
                Ok(n) if n >= 10 => {
                    let parsed = match pad.model {
                        ControllerModel::DualShock4 => {
                            parse_ds4_report(&read_buf[..n], pad.transport)
                        }
                        _ => parse_dualsense_report(&read_buf[..n], pad.model, pad.transport),
                    };
                    if let Some(snap) = parsed {
                        if let Ok(mut g) = shared.snapshot.lock() {
                            *g = snap;
                        }
                    }
                }
                Ok(_) => {}
                Err(()) => {
                    // Unplugged or Bluetooth sleep -> clean disconnect!
                    hid_pad = None;
                    rumble_until = None;
                    if let Ok(mut g) = shared.snapshot.lock() {
                        *g = GamepadSnapshot::default();
                    }
                    continue;
                }
            }

            // Lightbar + subtle micro-haptics strictly while Walkman is focused (game-safe!).
            if focused {
                let mut need_send = false;
                let pulse = shared.pulse_strength.swap(0, Ordering::Relaxed) as u8;
                let mut light_rumble = 0u8;
                let mut heavy_rumble = 0u8;
                if pulse > 0 && shared.haptics_enabled.load(Ordering::Relaxed) {
                    light_rumble = pulse;
                    heavy_rumble = pulse / 3;
                    rumble_until = Some(Instant::now() + Duration::from_millis(22));
                    need_send = true;
                } else if let Some(until) = rumble_until {
                    if Instant::now() >= until {
                        rumble_until = None;
                        need_send = true;
                    }
                }
                let rgb_packed = if shared.lightbar_enabled.load(Ordering::Relaxed) {
                    shared.desired_rgb.load(Ordering::Relaxed)
                } else {
                    0x0010_141E // Calm dim neutral blue-gray when album sync off
                };
                if rgb_packed != last_rgb_sent && last_out_at.elapsed() >= Duration::from_millis(90)
                {
                    need_send = true;
                }
                if need_send {
                    let rgb = [
                        ((rgb_packed >> 16) & 0xFF) as u8,
                        ((rgb_packed >> 8) & 0xFF) as u8,
                        (rgb_packed & 0xFF) as u8,
                    ];
                    unsafe { pad.write_output(rgb, light_rumble, heavy_rumble) };
                    last_rgb_sent = rgb_packed;
                    last_out_at = Instant::now();
                }
            } else if was_focused && rumble_until.is_some() {
                // Immediately zero rumble on focus loss so games take over cleanly!
                rumble_until = None;
                let rgb = [
                    ((last_rgb_sent >> 16) & 0xFF) as u8,
                    ((last_rgb_sent >> 8) & 0xFF) as u8,
                    (last_rgb_sent & 0xFF) as u8,
                ];
                unsafe { pad.write_output(rgb, 0, 0) };
            }
            was_focused = focused;
            continue;
        }

        // XInput fallback (only when NO native Sony HID device is open -> DS4Windows/Steam compat)
        if let Some(xget) = apis().xinput_get {
            let mut active = None;
            let slots: [u32; 4] = if let Some(s) = xinput_slot {
                [s, (s + 1) % 4, (s + 2) % 4, (s + 3) % 4]
            } else {
                [0, 1, 2, 3]
            };
            for slot in slots {
                let mut st = XInputState::default();
                if unsafe { xget(slot, &mut st) } == 0 {
                    xinput_slot = Some(slot);
                    active = Some(parse_xinput_state(
                        st.gamepad.w_buttons,
                        st.gamepad.b_left_trigger,
                        st.gamepad.b_right_trigger,
                        st.gamepad.s_thumb_lx,
                        st.gamepad.s_thumb_ly,
                        st.gamepad.s_thumb_rx,
                        st.gamepad.s_thumb_ry,
                    ));
                    break;
                }
            }
            if let Some(snap) = active {
                if let Ok(mut g) = shared.snapshot.lock() {
                    *g = snap;
                }
                if let (Some(slot), Some(xset)) = (xinput_slot, apis().xinput_set) {
                    if focused {
                        let pulse = shared.pulse_strength.swap(0, Ordering::Relaxed);
                        if pulse > 0 && shared.haptics_enabled.load(Ordering::Relaxed) {
                            let mut vib = XInputVibration {
                                w_left_motor_speed: (pulse * 120).min(24_000) as u16,
                                w_right_motor_speed: (pulse * 200).min(36_000) as u16,
                            };
                            unsafe {
                                let _ = xset(slot, &mut vib);
                            }
                            rumble_until = Some(Instant::now() + Duration::from_millis(22));
                        } else if rumble_until.is_some_and(|u| Instant::now() >= u) {
                            rumble_until = None;
                            let mut vib = XInputVibration::default();
                            unsafe {
                                let _ = xset(slot, &mut vib);
                            }
                        }
                    } else if was_focused && rumble_until.is_some() {
                        rumble_until = None;
                        let mut vib = XInputVibration::default();
                        unsafe {
                            let _ = xset(slot, &mut vib);
                        }
                    }
                }
                was_focused = focused;
                thread::sleep(Duration::from_millis(8));
                continue;
            } else if xinput_slot.is_some() {
                xinput_slot = None;
                if let Ok(mut g) = shared.snapshot.lock() {
                    *g = GamepadSnapshot::default();
                }
            }
        }

        was_focused = focused;
        thread::sleep(Duration::from_millis(40));
    }

    // Ensure rumble stops cleanly on shutdown
    if let Some(ref pad) = hid_pad {
        if rumble_until.is_some() {
            unsafe { pad.write_output([0x28, 0x24, 0x1A], 0, 0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_dualshock4_usb_and_bluetooth_full_reports() {
        // DS4 USB report 0x01
        let mut usb = vec![0u8; 64];
        usb[0] = 0x01;
        usb[1] = 255; // LX right
        usb[2] = 128; // LY neutral
        usb[3] = 128;
        usb[4] = 0; // RY up
        usb[5] = 0x20 | 0x02; // Cross + D-Pad Right (hat=2)
        usb[6] = 0x02 | 0x20; // R1 + Options
        usb[7] = 0x02; // Touchpad click
        usb[8] = 128; // L2 ~0.5
        usb[9] = 255; // R2 1.0
        usb[30] = 0x07; // Not charging, level 7 -> 80%
        let s = parse_ds4_report(&usb, TransportKind::Usb).unwrap();
        assert_eq!(s.model, Some(ControllerModel::DualShock4));
        assert!((s.lx - 1.0).abs() < 0.02);
        assert!((s.ry + 1.0).abs() < 0.02);
        assert_ne!(s.buttons & btn::CROSS, 0);
        assert_ne!(s.buttons & btn::DPAD_RIGHT, 0);
        assert_ne!(s.buttons & btn::R1, 0);
        assert_ne!(s.buttons & btn::OPTIONS, 0);
        assert_ne!(s.buttons & btn::TOUCHPAD, 0);
        assert!((s.r2 - 1.0).abs() < 0.01);
        assert_eq!(s.battery_pct, Some(80));
        assert!(!s.charging);

        // DS4 BT full report 0x11 (+2 offset)
        let mut bt = vec![0u8; 78];
        bt[0] = 0x11;
        bt[3] = 128;
        bt[4] = 128;
        bt[5] = 128;
        bt[6] = 128;
        bt[7] = 0x40 | 0x04; // Circle + D-Pad Down (hat=4)
        bt[8] = 0x01; // L1
        bt[32] = 0x15; // Charging, level 5 -> 50%
        let sb = parse_ds4_report(&bt, TransportKind::Bluetooth).unwrap();
        assert_ne!(sb.buttons & btn::CIRCLE, 0);
        assert_ne!(sb.buttons & btn::DPAD_DOWN, 0);
        assert_ne!(sb.buttons & btn::L1, 0);
        assert_eq!(sb.battery_pct, Some(50));
        assert!(sb.charging);
    }

    #[test]
    fn decodes_dualsense_usb_and_bluetooth_full_reports() {
        // DualSense USB report 0x01 (triggers at [5..7], buttons at [8..11])
        let mut usb = vec![0u8; 64];
        usb[0] = 0x01;
        usb[1] = 128;
        usb[2] = 128;
        usb[3] = 128;
        usb[4] = 128;
        usb[5] = 200; // L2
        usb[6] = 50; // R2
        usb[8] = 0x80 | 0x00; // Triangle + D-Pad Up (hat=0)
        usb[9] = 0x10 | 0x80; // Create + R3
        usb[10] = 0x01; // PS
        usb[53] = 0x16; // Charging, level 6 -> 65%
        let s = parse_dualsense_report(&usb, ControllerModel::DualSense, TransportKind::Usb).unwrap();
        assert_eq!(s.model, Some(ControllerModel::DualSense));
        assert!((s.l2 - (200.0 / 255.0)).abs() < 0.01);
        assert_ne!(s.buttons & btn::TRIANGLE, 0);
        assert_ne!(s.buttons & btn::DPAD_UP, 0);
        assert_ne!(s.buttons & btn::SHARE, 0);
        assert_ne!(s.buttons & btn::R3, 0);
        assert_ne!(s.buttons & btn::PS, 0);
        assert!(s.charging);
        assert_eq!(s.battery_pct, Some(65));

        // DualSense BT full report 0x31
        let mut bt = vec![0u8; 78];
        bt[0] = 0x31;
        bt[2] = 0; // LX left
        bt[3] = 128;
        bt[4] = 128;
        bt[5] = 128;
        bt[6] = 0;
        bt[7] = 255; // R2
        bt[9] = 0x10 | 0x06; // Square + D-Pad Left (hat=6)
        bt[10] = 0x40; // L3
        bt[54] = 0x20; // Full battery
        let sb = parse_dualsense_report(
            &bt,
            ControllerModel::DualSenseEdge,
            TransportKind::Bluetooth,
        )
        .unwrap();
        assert_eq!(sb.model, Some(ControllerModel::DualSenseEdge));
        assert!((sb.lx + 1.0).abs() < 0.02);
        assert!((sb.r2 - 1.0).abs() < 0.01);
        assert_ne!(sb.buttons & btn::SQUARE, 0);
        assert_ne!(sb.buttons & btn::DPAD_LEFT, 0);
        assert_ne!(sb.buttons & btn::L3, 0);
        assert_eq!(sb.battery_pct, Some(100));
    }

    #[test]
    fn bluetooth_output_reports_append_valid_crc32() {
        let ds4 = build_ds4_output(TransportKind::Bluetooth, [0xE5, 0xC4, 0x86], 40, 15);
        assert_eq!(ds4.len(), 78);
        assert_eq!(ds4[0], 0x11);
        let expected_ds4 = ps_bt_crc32(0xA2, &ds4[..74]).to_le_bytes();
        assert_eq!(&ds4[74..78], &expected_ds4);

        let ds5 = build_dualsense_output(TransportKind::Bluetooth, [0xE5, 0xC4, 0x86], 40, 15);
        assert_eq!(ds5.len(), 78);
        assert_eq!(ds5[0], 0x31);
        let expected_ds5 = ps_bt_crc32(0xA2, &ds5[..74]).to_le_bytes();
        assert_eq!(&ds5[74..78], &expected_ds5);
    }

    #[test]
    fn xinput_mapping_matches_playstation_layout() {
        let s = parse_xinput_state(0x1000 | 0x0200 | 0x0001, 0, 255, 0, 32767, 0, 0);
        assert_ne!(s.buttons & btn::CROSS, 0);
        assert_ne!(s.buttons & btn::R1, 0);
        assert_ne!(s.buttons & btn::DPAD_UP, 0);
        assert!((s.ly + 1.0).abs() < 0.02); // Up is negative Y
        assert!((s.r2 - 1.0).abs() < 0.01);
    }
}
