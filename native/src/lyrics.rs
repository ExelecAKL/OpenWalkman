use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
pub struct Line {
    pub start: f64,
    pub end: f64,
    pub words: Vec<(f64, f64, String)>,
}
fn seconds(text: &str) -> Option<f64> {
    let s = text.trim();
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
        if head.len() <= 4
            && head.len() > 1
            && head.starts_with(['v', 'V'])
            && head[1..].bytes().all(|v| v.is_ascii_digit())
        {
            return rest.trim_start();
        }
    }
    s
}
fn lrc(raw: &str) -> Vec<Line> {
    let mut lines = vec![];
    let offset = raw
        .lines()
        .find_map(|s| {
            s.trim()
                .strip_prefix("[offset:")?
                .strip_suffix(']')?
                .trim()
                .parse::<f64>()
                .ok()
        })
        .unwrap_or(0.)
        / 1000.;
    for row in raw.lines() {
        let mut rest = row.trim().trim_start_matches('\u{feff}');
        let mut stamps = vec![];
        while let Some((s, body)) = rest.strip_prefix('[').and_then(|s| s.split_once(']')) {
            let Some(at) = seconds(s) else { break };
            stamps.push(at);
            rest = body;
        }
        if stamps.is_empty() {
            if let Some(t) = rest
                .strip_prefix('<')
                .and_then(|s| s.split_once('>'))
                .and_then(|(t, _)| seconds(t))
            {
                stamps.push(t);
            }
        }
        for &stamp in &stamps {
            let start = (stamp - offset).max(0.);
            let mut words: Vec<(f64, f64, String)> = vec![];
            let mut at = start;
            let mut body = strip_voice(rest);
            while let Some((word, next)) = body.split_once('<') {
                let Some((tag, tail)) = next.split_once('>') else {
                    break;
                };
                let Some(t) = seconds(tag) else { break };
                let t = t + stamp - stamps[0] - offset;
                if !word.is_empty() {
                    words.push((at, t, word.into()));
                }
                at = t;
                body = tail;
            }
            if !body.is_empty() {
                words.push((at, f64::INFINITY, body.into()));
            }
            lines.push(Line {
                start,
                end: f64::INFINITY,
                words,
            });
        }
    }
    lines
}
pub fn parse(raw: &str, duration: f64) -> Vec<Line> {
    let mut lines = if raw.contains("<tt") || raw.contains(":tt ") {
        ttml(raw)
    } else {
        lrc(raw)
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
    if raw.contains('<') && !raw.contains("<tt") {
        for l in &mut lines {
            if l.end - l.start >= 1. && l.words.iter().all(|(_, _, t)| t.trim().is_empty()) {
                l.words = vec![(l.start, l.end, "...".into())]
            }
        }
    }
    lines.retain(|l| l.words.iter().any(|(_, _, s)| !s.trim().is_empty()));
    lines
}
pub fn sidecar(path: &Path) -> Option<PathBuf> {
    ["ttml", "elrc", "lrc", "TTML", "ELRC", "LRC"]
        .into_iter()
        .map(|e| path.with_extension(e))
        .find(|f| f.is_file())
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
