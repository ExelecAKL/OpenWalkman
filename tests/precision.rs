use std::fs::File;
use wm_player::{audio::Stream, tags};

// Generate independent reference files with FFmpeg. A missing fixture must
// never silently skip the precision assertions.
fn fixture(ext: &str) -> String {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let path = format!("test-results/precision.{ext}");
    if std::path::Path::new(&path).is_file() {
        return path;
    }
    std::fs::create_dir_all("test-results").unwrap();
    let codec = if ext == "wav" { "pcm_s24le" } else { "flac" };
    let mut encoder = Command::new("ffmpeg")
        .args([
            "-v", "error", "-nostdin", "-f", "s24le", "-ar", "192000", "-ac", "2", "-i", "pipe:0",
            "-c:a", codec, "-n", &path,
        ])
        .stdin(Stdio::piped())
        .spawn()
        .expect("Install FFmpeg to generate the 24-bit test files");
    let mut ramp = Vec::with_capacity(384000 * 3);
    for i in 0..384000i64 {
        let sample = ((i * 104729) % 16777216 - 8388608) as i32;
        ramp.extend_from_slice(&sample.to_le_bytes()[..3]);
    }
    encoder.stdin.take().unwrap().write_all(&ramp).unwrap();
    assert!(encoder.wait().unwrap().success());
    path
}
#[test]
fn high_resolution_pcm() {
    for ext in ["wav", "flac"] {
        let path = fixture(ext);
        let meta = tags::inspect(File::open(&path).unwrap(), &mut vec![]).unwrap();
        assert_eq!(meta["bits"], 24);
        assert_eq!(meta["rate"], 192000);
        assert_eq!(meta["hires"], true);
        let (mut stream, params) = Stream::new(File::open(&path).unwrap(), 0.).unwrap();
        assert_eq!(params["pcm"], 192000);
        assert_eq!(params["channels"], 2);
        let mut index = 0i64;
        loop {
            let mut buf = vec![];
            stream.decode(&mut buf).unwrap();
            if buf.is_empty() {
                break;
            }
            for value in buf {
                let expected = (index * 104729) % 16777216 - 8388608;
                assert_eq!(value * 8388608., expected as f32);
                index += 1;
            }
        }
        assert_eq!(index, 384000);
        println!("{} native samples matched from {}", index, ext);
    }
}
#[test]
fn play_all_assets() {
    for i in 0..10 {
        let path = format!("native/assets/demo/{i}.flac");
        let (mut stream, params) = Stream::new(File::open(&path).unwrap(), 45.).unwrap();
        let mut pcm = vec![];
        stream.decode(&mut pcm).unwrap();
        assert_eq!(params["pcm"], if i == 0 { 96000 } else { 44100 });
        assert!(pcm.iter().any(|s| s.abs() > 0.01));
    }
}
