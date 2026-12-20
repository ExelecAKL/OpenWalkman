use crate::library::{Library, Song};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    thread,
};
pub fn is_audio_file(p: &Path) -> bool {
    matches!(
        p.extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase()
            .as_str(),
        "flac" | "wav" | "mp3" | "m4a" | "aac" | "aif" | "aiff" | "ogg" | "dsf" | "dff"
    )
}
pub fn files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = root.read_dir() else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let p = entry.path();
        if kind.is_dir() {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            if s.starts_with('.')
                || (p.parent().and_then(|q| q.file_name()).is_some_and(|n| n == "Android")
                    && matches!(s.as_ref(), "data" | "obb" | "media"))
            {
                continue;
            }
            files(&p, out)
        } else if kind.is_file() && is_audio_file(&p) {
            out.push(p)
        }
    }
}
pub fn scan_all(
    roots: Vec<PathBuf>,
    folder: PathBuf,
    known: HashSet<PathBuf>,
) -> Receiver<Result<Vec<Song>, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut paths = vec![];
        let mut readable = 0usize;
        for root in &roots {
            if root.read_dir().is_ok() {
                readable += 1;
                files(root, &mut paths);
            }
        }
        if readable == 0 {
            let _ = tx.send(Err("Music folder unavailable".into()));
            return;
        }
        paths.sort();
        paths.dedup();
        let mut db = Library::empty(roots.into_iter().next().unwrap_or_default(), folder);
        for path in paths {
            if !known.contains(&path) {
                let _ = db.decode_file(&path);
                if db.songs.len() >= 48 && tx.send(Ok(std::mem::take(&mut db.songs))).is_err() {
                    return;
                }
            }
        }
        let _ = tx.send(Ok(db.songs));
    });
    rx
}
#[test]
fn recursive_music_only() {
    let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/demo");
    if demo.join("0.flac").exists() {
        let mut v = vec![];
        files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"), &mut v);
        assert_eq!(v.len(), 10);
    } else {
        let tmp = std::env::temp_dir().join("walkman_folders_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("sub")).unwrap();
        std::fs::write(tmp.join("a.flac"), b"").unwrap();
        std::fs::write(tmp.join("sub/b.wav"), b"").unwrap();
        std::fs::write(tmp.join("notes.txt"), b"ignore").unwrap();
        let mut v = vec![];
        files(&tmp, &mut v);
        let _ = std::fs::remove_dir_all(&tmp);
        assert_eq!(v.len(), 2);
    }
}
#[test]
fn multi_folder_deduplicates_paths() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/demo");
    if !dir.join("0.flac").exists() {
        return;
    }
    let rx = scan_all(vec![dir.clone(), dir], std::env::temp_dir().join("wm-multi-test"), HashSet::new());
    let mut total = 0usize;
    while let Ok(batch) = rx.recv() {
        total += batch.unwrap().len();
    }
    assert_eq!(total, 10);
}
