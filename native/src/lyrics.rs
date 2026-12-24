use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Default, Clone)]
pub struct Line {
    pub start: f64,
    pub end: f64,
    pub words: Vec<(f64, f64, String)>,
}

/// Parses TTML / generic clock timestamps (`hh:mm:ss.xxx`, `120ms`, `5s`, `2m`).
fn seconds(text: &str) -> Option<f64> {
    let s = text.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(v) = s.strip_suffix("ms") {
        return Some(v.parse::<f64>().ok()? / 1000.);
    }
    if let Some(v) = s.strip_suffix('s') {
        return v.parse().ok();
    }
    if let Some(v) = s.strip_suffix('m') {
        return Some(v.parse::<f64>().ok()? * 60.);
    }
    let mut n = 0.;
    for part in s.split(':') {
        n = n * 60. + part.replace(',', ".").parse::<f64>().ok()?;
    }
    n.is_finite().then_some(n)
}

/// Parses LRC & Enhanced LRC (`.elrc`) timestamps:
/// - `mm:ss.xx` / `mm:ss.xxx` / `mm:ss,xx`
/// - `mm:ss:xx` / `mm:ss:xxx` (colon fractional seconds used by many .elrc tools!)
/// - `hh:mm:ss.xx` (when a decimal `.` or `,` is present on the final field)
/// - `ss.xx`
fn lrc_seconds(text: &str) -> Option<f64> {
    let s = text.trim();
    if s.is_empty() || !s.bytes().next()?.is_ascii_digit() {
        return None;
    }
    let parts: Vec<&str> = s.split(':').collect();
    let val = match parts.as_slice() {
        [sec] => {
            if !sec.contains('.') && !sec.contains(',') {
                return None;
            }
            sec.replace(',', ".").parse::<f64>().ok()?
        }
        [min, sec] => {
            let m: f64 = min.parse().ok()?;
            let sc: f64 = sec.replace(',', ".").parse().ok()?;
            if m < 0.0 || sc < 0.0 {
                return None;
            }
            m * 60.0 + sc
        }
        [a, b, c] => {
            if c.contains('.') || c.contains(',') {
                // Explicit decimal -> hh:mm:ss.xxx
                let h: f64 = a.parse().ok()?;
                let m: f64 = b.parse().ok()?;
                let sc: f64 = c.replace(',', ".").parse().ok()?;
                h * 3600.0 + m * 60.0 + sc
            } else {
                // Colon centiseconds/milliseconds -> mm:ss:xx or mm:ss:xxx
                let m: f64 = a.parse().ok()?;
                let sc: f64 = b.parse().ok()?;
                let frac_digits = c.len();
                if frac_digits == 0 || frac_digits > 4 || !c.bytes().all(|ch| ch.is_ascii_digit()) {
                    return None;
                }
                let frac_val: f64 = c.parse().ok()?;
                let denom = 10f64.powi(frac_digits as i32);
                m * 60.0 + sc + frac_val / denom
            }
        }
        _ => return None,
    };
    (val.is_finite() && val >= 0.0).then_some(val)
}

fn is_lrc_metadata_tag(tag: &str) -> bool {
    let Some((key, _)) = tag.split_once(':') else {
        return false;
    };
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "ti" | "ar"
            | "al"
            | "au"
            | "lr"
            | "by"
            | "length"
            | "offset"
            | "re"
            | "ve"
            | "la"
            | "id"
            | "tool"
            | "#"
    )
}

fn is_formatting_angle_tag(tag: &str) -> bool {
    let t = tag.trim().to_ascii_lowercase();
    matches!(
        t.as_str(),
        "i" | "/i" | "b" | "/b" | "u" | "/u" | "bg" | "/bg" | "duet" | "/duet"
    ) || (t.len() >= 2
        && t.len() <= 4
        && t.starts_with('v')
        && t[1..].bytes().all(|b| b.is_ascii_digit()))
}

fn ttml(raw: &str) -> Vec<Line> {
    let Ok(doc) = roxmltree::Document::parse(raw) else {
        return Vec::new();
    };
    let fps = doc
        .root_element()
        .attributes()
        .find(|a| a.name() == "frameRate")
        .and_then(|a| a.value().parse().ok())
        .unwrap_or(30.);
    let ticks = doc
        .root_element()
        .attributes()
        .find(|a| a.name() == "tickRate")
        .and_then(|a| a.value().parse().ok())
        .unwrap_or(1.);
    let time = |node: roxmltree::Node, key: &str| -> Option<f64> {
        let value = node.attribute(key)?;
        if let Some(n) = value.strip_suffix('f') {
            return Some(n.parse::<f64>().ok()? / fps);
        }
        if let Some(n) = value.strip_suffix('t') {
            return Some(n.parse::<f64>().ok()? / ticks);
        }
        if value.matches(':').count() == 3 {
            let (v, f) = value.rsplit_once(':')?;
            return Some(seconds(v)? + seconds(f)? / fps);
        }
        seconds(value)
    };
    let mut lines = vec![];
    for p in doc.descendants().filter(|n| n.has_tag_name("p")) {
        let offset = p
            .ancestors()
            .skip(1)
            .filter_map(|n| time(n, "begin"))
            .sum::<f64>();
        let start = offset + time(p, "begin").unwrap_or_default();
        let end = time(p, "end")
            .map(|v| offset + v)
            .or_else(|| time(p, "dur").map(|d| start + d))
            .unwrap_or(f64::INFINITY);
        let mut line = Line {
            start,
            end,
            words: vec![],
        };
        let first = p.descendants().skip(1).find_map(|n| time(n, "begin"));
        let absolute = first.is_some_and(|t| t >= start && t < end && start > 0.);
        for text in p
            .descendants()
            .filter(|n| n.is_text() || n.has_tag_name("br"))
        {
            let word = if text.is_text() {
                text.text().unwrap_or("")
            } else {
                "\n"
            };
            if word.is_empty() {
                continue;
            }
            let span = text
                .ancestors()
                .take_while(|n| *n != p)
                .find(|n| n.attribute("begin").is_some());
            let (a, b) = if let Some(span) = span {
                let base = if absolute { 0. } else { start };
                let a = base + time(span, "begin").unwrap_or_default();
                (
                    a,
                    time(span, "end")
                        .map(|t| base + t)
                        .or_else(|| time(span, "dur").map(|t| a + t))
                        .unwrap_or(end),
                )
            } else {
                (start, end)
            };
            line.words.push((a, b.min(end), word.into()));
        }
        if !line.words.is_empty() {
            if p.attribute("begin").is_none() {
                line.start = first.unwrap_or(start);
            }
            lines.push(line);
        }
    }
    lines
}

fn strip_voice(s: &str) -> &str {
    let t = s.trim_start();
    if let Some((head, rest)) = t.split_once(':') {
        let h = head.trim();
        let is_voice = (h.len() > 1
            && h.len() <= 4
            && h.starts_with(['v', 'V'])
            && h[1..].bytes().all(|v| v.is_ascii_digit()))
            || h.eq_ignore_ascii_case("bg")
            || matches!(h, "F" | "M" | "D");
        if is_voice {
            return rest.trim_start();
        }
    }
    s
}

/// Unwraps `[bg: ...]` Apple Music / Musixmatch background vocal brackets into plain timed text.
fn unwrap_bg_block(s: &str) -> String {
    let trimmed = s.trim();
    if let Some(inner) = trimmed
        .strip_prefix("[bg:")
        .or_else(|| trimmed.strip_prefix("[BG:"))
        .and_then(|x| x.strip_suffix(']'))
    {
        return inner.trim_start().to_owned();
    }
    s.to_owned()
}

/// Parses inline word-level timestamps (`<mm:ss.xx>`, `<mm:ss:xx>`, and inline `[mm:ss.xx]`)
/// without ever aborting on non-timestamp angle/square brackets like `<3` or `<i>`.
fn parse_inline_words(
    body: &str,
    start: f64,
    stamp_shift: f64,
    offset: f64,
) -> (Vec<(f64, f64, String)>, f64) {
    let mut words: Vec<(f64, f64, String)> = vec![];
    let mut at = start;
    let mut line_end = f64::INFINITY;
    let mut acc = String::new();
    let bytes = body.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let open = bytes[i];
        if open == b'<' || open == b'[' {
            let close = if open == b'<' { b'>' } else { b']' };
            if let Some(rel_end) = body[i + 1..].find(close as char) {
                let tag = &body[i + 1..i + 1 + rel_end];
                if let Some(raw_t) = lrc_seconds(tag) {
                    let t = (raw_t + stamp_shift - offset).max(0.0);
                    if !acc.is_empty() {
                        words.push((at, t, std::mem::take(&mut acc)));
                    }
                    at = t;
                    i += rel_end + 2;
                    if i >= bytes.len() || body[i..].trim().is_empty() {
                        // Explicit closing timestamp at end of line!
                        line_end = t;
                        break;
                    }
                    continue;
                }
                if open == b'<' && is_formatting_angle_tag(tag) {
                    i += rel_end + 2;
                    continue;
                }
                if open == b'[' {
                    let low = tag.trim().to_ascii_lowercase();
                    if low.starts_with("bg:") {
                        // Unwrap inline `[bg: <ts>backing]` cleanly
                        acc.push_str(tag[3..].trim_start());
                        i += rel_end + 2;
                        continue;
                    }
                }
            }
        }
        let ch = body[i..].chars().next().unwrap();
        acc.push(ch);
        i += ch.len_utf8();
    }

    if !acc.is_empty() {
        words.push((at, line_end, acc));
    }
    (words, line_end)
}

fn lrc(raw: &str) -> Vec<Line> {
    let mut lines = vec![];
    let offset = raw
        .lines()
        .find_map(|s| {
            let t = s.trim().trim_start_matches('\u{feff}');
            let inner = t.strip_prefix('[')?.strip_suffix(']')?;
            let (k, v) = inner.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("offset") {
                v.trim().parse::<f64>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0.)
        / 1000.;

    for row in raw.lines() {
        let mut rest = row.trim().trim_start_matches('\u{feff}');
        if rest.is_empty() {
            continue;
        }
        // Skip pure metadata rows (`[ti:Song]`, `[ar:Artist]`, `[offset:+50]`, etc.)
        if let Some(inner) = rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if lrc_seconds(inner).is_none() && is_lrc_metadata_tag(inner) {
                continue;
            }
        }
        let mut stamps = vec![];
        while let Some((s, body)) = rest.strip_prefix('[').and_then(|s| s.split_once(']')) {
            let Some(at) = lrc_seconds(s) else { break };
            stamps.push(at);
            rest = body;
        }
        // Support Enhanced LRC rows that start directly with `<mm:ss.xx>` (no `[mm:ss.xx]` prefix!)
        if stamps.is_empty() {
            if let Some(t) = rest
                .strip_prefix('<')
                .and_then(|s| s.split_once('>'))
                .and_then(|(t, _)| lrc_seconds(t))
            {
                stamps.push(t);
            }
        }
        if stamps.is_empty() {
            continue;
        }

        let cleaned_bg = unwrap_bg_block(rest);
        let body_stripped = strip_voice(&cleaned_bg);
        for &stamp in &stamps {
            let start = (stamp - offset).max(0.);
            let stamp_shift = stamp - stamps[0];
            let (words, explicit_end) =
                parse_inline_words(body_stripped, start, stamp_shift, offset);
            lines.push(Line {
                start,
                end: explicit_end,
                words,
            });
        }
    }
    lines
}

pub fn parse(raw: &str, duration: f64) -> Vec<Line> {
    let cleaned = raw.trim_start_matches('\u{feff}');
    let mut lines = if cleaned.contains("<tt") || cleaned.contains(":tt ") {
        ttml(cleaned)
    } else {
        lrc(cleaned)
    };
    for line in &mut lines {
        if let Some(w) = line.words.first_mut() {
            w.2 = strip_voice(&w.2).to_owned();
        }
    }
    lines.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut next = duration;
    for line in lines.iter_mut().rev() {
        if !line.end.is_finite() {
            line.end = next;
        } else {
            line.end = line.end.min(next.max(line.start));
        }
        let mut end = line.end;
        for (a, b, text) in line.words.iter_mut().rev() {
            if text.trim().is_empty() {
                continue;
            }
            *b = b.min(end);
            end = *a;
        }
        next = line.start;
    }
    if cleaned.contains('<') && !cleaned.contains("<tt") {
        for l in &mut lines {
            if l.end - l.start >= 1. && l.words.iter().all(|(_, _, t)| t.trim().is_empty()) {
                l.words = vec![(l.start, l.end, "...".into())]
            }
        }
    }
    lines.retain(|l| l.words.iter().any(|(_, _, s)| !s.trim().is_empty()));
    lines
}

/// Encoding-resilient text loader for `.elrc` / `.lrc` / `.ttml` files.
/// Handles UTF-8 (with or without BOM), UTF-16 LE, UTF-16 BE, and Latin-1/Windows-1252 fallback.
pub fn read_text_file(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(decode_lyrics_bytes(&bytes))
}

pub fn decode_lyrics_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units)
            .trim_start_matches('\u{feff}')
            .to_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units)
            .trim_start_matches('\u{feff}')
            .to_owned();
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(body) {
        Ok(s) => s.to_owned(),
        Err(_) => {
            // Heuristic: if many zero bytes appear at odd/even indices, treat as BOM-less UTF-16 LE/BE
            let zeros_odd = body.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
            let zeros_even = body.iter().step_by(2).filter(|&&b| b == 0).count();
            if body.len() >= 4 && zeros_odd > body.len() / 4 {
                let units: Vec<u16> = body
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            } else if body.len() >= 4 && zeros_even > body.len() / 4 {
                let units: Vec<u16> = body
                    .chunks_exact(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            } else {
                // Single-byte Latin-1 / Windows-1252 fallback (preserves accented characters cleanly)
                body.iter().map(|&b| b as char).collect()
            }
        }
    }
}

/// Format priority for automatic sidecar selection: `.ttml` > `.elrc` > `.lrcx` > `.lrc`.
pub fn format_priority(path: &Path) -> u8 {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("ttml") => 4,
        Some("elrc") => 3,
        Some("lrcx") => 2,
        Some("lrc") => 1,
        _ => 0,
    }
}

pub fn is_lyric_file(path: &Path) -> bool {
    format_priority(path) > 0
}

/// Normalizes a filename stem or track title for fuzzy `.elrc` matching:
/// strips leading track numbers (`01 - `, `01. `, `1-02 `, `01 `), lowercases, and keeps
/// only Unicode alphanumeric runs separated by single spaces.
pub fn normalize_match_key(raw: &str) -> String {
    let mut s = raw.trim();
    // Strip leading track numbers like "01 - ", "01. ", "1-02 - ", "02 "
    let bytes = s.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() && (bytes[idx].is_ascii_digit() || bytes[idx] == b'-') {
        idx += 1;
    }
    if idx > 0 && bytes[..idx].iter().any(|b| b.is_ascii_digit()) {
        let rem = s[idx..].trim_start();
        if let Some(after) = rem
            .strip_prefix('.')
            .or_else(|| rem.strip_prefix('-'))
            .or_else(|| rem.strip_prefix('–'))
            .or_else(|| rem.strip_prefix('—'))
            .or_else(|| rem.strip_prefix('_'))
        {
            let cand = after.trim_start();
            if !cand.is_empty() {
                s = cand;
            }
        } else if rem.len() < s[idx..].len() && !rem.is_empty() {
            s = rem;
        }
    }
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_owned()
}

/// Smart sidecar discovery for a song:
/// - Case-insensitive extension matching (`.ttml` > `.elrc` > `.lrcx` > `.lrc`)
/// - Supports double extensions (`Song.flac.elrc`, `Song.mp3.lrc`)
/// - Searches `<track_dir>`, `<track_dir>/Lyrics|lyrics|.lyrics`, and `<parent>/Lyrics|lyrics`
/// - Matches exact filename stem first, then normalized track-number-stripped stem, `<Title>`,
///   `<Artist> - <Title>`, and `<Title> - <Artist>`.
pub fn sidecar_for_song(audio_path: &Path, title: &str, artist: &str) -> Option<PathBuf> {
    let audio_dir = audio_path.parent()?;
    let audio_stem = audio_path.file_stem()?.to_string_lossy();
    let audio_name = audio_path.file_name()?.to_string_lossy();

    let norm_stem = normalize_match_key(&audio_stem);
    let clean_title = (!title.is_empty() && title != "Unknown")
        .then(|| normalize_match_key(title))
        .filter(|s| !s.is_empty());
    let clean_artist = (!artist.is_empty() && artist != "Unknown")
        .then(|| normalize_match_key(artist))
        .filter(|s| !s.is_empty());
    let artist_title = match (&clean_artist, &clean_title) {
        (Some(a), Some(t)) => Some(format!("{a} {t}")),
        _ => None,
    };
    let title_artist = match (&clean_title, &clean_artist) {
        (Some(t), Some(a)) => Some(format!("{t} {a}")),
        _ => None,
    };

    let mut search_dirs: Vec<(u8, PathBuf)> = vec![(0, audio_dir.to_path_buf())];
    for sub in ["Lyrics", "lyrics", ".lyrics"] {
        let p = audio_dir.join(sub);
        if p.is_dir() {
            search_dirs.push((1, p));
        }
    }
    if let Some(parent) = audio_dir.parent() {
        for sub in ["Lyrics", "lyrics"] {
            let p = parent.join(sub);
            if p.is_dir() {
                search_dirs.push((2, p));
            }
        }
    }

    let mut best: Option<((u8, u8, u8), PathBuf)> = None;
    for (dir_penalty, dir) in search_dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let fmt_prio = format_priority(&p);
            if fmt_prio == 0 || !p.is_file() {
                continue;
            }
            let Some(cand_stem_os) = p.file_stem() else {
                continue;
            };
            let cand_stem = cand_stem_os.to_string_lossy();
            let match_tier = if cand_stem.eq_ignore_ascii_case(&audio_stem)
                || cand_stem.eq_ignore_ascii_case(&audio_name)
            {
                4u8
            } else {
                // Also handle double extension stripped (e.g., "01 - Song.flac" from "01 - Song.flac.elrc")
                let inner_stem = Path::new(cand_stem.as_ref())
                    .file_stem()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_else(|| cand_stem.clone());
                let cand_norm = normalize_match_key(&cand_stem);
                let inner_norm = normalize_match_key(&inner_stem);
                if !norm_stem.is_empty() && (cand_norm == norm_stem || inner_norm == norm_stem) {
                    3u8
                } else if artist_title
                    .as_deref()
                    .is_some_and(|k| cand_norm == k || inner_norm == k)
                    || title_artist
                        .as_deref()
                        .is_some_and(|k| cand_norm == k || inner_norm == k)
                {
                    2u8
                } else if clean_title
                    .as_deref()
                    .is_some_and(|k| k.len() >= 3 && (cand_norm == k || inner_norm == k))
                {
                    1u8
                } else {
                    0u8
                }
            };
            if match_tier == 0 {
                continue;
            }
            // Prefer closer directory, stronger match tier, and richer format (.ttml > .elrc > .lrcx > .lrc)
            let dir_score = 3u8.saturating_sub(dir_penalty);
            let score = (match_tier, fmt_prio, dir_score);
            if best.as_ref().is_none_or(|(b, _)| score > *b) {
                best = Some((score, p));
            }
        }
    }
    best.map(|(_, p)| p)
}

#[allow(dead_code)]
pub fn sidecar(path: &Path) -> Option<PathBuf> {
    sidecar_for_song(path, "", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_tags() {
        let lines = parse(
            "[00:00.00]v1:I'm here\n[00:02.00]<00:02.00>v2:And <00:02.2>you\n[00:03.00]Version: 1",
            9.,
        );
        assert_eq!(lines[0].words[0].2, "I'm here");
        assert_eq!(lines[1].words[0].2, "And ");
        assert_eq!(lines[2].words[0].2, "Version: 1");
    }

    #[test]
    fn enhanced() {
        let lines = parse(
            "[offset:+50]\n[00:01.20][00:04.20]<00:01.20>A <00:01.55>B<00:01.9>",
            6.,
        );
        assert_eq!(lines.len(), 2);
        assert!((lines[1].words[1].0 - 4.5).abs() < 1e-5);
    }

    #[test]
    fn xml() {
        let lines = parse(
            r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><p begin="5s" dur="4s"><span begin="0ms" end="1s">A </span><span begin="1s" dur="2s">B</span></p><p begin="00:12.0" end="00:15.0"><span begin="00:12.2">C</span></p></body></tt>"#,
            20.,
        );
        assert_eq!(lines[0].words[1], (6., 8., "B".to_string()));
        assert_eq!(lines[1].words[0].0, 12.2);
    }

    #[test]
    fn elrc_colon_centiseconds_inline_brackets_and_non_timestamp_tags() {
        let raw = "\
[TI:Test Song]
[OFFSET:+100]
[00:12:34]<00:12:34>Hello <00:12:80><i>world</i> <00:13:20><3<00:13:60>
[00:15.00]Inline [00:15.40]bracket [00:15.90]words [00:16.50]
[00:18.00][bg: <00:18.10>ooh <00:18.60>yeah]
<00:20.00>Bare <00:20.45>angle <00:20.90>line<00:21.40>
";
        let lines = parse(raw, 30.0);
        assert_eq!(lines.len(), 4);
        // Line 0: colon centiseconds (12.34 - 0.10 = 12.24), strips <i>/</i>, preserves `<3`!
        assert!((lines[0].start - 12.24).abs() < 1e-4);
        let text0: String = lines[0].words.iter().map(|w| w.2.as_str()).collect();
        assert_eq!(text0, "Hello world <3");
        assert_eq!(lines[0].words.len(), 3);
        assert!((lines[0].end - 13.50).abs() < 1e-4);

        // Line 1: inline [mm:ss.xx] A2 square-bracket word sync
        assert_eq!(lines[1].words.len(), 3);
        assert_eq!(lines[1].words[1].2, "bracket ");
        assert!((lines[1].words[1].0 - 15.30).abs() < 1e-4);

        // Line 2: [bg: ...] unwrapped cleanly
        let text2: String = lines[2].words.iter().map(|w| w.2.as_str()).collect();
        assert_eq!(text2, "ooh yeah");

        // Line 3: bare <mm:ss.xx> line without leading [mm:ss.xx]
        assert_eq!(lines[3].words.len(), 3);
        assert!((lines[3].start - 19.90).abs() < 1e-4);
    }

    #[test]
    fn utf16_bom_decoding_and_smart_elrc_sidecar_discovery() {
        // 1) UTF-16 LE with BOM
        let sample = "[00:01.00]<00:01.00>Hi <00:01.50>there";
        let mut utf16le = vec![0xFFu8, 0xFE];
        for u in sample.encode_utf16() {
            utf16le.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_lyrics_bytes(&utf16le), sample);

        // 2) Smart discovery: prefers .elrc over .lrc, finds Lyrics/ subfolder, double ext, fuzzy title
        let dir = std::env::temp_dir().join("wm_elrc_sidecar_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Lyrics")).unwrap();

        let track1 = dir.join("01 - Midnight Run.flac");
        fs::write(&track1, b"").unwrap();
        fs::write(dir.join("01 - Midnight Run.lrc"), b"[00:01.00]plain").unwrap();
        fs::write(dir.join("01 - Midnight Run.eLRC"), b"[00:01.00]<00:01.00>rich").unwrap();
        let found1 = sidecar_for_song(&track1, "Midnight Run", "NIGHT/DRIVE").unwrap();
        assert!(
            found1
                .extension()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("elrc"),
            "Expected .eLRC to win over .lrc, got {found1:?}"
        );

        let track2 = dir.join("02. Starlight.mp3");
        fs::write(&track2, b"").unwrap();
        fs::write(dir.join("Lyrics/Artist - Starlight.elrc"), b"[00:02.00]<00:02.00>hi").unwrap();
        let found2 = sidecar_for_song(&track2, "Starlight", "Artist").unwrap();
        assert!(found2.ends_with("Artist - Starlight.elrc"));

        let track3 = dir.join("03 Blue Hour.flac");
        fs::write(&track3, b"").unwrap();
        fs::write(dir.join("03 Blue Hour.flac.elrc"), b"[00:03.00]<00:03.00>double").unwrap();
        let found3 = sidecar_for_song(&track3, "Blue Hour", "Aoi").unwrap();
        assert!(found3.ends_with("03 Blue Hour.flac.elrc"));

        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn instrumental() {
    let r = parse(
        "[00:01.2]<00:01.2>Intro<00:03.0>\n[00:03.0]...\n[00:06.0]<00:06.0>Now<00:08.0>",
        10.,
    );
    assert_eq!(r[1].words[0].2, "...");
    assert_eq!(r[1].end, 6.);
}
