//! Windows real-time audio hardening:
//! - Process-wide Windows 11 EcoQoS (Efficiency Mode) & timer-coalescing opt-out so minimizing
//!   Walkman never throttles audio threads onto sluggish E-cores.
//! - MMCSS `"Pro Audio"` thread registration (`avrt.dll`, dynamically loaded) + true
//!   `SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL)` to bypass
//!   upstream `cpal 0.16.0`'s broken `GetCurrentThreadId()` priority bug.
//! - Decoder thread elevation (`THREAD_PRIORITY_HIGHEST` + `ThreadPowerThrottling` opt-out).
//! - Off-thread default audio endpoint watcher so the decode loop never blocks on COM RPC.

use std::{
    ffi::{c_void, CStr},
    sync::{
        atomic::{AtomicU64, Ordering},
        Once, OnceLock,
    },
    thread,
    time::Duration,
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HANDLE,
        Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator},
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED},
            Threading::{
                GetCurrentProcess, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
                THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_TIME_CRITICAL,
            },
        },
    },
};

#[repr(C)]
struct PowerThrottlingState {
    version: u32,
    control_mask: u32,
    state_mask: u32,
}

const POWER_THROTTLING_CURRENT_VERSION: u32 = 1;
const POWER_THROTTLING_EXECUTION_SPEED: u32 = 0x1;
const POWER_THROTTLING_IGNORE_TIMER_RESOLUTION: u32 = 0x4;
const PROCESS_POWER_THROTTLING_CLASS: i32 = 4;
const THREAD_POWER_THROTTLING_CLASS: i32 = 3;

type SetProcessInformationFn =
    unsafe extern "system" fn(HANDLE, i32, *const c_void, u32) -> i32;
type SetThreadInformationFn =
    unsafe extern "system" fn(HANDLE, i32, *const c_void, u32) -> i32;
type AvSetMmThreadCharacteristicsWFn =
    unsafe extern "system" fn(*const u16, *mut u32) -> *mut c_void;
type AvRevertMmThreadCharacteristicsFn = unsafe extern "system" fn(*mut c_void) -> i32;
type TimeBeginPeriodFn = unsafe extern "system" fn(u32) -> u32;
type TimeEndPeriodFn = unsafe extern "system" fn(u32) -> u32;

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
    fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
}

struct DynamicWinRt {
    set_process_info: Option<SetProcessInformationFn>,
    set_thread_info: Option<SetThreadInformationFn>,
    av_set: Option<AvSetMmThreadCharacteristicsWFn>,
    av_revert: Option<AvRevertMmThreadCharacteristicsFn>,
    time_begin: Option<TimeBeginPeriodFn>,
    time_end: Option<TimeEndPeriodFn>,
}

// SAFETY: Function pointers loaded from permanent system DLLs (`kernel32.dll`, `avrt.dll`, `winmm.dll`).
unsafe impl Send for DynamicWinRt {}
unsafe impl Sync for DynamicWinRt {}

fn utf16_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn dyn_rt() -> &'static DynamicWinRt {
    static RT: OnceLock<DynamicWinRt> = OnceLock::new();
    RT.get_or_init(|| unsafe {
        let k32_name = utf16_z("kernel32.dll");
        let k32 = GetModuleHandleW(k32_name.as_ptr());

        let avrt_name = utf16_z("avrt.dll");
        let avrt = LoadLibraryW(avrt_name.as_ptr());

        let winmm_name = utf16_z("winmm.dll");
        let winmm = LoadLibraryW(winmm_name.as_ptr());

        let sym = |h: *mut c_void, name: &CStr| -> *mut c_void {
            if h.is_null() {
                std::ptr::null_mut()
            } else {
                GetProcAddress(h, name.as_ptr().cast())
            }
        };

        let sp = sym(k32, c"SetProcessInformation");
        let st = sym(k32, c"SetThreadInformation");
        let avs = sym(avrt, c"AvSetMmThreadCharacteristicsW");
        let avr = sym(avrt, c"AvRevertMmThreadCharacteristics");
        let tb = sym(winmm, c"timeBeginPeriod");
        let te = sym(winmm, c"timeEndPeriod");

        DynamicWinRt {
            set_process_info: (!sp.is_null()).then(|| std::mem::transmute(sp)),
            set_thread_info: (!st.is_null()).then(|| std::mem::transmute(st)),
            av_set: (!avs.is_null()).then(|| std::mem::transmute(avs)),
            av_revert: (!avr.is_null()).then(|| std::mem::transmute(avr)),
            time_begin: (!tb.is_null()).then(|| std::mem::transmute(tb)),
            time_end: (!te.is_null()).then(|| std::mem::transmute(te)),
        }
    })
}

/// Disables Windows 10/11 EcoQoS (Efficiency Mode) and minimized timer throttling for Walkman.
/// Safe no-op on older Windows versions that do not expose these flags.
pub fn disable_process_eco_qos() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let Some(func) = dyn_rt().set_process_info else {
            return;
        };
        unsafe {
            let proc = GetCurrentProcess();
            // 1) Disable Efficiency Mode CPU throttling (Windows 10 1709+ / Windows 11).
            let exec = PowerThrottlingState {
                version: POWER_THROTTLING_CURRENT_VERSION,
                control_mask: POWER_THROTTLING_EXECUTION_SPEED,
                state_mask: 0,
            };
            let _ = func(
                proc,
                PROCESS_POWER_THROTTLING_CLASS,
                (&exec as *const PowerThrottlingState).cast(),
                std::mem::size_of::<PowerThrottlingState>() as u32,
            );
            // 2) Opt out of Windows 11 minimized/occluded timer coalescing (separate call so Win10 never rejects #1).
            let timer = PowerThrottlingState {
                version: POWER_THROTTLING_CURRENT_VERSION,
                control_mask: POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
                state_mask: 0,
            };
            let _ = func(
                proc,
                PROCESS_POWER_THROTTLING_CLASS,
                (&timer as *const PowerThrottlingState).cast(),
                std::mem::size_of::<PowerThrottlingState>() as u32,
            );
        }
    });
}

/// Disables EcoQoS throttling on the current thread.
pub fn disable_thread_eco_qos() {
    let Some(func) = dyn_rt().set_thread_info else {
        return;
    };
    unsafe {
        let state = PowerThrottlingState {
            version: POWER_THROTTLING_CURRENT_VERSION,
            control_mask: POWER_THROTTLING_EXECUTION_SPEED,
            state_mask: 0,
        };
        let _ = func(
            GetCurrentThread(),
            THREAD_POWER_THROTTLING_CLASS,
            (&state as *const PowerThrottlingState).cast(),
            std::mem::size_of::<PowerThrottlingState>() as u32,
        );
    }
}

/// Promotes the current audio decoder/DSP worker thread so browser/app launches cannot starve it.
pub fn promote_decoder_thread() {
    disable_process_eco_qos();
    disable_thread_eco_qos();
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
}

/// RAII guard holding an MMCSS `"Pro Audio"` registration for a real-time audio output thread.
pub struct ProAudioGuard {
    handle: *mut c_void,
}

// SAFETY: Opaque Win32 MMCSS handle; reverted when the audio callback closure drops on thread exit.
unsafe impl Send for ProAudioGuard {}

impl Drop for ProAudioGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            if let Some(revert) = dyn_rt().av_revert {
                unsafe {
                    let _ = revert(self.handle);
                }
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

/// Promotes the current real-time audio callback/render thread to MMCSS `"Pro Audio"` +
/// `THREAD_PRIORITY_TIME_CRITICAL` + EcoQoS opt-out.
/// Directly bypasses upstream `cpal 0.16.0`'s broken `GetCurrentThreadId()` priority call.
pub fn promote_realtime_audio_thread() -> ProAudioGuard {
    disable_process_eco_qos();
    disable_thread_eco_qos();
    let mut handle = std::ptr::null_mut();
    if let Some(av_set) = dyn_rt().av_set {
        let mut task_idx = 0u32;
        let pro = utf16_z("Pro Audio");
        handle = unsafe { av_set(pro.as_ptr(), &mut task_idx) };
        if handle.is_null() {
            let audio = utf16_z("Audio");
            handle = unsafe { av_set(audio.as_ptr(), &mut task_idx) };
        }
    }
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
    }
    ProAudioGuard { handle }
}

/// RAII guard for 1 ms Windows multimedia timer resolution (used only when Exclusive fallback sleeps).
pub struct TimerResolutionGuard {
    ms: u32,
}

impl TimerResolutionGuard {
    pub fn request(ms: u32) -> Self {
        if let Some(tb) = dyn_rt().time_begin {
            unsafe {
                let _ = tb(ms);
            }
        }
        Self { ms }
    }
}

impl Drop for TimerResolutionGuard {
    fn drop(&mut self) {
        if let Some(te) = dyn_rt().time_end {
            unsafe {
                let _ = te(self.ms);
            }
        }
    }
}

static DEFAULT_ENDPOINT_EPOCH: AtomicU64 = AtomicU64::new(1);

unsafe fn query_default_endpoint_id(enumerator: &IMMDeviceEnumerator) -> Option<String> {
    let dev = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
    let raw = dev.GetId().ok()?;
    let text = PCWSTR(raw.0).to_string().ok();
    CoTaskMemFree(Some(raw.0.cast()));
    text
}

/// Returns a monotonically increasing epoch counter that increments whenever the Windows default
/// multimedia render endpoint changes. Backed by a dedicated low-priority watcher thread so the
/// audio decoder loop NEVER performs blocking COM RPC calls.
pub fn default_endpoint_epoch() -> u64 {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = thread::Builder::new()
            .name("wm-audio-route-watch".into())
            .spawn(|| unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                    return;
                }
                let Ok(enumerator): windows::core::Result<IMMDeviceEnumerator> =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                else {
                    CoUninitialize();
                    return;
                };
                let mut last_id = query_default_endpoint_id(&enumerator);
                loop {
                    thread::sleep(Duration::from_millis(450));
                    let cur = query_default_endpoint_id(&enumerator);
                    if cur != last_id && cur.is_some() {
                        last_id = cur;
                        DEFAULT_ENDPOINT_EPOCH.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
    });
    DEFAULT_ENDPOINT_EPOCH.load(Ordering::Relaxed)
}
