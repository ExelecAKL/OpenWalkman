# WM Music verification

## Native audio

The Rust core tests cover queue traversal and repeat modes, DSD silence and seeking, invalid input, playback from a seek point in the ten demo assets, and full signed 24-bit sample comparisons. The native tests cover packing for 24-bit and padded 32-bit output, TTML timing and Enhanced LRC offsets.

`tests/dsd_containers.rs` encodes the same left and right data as blocked, least-significant-bit-first DSF and interleaved, most-significant-bit-first DFF. Each pair decoded to identical PCM at DSD64, DSD128 and DSD256.

Each one-second, stereo, 192 kHz fixture contained 384,000 signed samples. The FLAC and WAV decoders each matched every expected sample in `tests/precision.rs` before the output device. This is a decoder test. It does not measure a DAC, Bluetooth transmission or analogue output.

The default Windows audio endpoint was tested with 0.300 seconds of stereo digital silence at 24-bit/192 kHz.

| Setting | Observed result |
| --- | --- |
| Shared with conversion explicitly enabled | 48,000 Hz, converted, 0.300 s |
| Shared with strict rate matching | Refused the mismatch, 0.000 s |
| WASAPI exclusive with strict matching | 192,000 Hz, direct, 0.300 s |

The exclusive endpoint is device-dependent. A different audio interface or driver may decline the format. The player leaves the choice with the listener.

## Repeat the tests

Run these commands from the source checkout with FFmpeg and a Rust toolchain available.

```sh
cargo test --locked -- --nocapture
cargo test --locked --manifest-path native/Cargo.toml --lib
```

The optional output check takes temporary control of the default endpoint. It can interrupt other audio. Lower external amplifier volume first. Run it separately with a fresh silent test file.

```sh
ffmpeg -v error -f lavfi -i anullsrc=r=192000:cl=stereo -t 0.300 -c:a pcm_s24le -y test-results/silence.wav
cargo test --locked --manifest-path native/Cargo.toml --lib playback::silent_device_probe -- --ignored --nocapture
```

## Native UI captures

On Windows the `WM_PREVIEW` development hook accepts `now`, `wide`, `lyrics`, `queue`, `details`, `sound`, `output`, `tape` and `motion`. Run from the source checkout with `test-results` and `test-results/motion` present. The window closes after capture and the preview never saves player settings. Motion capture runs on a scripted 30 fps clock using the actual UI. It is silent and is separate from the device test.

The DSD implementation follows the [DSF layout](https://dsd-guide.com/sites/default/files/white-papers/DSFFileFormatSpec_E.pdf) and uncompressed data structure in [DSDIFF 1.5](https://sonicstudio.com/pdf/dsd/DSDIFF_1.5_Spec.pdf). Bluetooth support for [LDAC](https://www.sony.com/electronics/support/wireless-headphones-bluetooth-headphones/wf-lc900/articles/00376856) depends on the active route. No Bluetooth device was verified in this run.
