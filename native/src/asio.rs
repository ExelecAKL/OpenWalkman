//! Windows pure-Rust zero-crate ASIO 2.3 COM bridge.
//! - Discovers installed ASIO DAC drivers from `HKLM\SOFTWARE\ASIO`
//! - Negotiates Native 1-bit DSD64 / DSD128 / DSD256 / DSD512 (`kASIODSDFormat`,
//!   `ASIOSTDSDInt8MSB1` / `ASIOSTDSDInt8LSB1` / `ASIOSTDSDInt8NER8`)
//! - Supports ASIO DoP v1.1 (`Int32LSB` / `Int24LSB` at 176.4 / 352.8 / 705.6 kHz)
//! - Supports bit-exact PCM playback when an ASIO DAC is chosen in Audio Output

use core::ffi::{c_char, c_void};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};
use windows::{
    core::GUID,
    Win32::System::Com::{
        CLSIDFromString, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    },
};

pub const ASIO_PREFIX: &str = "ASIO · ";

const ASE_OK: i32 = 0;
const ASE_SUCCESS: i32 = 0x3f4847a0;
const K_ASIO_SET_IO_FORMAT: i32 = 0x23111961;
const K_ASIO_CAN_DO_IO_FORMAT: i32 = 0x23112004;
const K_ASIO_PCM_FORMAT: i32 = 0;
const K_ASIO_DSD_FORMAT: i32 = 1;

const ASIO_ST_INT16_LSB: i32 = 16;
const ASIO_ST_INT24_LSB: i32 = 17;
const ASIO_ST_INT32_LSB: i32 = 18;
const ASIO_ST_FLOAT32_LSB: i32 = 19;
const ASIO_ST_DSD_INT8_LSB1: i32 = 32;
const ASIO_ST_DSD_INT8_MSB1: i32 = 33;
const ASIO_ST_DSD_INT8_NER8: i32 = 40;

const K_ASIO_SELECTOR_SUPPORTED: i32 = 1;
const K_ASIO_ENGINE_VERSION: i32 = 2;
const K_ASIO_RESET_REQUEST: i32 = 3;
const K_ASIO_RESYNC_REQUEST: i32 = 5;
const K_ASIO_SUPPORTS_TIME_INFO: i32 = 7;

#[derive(Clone, Debug)]
pub struct DriverInfo {
    pub name: String,
    pub clsid: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Raw 1-bit Native DSD (`lsb_first = true` for `ASIOSTDSDInt8LSB1`).
    NativeDsd { lsb_first: bool },
    /// DoP v1.1 packed into 32-bit or 24-bit ASIO PCM containers.
    Dop { container_bytes: usize },
    /// Bit-exact PCM (`f32` converted to native ASIO sample type).
    Pcm { sample_type: i32 },
}

#[repr(C)]
struct IAsioVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    init: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    get_driver_name: unsafe extern "system" fn(*mut c_void, *mut c_char),
    get_driver_version: unsafe extern "system" fn(*mut c_void) -> i32,
    get_error_message: unsafe extern "system" fn(*mut c_void, *mut c_char),
    start: unsafe extern "system" fn(*mut c_void) -> i32,
    stop: unsafe extern "system" fn(*mut c_void) -> i32,
    get_channels: unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32) -> i32,
    get_latencies: unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32) -> i32,
    get_buffer_size:
        unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32, *mut i32, *mut i32) -> i32,
    can_sample_rate: unsafe extern "system" fn(*mut c_void, f64) -> i32,
    get_sample_rate: unsafe extern "system" fn(*mut c_void, *mut f64) -> i32,
    set_sample_rate: unsafe extern "system" fn(*mut c_void, f64) -> i32,
    get_clock_sources: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i32) -> i32,
    set_clock_source: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    get_sample_position: unsafe extern "system" fn(*mut c_void, *mut i64, *mut i64) -> i32,
    get_channel_info: unsafe extern "system" fn(*mut c_void, *mut AsioChannelInfo) -> i32,
    create_buffers: unsafe extern "system" fn(
        *mut c_void,
        *mut AsioBufferInfo,
        i32,
        i32,
        *const AsioCallbacks,
    ) -> i32,
    dispose_buffers: unsafe extern "system" fn(*mut c_void) -> i32,
    control_panel: unsafe extern "system" fn(*mut c_void) -> i32,
    future: unsafe extern "system" fn(*mut c_void, i32, *mut c_void) -> i32,
    output_ready: unsafe extern "system" fn(*mut c_void) -> i32,
}

#[repr(C)]
struct IAsio {
    vtbl: *const IAsioVtbl,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AsioBufferInfo {
    is_input: i32,
    channel_num: i32,
    buffers: [*mut c_void; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AsioChannelInfo {
    channel: i32,
    is_input: i32,
    is_active: i32,
    channel_group: i32,
    sample_type: i32,
    name: [u8; 32],
}

#[repr(C)]
struct AsioIoFormat {
    format_type: i32,
    future: [u8; 508],
}

#[repr(C)]
struct AsioCallbacks {
    buffer_switch: unsafe extern "C" fn(i32, i32),
    sample_rate_did_change: unsafe extern "C" fn(f64),
    asio_message: unsafe extern "C" fn(i32, i32, *mut c_void, *mut f64) -> i32,
    buffer_switch_time_info: unsafe extern "C" fn(*mut c_void, i32, i32) -> *mut c_void,
}

// Win32 Registry FFI from advapi32.dll (zero extra Cargo dependencies)
type HKEY = isize;
const HKEY_LOCAL_MACHINE: HKEY = -2147483646isize; // 0x80000002
const KEY_READ: u32 = 0x20019;
const REG_SZ: u32 = 1;

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(
        hkey: HKEY,
        subkey: *const u16,
        options: u32,
        sam: u32,
        result: *mut HKEY,
    ) -> i32;
    fn RegEnumKeyExW(
        hkey: HKEY,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_len: *mut u32,
        last_write: *mut u64,
    ) -> i32;
    fn RegQueryValueExW(
        hkey: HKEY,
        value_name: *const u16,
        reserved: *mut u32,
        val_type: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> i32;
    fn RegCloseKey(hkey: HKEY) -> i32;
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn reg_read_string(hkey: HKEY, name: &str) -> Option<String> {
    let wname = wide_z(name);
    let mut ty = 0u32;
    let mut len = 0u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            wname.as_ptr(),
            core::ptr::null_mut(),
            &mut ty,
            core::ptr::null_mut(),
            &mut len,
        )
    };
    if rc != 0 || ty != REG_SZ || len < 2 || len > 4096 {
        return None;
    }
    let mut buf = vec![0u16; (len as usize + 1) / 2];
    let mut real_len = len;
    let rc2 = unsafe {
        RegQueryValueExW(
            hkey,
            wname.as_ptr(),
            core::ptr::null_mut(),
            &mut ty,
            buf.as_mut_ptr().cast::<u8>(),
            &mut real_len,
        )
    };
    if rc2 != 0 {
        return None;
    }
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..nul]).trim().to_owned();
    (!s.is_empty()).then_some(s)
}

/// Enumerates all installed ASIO audio drivers on Windows from `HKLM\SOFTWARE\ASIO`.
pub fn list_drivers() -> Vec<DriverInfo> {
    let mut out = Vec::new();
    let root_w = wide_z("SOFTWARE\\ASIO");
    let mut root: HKEY = 0;
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, root_w.as_ptr(), 0, KEY_READ, &mut root) } != 0 {
        return out;
    }
    let mut index = 0u32;
    loop {
        let mut name_buf = [0u16; 256];
        let mut name_len = name_buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                root,
                index,
                name_buf.as_mut_ptr(),
                &mut name_len,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            )
        };
        if rc != 0 {
            break;
        }
        index += 1;
        let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        let sub_w = wide_z(&sub_name);
        let mut sub: HKEY = 0;
        if unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut sub) } == 0 {
            if let Some(clsid) = reg_read_string(sub, "CLSID") {
                let desc = reg_read_string(sub, "Description").unwrap_or_else(|| sub_name.clone());
                out.push(DriverInfo { name: desc, clsid });
            }
            unsafe { RegCloseKey(sub) };
        }
    }
    unsafe { RegCloseKey(root) };
    out
}

pub fn driver_label(d: &DriverInfo) -> String {
    format!("{ASIO_PREFIX}{}", d.name)
}

pub fn find_driver(device_label: &str) -> Option<DriverInfo> {
    let stripped = device_label.strip_prefix(ASIO_PREFIX)?;
    list_drivers().into_iter().find(|d| d.name == stripped)
}

struct Ring {
    left: VecDeque<u8>,
    right: VecDeque<u8>,
    paused: bool,
    closed: bool,
}

struct ActiveSession {
    ring: Mutex<Ring>,
    played_frames: AtomicU64,
    mode: Mode,
    buf_frames: usize,
    buffers: [[usize; 2]; 2], // [ch][double_buf_idx] as raw pointer addresses
    driver_ptr: usize,
    output_ready_supported: bool,
    reset_requested: AtomicBool,
}

static ACTIVE: Mutex<Option<Arc<ActiveSession>>> = Mutex::new(None);

unsafe extern "C" fn cb_buffer_switch(double_index: i32, _direct_process: i32) {
    let idx = if double_index == 0 { 0 } else { 1 };
    let sess = match ACTIVE.try_lock() {
        Ok(g) => g.clone(),
        Err(_) => return,
    };
    let Some(s) = sess else {
        return;
    };
    let bytes_per_ch = match s.mode {
        Mode::NativeDsd { .. } => s.buf_frames / 8,
        Mode::Dop { container_bytes } => s.buf_frames * container_bytes,
        Mode::Pcm { sample_type } => {
            s.buf_frames
                * match sample_type {
                    ASIO_ST_INT16_LSB => 2,
                    ASIO_ST_INT24_LSB => 3,
                    _ => 4,
                }
        }
    };
    let silence_byte = match s.mode {
        Mode::NativeDsd { .. } => 0x69u8,
        _ => 0x00u8,
    };
    let dst_l = core::slice::from_raw_parts_mut(s.buffers[0][idx] as *mut u8, bytes_per_ch);
    let dst_r = core::slice::from_raw_parts_mut(s.buffers[1][idx] as *mut u8, bytes_per_ch);
    let mut advanced = false;
    if let Ok(mut ring) = s.ring.try_lock() {
        if !ring.paused && !ring.closed && ring.left.len() >= bytes_per_ch && ring.right.len() >= bytes_per_ch {
            drain_to_slice(&mut ring.left, dst_l);
            drain_to_slice(&mut ring.right, dst_r);
            advanced = true;
        } else {
            dst_l.fill(silence_byte);
            dst_r.fill(silence_byte);
        }
    } else {
        dst_l.fill(silence_byte);
        dst_r.fill(silence_byte);
    }
    if advanced {
        s.played_frames
            .fetch_add(s.buf_frames as u64, Ordering::Relaxed);
    }
    if s.output_ready_supported && s.driver_ptr != 0 {
        let drv = s.driver_ptr as *mut IAsio;
        let _ = ((*(*drv).vtbl).output_ready)(drv as *mut c_void);
    }
}

fn drain_to_slice(q: &mut VecDeque<u8>, dst: &mut [u8]) {
    let (a, b) = q.as_slices();
    let n1 = dst.len().min(a.len());
    dst[..n1].copy_from_slice(&a[..n1]);
    let n2 = dst.len() - n1;
    if n2 > 0 {
        dst[n1..].copy_from_slice(&b[..n2]);
    }
    q.drain(..dst.len());
}

unsafe extern "C" fn cb_sample_rate_changed(_rate: f64) {}

unsafe extern "C" fn cb_asio_message(
    selector: i32,
    value: i32,
    _message: *mut c_void,
    _opt: *mut f64,
) -> i32 {
    match selector {
        K_ASIO_SELECTOR_SUPPORTED => match value {
            K_ASIO_ENGINE_VERSION | K_ASIO_RESET_REQUEST | K_ASIO_RESYNC_REQUEST => 1,
            K_ASIO_SUPPORTS_TIME_INFO => 0,
            _ => 0,
        },
        K_ASIO_ENGINE_VERSION => 2,
        K_ASIO_RESET_REQUEST => {
            if let Ok(g) = ACTIVE.try_lock() {
                if let Some(s) = g.as_ref() {
                    s.reset_requested.store(true, Ordering::Release);
                }
            }
            1
        }
        K_ASIO_RESYNC_REQUEST => 1,
        _ => 0,
    }
}

unsafe extern "C" fn cb_buffer_switch_time_info(
    params: *mut c_void,
    double_index: i32,
    direct_process: i32,
) -> *mut c_void {
    cb_buffer_switch(double_index, direct_process);
    params
}

pub struct Output {
    session: Arc<ActiveSession>,
    mode: Mode,
    rate: u32,
    stop_flag: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Output {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Ok(mut r) = self.session.ring.lock() {
            r.closed = true;
        }
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

#[derive(Clone, Copy)]
pub enum OpenRequest {
    NativeDsd { dsd_rate: u32 },
    Dop { dop_rate: u32 },
    Pcm { pcm_rate: u32 },
}

impl Output {
    pub fn open(driver: &DriverInfo, req: OpenRequest) -> Result<Self, String> {
        let clsid_str = driver.clsid.clone();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_w = stop_flag.clone();
        let (tx, rx) = mpsc::channel::<Result<(Arc<ActiveSession>, Mode, u32), String>>();
        let thread = thread::spawn(move || unsafe {
            let com_ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let res = run_asio_thread(&clsid_str, req, &stop_w, &tx);
            if let Err(e) = res {
                let _ = tx.send(Err(e));
            }
            if com_ok {
                CoUninitialize();
            }
        });
        let (session, mode, rate) = rx.recv().map_err(|_| "ASIO driver thread exited")??;
        Ok(Self {
            session,
            mode,
            rate,
            stop_flag,
            thread: Some(thread),
        })
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn played(&self) -> Result<u64, String> {
        if self.session.reset_requested.load(Ordering::Acquire) {
            return Err("ASIO device requested reset".into());
        }
        Ok(self.session.played_frames.load(Ordering::Relaxed))
    }

    #[allow(dead_code)]
    pub fn queued_bytes(&self) -> usize {
        self.session
            .ring
            .lock()
            .map(|r| r.left.len().min(r.right.len()))
            .unwrap_or(0)
    }

    /// Push planar native 1-bit DSD bytes directly to ASIO L/R output channels.
    pub fn push_dsd_planar(&self, left: &[u8], right: &[u8]) {
        if let Ok(mut r) = self.session.ring.lock() {
            r.left.extend(left);
            r.right.extend(right);
        }
    }

    /// Push interleaved DoP v1.1 frames (2 channels × `container_bytes` per frame) into planar ASIO L/R rings.
    pub fn push_dop_interleaved(&self, interleaved: &[u8], container_bytes: usize) {
        let stride = container_bytes * 2;
        if let Ok(mut r) = self.session.ring.lock() {
            for frame in interleaved.chunks_exact(stride) {
                r.left.extend(&frame[..container_bytes]);
                r.right.extend(&frame[container_bytes..]);
            }
        }
    }

    /// Push interleaved stereo `f32` PCM samples converted cleanly to the driver's native ASIO sample format.
    pub fn push_pcm_f32(&self, interleaved: &[f32]) {
        let Mode::Pcm { sample_type } = self.mode else {
            return;
        };
        if let Ok(mut r) = self.session.ring.lock() {
            for pair in interleaved.chunks_exact(2) {
                push_sample(&mut r.left, pair[0], sample_type);
                push_sample(&mut r.right, pair[1], sample_type);
            }
        }
    }

    pub fn pause(&self) {
        if let Ok(mut r) = self.session.ring.lock() {
            r.paused = true;
        }
    }

    pub fn resume(&self) {
        if let Ok(mut r) = self.session.ring.lock() {
            r.paused = false;
        }
    }

    pub fn flush(&self) {
        if let Ok(mut r) = self.session.ring.lock() {
            r.left.clear();
            r.right.clear();
        }
    }
}

#[inline]
fn push_sample(dst: &mut VecDeque<u8>, s: f32, sample_type: i32) {
    let clamped = s.clamp(-1.0, 0.999_999_9);
    match sample_type {
        ASIO_ST_INT16_LSB => {
            let v = (clamped * 32767.0).round() as i16;
            dst.extend(v.to_le_bytes());
        }
        ASIO_ST_INT24_LSB => {
            let v = (clamped * 8_388_607.0).round() as i32;
            let b = v.to_le_bytes();
            dst.extend(&b[..3]);
        }
        ASIO_ST_FLOAT32_LSB => {
            dst.extend(clamped.to_le_bytes());
        }
        _ => {
            // ASIOSTInt32LSB (standard 24-in-32 or 32-bit DACs)
            let v = (clamped as f64 * 2_147_483_647.0).round() as i32;
            dst.extend(v.to_le_bytes());
        }
    }
}

unsafe fn run_asio_thread(
    clsid_str: &str,
    req: OpenRequest,
    stop_flag: &AtomicBool,
    ready: &mpsc::Sender<Result<(Arc<ActiveSession>, Mode, u32), String>>,
) -> Result<(), String> {
    let clsid_w = wide_z(clsid_str);
    let clsid = CLSIDFromString(windows::core::PCWSTR(clsid_w.as_ptr()))
        .map_err(|_| "Invalid ASIO driver CLSID")?;
    let mut raw_ptr: *mut c_void = core::ptr::null_mut();
    // Use raw ole32 CoCreateInstance so IID == CLSID (exact Steinberg ASIO COM convention)
    #[link(name = "ole32")]
    extern "system" {
        fn CoCreateInstance(
            rclsid: *const GUID,
            outer: *mut c_void,
            clsctx: u32,
            riid: *const GUID,
            ppv: *mut *mut c_void,
        ) -> i32;
    }
    let create_hr = CoCreateInstance(
        &clsid,
        core::ptr::null_mut(),
        CLSCTX_INPROC_SERVER.0,
        &clsid,
        &mut raw_ptr,
    );
    if create_hr != 0 || raw_ptr.is_null() {
        return Err(format!("Could not instantiate ASIO driver (0x{:08X})", create_hr as u32));
    }
    let drv = raw_ptr as *mut IAsio;
    let vtbl = &*(*drv).vtbl;

    if (vtbl.init)(raw_ptr, core::ptr::null_mut()) == 0 {
        (vtbl.release)(raw_ptr);
        return Err("ASIO driver failed to initialize (check DAC connection)".into());
    }

    let mut in_ch = 0i32;
    let mut out_ch = 0i32;
    if (vtbl.get_channels)(raw_ptr, &mut in_ch, &mut out_ch) != ASE_OK || out_ch < 2 {
        (vtbl.release)(raw_ptr);
        return Err("ASIO device does not expose stereo output channels".into());
    }

    let (target_rate, want_dsd) = match req {
        OpenRequest::NativeDsd { dsd_rate } => (dsd_rate, true),
        OpenRequest::Dop { dop_rate } => (dop_rate, false),
        OpenRequest::Pcm { pcm_rate } => (pcm_rate, false),
    };

    if want_dsd {
        let mut fmt = AsioIoFormat {
            format_type: K_ASIO_DSD_FORMAT,
            future: [0u8; 508],
        };
        let can = (vtbl.future)(raw_ptr, K_ASIO_CAN_DO_IO_FORMAT, (&mut fmt as *mut AsioIoFormat).cast());
        if can != ASE_SUCCESS && can != ASE_OK {
            (vtbl.release)(raw_ptr);
            return Err("ASIO driver does not advertise Native DSD IO format".into());
        }
        let set = (vtbl.future)(raw_ptr, K_ASIO_SET_IO_FORMAT, (&mut fmt as *mut AsioIoFormat).cast());
        if set != ASE_SUCCESS && set != ASE_OK {
            (vtbl.release)(raw_ptr);
            return Err("ASIO driver refused Native DSD mode".into());
        }
    } else {
        let mut fmt = AsioIoFormat {
            format_type: K_ASIO_PCM_FORMAT,
            future: [0u8; 508],
        };
        let _ = (vtbl.future)(raw_ptr, K_ASIO_SET_IO_FORMAT, (&mut fmt as *mut AsioIoFormat).cast());
    }

    if (vtbl.can_sample_rate)(raw_ptr, target_rate as f64) != ASE_OK
        || (vtbl.set_sample_rate)(raw_ptr, target_rate as f64) != ASE_OK
    {
        (vtbl.release)(raw_ptr);
        return Err(format!("ASIO driver does not support {} Hz", target_rate));
    }

    let mut ch_info = AsioChannelInfo {
        channel: 0,
        is_input: 0,
        is_active: 0,
        channel_group: 0,
        sample_type: 0,
        name: [0; 32],
    };
    if (vtbl.get_channel_info)(raw_ptr, &mut ch_info) != ASE_OK {
        (vtbl.release)(raw_ptr);
        return Err("Unable to query ASIO channel sample format".into());
    }

    let mode = match req {
        OpenRequest::NativeDsd { .. } => match ch_info.sample_type {
            ASIO_ST_DSD_INT8_LSB1 => Mode::NativeDsd { lsb_first: true },
            ASIO_ST_DSD_INT8_MSB1 | ASIO_ST_DSD_INT8_NER8 => Mode::NativeDsd { lsb_first: false },
            other => {
                (vtbl.release)(raw_ptr);
                return Err(format!("Unsupported ASIO DSD sample type ({other})"));
            }
        },
        OpenRequest::Dop { .. } => match ch_info.sample_type {
            ASIO_ST_INT32_LSB => Mode::Dop { container_bytes: 4 },
            ASIO_ST_INT24_LSB => Mode::Dop { container_bytes: 3 },
            other => {
                (vtbl.release)(raw_ptr);
                return Err(format!("ASIO DoP requires 24/32-bit integer PCM (got {other})"));
            }
        },
        OpenRequest::Pcm { .. } => match ch_info.sample_type {
            ASIO_ST_INT16_LSB | ASIO_ST_INT24_LSB | ASIO_ST_INT32_LSB | ASIO_ST_FLOAT32_LSB => {
                Mode::Pcm {
                    sample_type: ch_info.sample_type,
                }
            }
            other => {
                (vtbl.release)(raw_ptr);
                return Err(format!("Unsupported ASIO PCM sample type ({other})"));
            }
        },
    };

    let (mut min_sz, mut max_sz, mut pref_sz, mut gran) = (0i32, 0i32, 0i32, 0i32);
    if (vtbl.get_buffer_size)(raw_ptr, &mut min_sz, &mut max_sz, &mut pref_sz, &mut gran) != ASE_OK
        || pref_sz <= 0
    {
        (vtbl.release)(raw_ptr);
        return Err("Unable to read ASIO buffer size".into());
    }
    let buf_frames = pref_sz as usize;
    let mut infos = [
        AsioBufferInfo {
            is_input: 0,
            channel_num: 0,
            buffers: [core::ptr::null_mut(); 2],
        },
        AsioBufferInfo {
            is_input: 0,
            channel_num: 1,
            buffers: [core::ptr::null_mut(); 2],
        },
    ];
    let callbacks = AsioCallbacks {
        buffer_switch: cb_buffer_switch,
        sample_rate_did_change: cb_sample_rate_changed,
        asio_message: cb_asio_message,
        buffer_switch_time_info: cb_buffer_switch_time_info,
    };
    if (vtbl.create_buffers)(raw_ptr, infos.as_mut_ptr(), 2, pref_sz, &callbacks) != ASE_OK {
        (vtbl.release)(raw_ptr);
        return Err("ASIO driver failed to allocate output buffers".into());
    }
    let output_ready_supported = (vtbl.output_ready)(raw_ptr) == ASE_OK;
    let session = Arc::new(ActiveSession {
        ring: Mutex::new(Ring {
            left: VecDeque::new(),
            right: VecDeque::new(),
            paused: false,
            closed: false,
        }),
        played_frames: AtomicU64::new(0),
        mode,
        buf_frames,
        buffers: [
            [infos[0].buffers[0] as usize, infos[0].buffers[1] as usize],
            [infos[1].buffers[0] as usize, infos[1].buffers[1] as usize],
        ],
        driver_ptr: raw_ptr as usize,
        output_ready_supported,
        reset_requested: AtomicBool::new(false),
    });
    if let Ok(mut g) = ACTIVE.lock() {
        *g = Some(session.clone());
    }
    if (vtbl.start)(raw_ptr) != ASE_OK {
        if let Ok(mut g) = ACTIVE.lock() {
            *g = None;
        }
        let _ = (vtbl.dispose_buffers)(raw_ptr);
        (vtbl.release)(raw_ptr);
        return Err("ASIO driver failed to start stream".into());
    }
    if ready.send(Ok((session.clone(), mode, target_rate))).is_err() {
        stop_flag.store(true, Ordering::Release);
    }
    while !stop_flag.load(Ordering::Acquire) && !session.reset_requested.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(8));
    }
    let _ = (vtbl.stop)(raw_ptr);
    if let Ok(mut g) = ACTIVE.lock() {
        *g = None;
    }
    let _ = (vtbl.dispose_buffers)(raw_ptr);
    (vtbl.release)(raw_ptr);
    Ok(())
}
