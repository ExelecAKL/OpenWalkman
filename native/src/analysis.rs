use rustfft::{num_complex::Complex, FftPlanner};
use std::{fs::File, path::Path};
use wm_player::audio::Stream;
pub struct Analysis {
    pub rate: u32,
    pub bins: [f32; 128],
    pub peaks: Vec<f32>,
    pub effective: Option<u32>,
    pub bandwidth: f32,
}
pub fn analyze(path: &Path, duration: f64, bits: u16) -> Result<Analysis, String> {
    const N: usize = 4096;
    let mut fft = FftPlanner::<f32>::new();
    let fft = fft.plan_fft_forward(N);
    let mut frame = vec![Complex::default(); N];
    let mut bins = [0f32; 128];
    let mut peaks = vec![];
    let mut rate = 0;
    let mut mask = 0u32;
    for pos in [0., 0.15, 0.34, 0.5, 0.72, 0.88] {
        let Ok((mut stream, info)) =
            Stream::new(File::open(path).map_err(|e| e.to_string())?, duration * pos)
        else {
            continue;
        };
        rate = info["pcm"].as_u64().ok_or("Missing rate")? as u32;
        let ch = info["channels"].as_u64().unwrap_or(2) as usize;
        let mut data = vec![];
        if stream.decode(&mut data).is_err() || data.is_empty() {
            continue;
        }
        for block in data.chunks_exact(ch * N).take(16) {
            let mut peak = 0f32;
            for channel in 0..ch {
                for (i, v) in frame.iter_mut().enumerate() {
                    let s = block[i * ch + channel];
                    peak = peak.max(s.abs());
                    mask |= ((s * 8388608.).round() as i32) as u32;
                    v.re = s * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos());
                    v.im = 0.;
                }
                fft.process(&mut frame);
                for (i, bin) in frame[..N / 2].iter().enumerate() {
                    let b = &mut bins[i * 256 / N];
                    *b = b.max(bin.norm() * 4. / N as f32);
                }
            }
            peaks.push(peak);
        }
    }
    if peaks.is_empty() {
        return Err("Too little audio for a spectrum".into());
    }
    let floor = bins.iter().copied().fold(0f32, f32::max) * 0.000316;
    let bandwidth = bins
        .iter()
        .rposition(|v| *v > floor)
        .map_or(0., |i| (i + 1) as f32 / 256. * rate as f32);
    for b in &mut bins {
        *b = 20. * b.max(0.000001).log10()
    }
    Ok(Analysis {
        rate,
        bins,
        peaks,
        effective: if matches!(bits, 16 | 24) && mask != 0 {
            Some(24u32.saturating_sub(mask.trailing_zeros()))
        } else {
            None
        },
        bandwidth,
    })
}
#[test]
fn inspects_real_pcm() {
    let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/demo/0.flac");
    if demo.exists() {
        let a = analyze(&demo, 90., 24).unwrap();
        assert_eq!(a.rate, 96000);
        assert!(a.peaks.len() > 10);
        assert!(a.bins.iter().all(|n| n.is_finite()));
        assert!(a.bandwidth > 0.);
    } else {
        let tmp = std::env::temp_dir().join("walkman_test_96k.wav");
        let rate: u32 = 96_000;
        let frames: usize = 96_000;
        let data_bytes = (frames * 2 * 3) as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 6).to_le_bytes());
        wav.extend_from_slice(&6u16.to_le_bytes());
        wav.extend_from_slice(&24u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..frames {
            let s = ((i as f64 * 1000.0 * std::f64::consts::TAU / rate as f64).sin() * 4_000_000.0) as i32;
            let b = s.to_le_bytes();
            wav.extend_from_slice(&b[..3]);
            wav.extend_from_slice(&b[..3]);
        }
        std::fs::write(&tmp, &wav).unwrap();
        let a = analyze(&tmp, 1., 24).unwrap();
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(a.rate, 96000);
        assert!(a.peaks.len() > 10);
        assert!(a.bins.iter().all(|n| n.is_finite()));
        assert!(a.bandwidth > 0.);
    }
}
