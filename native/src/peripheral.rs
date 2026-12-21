//! Endpoint routing is local. Device commands require an explicitly selected companion.
#[cfg(target_os = "android")]
static ACTIVITY: std::sync::RwLock<Option<winit::platform::android::activity::AndroidApp>> =
    std::sync::RwLock::new(None);

#[cfg(target_os = "android")]
pub fn set_activity(app: winit::platform::android::activity::AndroidApp) {
    if let Ok(mut guard) = ACTIVITY.write() {
        *guard = Some(app);
    }
}

#[cfg(target_os = "android")]
pub fn clear_activity() {
    if let Ok(mut guard) = ACTIVITY.write() {
        *guard = None;
    }
}

#[cfg(target_os = "android")]
pub fn current_activity() -> Option<winit::platform::android::activity::AndroidApp> {
    ACTIVITY.read().ok().and_then(|g| g.clone())
}
#[cfg(target_os = "android")]
pub fn open(package: &str) -> Result<(), String> {
    use jni::{
        objects::{JObject, JValue},
        JavaVM,
    };
    let activity = current_activity().ok_or("Android activity unavailable")?;
    if activity.activity_as_ptr().is_null() {
        return Err("Android activity unavailable".into());
    }
    // NativeActivity owns the VM and the global activity reference for this event loop.
    let vm = unsafe { JavaVM::from_raw(activity.vm_as_ptr().cast()) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let owner = unsafe { JObject::from_raw(activity.activity_as_ptr().cast()) };
    let result = env.with_local_frame::<_, _, jni::errors::Error>(12, |e| {
        let intent = e.new_object("android/content/Intent", "()V", &[])?;
        let target = match package {
            "connect" => Some((
                "com.sony.songpal.mdr",
                "com.sony.songpal.mdr.vim.activity.MdrMainActivity",
            )),
            "walkman" => Some((
                "com.sony.walkman.soundeffectapp",
                "com.sony.walkman.soundeffectapp.activity.SoundEffectMainActivity",
            )),
            _ => None,
        };
        if let Some((pkg, cls)) = target {
            let a = e.new_string(pkg)?;
            let b = e.new_string(cls)?;
            e.call_method(
                &intent,
                "setClassName",
                "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::Object(&a), JValue::Object(&b)],
            )?;
        } else {
            let s = e.new_string("android.settings.BLUETOOTH_SETTINGS")?;
            e.call_method(
                &intent,
                "setAction",
                "(Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::Object(&s)],
            )?;
        }
        e.call_method(
            &owner,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    });
    if result.is_err() {
        let _ = env.exception_clear();
        return Err("Companion unavailable on this device".into());
    }
    Ok(())
}
#[cfg(windows)]
pub fn command(_: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let script = r#"[Console]::OutputEncoding=[Text.Encoding]::UTF8
Get-PnpDevice -Class Bluetooth -PresentOnly -ErrorAction SilentlyContinue |
Where-Object { $_.FriendlyName -and $_.InstanceId -match '^BTH' } |
ForEach-Object { $p=Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName '{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2' -ErrorAction SilentlyContinue
if ($null -ne $p.Data -and $p.Data -le 100) { Write-Output ($_.FriendlyName+'  '+$p.Data+'%') } }"#;
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(0x08000000)
        .output()
        .map_err(|e| e.to_string())?;
    let s = String::from_utf8_lossy(&output.stdout);
    if s.trim().is_empty() {
        Err("No Bluetooth battery level reported by Windows".into())
    } else {
        Ok(s.trim().lines().take(3).collect::<Vec<_>>().join("   "))
    }
}
#[cfg(windows)]
pub fn open(_: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer.exe")
        .arg("ms-settings:bluetooth")
        .creation_flags(0x08000000)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}
#[cfg(target_os = "linux")]
fn pactl(args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("pactl")
        .args(args)
        .output()
        .map_err(|_| "Install pactl to manage Bluetooth profiles")?;
    if !out.status.success() {
        return Err("Bluetooth profile unavailable".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().into())
}
#[cfg(target_os = "linux")]
fn request_ldac() -> Result<String, String> {
    use serde_json::Value;
    let list = |name: &str| -> Result<Value, String> {
        serde_json::from_str(&pactl(&["--format=json", "list", name])?).map_err(|e| e.to_string())
    };
    let name = pactl(&["get-default-sink"])?;
    let sinks = list("sinks")?;
    let sink = sinks
        .as_array()
        .and_then(|a| a.iter().find(|s| s["name"] == name))
        .ok_or("No default sink")?;
    let cards = list("cards")?;
    let card = cards
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|v| v["index"].is_number() && v["index"] == sink["card"])
        })
        .ok_or("No default Bluetooth card")?;
    let profile = card["profiles"]
        .as_object()
        .and_then(|m| {
            m.iter().find(|(k, p)| {
                k.starts_with("a2dp-sink")
                    && k.to_lowercase().contains("ldac")
                    && p["available"] != "no"
            })
        })
        .ok_or("LDAC is unavailable on the default route")?;
    pactl(&[
        "set-card-profile",
        card["name"].as_str().ok_or("Unknown card")?,
        profile.0,
    ])?;
    Ok("LDAC requested. Start playback to check the codec.".into())
}
#[cfg(target_os = "linux")]
pub fn command(key: &str) -> Result<String, String> {
    use std::process::Command;
    if key == "ldac" {
        return request_ldac();
    }
    let args: &[&str] = match key {
        "dsee" => &["set", "dsee", "toggle"],
        "anc" => &["set", "nc", "noise-cancelling"],
        "off" => &["set", "nc", "off"],
        "ambient" => &["set", "nc", "ambient-sound"],
        "speak" => &["set", "speak-to-chat", "on"],
        "quiet" => &["set", "speak-to-chat", "off"],
        _ => &["status"],
    };
    let out = Command::new("sony-headphones")
        .args(args)
        .output()
        .map_err(|_| "Install the optional sony-headphones bridge for supported models")?;
    if !out.status.success() {
        return Err("Headset unavailable or setting unsupported".into());
    }
    if key != "status" {
        return command("status");
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let fields = raw
        .lines()
        .filter(|s| {
            ["battery", "dsee", "model", "noise", "ambient", "codec"]
                .iter()
                .any(|k| s.to_lowercase().contains(k))
        })
        .collect::<Vec<_>>()
        .join("  ");
    Ok(if fields.is_empty() {
        raw.to_string()
    } else {
        fields
    }
    .chars()
    .take(400)
    .collect())
}
