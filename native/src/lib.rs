mod ambience;
mod analysis;
#[cfg(target_os = "android")]
mod android_audio;
#[cfg(target_os = "android")]
mod android_bt;
mod app;
mod artist_art;
mod artwork;
mod audio_ring;
mod connect;
#[cfg(any(windows, target_os = "linux"))]
mod disc;
mod draw;
mod dsd_mod;
mod dsp;
#[cfg(windows)]
mod asio;
#[cfg(windows)]
mod exclusive;
#[cfg(windows)]
mod win_gamepad;
#[cfg(windows)]
mod win_media;
#[cfg(windows)]
mod win_rt;
#[cfg(windows)]
mod win_taskbar;
mod folders;
mod library;
mod lyrics;
mod peripheral;
mod playback;
mod sfx;
mod tape_sfx;
mod updater;
#[cfg(target_os = "ios")]
#[no_mangle]
pub extern "C" fn wm_pause_ui_sounds() {
    sfx::foreground(false);
    ambience::stop_burst();
    ambience::interrupt_fast();
}
#[cfg(any(windows, target_os = "android"))]
mod xm;

use eframe::egui;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
fn output_codec() -> Option<String> {
    let pactl = |args: &[&str]| {
        let out = std::process::Command::new("pactl")
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let name = pactl(&["get-default-sink"])?;
    let sinks: serde_json::Value =
        serde_json::from_str(&pactl(&["--format=json", "list", "sinks"])?).ok()?;
    let sink = sinks
        .as_array()?
        .iter()
        .find(|s| s["name"] == name.trim() && s["state"] == "RUNNING")?;
    let props = &sink["properties"];
    let codec = props["api.bluez5.codec"]
        .as_str()
        .or_else(|| props["bluetooth.codec"].as_str())?;
    Some(codec.to_uppercase())
}

pub fn run() {
    #[cfg(windows)]
    win_rt::disable_process_eco_qos();
    #[cfg(not(target_os = "ios"))]
    let folder = {
        let dir = directories::ProjectDirs::from("app", "OpenWalkman", "Walkman")
            .map(|d| d.data_local_dir().to_owned())
            .unwrap_or_else(std::env::temp_dir);
        // Seamlessly carry over settings, playlists & Sound Adjustment presets from legacy WM Music folder.
        if !dir.join("settings.json").exists() {
            if let Some(legacy) = directories::ProjectDirs::from("app", "WM", "WM Music")
                .map(|d| d.data_local_dir().to_owned())
            {
                if legacy.join("settings.json").exists() {
                    let _ = std::fs::create_dir_all(&dir);
                    for name in ["settings.json", "library.json", "favorites.json"] {
                        let src = legacy.join(name);
                        let dst = dir.join(name);
                        if src.is_file() && !dst.exists() {
                            let _ = std::fs::copy(&src, &dst);
                        }
                    }
                }
            }
        }
        dir
    };
    #[cfg(target_os = "ios")]
    let folder = std::env::var_os("HOME")
        .map(|p| PathBuf::from(p).join("Documents"))
        .unwrap_or_else(std::env::temp_dir);
    let log_dir = folder.clone();
    std::panic::set_hook(Box::new(move |info| {
        let _ = std::fs::create_dir_all(&log_dir);
        let _ = std::fs::write(
            log_dir.join("crash.log"),
            format!("{info}\n{:?}\n", std::backtrace::Backtrace::force_capture()),
        );
    }));
    let base = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.join("assets")))
        .unwrap_or_default();
    let assets = if base.join("ui").is_dir() || base.join("demo/0.flac").exists() {
        base
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets")
    };
    launch(Default::default(), assets, folder);
}
fn launch(mut opts: eframe::NativeOptions, assets: PathBuf, folder: PathBuf) {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    let _ = std::fs::create_dir_all(folder.join("Music"));
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap();
    opts.vsync = true;
    opts.multisampling = 0;
    opts.depth_buffer = 0;
    opts.stencil_buffer = 0;
    opts.viewport = egui::ViewportBuilder::default()
        .with_title("Walkman")
        .with_inner_size([1180., 760.])
        .with_min_inner_size([308., 490.])
        .with_icon(icon);
    opts.run_and_return = cfg!(target_os = "android");
    let preview = std::env::var("WM_PREVIEW").ok();
    if preview.as_deref() == Some("tablet") {
        opts.viewport = opts.viewport.with_inner_size([850., 682.]);
    } else if preview.as_deref().is_some_and(|p| p.starts_with("wide")) {
        opts.viewport = opts.viewport.with_inner_size([1100., 780.]);
    } else if preview.is_some() {
        opts.viewport = opts.viewport.with_inner_size([444., 750.]);
    } else {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            // Prevent stale eframe window geometry from overriding WMC-style desktop fullscreen,
            // and enter borderless fullscreen right after eframe's Frame-1 `set_visible(true)`
            // so Windows Explorer hides the taskbar and sizes the HWND to 100% of the monitor.
            opts.persist_window = false;
            opts.centered = true;
        }
    }
    let result = eframe::run_native(
        "Walkman",
        opts,
        Box::new(move |cc| {
            #[cfg(windows)]
            let hwnd = {
                use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
                match cc.window_handle().map(|handle| handle.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => {
                        Some(windows::Win32::Foundation::HWND(handle.hwnd.get() as *mut _))
                    }
                    _ => None,
                }
            };
            Ok(Box::new(app::App::new(
                &cc.egui_ctx, assets, folder,
                #[cfg(windows)]
                hwnd,
            )))
        }),
    );
    if let Err(err) = result {
        eprintln!("{err}");
    }
}
#[cfg(target_os = "ios")]
#[no_mangle]
pub extern "C" fn wm_main() {
    run();
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    use std::{ffi::CString, fs};

    struct ActivityGuard;
    impl Drop for ActivityGuard {
        fn drop(&mut self) {
            app::clear_android_ui_ctx();
            android_bt::clear_insets_cache();
            peripheral::clear_activity();
        }
    }

    android_bt::init_process_jni(&app);
    peripheral::set_activity(app.clone());
    android_bt::clear_insets_cache();
    let _activity_guard = ActivityGuard;
    let root = app.internal_data_path().unwrap();
    let assets = root.join("assets");
    let _ = fs::remove_dir_all(assets.join("demo"));
    let _ = fs::remove_dir_all(assets.join("art"));
    let folder = app.external_data_path().unwrap_or(root);
    let manager = app.asset_manager();
    for name in include!(concat!(env!("OUT_DIR"), "/assets.rs")) {
        let path = assets.join(name);
        let ok = path.metadata().map(|m| m.len() > 0).unwrap_or(false);
        if !ok {
            if let Some(mut asset) = manager.open(&CString::new(name).unwrap()) {
                let _ = fs::create_dir_all(path.parent().unwrap());
                let tmp = path.with_extension("tmp");
                if let Ok(mut out) = fs::File::create(&tmp) {
                    if std::io::copy(&mut asset, &mut out).is_ok() {
                        let _ = fs::rename(&tmp, &path);
                    } else {
                        let _ = fs::remove_file(&tmp);
                    }
                }
            }
        }
    }
    launch(
        eframe::NativeOptions {
            android_app: Some(app),
            ..Default::default()
        },
        assets,
        folder,
    );
}
