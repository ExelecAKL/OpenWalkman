//! Sound Connect model catalog and APNG header. All file I/O and decoding run off the UI thread.
use eframe::egui::{self, ColorImage, TextureHandle};
use image::{AnimationDecoder, ImageDecoder};
use serde_json::Value;
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError},
    time::Duration,
};

const LIMIT: usize = 12 * 1024 * 1024;
fn read(path: &Path) -> Option<Vec<u8>> {
    let meta = path.metadata().ok()?;
    (meta.is_file() && meta.len() <= LIMIT as u64)
        .then(|| fs::read(path).ok())
        .flatten()
}
fn entries(blob: &Value) -> Option<&Vec<Value>> {
    blob.pointer("/data/HPC/getAllCloudModelInfos")
        .and_then(Value::as_array)
}
fn color_id(v: &Value) -> Option<u8> {
    if let Some(n) = v.as_u64() {
        return n.try_into().ok();
    }
    let s = v.as_str()?.trim();
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(x) => u8::from_str_radix(x, 16).ok(),
        None => s.parse().ok(),
    }
}
fn urls<'a>(rows: &'a [Value], name: &str, color: u8) -> Vec<&'a str> {
    let entry = |n| {
        rows.iter().find(|r| {
            r["model_name"]
                .as_str()
                .is_some_and(|m| m.eq_ignore_ascii_case(name))
                && color_id(&r["model_color_id"]) == Some(n)
        })
    };
    let mut sources = vec![];
    if let Some(row) = entry(color).or_else(|| entry(0)) {
        for val in [
            &row["sca_anime_image_url"],
            &row["sca_image_image_url"],
            &entry(0).unwrap_or(row)["sca_image_image_url"],
        ] {
            if let Some(url) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                if !sources.contains(&url) {
                    sources.push(url)
                }
            }
        }
    }
    sources
}
fn parse(bytes: &[u8]) -> Option<Value> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    if entries(&v)?
        .iter()
        .any(|row| row["model_name"].is_string() && color_id(&row["model_color_id"]).is_some())
    {
        Some(v)
    } else {
        None
    }
}
pub fn valid(path: &Path) -> bool {
    read(path).and_then(|data| parse(&data)).is_some()
}

#[cfg(any(windows, target_os = "linux"))]
fn fetch(url: &str, key: Option<&str>) -> Option<Vec<u8>> {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    // No shell interpretation, redirects, curlrc, user credentials in argv, or credentials on artwork requests.
    let mut c = Command::new(if cfg!(windows) {
        "C:\\Windows\\System32\\curl.exe"
    } else {
        "/usr/bin/curl"
    });
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    c.env_remove("WM_MUSIC_CATALOG_KEY").args([
        "-q",
        "--silent",
        "--fail",
        "--globoff",
        "--max-time",
        "12",
        "--connect-timeout",
        "5",
        "--max-filesize",
        "12582912",
        "--proto",
        "=https",
        "--url",
        url,
    ]);
    if key.is_some() {
        c.args(["--header","@-","--data-binary",r#"{"query":"query GetAllCloudModelInfos { HPC { getAllCloudModelInfos { model_name model_color_id sca_image_image_url sca_anime_image_url } } }"}"#]);
    }
    let mut child = c
        .stdout(Stdio::piped())
        .stdin(Stdio::piped())
        .spawn()
        .ok()?;
    if let Some(k) = key {
        writeln!(
            child.stdin.take()?,
            "Content-Type: application/json\nx-api-key: {k}"
        )
        .ok()?;
    }
    let r = child.wait_with_output().ok()?;
    (r.status.success() && r.stdout.len() <= LIMIT).then_some(r.stdout)
}
#[cfg(not(any(windows, target_os = "linux")))]
fn fetch(_url: &str, _key: Option<&str>) -> Option<Vec<u8>> {
    None
}
fn catalog(root: &Path, custom: Option<&Path>) -> Option<(Value, PathBuf, bool)> {
    let local = root.join("model_images.json");
    if let Some(path) = custom.or_else(|| local.exists().then_some(local.as_path())) {
        return Some((parse(&read(path)?)?, path.parent()?.to_owned(), false));
    }
    let path = root.join("catalog-cache.json");
    let old = read(&path).and_then(|b| parse(&b));
    let stale = path
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_none_or(|t| t >= Duration::from_secs(86400));
    if (stale || old.is_none()) && std::env::var_os("WM_PREVIEW").is_none() {
        if let Ok(key) = std::env::var("WM_MUSIC_CATALOG_KEY") {
            if !key.is_empty() && key.bytes().all(|n| n.is_ascii_graphic()) {
                if let Some(data) = fetch(
                    "https://v1.api.data-gateway.seeds.services/graphql",
                    Some(&key),
                ) {
                    if let Some(v) = parse(&data) {
                        let _ = fs::create_dir_all(root);
                        let _ = fs::write(path, data);
                        return Some((v, root.into(), true));
                    }
                }
            }
        }
    }
    Some((old?, root.into(), true))
}
struct Clip {
    frames: Vec<(ColorImage, f64)>,
    duration: f64,
}
fn decode(data: &[u8]) -> Option<Clip> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        let decoder = image::codecs::png::PngDecoder::new(Cursor::new(data)).ok()?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 || w > 2048 || h > 2048 {
            return None;
        }
        let mut clip = Clip {
            frames: vec![],
            duration: 0.,
        };
        let mut budget = 24 * 1024 * 1024usize;
        let mut push = |img: image::RgbaImage, delay: f64| {
            let thumb = if img.width().max(img.height()) > 384 {
                image::DynamicImage::ImageRgba8(img)
                    .resize(384, 384, image::imageops::FilterType::Triangle)
                    .into_rgba8()
            } else {
                img
            };
            budget = budget.checked_sub(thumb.len())?;
            clip.duration += delay;
            clip.frames.push((
                ColorImage::from_rgba_unmultiplied(
                    [thumb.width() as usize, thumb.height() as usize],
                    &thumb,
                ),
                clip.duration,
            ));
            Some(())
        };
        if decoder.is_apng().ok()? {
            for frame in decoder.apng().ok()?.into_frames().take(151) {
                let frame = frame.ok()?;
                let (n, d) = frame.delay().numer_denom_ms();
                push(
                    frame.into_buffer(),
                    (n as f64 / d.max(1) as f64 / 1000.).clamp(0.016, 10.),
                )?;
            }
        } else {
            push(
                image::DynamicImage::from_decoder(decoder)
                    .ok()?
                    .into_rgba8(),
                1.,
            )?;
        }
        return (!clip.frames.is_empty() && clip.frames.len() <= 150).then_some(clip);
    }
    let img = image::load_from_memory(data).ok()?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 || w > 2048 || h > 2048 {
        return None;
    }
    let thumb = if w.max(h) > 384 {
        img.resize(384, 384, image::imageops::FilterType::Triangle)
            .into_rgba8()
    } else {
        img.into_rgba8()
    };
    Some(Clip {
        frames: vec![(
            ColorImage::from_rgba_unmultiplied(
                [thumb.width() as usize, thumb.height() as usize],
                &thumb,
            ),
            1.,
        )],
        duration: 1.,
    })
}

fn color_name(color: u8) -> &'static str {
    match color {
        0 => "black",
        1 => "white",
        2 => "silver",
        3 => "red",
        4 => "blue",
        5 => "pink",
        6 => "yellow",
        7 => "green",
        8 => "gray",
        9 => "gold",
        10 => "cream",
        11 => "orange",
        _ => "black",
    }
}

fn normalize_device_keys(raw: &str) -> Vec<String> {
    let mut cleaned = raw.trim().to_ascii_lowercase();
    // Strip Windows endpoint wrappers like "Headphones (WH-1000XM5 Stereo)" or "LE_WH-1000XM6".
    if let (Some(l), Some(r)) = (cleaned.find('('), cleaned.rfind(')')) {
        if r > l + 1 {
            cleaned = cleaned[l + 1..r].to_owned();
        }
    }
    for prefix in ["le_", "le-", "sony "] {
        if let Some(rest) = cleaned.strip_prefix(prefix) {
            cleaned = rest.trim().to_owned();
        }
    }
    for suffix in [" stereo", " hands-free ag audio", " hands-free", " avrcp transport"] {
        if let Some(rest) = cleaned.strip_suffix(suffix) {
            cleaned = rest.trim().to_owned();
        }
    }
    let mut keys = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && !keys.contains(&s) {
            keys.push(s);
        }
    };
    push(cleaned.clone());
    push(cleaned.replace(['-', ' '], "_"));
    push(cleaned.replace(['-', '_', ' '], ""));
    // Also inspect individual model tokens (e.g., "WH-1000XM5" inside a longer friendly name).
    for tok in cleaned.split(|c: char| c.is_whitespace() || c == '/' || c == '(' || c == ')') {
        if tok.len() >= 4 {
            push(tok.to_owned());
            push(tok.replace('-', "_"));
            push(tok.replace(['-', '_'], ""));
        }
    }
    keys
}

pub fn lookup_bundled_file(assets_root: &Path, model: &str, color: u8) -> Option<PathBuf> {
    let dir = assets_root.join("devices");
    let index_bytes = read(&dir.join("index.json"))?;
    let index: Value = serde_json::from_slice(&index_bytes).ok()?;
    let models = index["models"].as_object()?;
    let aliases = index["aliases"].as_object();

    let mut matched_model: Option<&serde_json::Map<String, Value>> = None;
    for key in normalize_device_keys(model) {
        if let Some(canonical) = aliases
            .and_then(|a| a.get(&key))
            .and_then(Value::as_str)
        {
            if let Some(m) = models.get(canonical).and_then(Value::as_object) {
                matched_model = Some(m);
                break;
            }
        }
        if let Some(m) = models.get(&key).and_then(Value::as_object) {
            matched_model = Some(m);
            break;
        }
    }
    let variants = matched_model?;
    let wanted = color_name(color);
    let file = variants
        .get(wanted)
        .or_else(|| variants.get("black"))
        .or_else(|| variants.get("default"))
        .or_else(|| variants.values().next())
        .and_then(Value::as_str)?;
    let path = dir.join(file);
    path.is_file().then_some(path)
}

fn resolve(
    assets_root: PathBuf,
    root: PathBuf,
    custom: Option<PathBuf>,
    model: String,
    color: u8,
) -> Option<Clip> {
    use std::hash::{Hash, Hasher};
    // 1. Optional Sound Connect cloud/exported catalog (supports animated APNGs + custom overrides).
    if let Some((v, base, online)) = catalog(&root, custom.as_deref()) {
        if let Some(rows) = entries(&v) {
            for url in urls(rows, &model, color) {
                let mut hash = std::collections::hash_map::DefaultHasher::new();
                url.hash(&mut hash);
                let cached = root.join(format!("image-{:016x}.png", hash.finish()));
                if let Some(c) = read(&cached).and_then(|b| decode(&b)) {
                    return Some(c);
                }
                let Some(name) = url.split(['?', '#']).next().and_then(|s| s.rsplit('/').next())
                else {
                    continue;
                };
                if name.is_empty() || name.contains(['\\', ':']) || name == ".." || name == "." {
                    continue;
                }
                if let Some(clip) = read(&base.join(name)).and_then(|b| decode(&b)) {
                    return Some(clip);
                }
                if online && url.starts_with("https://") && std::env::var_os("WM_PREVIEW").is_none()
                {
                    if let Some(bytes) = fetch(url, None) {
                        if let Some(c) = decode(&bytes) {
                            let _ = fs::create_dir_all(&root);
                            let _ = fs::write(cached, bytes);
                            return Some(c);
                        }
                    }
                }
            }
        }
    }
    // 2. Bundled transparent Sony Music Center + Sound Connect peripheral WebP library.
    let bundled = lookup_bundled_file(&assets_root, &model, color)?;
    let bytes = read(&bundled)?;
    decode(&bytes)
}

#[derive(Default)]
pub struct Portrait {
    key: (String, u8),
    pending: Option<Receiver<Option<Clip>>>,
    clip: Option<Clip>,
    texture: Option<TextureHandle>,
    index: usize,
    start: f64,
}
impl Portrait {
    pub fn frame(
        &mut self,
        ctx: &egui::Context,
        assets_root: &Path,
        folder: &Path,
        custom: Option<&Path>,
        name: &str,
        color: u8,
        time: f64,
    ) -> Option<TextureHandle> {
        if self.key.0 != name || self.key.1 != color {
            *self = Self::default();
            self.key = (name.to_owned(), color);
            let model = name.to_string();
            let assets_root = assets_root.to_path_buf();
            let folder = folder.join("Sound Connect");
            let custom = custom.map(Path::to_path_buf);
            let (tx, rx) = std::sync::mpsc::channel();
            self.pending = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(resolve(assets_root, folder, custom, model, color));
            });
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(clip) => {
                    self.clip = clip;
                    self.start = time;
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(55));
                    return None;
                }
                Err(_) => self.pending = None,
            }
        }
        let clip = self.clip.as_ref()?;
        let now = (time - self.start).rem_euclid(clip.duration);
        let i = clip
            .frames
            .partition_point(|f| f.1 <= now)
            .min(clip.frames.len() - 1);
        let (image, end) = &clip.frames[i];
        if clip.frames.len() > 1 {
            ctx.request_repaint_after(Duration::from_secs_f64((end - now).max(0.001)));
        }
        if let Some(tex) = self.texture.as_mut() {
            if self.index != i {
                tex.set(image.clone(), egui::TextureOptions::LINEAR);
            }
        } else {
            self.texture =
                Some(ctx.load_texture("Headset", image.clone(), egui::TextureOptions::LINEAR));
        }
        self.index = i;
        self.texture.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn choose_exact_color_animation_before_fallback() {
        let rows = json!([
            {"model_name":"WH-1000XM6","model_color_id":"0x00","sca_image_image_url":"base.png"},
            {"model_name":"WH-1000XM6","model_color_id":"0x03","sca_anime_image_url":"motion.png","sca_image_image_url":"silver.png"}
        ]);
        let rows = rows.as_array().unwrap();
        assert_eq!(
            urls(rows, "wh-1000xm6", 3),
            ["motion.png", "silver.png", "base.png"]
        );
        assert_eq!(urls(rows, "WH-1000XM6", 1), ["base.png"]);
        assert!(urls(rows, "WF-1000XM6", 3).is_empty());
    }
    #[test]
    fn animated_header_preserves_frame_times() {
        let clip = decode(include_bytes!("../tests/fixtures/animation.png")).unwrap();
        assert_eq!(clip.frames.len(), 3);
        assert!((clip.duration - 0.60).abs() < 0.001);
        assert_ne!(clip.frames[0].0.pixels, clip.frames[2].0.pixels);
    }
    #[test]
    fn still_and_invalid_data() {
        assert!(decode(b"broken").is_none());
        assert_eq!(
            decode(include_bytes!("../assets/mark.png"))
                .unwrap()
                .frames
                .len(),
            1
        );
    }
    #[test]
    fn bundled_sony_peripherals_resolve_cleanly() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        for (query, color, expect_sub) in [
            ("WH-1000XM6", 0, "wh_1000xm6_black.webp"),
            ("Headphones (WH-1000XM5 Stereo)", 2, "wh_1000xm5_silver.webp"),
            ("WF-1000XM5", 0, "wf_1000xm5_black.webp"),
            ("WH-CH720N", 0, "wh_ch700n_black.webp"),
            ("ULT FIELD 1", 4, "ult_field_1_blue.webp"),
            ("ULT WEAR", 0, "wh_xb910n_black.webp"),
            ("LinkBuds S", 1, "linkbuds_s_white.webp"),
            ("LE_SRS-XB43", 0, "srs_xb43_black.webp"),
        ] {
            let p = lookup_bundled_file(&assets, query, color)
                .unwrap_or_else(|| panic!("expected bundled Sony image for {query}"));
            assert!(
                p.to_string_lossy().ends_with(expect_sub),
                "for {query} got {}",
                p.display()
            );
            assert!(decode(&fs::read(&p).unwrap()).is_some());
        }
    }
}
