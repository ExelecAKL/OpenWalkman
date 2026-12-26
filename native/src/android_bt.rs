//! Paired classic audio accessories only. No discovery or background pairing.
use jni::{
    errors::Result as JNIResult,
    objects::{GlobalRef, JClass, JObject, JObjectArray, JString, JValue},
    strings::JNIString,
    JNIEnv, JavaVM, NativeMethod,
};
use std::{
    ffi::c_void,
    io::{self, Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

struct ProcessJni {
    vm_ptr: usize,
    app_ctx: GlobalRef,
    wm_activity_cls: GlobalRef,
}

static PROCESS_JNI: OnceLock<ProcessJni> = OnceLock::new();
static NATIVES_REGISTERED: AtomicBool = AtomicBool::new(false);
static ACTIVITY_FOREGROUND: AtomicBool = AtomicBool::new(false);

pub fn init_process_jni(app: &winit::platform::android::activity::AndroidApp) {
    if PROCESS_JNI.get().is_some() {
        return;
    }
    let vm_ptr = app.vm_as_ptr() as usize;
    let act_ptr = app.activity_as_ptr();
    if vm_ptr == 0 || act_ptr.is_null() {
        return;
    }
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) }) else {
        return;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return;
    };
    let owner = unsafe { JObject::from_raw(act_ptr.cast()) };
    let init_res = env.with_local_frame::<_, _, jni::errors::Error>(32, |e| {
        let app_ctx = e
            .call_method(
                &owner,
                "getApplicationContext",
                "()Landroid/content/Context;",
                &[],
            )?
            .l()?;
        let cls = e.get_object_class(&owner)?;
        // NativeActivity loads libwm_native.so via dlopen() rather than System.loadLibrary(),
        // so ART does not bind Java-declared `native` methods on WmActivity unless we register
        // them explicitly here via RegisterNatives.
        let methods = [
            NativeMethod {
                name: JNIString::from("nativeWakeMediaController"),
                sig: JNIString::from("()V"),
                fn_ptr: Java_app_wm_nativeplayer_WmActivity_nativeWakeMediaController as *mut c_void,
            },
            NativeMethod {
                name: JNIString::from("nativeStopAmbience"),
                sig: JNIString::from("()V"),
                fn_ptr: Java_app_wm_nativeplayer_WmActivity_nativeStopAmbience as *mut c_void,
            },
            NativeMethod {
                name: JNIString::from("nativeOnResume"),
                sig: JNIString::from("()V"),
                fn_ptr: Java_app_wm_nativeplayer_WmActivity_nativeOnResume as *mut c_void,
            },
        ];
        if e.register_native_methods(&cls, &methods).is_ok() {
            NATIVES_REGISTERED.store(true, Ordering::Release);
        } else {
            let _ = e.exception_clear();
        }
        if let Ok(fg) = e
            .call_static_method(&cls, "isForeground", "()Z", &[])
            .and_then(|v| v.z())
        {
            ACTIVITY_FOREGROUND.store(fg, Ordering::Release);
        } else {
            let _ = e.exception_clear();
        }
        Ok((e.new_global_ref(app_ctx)?, e.new_global_ref(cls)?))
    });
    match init_res {
        Ok((app_ctx, wm_activity_cls)) => {
            let _ = PROCESS_JNI.set(ProcessJni {
                vm_ptr,
                app_ctx,
                wm_activity_cls,
            });
        }
        Err(_) => {
            let _ = env.exception_clear();
        }
    }
}

/// Process-lifetime JNI call using cached `ApplicationContext` + `WmActivity` class `GlobalRef`.
/// Safe to call from background threads even when `WmActivity` has been destroyed!
fn java_process<T>(
    op: impl FnOnce(&mut JNIEnv, &JObject, &JClass) -> JNIResult<T>,
) -> Result<T, String> {
    let p = PROCESS_JNI
        .get()
        .ok_or("Android process JNI unavailable")?;
    let vm = unsafe { JavaVM::from_raw(p.vm_ptr as *mut jni::sys::JavaVM) }
        .map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let cls = unsafe { JClass::from_raw(p.wm_activity_cls.as_raw()) };
    let result =
        env.with_local_frame::<_, _, jni::errors::Error>(96, |env| op(env, p.app_ctx.as_obj(), &cls));
    if result.is_err() {
        let _ = env.exception_clear();
    }
    result.map_err(|_| {
        "Bluetooth access unavailable. Check Nearby devices permission and pairing.".into()
    })
}

/// Activity-scoped JNI call for UI operations (`getWindow`, `pickFolder`, `requestPermissions`, etc.).
fn java<T>(op: impl FnOnce(&mut JNIEnv, &JObject) -> JNIResult<T>) -> Result<T, String> {
    let a = crate::peripheral::current_activity().ok_or("Android activity unavailable")?;
    let act_ptr = a.activity_as_ptr();
    if act_ptr.is_null() {
        return Err("Android activity unavailable".into());
    }
    let vm = unsafe { JavaVM::from_raw(a.vm_as_ptr().cast()) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let owner = unsafe { JObject::from_raw(act_ptr.cast()) };
    let result = env.with_local_frame::<_, _, jni::errors::Error>(96, |env| op(env, &owner));
    if result.is_err() {
        let _ = env.exception_clear();
    }
    result.map_err(|_| {
        "Bluetooth access unavailable. Check Nearby devices permission and pairing.".into()
    })
}
pub fn haptic() {
    let _ = java(|e, a| {
        let window = e
            .call_method(a, "getWindow", "()Landroid/view/Window;", &[])?
            .l()?;
        let view = e
            .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])?
            .l()?;
        e.call_method(&view, "performHapticFeedback", "(I)Z", &[JValue::Int(1)])?;
        Ok(())
    });
}
fn sdk(e: &mut JNIEnv) -> JNIResult<i32> {
    e.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?
        .i()
}
const PERM: &str = "android.permission.BLUETOOTH_CONNECT";
pub fn has_bluetooth_permission() -> bool {
    java_process(|e, a, _| {
        if sdk(e)? < 31 {
            return Ok(true);
        }
        let perm = e.new_string(PERM)?;
        Ok(e
            .call_method(
                a,
                "checkSelfPermission",
                "(Ljava/lang/String;)I",
                &[JValue::Object(&perm)],
            )?
            .i()?
            == 0)
    })
    .unwrap_or(false)
}
pub fn allow() -> Result<(), String> {
    java(|e, a| {
        if sdk(e)? >= 31 {
            let perm = e.new_string(PERM)?;
            let array = e.new_object_array(1, "java/lang/String", perm)?;
            e.call_method(
                a,
                "requestPermissions",
                "([Ljava/lang/String;I)V",
                &[JValue::Object(&array), JValue::Int(504)],
            )?;
        }
        Ok(())
    })
}
/// Requests all onboarding permissions (Audio storage + Nearby Bluetooth devices) in one prompt.
pub fn request_onboarding_permissions() {
    let _ = java(|e, a| {
        e.call_method(a, "requestAllPermissions", "()V", &[])?;
        Ok(())
    });
}
/// Opens Android's native system folder picker (Intent.ACTION_OPEN_DOCUMENT_TREE).
pub fn launch_system_folder_picker() -> Result<(), String> {
    java(|e, a| {
        e.call_method(a, "pickFolder", "()V", &[])?;
        Ok(())
    })
}
/// Polls any folder returned from Android's native system folder picker (non-blocking).
pub fn poll_picked_folder() -> Option<std::path::PathBuf> {
    java_process(|e, _, cls| {
        let obj = e
            .call_static_method(cls, "pollPickedFolder", "()Ljava/lang/String;", &[])?
            .l()?;
        if obj.is_null() {
            return Ok(None);
        }
        let s = JString::from(obj);
        let text: String = e.get_string(&s)?.into();
        if text.is_empty() {
            Ok(None)
        } else {
            Ok(Some(std::path::PathBuf::from(text)))
        }
    })
    .ok()
    .flatten()
}
fn is_sony_mdr_name(upper: &str) -> bool {
    upper.starts_with("WH-")
        || upper.starts_with("WF-")
        || upper.starts_with("WI-")
        || upper.starts_with("MDR-")
        || upper.starts_with("LINKBUDS")
        || upper.starts_with("ULT WEAR")
        || upper.starts_with("INZONE")
}
/// Returns the real active Android audio output name (Bluetooth model, USB DAC, Wired, or Phone speaker).
pub fn active_output_name() -> String {
    java_process(|e, a, _| {
        let svc = e.new_string("audio")?;
        let audio = e
            .call_method(
                a,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(&svc)],
            )?
            .l()?;
        let routes = JObjectArray::from(
            e.call_method(
                &audio,
                "getDevices",
                "(I)[Landroid/media/AudioDeviceInfo;",
                &[JValue::Int(2)],
            )?
            .l()?,
        );
        let mut best: Option<(u8, String)> = None;
        for i in 0..e.get_array_length(&routes)?.min(32) {
            let route = e.get_object_array_element(&routes, i)?;
            let kind = e.call_method(&route, "getType", "()I", &[])?.i()?;
            let (prio, fallback) = match kind {
                8 | 26 | 27 | 30 => (4u8, "Bluetooth Audio"),
                22 | 11 => (3u8, "USB DAC"),
                3 | 4 => (2u8, "Wired headphones"),
                2 => (1u8, "Phone speaker"),
                _ => continue,
            };
            let cs = e
                .call_method(&route, "getProductName", "()Ljava/lang/CharSequence;", &[])?
                .l()?;
            let mut label = if !cs.is_null() {
                get_text(e, &cs, "toString").unwrap_or_default()
            } else {
                String::new()
            };
            label = label.trim().to_owned();
            if prio == 1 || label.is_empty() || label.eq_ignore_ascii_case("default") {
                label = fallback.into();
            }
            if best.as_ref().is_none_or(|(p, _)| prio > *p) {
                best = Some((prio, label));
            }
        }
        Ok(best.map(|(_, s)| s).unwrap_or_else(|| "Phone speaker".into()))
    })
    .unwrap_or_else(|_| "Phone speaker".into())
}
fn get_text(e: &mut JNIEnv, obj: &JObject, method: &str) -> JNIResult<String> {
    let t = JString::from(
        e.call_method(obj, method, "()Ljava/lang/String;", &[])?
            .l()?,
    );
    if t.is_null() {
        return Ok(String::new());
    }
    let v: String = e.get_string(&t)?.into();
    Ok(v)
}
pub fn linked(_endpoint: &str) -> Result<(String, u64), String> {
    java_process(|e, a, _| {
        let version = sdk(e)?;
        if version < 28 {
            return Ok(Err("Use Sound Connect for Android 8 devices.".into()));
        }
        if version >= 31 {
            let perm = e.new_string(PERM)?;
            if e.call_method(
                a,
                "checkSelfPermission",
                "(Ljava/lang/String;)I",
                &[JValue::Object(&perm)],
            )?
            .i()?
                != 0
            {
                return Ok(Err("Allow paired headphones, then refresh.".into()));
            }
        }
        let svc = e.new_string("audio")?;
        let audio = e
            .call_method(
                a,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(&svc)],
            )?
            .l()?;
        let routes = JObjectArray::from(
            e.call_method(
                &audio,
                "getDevices",
                "(I)[Landroid/media/AudioDeviceInfo;",
                &[JValue::Int(2)],
            )?
            .l()?,
        );
        let mut matches = vec![];
        for i in 0..e.get_array_length(&routes)?.min(32) {
            let route = e.get_object_array_element(&routes, i)?;
            if e.call_method(&route, "getType", "()I", &[])?.i()? != 8 {
                continue;
            }
            let s = get_text(e, &route, "getAddress")?;
            if let Ok(addr) = u64::from_str_radix(&s.replace(':', ""), 16) {
                let dev = device(e, addr)?;
                if e.call_method(&dev, "getBondState", "()I", &[])?.i()? != 12 {
                    continue;
                }
                let name = get_text(e, &dev, "getName")?.trim().to_owned();
                let upper = name.to_uppercase();
                if is_sony_mdr_name(&upper) {
                    matches.push((name, addr))
                }
            }
        }
        Ok(if matches.len() == 1 {
            Ok(matches.remove(0))
        } else {
            Err(String::new())
        })
    })?
}
fn device<'a>(e: &mut JNIEnv<'a>, addr: u64) -> JNIResult<JObject<'a>> {
    let adapter = e
        .call_static_method(
            "android/bluetooth/BluetoothAdapter",
            "getDefaultAdapter",
            "()Landroid/bluetooth/BluetoothAdapter;",
            &[],
        )?
        .l()?;
    let name = e.new_string(
        addr.to_be_bytes()[2..]
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":"),
    )?;
    e.call_method(
        adapter,
        "getRemoteDevice",
        "(Ljava/lang/String;)Landroid/bluetooth/BluetoothDevice;",
        &[JValue::Object(&name)],
    )?
    .l()
}
pub struct Link {
    sock: GlobalRef,
    rx: GlobalRef,
    tx: GlobalRef,
    timeout_ms: u64,
}
impl Link {
    pub fn set_read_timeout(&mut self, dur: Option<Duration>) -> io::Result<()> {
        self.timeout_ms = dur.map_or(1400, |d| d.as_millis().clamp(10, 10_000) as u64);
        Ok(())
    }
}
pub fn connect_headset(addr: u64) -> Result<Link, String> {
    for service in [
        "956c7b26-d49a-4ba8-b03f-b17d393cb6e2",
        "96cc203e-5068-46ad-b32d-e316f5e069ba",
    ] {
        let result = java_process(|e, _, _| {
            let peer = device(e, addr)?;
            let id = e.new_string(service)?;
            let uuid = e
                .call_static_method(
                    "java/util/UUID",
                    "fromString",
                    "(Ljava/lang/String;)Ljava/util/UUID;",
                    &[JValue::Object(&id)],
                )?
                .l()?;
            let sock = e
                .call_method(
                    peer,
                    "createRfcommSocketToServiceRecord",
                    "(Ljava/util/UUID;)Landroid/bluetooth/BluetoothSocket;",
                    &[JValue::Object(&uuid)],
                )?
                .l()?;
            if let Err(err) = e.call_method(&sock, "connect", "()V", &[]) {
                let _ = e.exception_clear();
                let _ = e.call_method(&sock, "close", "()V", &[]);
                return Err(err);
            }
            let rx = e
                .call_method(&sock, "getInputStream", "()Ljava/io/InputStream;", &[])?
                .l()?;
            let tx = e
                .call_method(&sock, "getOutputStream", "()Ljava/io/OutputStream;", &[])?
                .l()?;
            Ok(Link {
                sock: e.new_global_ref(sock)?,
                rx: e.new_global_ref(rx)?,
                tx: e.new_global_ref(tx)?,
                timeout_ms: 450,
            })
        });
        if result.is_ok() {
            return result;
        }
    }
    Err("Headset connection unavailable. Close other control apps and retry.".into())
}
impl Drop for Link {
    fn drop(&mut self) {
        let _ = java_process(|e, _, _| {
            e.call_method(self.sock.as_obj(), "close", "()V", &[])?;
            Ok(())
        });
    }
}
impl Read for Link {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let start = Instant::now();
        let timeout = Duration::from_millis(self.timeout_ms);
        let cap = out.len().min(512);
        let chunk = java_process(|e, _, _| {
            loop {
                let avail = e
                    .call_method(self.rx.as_obj(), "available", "()I", &[])?
                    .i()?;
                if avail > 0 {
                    let want = (avail as usize).min(cap) as i32;
                    let buf = e.new_byte_array(want)?;
                    let n = e
                        .call_method(
                            self.rx.as_obj(),
                            "read",
                            "([BII)I",
                            &[JValue::Object(&buf), JValue::Int(0), JValue::Int(want)],
                        )?
                        .i()?;
                    if n <= 0 {
                        return Ok(Some(Vec::new()));
                    }
                    let mut tmp = vec![0i8; n as usize];
                    e.get_byte_array_region(&buf, 0, &mut tmp)?;
                    let bytes: Vec<u8> = tmp.into_iter().map(|b| b as u8).collect();
                    return Ok(Some(bytes));
                }
                if start.elapsed() >= timeout {
                    return Ok(None);
                }
                let rem = timeout.saturating_sub(start.elapsed());
                std::thread::sleep(rem.min(Duration::from_millis(4)));
            }
        })
        .map_err(io::Error::other)?;
        match chunk {
            None => Err(io::ErrorKind::TimedOut.into()),
            Some(bytes) if bytes.is_empty() => Err(io::ErrorKind::UnexpectedEof.into()),
            Some(bytes) => {
                let n = bytes.len().min(out.len());
                out[..n].copy_from_slice(&bytes[..n]);
                Ok(n)
            }
        }
    }
}
impl Write for Link {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        java_process(|e, _, _| {
            let bytes = e.byte_array_from_slice(b)?;
            e.call_method(
                self.tx.as_obj(),
                "write",
                "([B)V",
                &[JValue::Object(&bytes)],
            )?;
            Ok(b.len())
        })
        .map_err(io::Error::other)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Sends the NativeActivity to the background when System Back is pressed on the root screen.
pub fn move_to_back() {
    let _ = java(|e, a| {
        let _ = e.call_method(a, "moveTaskToBack", "(Z)Z", &[JValue::Bool(1)])?;
        Ok(())
    });
}

struct CachedInsets {
    at: Instant,
    size: (i32, i32),
    insets: (f32, f32, f32, f32),
}
static INSETS_CACHE: OnceLock<Mutex<Option<CachedInsets>>> = OnceLock::new();

pub fn clear_insets_cache() {
    if let Some(c) = INSETS_CACHE.get() {
        if let Ok(mut guard) = c.lock() {
            *guard = None;
        }
    }
}

/// Returns `(top, bottom, left, right)` safe-area insets in physical pixels so the UI never
/// overlaps Android's status bar, notifications, display cutout, or navigation bar.
/// Cached for 250ms per `(win_w, win_h)` so 120Hz rendering has near-zero JNI overhead.
pub fn system_insets_px() -> (f32, f32, f32, f32) {
    let Some(app) = crate::peripheral::current_activity() else {
        return (0., 0., 0., 0.);
    };
    let (win_w, win_h) = app
        .native_window()
        .map(|w| (w.width() as i32, w.height() as i32))
        .unwrap_or((0, 0));

    let cache = INSETS_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some(c) = guard.as_ref() {
            if c.size == (win_w, win_h)
                && c.at.elapsed() < Duration::from_millis(250)
                && (c.insets.0 > 0. || c.at.elapsed() < Duration::from_millis(60))
            {
                return c.insets;
            }
        }
    }

    let cr = app.content_rect();
    let cr_top = cr.top.max(0);
    let cr_left = cr.left.max(0);
    let cr_bottom = if win_h > 0 && cr.bottom > 0 && cr.bottom <= win_h {
        (win_h - cr.bottom).max(0)
    } else {
        0
    };
    let cr_right = if win_w > 0 && cr.right > 0 && cr.right <= win_w {
        (win_w - cr.right).max(0)
    } else {
        0
    };

    let jni_insets = java(|e, a| {
        let version = sdk(e)?;
        let window = e
            .call_method(a, "getWindow", "()Landroid/view/Window;", &[])?
            .l()?;
        let decor = e
            .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])?
            .l()?;
        let decor_h = e.call_method(&decor, "getHeight", "()I", &[])?.i()?;
        let loc = e.new_int_array(2)?;
        e.call_method(&decor, "getLocationOnScreen", "([I)V", &[JValue::Object(&loc)])?;
        let mut loc_xy = [0i32; 2];
        let _ = e.get_int_array_region(&loc, 0, &mut loc_xy);
        let loc_y = loc_xy[1].max(0);

        let root = e
            .call_method(
                &decor,
                "getRootWindowInsets",
                "()Landroid/view/WindowInsets;",
                &[],
            )?
            .l()?;
        let (mut top, mut bottom, mut left, mut right) = (0i32, 0i32, 0i32, 0i32);
        if !root.is_null() {
            if version >= 30 {
                let sys = e
                    .call_static_method("android/view/WindowInsets$Type", "systemBars", "()I", &[])?
                    .i()?;
                let cut = e
                    .call_static_method(
                        "android/view/WindowInsets$Type",
                        "displayCutout",
                        "()I",
                        &[],
                    )?
                    .i()?;
                let ins = e
                    .call_method(
                        &root,
                        "getInsets",
                        "(I)Landroid/graphics/Insets;",
                        &[JValue::Int(sys | cut)],
                    )?
                    .l()?;
                if !ins.is_null() {
                    top = e.get_field(&ins, "top", "I")?.i()?;
                    bottom = e.get_field(&ins, "bottom", "I")?.i()?;
                    left = e.get_field(&ins, "left", "I")?.i()?;
                    right = e.get_field(&ins, "right", "I")?.i()?;
                }
            } else {
                top = e
                    .call_method(&root, "getSystemWindowInsetTop", "()I", &[])?
                    .i()?;
                bottom = e
                    .call_method(&root, "getSystemWindowInsetBottom", "()I", &[])?
                    .i()?;
                left = e
                    .call_method(&root, "getSystemWindowInsetLeft", "()I", &[])?
                    .i()?;
                right = e
                    .call_method(&root, "getSystemWindowInsetRight", "()I", &[])?
                    .i()?;
            }
        }
        // Fallback to Android system status_bar_height / navigation_bar_height dimens before first attach.
        if top == 0 && loc_y == 0 {
            let res = e
                .call_method(a, "getResources", "()Landroid/content/res/Resources;", &[])?
                .l()?;
            let dimen = e.new_string("dimen")?;
            let pkg = e.new_string("android")?;
            let sb = e.new_string("status_bar_height")?;
            let sb_id = e
                .call_method(
                    &res,
                    "getIdentifier",
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I",
                    &[
                        JValue::Object(&sb),
                        JValue::Object(&dimen),
                        JValue::Object(&pkg),
                    ],
                )?
                .i()?;
            if sb_id > 0 {
                top = e
                    .call_method(&res, "getDimensionPixelSize", "(I)I", &[JValue::Int(sb_id)])?
                    .i()?;
            }
            if bottom == 0 {
                let nb = e.new_string("navigation_bar_height")?;
                let nb_id = e
                    .call_method(
                        &res,
                        "getIdentifier",
                        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I",
                        &[
                            JValue::Object(&nb),
                            JValue::Object(&dimen),
                            JValue::Object(&pkg),
                        ],
                    )?
                    .i()?;
                if nb_id > 0 {
                    bottom = e
                        .call_method(
                            &res,
                            "getDimensionPixelSize",
                            "(I)I",
                            &[JValue::Int(nb_id)],
                        )?
                        .i()?;
                }
            }
        }
        // If Android already shrank the NativeActivity surface vertically below decor_h (e.g. classic nav bar),
        // subtract only the already-cropped amount from bottom so we never double-inset while preserving top!
        if win_h > 0 && decor_h > 0 && win_h < decor_h - 4 {
            let cropped = (decor_h - win_h).max(0);
            bottom = (bottom - cropped).max(0);
        }
        Ok((
            top.max(cr_top),
            bottom.max(cr_bottom),
            left.max(cr_left),
            right.max(cr_right),
        ))
    });

    let result = match jni_insets {
        Ok((t, b, l, r)) => (t.max(0) as f32, b.max(0) as f32, l.max(0) as f32, r.max(0) as f32),
        Err(_) => (cr_top as f32, cr_bottom as f32, cr_left as f32, cr_right as f32),
    };
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(CachedInsets {
            at: Instant::now(),
            size: (win_w, win_h),
            insets: result,
        });
    }
    result
}

pub fn has_all_files_access() -> bool {
    java_process(|e, a, _| {
        if sdk(e)? >= 30 {
            Ok(e
                .call_static_method(
                    "android/os/Environment",
                    "isExternalStorageManager",
                    "()Z",
                    &[],
                )?
                .z()?)
        } else {
            let p = e.new_string("android.permission.READ_EXTERNAL_STORAGE")?;
            Ok(e
                .call_method(
                    a,
                    "checkSelfPermission",
                    "(Ljava/lang/String;)I",
                    &[JValue::Object(&p)],
                )?
                .i()?
                == 0)
        }
    })
    .unwrap_or(false)
}

pub fn has_audio_permission() -> bool {
    if has_all_files_access() {
        return true;
    }
    java_process(|e, a, _| {
        let perm_name = if sdk(e)? >= 33 {
            "android.permission.READ_MEDIA_AUDIO"
        } else {
            "android.permission.READ_EXTERNAL_STORAGE"
        };
        let p = e.new_string(perm_name)?;
        Ok(e
            .call_method(
                a,
                "checkSelfPermission",
                "(Ljava/lang/String;)I",
                &[JValue::Object(&p)],
            )?
            .i()?
            == 0)
    })
    .unwrap_or(false)
}

pub fn request_audio_permission() -> Result<(), String> {
    java(|e, a| {
        let perm_name = if sdk(e)? >= 33 {
            "android.permission.READ_MEDIA_AUDIO"
        } else {
            "android.permission.READ_EXTERNAL_STORAGE"
        };
        let perm = e.new_string(perm_name)?;
        let array = e.new_object_array(1, "java/lang/String", perm)?;
        e.call_method(
            a,
            "requestPermissions",
            "([Ljava/lang/String;I)V",
            &[JValue::Object(&array), JValue::Int(505)],
        )?;
        Ok(())
    })
}

pub fn open_all_files_settings() -> Result<(), String> {
    java(|e, a| {
        if sdk(e)? < 30 {
            let perm = e.new_string("android.permission.READ_EXTERNAL_STORAGE")?;
            let array = e.new_object_array(1, "java/lang/String", perm)?;
            e.call_method(
                a,
                "requestPermissions",
                "([Ljava/lang/String;I)V",
                &[JValue::Object(&array), JValue::Int(506)],
            )?;
            return Ok(());
        }
        let action = e.new_string("android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION")?;
        let pkg = get_text(e, a, "getPackageName")?;
        let uri_str = e.new_string(format!("package:{pkg}"))?;
        let uri = e
            .call_static_method(
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[JValue::Object(&uri_str)],
            )?
            .l()?;
        let intent = e.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;Landroid/net/Uri;)V",
            &[JValue::Object(&action), JValue::Object(&uri)],
        )?;
        if e.call_method(
            a,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )
        .is_err()
        {
            let _ = e.exception_clear();
            let fallback = e.new_string("android.settings.MANAGE_ALL_FILES_ACCESS_PERMISSION")?;
            let fi = e.new_object(
                "android/content/Intent",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&fallback)],
            )?;
            e.call_method(
                a,
                "startActivity",
                "(Landroid/content/Intent;)V",
                &[JValue::Object(&fi)],
            )?;
        }
        Ok(())
    })
}

/// Formats an Android storage path cleanly for UI display.
pub fn pretty_path(path: &std::path::Path) -> String {
    let s = path.to_string_lossy();
    if s == "/storage/emulated/0" || s == "/sdcard" {
        return "Internal storage".into();
    }
    if let Some(rest) = s.strip_prefix("/storage/emulated/0/") {
        return format!("Internal storage / {}", rest.replace('/', " / "));
    }
    if let Some(rest) = s.strip_prefix("/storage/") {
        let mut parts = rest.splitn(2, '/');
        if let Some(vol) = parts.next() {
            return match parts.next() {
                Some(sub) if !sub.is_empty() => format!("SD Card ({vol}) / {}", sub.replace('/', " / ")),
                _ => format!("SD Card ({vol})"),
            };
        }
    }
    s.into_owned()
}

static LAST_UI_FRAME_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static MEDIA_WAKE: std::sync::OnceLock<
    std::sync::Arc<(std::sync::Mutex<u64>, std::sync::Condvar)>,
> = std::sync::OnceLock::new();

pub fn register_media_wake(wake: std::sync::Arc<(std::sync::Mutex<u64>, std::sync::Condvar)>) {
    let _ = MEDIA_WAKE.set(wake);
}

#[no_mangle]
pub extern "system" fn Java_app_wm_nativeplayer_WmActivity_nativeWakeMediaController(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
) {
    if let Some(w) = MEDIA_WAKE.get() {
        if let Ok(mut seq) = w.0.lock() {
            *seq = seq.wrapping_add(1);
            w.1.notify_all();
        }
    }
}

fn epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn note_ui_frame() {
    LAST_UI_FRAME_MS.store(epoch_ms(), std::sync::atomic::Ordering::Relaxed);
}

pub fn set_native_ready(ready: bool) {
    let _ = java_process(|e, _, cls| {
        e.call_static_method(
            cls,
            "setNativeReady",
            "(Z)V",
            &[JValue::Bool(u8::from(ready))],
        )?;
        if ready {
            if let Ok(fg) = e
                .call_static_method(cls, "isForeground", "()Z", &[])
                .and_then(|v| v.z())
            {
                ACTIVITY_FOREGROUND.store(fg, Ordering::Release);
                crate::sfx::foreground(fg);
            } else {
                let _ = e.exception_clear();
            }
        }
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_wm_nativeplayer_WmActivity_nativeOnResume(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
) {
    ACTIVITY_FOREGROUND.store(true, Ordering::Release);
    crate::sfx::foreground(true);
}

#[no_mangle]
pub extern "system" fn Java_app_wm_nativeplayer_WmActivity_nativeStopAmbience(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
) {
    ACTIVITY_FOREGROUND.store(false, Ordering::Release);
    crate::sfx::foreground(false);
    crate::ambience::stop_burst();
    crate::ambience::interrupt_fast();
}

pub fn can_start_ambience() -> bool {
    java_process(|e, context, cls| {
        e.call_static_method(
            cls,
            "canStartAmbience",
            "(Landroid/content/Context;)Z",
            &[JValue::Object(context)],
        )?.z()
    }).unwrap_or(false)
}

pub fn is_activity_foreground() -> bool {
    if NATIVES_REGISTERED.load(Ordering::Acquire) {
        return ACTIVITY_FOREGROUND.load(Ordering::Acquire);
    }
    java_process(|e, _, cls| {
        Ok(e
            .call_static_method(cls, "isForeground", "()Z", &[])?
            .z()?)
    })
    .unwrap_or(false)
}

#[allow(dead_code)]
pub fn ui_is_backgrounded() -> bool {
    if !is_activity_foreground() {
        return true;
    }
    let last = LAST_UI_FRAME_MS.load(std::sync::atomic::Ordering::Relaxed);
    last > 0 && epoch_ms().saturating_sub(last) >= 350
}

pub fn update_media_notification(
    track_id: i64,
    title: &str,
    artist: &str,
    album: &str,
    format: &str,
    playing: bool,
    pos_ms: i64,
    dur_ms: i64,
    art_bytes: Option<&[u8]>,
    art_changed: bool,
    shuffled: bool,
    repeat_mode: u8,
    is_remote: bool,
    connect_keep_alive: bool,
) {
    let _ = java_process(|e, app_ctx, cls| {
        let j_title = e.new_string(title)?;
        let j_artist = e.new_string(artist)?;
        let j_album = e.new_string(album)?;
        let j_format = e.new_string(format)?;
        let j_art = match art_bytes {
            Some(bytes) if !bytes.is_empty() => JObject::from(e.byte_array_from_slice(bytes)?),
            _ => JObject::null(),
        };
        e.call_static_method(
            cls,
            "updateMediaNotificationFromContext",
            "(Landroid/content/Context;JLjava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;ZJJ[BZZIZZ)V",
            &[
                JValue::Object(app_ctx),
                JValue::Long(track_id),
                JValue::Object(&j_title),
                JValue::Object(&j_artist),
                JValue::Object(&j_album),
                JValue::Object(&j_format),
                JValue::Bool(u8::from(playing)),
                JValue::Long(pos_ms.max(0)),
                JValue::Long(dur_ms.max(0)),
                JValue::Object(&j_art),
                JValue::Bool(u8::from(art_changed)),
                JValue::Bool(u8::from(shuffled)),
                JValue::Int(i32::from(repeat_mode.min(2))),
                JValue::Bool(u8::from(is_remote)),
                JValue::Bool(u8::from(connect_keep_alive)),
            ],
        )?;
        Ok(())
    });
}

/// Android 14+ Bit-Perfect USB DAC DoP v1.1 bridge (`WmDsdAudioTrack`).
pub fn open_bitperfect_dop(dop_rate: u32, channels: u16) -> usize {
    java_process(|e, app_ctx, _| {
        let cls = find_app_class(e, app_ctx, "app.wm.nativeplayer.WmDsdAudioTrack")?;
        let n = e
            .call_static_method(
                cls,
                "openBitPerfectDop",
                "(Landroid/content/Context;II)I",
                &[
                    JValue::Object(app_ctx),
                    JValue::Int(dop_rate as i32),
                    JValue::Int(i32::from(channels)),
                ],
            )?
            .i()?;
        Ok(n.max(0) as usize)
    })
    .unwrap_or(0)
}

pub fn write_bitperfect_dop(bytes: &[u8]) -> i32 {
    java_process(|e, app_ctx, _| {
        let cls = find_app_class(e, app_ctx, "app.wm.nativeplayer.WmDsdAudioTrack")?;
        let arr = e.byte_array_from_slice(bytes)?;
        let arr_obj = JObject::from(arr);
        let n = e
            .call_static_method(
                cls,
                "writeBytes",
                "([B)I",
                &[JValue::Object(&arr_obj)],
            )?
            .i()?;
        Ok(n)
    })
    .unwrap_or(-1)
}

pub fn pause_bitperfect_dop() {
    let _ = java_process(|e, app_ctx, _| {
        let cls = find_app_class(e, app_ctx, "app.wm.nativeplayer.WmDsdAudioTrack")?;
        e.call_static_method(cls, "pause", "()V", &[])?;
        Ok(())
    });
}

pub fn resume_bitperfect_dop() {
    let _ = java_process(|e, app_ctx, _| {
        let cls = find_app_class(e, app_ctx, "app.wm.nativeplayer.WmDsdAudioTrack")?;
        e.call_static_method(cls, "resume", "()V", &[])?;
        Ok(())
    });
}

pub fn flush_bitperfect_dop() {
    let _ = java_process(|e, app_ctx, _| {
        let cls = find_app_class(e, app_ctx, "app.wm.nativeplayer.WmDsdAudioTrack")?;
        e.call_static_method(cls, "flush", "()V", &[])?;
        Ok(())
    });
}

pub fn played_bitperfect_dop() -> u64 {
    java_process(|e, app_ctx, _| {
        let cls = find_app_class(e, app_ctx, "app.wm.nativeplayer.WmDsdAudioTrack")?;
        let n = e
            .call_static_method(cls, "getPlaybackFrames", "()J", &[])?
            .j()?;
        Ok(n.max(0) as u64)
    })
    .unwrap_or(0)
}

pub fn close_bitperfect_dop() {
    let _ = java_process(|e, app_ctx, _| {
        let cls = find_app_class(e, app_ctx, "app.wm.nativeplayer.WmDsdAudioTrack")?;
        e.call_static_method(cls, "close", "()V", &[])?;
        Ok(())
    });
}

fn find_app_class<'a, 'b>(
    e: &mut jni::JNIEnv<'a>,
    ctx: &JObject<'b>,
    class_name: &str,
) -> jni::errors::Result<jni::objects::JClass<'a>> {
    let loader = e
        .call_method(ctx, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let j_name = e.new_string(class_name)?;
    let cls_obj = e
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&j_name)],
        )?
        .l()?;
    Ok(jni::objects::JClass::from(cls_obj))
}

pub fn poll_media_command() -> Option<String> {
    java_process(|e, _, cls| {
        let obj = e
            .call_static_method(cls, "pollMediaCommand", "()Ljava/lang/String;", &[])?
            .l()?;
        if obj.is_null() {
            return Ok(None);
        }
        let s = JString::from(obj);
        let text: String = e.get_string(&s)?.into();
        if text.is_empty() {
            Ok(None)
        } else {
            Ok(Some(text))
        }
    })
    .ok()
    .flatten()
}

pub fn is_ignoring_battery_optimizations() -> bool {
    java(|e, a| {
        Ok(e
            .call_method(a, "isIgnoringBatteryOptimizations", "()Z", &[])?
            .z()?)
    })
    .unwrap_or(false)
}

pub fn request_ignore_battery_optimizations() {
    let _ = java(|e, a| {
        e.call_method(a, "requestIgnoreBatteryOptimizations", "()V", &[])?;
        Ok(())
    });
}

pub fn https_get_text(url: &str) -> Result<String, String> {
    let raw = java_process(|e, _, cls| {
        let j_url = e.new_string(url)?;
        let obj = e
            .call_static_method(
                cls,
                "httpsGetText",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&j_url)],
            )?
            .l()?;
        if obj.is_null() {
            return Ok(String::new());
        }
        let s = JString::from(obj);
        let out: String = e.get_string(&s)?.into();
        Ok(out)
    })?;
    if let Some(body) = raw.strip_prefix("OK:") {
        Ok(body.to_owned())
    } else if let Some(err) = raw.strip_prefix("ERR:") {
        Err(err.to_owned())
    } else {
        Err("Unable to reach GitHub Releases.".into())
    }
}

pub fn https_get_bytes_with_status(
    url: &str,
    accept: &str,
    max_bytes: usize,
) -> Result<(u16, Vec<u8>), String> {
    let framed = java_process(|e, _, cls| {
        let j_url = e.new_string(url)?;
        let j_acc = e.new_string(accept)?;
        let obj = e
            .call_static_method(
                cls,
                "httpsGetBytesWithStatus",
                "(Ljava/lang/String;Ljava/lang/String;I)[B",
                &[
                    JValue::Object(&j_url),
                    JValue::Object(&j_acc),
                    JValue::Int(max_bytes.min(4 * 1024 * 1024) as i32),
                ],
            )?
            .l()?;
        if obj.is_null() {
            return Ok(None);
        }
        let arr = jni::objects::JByteArray::from(obj);
        let data = e.convert_byte_array(arr)?;
        Ok(Some(data))
    })?;
    let Some(data) = framed else {
        return Err("HTTPS request failed".into());
    };
    if data.len() < 2 {
        return Err("Invalid HTTPS status frame".into());
    }
    let status = u16::from_be_bytes([data[0], data[1]]);
    Ok((status, data[2..].to_vec()))
}

#[allow(dead_code)]
pub fn https_get_bytes(url: &str, accept: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    match https_get_bytes_with_status(url, accept, max_bytes)? {
        (code, body) if (200..300).contains(&code) => Ok(body),
        (code, _) => Err(format!("HTTP {code}")),
    }
}

pub fn download_and_install_apk(
    url: &str,
    expected_total: u64,
    tx: &std::sync::mpsc::Sender<crate::updater::DownloadProgress>,
) -> Result<(), String> {
    java(|e, a| {
        let j_url = e.new_string(url)?;
        e.call_method(
            a,
            "startApkUpdateDownload",
            "(Ljava/lang/String;J)V",
            &[JValue::Object(&j_url), JValue::Long(expected_total as i64)],
        )?;
        Ok(())
    })?;

    loop {
        std::thread::sleep(Duration::from_millis(120));
        let (phase, done, total, err) = java(|e, a| {
            let cls = e.get_object_class(a)?;
            let phase = e
                .call_static_method(&cls, "getUpdateDownloadPhase", "()I", &[])?
                .i()?;
            let done = e
                .call_static_method(&cls, "getUpdateDownloadBytes", "()J", &[])?
                .j()?
                .max(0) as u64;
            let total = e
                .call_static_method(&cls, "getUpdateDownloadTotal", "()J", &[])?
                .j()?
                .max(0) as u64;
            let err_obj = e
                .call_static_method(&cls, "getUpdateDownloadError", "()Ljava/lang/String;", &[])?
                .l()?;
            let err: String = if err_obj.is_null() {
                String::new()
            } else {
                e.get_string(&JString::from(err_obj))?.into()
            };
            Ok((phase, done, total, err))
        })?;
        match phase {
            1 => {
                let _ = tx.send(crate::updater::DownloadProgress::Bytes {
                    downloaded: done,
                    total: total.max(expected_total),
                });
            }
            2 => {
                let _ = tx.send(crate::updater::DownloadProgress::Bytes {
                    downloaded: done,
                    total: total.max(done),
                });
                let _ = tx.send(crate::updater::DownloadProgress::AndroidInstallerLaunched);
                return Ok(());
            }
            3 => {
                return Err(if err.is_empty() {
                    "APK download failed.".into()
                } else {
                    err
                });
            }
            _ => return Ok(()),
        }
    }
}

/// Raw hardware Volume `+` / `−` press and release events captured strictly in TPS-L2 Tape mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapeRockerEvent {
    VolUpDown,
    VolUpUp,
    VolDownDown,
    VolDownUp,
}

/// Enable or disable Android hardware Volume rocker interception strictly while
/// Walkman's TPS-L2 Cassette Player is active in the foreground.
pub fn set_tape_volume_transport(enabled: bool) {
    winit::platform::android::set_tape_volume_capture(enabled);
    let _ = java_process(|e, _, cls| {
        e.call_static_method(
            cls,
            "setTapeVolumeTransport",
            "(Z)V",
            &[JValue::Bool(u8::from(enabled))],
        )?;
        Ok(())
    });
}

/// Monotonic generation incremented on every `WmActivity.onResume()` so Rust can
/// force-resync hardware volume capture and clear stale held-key states on return.
pub fn resume_generation() -> i32 {
    java_process(|e, _, cls| Ok(e.call_static_method(cls, "getResumeGen", "()I", &[])?.i()?))
        .unwrap_or(0)
}

/// Crisp tactile Android haptic click when a TPS-L2 volume-rocker pattern fires.
pub fn tape_haptic_click() {
    let _ = java(|e, a| {
        e.call_method(a, "performTapeHaptic", "()V", &[])?;
        Ok(())
    });
}

/// Poll the next hardware Volume `+` / `−` press or release event captured in Tape mode.
pub fn poll_tape_rocker_event() -> Option<TapeRockerEvent> {
    if let Some(code) = winit::platform::android::poll_tape_volume_action() {
        return match code {
            1 => Some(TapeRockerEvent::VolUpDown),
            2 => Some(TapeRockerEvent::VolUpUp),
            3 => Some(TapeRockerEvent::VolDownDown),
            4 => Some(TapeRockerEvent::VolDownUp),
            _ => None,
        };
    }
    let raw = java_process(|e, _, cls| {
        let obj = e
            .call_static_method(cls, "pollTapeKey", "()Ljava/lang/String;", &[])?
            .l()?;
        if obj.is_null() {
            return Ok(None);
        }
        let s = JString::from(obj);
        let text: String = e.get_string(&s)?.into();
        Ok(Some(text))
    })
    .ok()
    .flatten()?;
    match raw.as_str() {
        "up_down" => Some(TapeRockerEvent::VolUpDown),
        "up_up" => Some(TapeRockerEvent::VolUpUp),
        "down_down" => Some(TapeRockerEvent::VolDownDown),
        "down_up" => Some(TapeRockerEvent::VolDownUp),
        _ => None,
    }
}

/// Acquires or releases Android `WifiManager.MulticastLock` for offline Walkman Connect discovery.
pub fn set_multicast_lock(enabled: bool) {
    let _ = java_process(|e, app_ctx, cls| {
        e.call_static_method(
            cls,
            "setMulticastLock",
            "(Landroid/content/Context;Z)V",
            &[JValue::Object(app_ctx), JValue::Bool(u8::from(enabled))],
        )?;
        Ok(())
    });
}

/// Returns the Android device model name (e.g. "Sony Xperia 1 VI").
pub fn device_model_name() -> String {
    java_process(|e, _, cls| {
        let obj = e
            .call_static_method(cls, "getDeviceModelName", "()Ljava/lang/String;", &[])?
            .l()?;
        if obj.is_null() {
            return Ok(String::new());
        }
        let s = JString::from(obj);
        let text: String = e.get_string(&s)?.into();
        Ok(text)
    })
    .unwrap_or_default()
}

/// Returns the active local Wi-Fi or Personal Hotspot IPv4 address on Android.
pub fn local_ipv4() -> String {
    java_process(|e, _, cls| {
        let obj = e
            .call_static_method(cls, "getLocalIpv4", "()Ljava/lang/String;", &[])?
            .l()?;
        if obj.is_null() {
            return Ok(String::new());
        }
        let s = JString::from(obj);
        let text: String = e.get_string(&s)?.into();
        Ok(text)
    })
    .unwrap_or_default()
}
