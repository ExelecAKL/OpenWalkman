use crate::lyrics;
use eframe::egui::{self, Color32, ColorImage, TextureHandle};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};
use wm_player::tags;

const COVER_MAX_PX: u32 = if cfg!(any(target_os = "android", target_os = "ios")) {
    512
} else {
    640
};
const COVER_CACHE_CAP: usize = 64;

pub struct Song {
    pub path: PathBuf,
    pub info: Value,
    pub cover: PathBuf,
    pub words: Option<PathBuf>,
    pub favorite: bool,
    pub offset: f64,
    pub(crate) cached_label: String,
}
impl Song {
    fn format_label(info: &Value) -> String {
        let format = info["format"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("Unknown");
        let rate = info["rate"].as_f64().unwrap_or_default();
        let bits = info["bits"].as_u64().unwrap_or_default() as u16;
        if format == "DSD" {
            let mult = info["dsd_multiple"]
                .as_u64()
                .unwrap_or_else(|| (rate / 44_100.0).round() as u64);
            format!("DSD{mult} · {:.1} MHz", rate / 1e6)
        } else if bits > 0 {
            format!("{}  {} kHz / {} bit", format, rate / 1000., bits)
        } else {
            format!(
                "{}  {} kbps",
                format,
                info["bitrate"].as_u64().unwrap_or_default()
            )
        }
    }
    fn new(path: PathBuf, info: Value, cover: PathBuf, words: Option<PathBuf>) -> Self {
        let cached_label = Self::format_label(&info);
        Self {
            path,
            info,
            cover,
            words,
            favorite: false,
            offset: 0.,
            cached_label,
        }
    }
    pub fn placeholder() -> Self {
        Self {
            path: PathBuf::new(),
            info: json!({
                "title": "No music loaded",
                "artist": "Choose a music folder",
                "album": "",
                "duration": 0.0,
                "bits": 0,
            }),
            cover: PathBuf::new(),
            words: None,
            favorite: false,
            offset: 0.,
            cached_label: "No track selected".into(),
        }
    }
    pub fn text(&self, k: &str) -> &str {
        self.info[k]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("Unknown")
    }
    pub fn duration(&self) -> f64 {
        self.info["duration"].as_f64().unwrap_or_default()
    }
    pub fn bits(&self) -> u16 {
        self.info["bits"].as_u64().unwrap_or_default() as u16
    }
    pub fn label(&self) -> &str {
        &self.cached_label
    }
    pub fn lyrics(&self) -> Vec<lyrics::Line> {
        // Dynamically re-probe sidecars so newly dropped `.elrc` / `.ttml` files (or upgraded
        // `.elrc` replacing an older `.lrc`) are picked up immediately without clearing library.json.
        let cached = self.words.as_ref().filter(|p| p.is_file());
        let cached_prio = cached.map(|p| lyrics::format_priority(p)).unwrap_or(0);
        let live_sidecar = if cached_prio < 3 {
            lyrics::sidecar_for_song(&self.path, self.text("title"), self.text("artist"))
        } else {
            None
        };
        let chosen = match (cached, live_sidecar.as_ref()) {
            (Some(c), Some(l)) if lyrics::format_priority(l) > lyrics::format_priority(c) => {
                Some(l.as_path())
            }
            (Some(c), _) => Some(c.as_path()),
            (None, Some(l)) => Some(l.as_path()),
            (None, None) => None,
        };
        let raw = chosen
            .and_then(lyrics::read_text_file)
            .unwrap_or_else(|| self.info["lyrics"].as_str().unwrap_or("").to_owned());
        lyrics::parse(&raw, self.duration())
    }
}

/// Extracts the true 1:1 center square from non-square album artwork (e.g. 16:9 YouTube
/// `1280x720` thumbnails with side pillarboxes or 4:3 `480x360` thumbnails with black top/bottom
/// letterboxes) while leaving already-square album covers 100% untouched.
pub(crate) fn crop_square_cover(im: image::DynamicImage) -> image::DynamicImage {
    let (w, h) = (im.width(), im.height());
    if w == 0 || h == 0 || w == h {
        return im;
    }
    if w > h {
        let mut top_trim = 0u32;
        let mut bot_trim = 0u32;
        // Detect YouTube 4:3 letterboxed thumbnails (e.g. 480x360 with ~45 px black bars top/bottom)
        let aspect = w as f32 / h as f32;
        if (1.20..=1.48).contains(&aspect) && h >= 80 {
            let rgb = im.to_rgb8();
            let max_bar = h / 4;
            let row_is_black = |y: u32| -> bool {
                let mut dark = 0u32;
                let step = (w / 32).max(1);
                let mut total = 0u32;
                let mut x = 0;
                while x < w {
                    let p = rgb.get_pixel(x, y).0;
                    if p[0] <= 18 && p[1] <= 18 && p[2] <= 18 {
                        dark += 1;
                    }
                    total += 1;
                    x += step;
                }
                total > 0 && dark * 100 >= total * 92
            };
            while top_trim < max_bar && row_is_black(top_trim) {
                top_trim += 1;
            }
            while bot_trim < max_bar && row_is_black(h - 1 - bot_trim) {
                bot_trim += 1;
            }
            // Only strip symmetric letterbox bars (>= 6% of height on BOTH top and bottom)
            let sym = top_trim.min(bot_trim);
            if sym * 100 >= h * 6 && h > sym * 2 + 16 {
                top_trim = sym;
                bot_trim = sym;
            } else {
                top_trim = 0;
                bot_trim = 0;
            }
        }
        let eff_h = h - top_trim - bot_trim;
        let side = eff_h.min(w);
        let x0 = (w - side) / 2;
        let y0 = top_trim + (eff_h - side) / 2;
        im.crop_imm(x0, y0, side, side)
    } else {
        // Portrait cover or artist image -> center square without horizontal stretch
        let side = w;
        let y0 = (h - side) / 2;
        im.crop_imm(0, y0, side, side)
    }
}

fn decode_cover(path: &Path) -> (ColorImage, [Color32; 2]) {
    let bytes = fs::read(path).unwrap_or_default();
    let raw = image::load_from_memory(&bytes).unwrap_or_else(|_| {
        image::load_from_memory(include_bytes!(
            "../assets/ui/ic_audio_play_substitute_jacket_no_track_picture.png"
        ))
        .unwrap()
    });
    let im = crop_square_cover(raw);
    let mut colors = [Color32::from_rgb(72, 68, 60); 2];
    let thumb = im.thumbnail_exact(10, 10).to_rgb8();
    for (i, dest) in colors.iter_mut().enumerate() {
        let mut top: Vec<_> = thumb.pixels().skip(i * 50).take(50).map(|p| p.0).collect();
        if top.len() >= 14 {
            top.sort_by_key(|p| {
                std::cmp::Reverse(p.iter().max().unwrap() - p.iter().min().unwrap())
            });
            let [r, g, b] = std::array::from_fn(|k| {
                (top[..14].iter().map(|p| p[k] as u32).sum::<u32>() / 14) as u8
            });
            *dest = Color32::from_rgb(r, g, b);
        }
    }
    let pixels = if im.width() > COVER_MAX_PX || im.height() > COVER_MAX_PX {
        im.thumbnail(COVER_MAX_PX, COVER_MAX_PX)
    } else {
        im
    }
    .into_rgba8();
    let size = [pixels.width() as usize, pixels.height() as usize];
    (ColorImage::from_rgba_unmultiplied(size, &pixels), colors)
}

pub struct Library {
    pub root: PathBuf,
    pub songs: Vec<Song>,
    pub folder: PathBuf,
    pub settings: Value,
    pub(crate) recent: VecDeque<PathBuf>,
    pub(crate) textures: HashMap<PathBuf, (TextureHandle, [Color32; 2])>,
    placeholder: Option<(TextureHandle, [Color32; 2])>,
    pending: HashSet<PathBuf>,
    req_tx: Option<Sender<PathBuf>>,
    res_rx: Option<Receiver<(PathBuf, ColorImage, [Color32; 2])>>,
}

impl Library {
    pub fn empty(root: PathBuf, folder: PathBuf) -> Self {
        Self {
            root,
            songs: vec![],
            folder,
            settings: Value::Null,
            recent: Default::default(),
            textures: HashMap::new(),
            placeholder: None,
            pending: HashSet::new(),
            req_tx: None,
            res_rx: None,
        }
    }

    pub fn load(root: PathBuf, folder: PathBuf) -> Self {
        let _ = fs::create_dir_all(&folder);
        let settings = fs::read(folder.join("library.json"))
            .ok()
            .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
            .unwrap_or(json!({}));
        let mut songs: Vec<Song> = vec![];
        #[cfg(not(target_os = "android"))]
        {
            let demos = [
                ("Last Light", "Aoi Kisaragi", "Blue Hour"),
                ("A Thousand Pines", "Jun Arai", "Sunset Studies"),
                ("Slow Motion", "Mika Hara", "Sway"),
                ("Saltwater", "Coastline", "Tidal"),
                ("Midnight Run", "NIGHT/DRIVE", "Velocity"),
                ("Soft Focus", "Emi Mori", "Glass Forms"),
                ("Through the Mist", "Northbound", "Still Forest"),
                ("Side A", "Metric Tone", "Loop"),
                ("Moonlit Lake", "Ren Ishida", "Nightfall"),
                ("Tiger Lily", "Hana Kato", "Botanical"),
            ];
            for (i, (title, artist, album)) in demos.into_iter().enumerate() {
                let path = root.join(format!("demo/{i}.flac"));
                if let Some(mut info) = File::open(&path)
                    .ok()
                    .and_then(|f| tags::inspect(f, &mut vec![]))
                {
                    info["title"] = title.into();
                    info["artist"] = artist.into();
                    info["album"] = album.into();
                    info["genre"] = [
                        "Ambient",
                        "Instrumental",
                        "Electronic",
                        "Ambient",
                        "Electronic",
                        "Ambient",
                        "Instrumental",
                        "Electronic",
                        "Ambient",
                        "Instrumental",
                    ][i]
                        .into();
                    let words = lyrics::sidecar_for_song(&path, title, artist);
                    songs.push(Song::new(path, info, root.join(format!("art/{i}.webp")), words));
                }
            }
        }
        let legacy_cast_cache = folder.join("cast_cache");
        if legacy_cast_cache.is_dir() {
            let _ = fs::remove_dir_all(&legacy_cast_cache);
        }
        if let Some(saved) = settings["songs"].as_array() {
            for item in saved {
                let Some(name) = item["path"].as_str() else {
                    continue;
                };
                let path = PathBuf::from(name);
                if path.starts_with(&legacy_cast_cache) {
                    continue;
                }
                #[cfg(target_os = "android")]
                if path.to_string_lossy().contains("/assets/demo/") {
                    continue;
                }
                if !path.exists() {
                    continue;
                }
                let song = if let Some(s) = songs.iter_mut().find(|t| t.path == path) {
                    s
                } else {
                    if !item["info"].is_object() {
                        continue;
                    }
                    if path.parent().is_some_and(|d| d.ends_with("assets/demo"))
                        && songs.iter().any(|s| {
                            s.path.file_name() == path.file_name()
                                && s.info["title"] == item["info"]["title"]
                        })
                    {
                        continue;
                    }
                    songs.push(Song::new(
                        path,
                        item["info"].clone(),
                        PathBuf::from(item["cover"].as_str().unwrap_or_default()),
                        None,
                    ));
                    songs.last_mut().unwrap()
                };
                if song.info.get("genre").is_none() {
                    song.info["genre"] = File::open(&song.path)
                        .ok()
                        .and_then(|file| tags::inspect(file, &mut vec![]))
                        .map(|v| v["genre"].clone())
                        .unwrap_or(Value::Null);
                }
                song.favorite = item["favorite"] == true;
                song.offset = item["offset"].as_f64().unwrap_or_default();
                let existing_words = item["words"]
                    .as_str()
                    .map(PathBuf::from)
                    .filter(|p| p.exists());
                let discovered = lyrics::sidecar_for_song(
                    &song.path,
                    song.text("title"),
                    song.text("artist"),
                );
                song.words = match (existing_words, discovered) {
                    (Some(cur), Some(found))
                        if lyrics::format_priority(&found) > lyrics::format_priority(&cur) =>
                    {
                        Some(found)
                    }
                    (Some(cur), _) => Some(cur),
                    (None, found) => found,
                };
            }
        }
        // Single background cover-art worker keeps disk I/O + image decoding completely off the UI thread.
        let (req_tx, req_rx) = mpsc::channel::<PathBuf>();
        let (res_tx, res_rx) = mpsc::channel::<(PathBuf, ColorImage, [Color32; 2])>();
        thread::spawn(move || {
            while let Ok(path) = req_rx.recv() {
                let (img, colors) = decode_cover(&path);
                if res_tx.send((path, img, colors)).is_err() {
                    break;
                }
            }
        });
        Self {
            root,
            songs,
            folder,
            settings,
            recent: Default::default(),
            textures: HashMap::new(),
            placeholder: None,
            pending: HashSet::new(),
            req_tx: Some(req_tx),
            res_rx: Some(res_rx),
        }
    }

    pub fn save(&mut self) {
        let cast_cache = self.folder.join("cast_cache");
        let songs: Vec<_> = self
            .songs
            .iter()
            .filter(|s| !s.path.starts_with(&cast_cache))
            .map(|s| {
                json!({
                    "info": s.info,
                    "path": s.path,
                    "cover": s.cover,
                    "words": s.words,
                    "favorite": s.favorite,
                    "offset": s.offset
                })
            })
            .collect();
        self.settings["songs"] = songs.into();
        if let Ok(data) = serde_json::to_vec(&self.settings) {
            let temp = self.folder.join("library.tmp");
            if fs::write(&temp, data).is_ok() {
                let _ = fs::rename(temp, self.folder.join("library.json"));
            }
        }
    }

    pub fn import(&mut self, path: &Path) -> Result<usize, String> {
        if let Some(index) = self.songs.iter().position(|s| s.path == path) {
            return Ok(index);
        }
        self.decode_file(path)
    }

    pub fn decode_file(&mut self, path: &Path) -> Result<usize, String> {
        let mut picture = vec![];
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut info =
            tags::inspect(file, &mut picture).ok_or("Unsupported or invalid music file")?;
        if info["duration"].as_f64().unwrap_or(0.) <= 0. {
            return Err("No audio duration".into());
        }
        if !info["title"].is_string() {
            info["title"] = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
                .into();
        }
        let mut cover = path.with_file_name("cover.jpg");
        if !picture.is_empty() {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            picture.hash(&mut h);
            cover = self.folder.join(format!("cover-{}.img", h.finish()));
            let _ = fs::write(&cover, picture);
        }
        info["added"] = json!(std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64);
        let title_str = info["title"].as_str().unwrap_or("");
        let artist_str = info["artist"].as_str().unwrap_or("");
        let words = lyrics::sidecar_for_song(path, title_str, artist_str);
        self.songs.push(Song::new(path.to_owned(), info, cover, words));
        Ok(self.songs.len() - 1)
    }

    pub fn is_cached(&self, path: &Path) -> bool {
        self.textures.contains_key(path)
    }

    fn insert_cover(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        image: ColorImage,
        colors: [Color32; 2],
    ) -> (TextureHandle, [Color32; 2]) {
        if self.textures.len() >= COVER_CACHE_CAP {
            if let Some(old) = self.recent.pop_front() {
                self.textures.remove(&old);
            }
        }
        self.recent.push_back(path.clone());
        let texture = ctx.load_texture("art", image, egui::TextureOptions::LINEAR);
        self.textures.insert(path, (texture.clone(), colors));
        (texture, colors)
    }

    /// Uploads up to 2 background-decoded covers per frame so GPU texture uploads never hitch scroll.
    pub fn pump_covers(&mut self, ctx: &egui::Context) -> bool {
        let mut uploaded = false;
        for _ in 0..2 {
            let next = self.res_rx.as_ref().and_then(|rx| rx.try_recv().ok());
            let Some((path, img, colors)) = next else {
                break;
            };
            self.pending.remove(&path);
            let _ = self.insert_cover(ctx, path, img, colors);
            uploaded = true;
        }
        if uploaded || !self.pending.is_empty() {
            ctx.request_repaint();
        }
        uploaded
    }

    fn fallback_cover(&mut self, ctx: &egui::Context) -> (TextureHandle, [Color32; 2]) {
        if let Some(p) = &self.placeholder {
            return p.clone();
        }
        let im = image::load_from_memory(include_bytes!(
            "../assets/ui/ic_audio_play_substitute_jacket_no_track_picture.png"
        ))
        .unwrap()
        .into_rgba8();
        let size = [im.width() as usize, im.height() as usize];
        let tex = ctx.load_texture(
            "art-placeholder",
            ColorImage::from_rgba_unmultiplied(size, &im),
            egui::TextureOptions::LINEAR,
        );
        let pair = (tex, [Color32::from_rgb(76, 70, 62), Color32::from_rgb(56, 52, 46)]);
        self.placeholder = Some(pair.clone());
        pair
    }

    pub fn cover(&mut self, ctx: &egui::Context, path: &Path) -> (TextureHandle, [Color32; 2]) {
        if let Some(x) = self.textures.get(path) {
            if self.recent.back().map(|x| x.as_path()) != Some(path) {
                if let Some(i) = self.recent.iter().position(|p| p == path) {
                    let p = self.recent.remove(i).unwrap();
                    self.recent.push_back(p);
                }
            }
            return x.clone();
        }
        // In automated WM_PREVIEW mode, decode synchronously so single-frame captures always have sleeves.
        if std::env::var_os("WM_PREVIEW").is_some() || self.req_tx.is_none() {
            let (img, colors) = decode_cover(path);
            return self.insert_cover(ctx, path.to_owned(), img, colors);
        }
        if !self.pending.contains(path) {
            if let Some(tx) = &self.req_tx {
                let owned = path.to_owned();
                if tx.send(owned.clone()).is_ok() {
                    self.pending.insert(owned);
                }
            }
        }
        self.fallback_cover(ctx)
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn pick() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(
            "Music and lyrics",
            &[
                "flac", "mp3", "wav", "dsf", "dff", "m4a", "aac", "aif", "aiff", "ogg", "ttml",
                "elrc", "lrcx", "lrc",
            ],
        )
        .pick_files()
        .unwrap_or_default()
}
