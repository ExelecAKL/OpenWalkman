//! Win32 thumbnail toolbar. The window thread owns every COM interface and GDI
//! handle. Publishers share only the latest display state and a message address.
use crate::win_media::{MediaCommand, MediaMeta};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex},
};
use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RPC_E_CHANGED_MODE, WPARAM},
        Graphics::Gdi::{
            CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER,
            DIB_RGB_COLORS,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::{
            HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
            Shell::{
                DefSubclassProc, ITaskbarList3, RemoveWindowSubclass, SetWindowSubclass,
                TaskbarList, THBF_DISABLED, THBF_ENABLED, THBN_CLICKED, THB_FLAGS, THB_ICON,
                THB_TOOLTIP, THUMBBUTTON,
            },
            WindowsAndMessaging::{
                CreateIconIndirect, DestroyIcon, KillTimer, PostMessageW, RegisterWindowMessageW,
                SetTimer, HICON, ICONINFO, SM_CXSMICON, WM_COMMAND, WM_DPICHANGED, WM_NCDESTROY,
                WM_SHOWWINDOW, WM_STYLECHANGED, WM_TIMER,
            },
        },
    },
};

const PREV: u32 = 0x5741;
const TOGGLE: u32 = 0x5742;
const NEXT: u32 = 0x5743;
const SUBCLASS_ID: usize = 0x574d_5442;

fn command(param: usize) -> Option<MediaCommand> {
    if (param >> 16) & 0xffff != THBN_CLICKED as usize {
        return None;
    }
    match param as u32 & 0xffff {
        PREV => Some(MediaCommand::Prev),
        TOGGLE => Some(MediaCommand::Toggle),
        NEXT => Some(MediaCommand::Next),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Glyph { Previous, Play, Pause, Next }

fn buttons(playing: bool) -> [(u32, Glyph, &'static str); 3] {
    [
        (PREV, Glyph::Previous, "Previous"),
        if playing { (TOGGLE, Glyph::Pause, "Pause") } else { (TOGGLE, Glyph::Play, "Play") },
        (NEXT, Glyph::Next, "Next"),
    ]
}

fn tooltip(title: &str, artist: &str) -> String {
    let title = title.trim();
    let artist = artist.trim();
    let text = match (title.is_empty(), artist.is_empty()) {
        (true, true) => "Walkman".to_string(),
        (true, false) => artist.to_string(),
        (false, true) => title.to_string(),
        _ => format!("{title} — {artist}"),
    };
    text.replace(['\0', '\r', '\n'], " ")
}

// 4x4 coverage in a 24-unit design grid. The color bitmap of an alpha icon
// contains premultiplied BGRA bytes in top-down scanline order.
fn pixel(glyph: Glyph, x: i32, y: i32, size: i32) -> u32 {
    let mut count = 0u32;
    for dy in 0..4 {
        for dx in 0..4 {
            let scale = 6.0 / size as f32;
            let u = ((4 * x + dx) as f32 + 0.5) * scale;
            let v = (((4 * y + dy) as f32 + 0.5) * scale - 12.0).abs();
            let inside = match glyph {
                Glyph::Play => u >= 5.5 && v < (20.5 - u) * 0.60,
                Glyph::Pause => v < 8.0 && (2.0..7.0).contains(&(u - 12.0).abs()),
                Glyph::Previous | Glyph::Next => {
                    let u = if glyph == Glyph::Next { u } else { 24.0 - u };
                    v < 7.5 && ((17.0..20.5).contains(&u) || (u >= 4.0 && v < (16.0 - u) * 0.625))
                }
            };
            count += u32::from(inside);
        }
    }
    let (r, g, b) = match glyph {
        Glyph::Pause | Glyph::Play => (255, 219, 148),
        _ => (255, 250, 238),
    };
    let channel = |c: u32| (c * count + 8) / 16;
    (channel(255) << 24) | (channel(r) << 16) | (channel(g) << 8) | channel(b)
}

struct Icon(HICON);

impl Icon {
    fn new(glyph: Glyph, size: i32) -> Option<Self> {
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: size is clamped to 16..=128. Each row is DWORD-aligned
        // at 32 bpp. CreateIconIndirect copies both source bitmaps.
        unsafe {
            let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let mask = CreateBitmap(size, size, 1, 1, None);
            let icon = if bits.is_null() || mask.is_invalid() {
                None
            } else {
                for y in 0..size {
                    for x in 0..size {
                        bits.cast::<u32>().add((y * size + x) as usize).write(pixel(glyph, x, y, size));
                    }
                }
                CreateIconIndirect(&ICONINFO {
                    fIcon: true.into(),
                    hbmColor: color,
                    hbmMask: mask,
                    ..Default::default()
                }).ok().map(Self)
            };
            let _ = DeleteObject(color.into());
            if !mask.is_invalid() {
                let _ = DeleteObject(mask.into());
            }
            icon
        }
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        unsafe { let _ = DestroyIcon(self.0); }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Display {
    playing: bool,
    tooltip: String,
}

#[derive(Clone)]
pub struct Updates {
    hwnd: usize,
    message: u32,
    latest: Arc<Mutex<Option<Display>>>,
}

impl Updates {
    pub fn publish(&self, meta: &MediaMeta) {
        let next = Display { playing: meta.playing, tooltip: tooltip(&meta.title, &meta.artist) };
        if let Ok(mut state) = self.latest.lock() {
            if state.as_ref() != Some(&next) {
                *state = Some(next);
                self.post();
            }
        }
    }

    fn post(&self) {
        // No pointer travels in the message, so window destruction is harmless.
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), self.message, WPARAM(0), LPARAM(0));
        }
    }
}

struct Toolbar {
    api: ITaskbarList3,
    added: bool,
    size: i32,
    icons: Vec<Icon>,
}

impl Toolbar {
    fn new() -> Option<Self> {
        unsafe {
            let api: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok()?;
            api.HrInit().ok()?;
            Some(Self { api, added: false, size: 0, icons: Vec::new() })
        }
    }

    fn apply(&mut self, hwnd: HWND, display: Option<Display>) -> bool {
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd)) }.clamp(16, 128);
        if size != self.size {
            let Some(icons) = [Glyph::Previous, Glyph::Play, Glyph::Pause, Glyph::Next]
                .into_iter().map(|g| Icon::new(g, size)).collect::<Option<Vec<_>>>() else { return false };
            self.icons = icons;
            self.size = size;
        }
        let playing = display.as_ref().is_some_and(|s| s.playing);
        let items = buttons(playing).map(|(id, glyph, label)| {
            let mut tip = [0u16; 260];
            for (slot, unit) in tip.iter_mut().zip(label.encode_utf16()) {
                *slot = unit;
            }
            THUMBBUTTON {
                dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
                iId: id,
                hIcon: self.icons[glyph as usize].0,
                szTip: tip,
                dwFlags: if display.is_some() { THBF_ENABLED } else { THBF_DISABLED },
                ..Default::default()
            }
        });
        let tip = display.as_ref().map_or("Walkman", |s| s.tooltip.as_str());
        unsafe {
            if !self.added {
                // A fullscreen style transition can keep an existing toolbar.
                // If the add races Explorer, try updating those same IDs.
                self.added = self.api.ThumbBarAddButtons(hwnd, &items).is_ok()
                    || self.api.ThumbBarUpdateButtons(hwnd, &items).is_ok();
            } else if self.api.ThumbBarUpdateButtons(hwnd, &items).is_err() {
                self.added = false;
            }
            self.added && self.api.SetThumbnailTooltip(hwnd, &HSTRING::from(tip)).is_ok()
        }
    }
}

// The subclass owns one strong reference until removal. COM may pump nested
// window messages, so there must be no mutable borrow across a Shell call.
struct Window {
    hwnd: HWND,
    created: u32,
    updates: Updates,
    send: Box<dyn Fn(MediaCommand)>,
    registered: Cell<bool>,
    generation: Cell<u64>,
    busy: Cell<bool>,
    pending: Cell<bool>,
    retries: Cell<u8>,
    toolbar: Cell<Option<Toolbar>>,
    uninitialize: bool,
}

impl Window {
    fn refresh(&self) {
        let generation = self.generation.get();
        if generation == 0 || !self.registered.get() {
            return;
        }
        if self.busy.replace(true) {
            self.pending.set(true);
            return;
        }
        let mut success = false;
        if let Some(mut bar) = self.toolbar.take().or_else(Toolbar::new) {
            let state = self.updates.latest.lock().ok().and_then(|s| s.clone());
            success = bar.apply(self.hwnd, state);
            if success && generation == self.generation.get() && self.registered.get() {
                self.toolbar.set(Some(bar));
            }
        }
        self.busy.set(false);
        if !self.registered.get() {
            return;
        }
        if self.pending.replace(false) || generation != self.generation.get() {
            self.updates.post();
        } else if success {
            self.retries.set(0);
            unsafe { let _ = KillTimer(Some(self.hwnd), SUBCLASS_ID); }
        } else if self.retries.get() < 3 {
            // Explorer may be rebuilding the flyout. Retry on the owner thread
            // even if playback is paused and no further metadata will arrive.
            self.retries.set(self.retries.get() + 1);
            unsafe { let _ = SetTimer(Some(self.hwnd), SUBCLASS_ID, 250, None); }
        }
    }

    fn detach(&self) {
        if self.registered.replace(false) {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), SUBCLASS_ID);
                if RemoveWindowSubclass(self.hwnd, Some(window_proc), SUBCLASS_ID).as_bool() {
                    // Balance the reference given to SetWindowSubclass.
                    drop(Rc::from_raw(self as *const Self));
                } else {
                    // Never free a pointer which might still be installed.
                    self.registered.set(true);
                }
            }
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        drop(self.toolbar.take());
        if self.uninitialize {
            unsafe { CoUninitialize(); }
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, data: usize,
) -> LRESULT {
    // SAFETY: the subclass holds an Rc, and all calls are on the HWND thread.
    // Pin a temporary reference even if WM_NCDESTROY arrives reentrantly.
    let ptr = data as *const Window;
    unsafe { Rc::increment_strong_count(ptr); }
    let state = unsafe { Rc::from_raw(ptr) };
    let handled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if msg == state.created {
            state.generation.set(state.generation.get().wrapping_add(1));
            state.retries.set(0);
            drop(state.toolbar.take());
            state.updates.post();
        } else if msg == WM_TIMER && wp.0 == SUBCLASS_ID {
            unsafe { let _ = KillTimer(Some(hwnd), SUBCLASS_ID); }
            state.refresh();
            return true;
        } else if msg == state.updates.message {
            state.refresh();
            return true;
        } else if msg == WM_COMMAND {
            if let Some(cmd) = command(wp.0) {
                (state.send)(cmd);
                return true;
            }
        } else if matches!(msg, WM_DPICHANGED | WM_STYLECHANGED | WM_SHOWWINDOW) {
            // Defer until winit has processed the new geometry or fullscreen style.
            state.updates.post();
        } else if msg == WM_NCDESTROY {
            state.detach();
        }
        false
    })).unwrap_or(false);
    if handled { LRESULT(0) } else { unsafe { DefSubclassProc(hwnd, msg, wp, lp) } }
}

pub struct Taskbar(Rc<Window>);

impl Taskbar {
    pub fn attach(hwnd: HWND, send: impl Fn(MediaCommand) + 'static) -> Option<Self> {
        // Called synchronously by the eframe app creator, before the first show.
        unsafe {
            let created = RegisterWindowMessageW(w!("TaskbarButtonCreated"));
            let message = RegisterWindowMessageW(w!("OpenWalkman.Thumbnail.Update"));
            if created == 0 || message == 0 {
                return None;
            }
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if hr.is_err() && hr != RPC_E_CHANGED_MODE {
                return None;
            }
            let window = Rc::new(Window {
                hwnd, created,
                updates: Updates {
                    hwnd: hwnd.0 as usize,
                    message,
                    latest: Arc::new(Mutex::new(None)),
                },
                send: Box::new(send),
                registered: Cell::new(true),
                generation: Cell::new(0),
                busy: Cell::new(false),
                pending: Cell::new(false),
                retries: Cell::new(0),
                toolbar: Cell::new(None),
                uninitialize: hr.is_ok(),
            });
            let raw = Rc::into_raw(window.clone());
            if !SetWindowSubclass(hwnd, Some(window_proc), SUBCLASS_ID, raw as usize).as_bool() {
                drop(Rc::from_raw(raw));
                return None;
            }
            Some(Self(window))
        }
    }

    pub fn updates(&self) -> Updates {
        self.0.updates.clone()
    }
}

impl Drop for Taskbar {
    fn drop(&mut self) {
        self.0.detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_thumbnail_clicks_for_our_ids_issue_commands() {
        let click = |id: u32| command(((THBN_CLICKED << 16) | id) as usize);
        assert_eq!(click(PREV), Some(MediaCommand::Prev));
        assert_eq!(click(TOGGLE), Some(MediaCommand::Toggle));
        assert_eq!(click(NEXT), Some(MediaCommand::Next));
        assert_eq!(click(0xff), None);
        assert_eq!(command(TOGGLE as usize), None);
    }

    #[test]
    fn button_order_is_fixed_and_the_middle_describes_the_action() {
        assert_eq!(buttons(false)[1], (TOGGLE, Glyph::Play, "Play"));
        assert_eq!(buttons(true)[1], (TOGGLE, Glyph::Pause, "Pause"));
        for playing in [true, false] {
            assert_eq!(buttons(playing).map(|b| b.0), [PREV, TOGGLE, NEXT]);
        }
        assert_eq!(tooltip(" 空 ", "Artist"), "空 — Artist");
        assert_eq!(tooltip("Song", ""), "Song");
        assert_eq!(tooltip("", ""), "Walkman");
        assert_eq!(tooltip("A\0B", "C"), "A B — C");
    }

    #[test]
    fn dpi_rasters_are_antialiased_premultiplied_and_mirrored() {
        for size in [16, 20, 24, 32, 48] {
            let mut edges = 0;
            for y in 0..size {
                for x in 0..size {
                    let p = pixel(Glyph::Next, x, y, size);
                    assert_eq!(p, pixel(Glyph::Previous, size - x - 1, y, size));
                    let alpha = p >> 24;
                    for shift in [0, 8, 16] {
                        assert!((p >> shift) & 255 <= alpha);
                    }
                    if (1..255).contains(&alpha) { edges += 1; }
                }
            }
            assert!(edges > 0);
        }
    }
}
