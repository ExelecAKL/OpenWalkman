use std::io::Cursor;
use wm_player::audio::Stream;

fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    [id.as_slice(), &(data.len() as u64).to_be_bytes(), data].concat()
}

fn decoded(bytes: Vec<u8>, rate: u32, kind: &str) -> Vec<f32> {
    let (mut stream, spec) = Stream::new(Cursor::new(bytes), 0.).unwrap();
    assert_eq!(spec["container"], kind);
    assert_eq!(spec["rate"], rate);
    assert_eq!(spec["pcm"], 88200);
    let mut out = vec![];
    stream.decode(&mut out).unwrap();
    assert_eq!(out.len(), (32768 / (rate / 88200)) as usize * 2);
    let mut end = vec![];
    stream.decode(&mut end).unwrap();
    assert!(end.is_empty());
    out
}

#[test]
fn dsf_and_dff_match_across_bit_and_channel_layouts() {
    // Encode the same two independent channels in blocked LSB-first DSF
    // and interleaved MSB-first DSDIFF. Compare the resulting PCM exactly.
    for rate in [2_822_400u32, 5_644_800, 11_289_600] {
        let mut dsf = vec![0u8; 92 + 8192];
        dsf[0..4].copy_from_slice(b"DSD ");
        dsf[4..12].copy_from_slice(&28u64.to_le_bytes());
        dsf[12..20].copy_from_slice(&8284u64.to_le_bytes());
        dsf[28..32].copy_from_slice(b"fmt ");
        dsf[32..40].copy_from_slice(&52u64.to_le_bytes());
        for (off, value) in [
            (40, 1u32),
            (48, 2),
            (52, 2),
            (56, rate),
            (60, 1),
            (64, 32768),
            (72, 4096),
        ] {
            dsf[off..off + 4].copy_from_slice(&value.to_le_bytes());
        }
        dsf[80..84].copy_from_slice(b"data");
        dsf[84..92].copy_from_slice(&8204u64.to_le_bytes());
        let mut interleaved = vec![];
        for i in 0..4096 {
            let left = if i % 57 < 27 {
                0b11101010u8
            } else {
                0b00101010
            };
            let right = if i % 83 < 43 {
                0b10110000u8
            } else {
                0b11110010
            };
            dsf[92 + i] = left.reverse_bits();
            dsf[92 + 4096 + i] = right.reverse_bits();
            interleaved.extend([left, right]);
        }
        let props = [
            b"SND ".to_vec(),
            chunk(b"FS  ", &rate.to_be_bytes()),
            chunk(b"CHNL", b"\0\x02SLFTSRGT"),
            chunk(b"CMPR", b"DSD \x03DSD"),
        ]
        .concat();
        let body = [
            b"DSD ".to_vec(),
            chunk(b"FVER", &0x01050000u32.to_be_bytes()),
            chunk(b"PROP", &props),
            chunk(b"DSD ", &interleaved),
        ]
        .concat();
        let dsf_out = decoded(dsf, rate, "DSF");
        let dff_out = decoded(chunk(b"FRM8", &body), rate, "DFF");
        assert_eq!(dsf_out, dff_out);
        assert!(dsf_out.chunks_exact(2).any(|s| (s[0] - s[1]).abs() > 0.1));
    }
}
