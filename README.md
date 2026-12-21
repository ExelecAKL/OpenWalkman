<div align="center">

<br />

<img src="docs/screenshots/walkman-mark.png" alt="Walkman Emblem" width="88" />

# OpenWalkman

**A Rebuilt Sony Walkman® Music Player — Native Rust High-Resolution Audio Player**

*Zero WebView · Zero Electron · 64-bit Floating-Point DSP · Bit-Transparent WASAPI Exclusive · Native DSD · Gapless Playback*

<br />

[![Release](https://img.shields.io/github/v/release/ExelecAKL/OpenWalkman?color=F5CE79&label=Walkman&style=for-the-badge)](https://github.com/ExelecAKL/OpenWalkman/releases/latest)
[![Platform](https://img.shields.io/badge/Windows%20x64-Android%20ARM64-18191E?style=for-the-badge&logoColor=F5CE79)](#downloads)
[![Built with Rust](https://img.shields.io/badge/Built%20in-Rust-F5CE79?style=for-the-badge&logo=rust&logoColor=14110B)](#architecture--signal-path)
[![License: MIT](https://img.shields.io/badge/License-MIT-F5CE79?style=for-the-badge)](LICENSE)
[![Audio](https://img.shields.io/badge/PCM%20384kHz%20%7C%20Native%20DSD512-Bit--Transparent-18191E?style=for-the-badge)](#audiophile-specifications)

<br />

<img src="docs/screenshots/desktop-home.png" alt="Walkman Desktop Experience" width="820" />

</div>

---

## What is OpenWalkman?

**OpenWalkman** (launched in-app simply as **Walkman**) is a ground-up rebuilt Sony Walkman® Music Player in native Rust for **Windows** and **Android**, pairing authentic Walkman® visual craftsmanship with a bit-transparent high-resolution audio engine.

Instead of wrapping a browser engine, every pixel and every audio sample runs directly on native GPU OpenGL shaders and a dedicated real-time Rust audio thread — delivering effortless **60–120 fps** responsiveness, **0 ms gapless track transitions**, and a pure, inspectable audio path from disk to DAC.

---

## Visual Tour

<div align="center">
<table>
  <tr>
    <td align="center" width="25%">
      <img src="docs/screenshots/now-playing.png" alt="Now Playing with Album Swipe Peek" width="210" /><br />
      <sub><b>Now Playing</b><br />Fluid album carousel &amp; Hi-Res telemetry</sub>
    </td>
    <td align="center" width="25%">
      <img src="docs/screenshots/cassette-deck.png" alt="1:1 Remastered Sony Metal Master 46 Cassette Deck" width="210" /><br />
      <sub><b>Cassette Deck</b><br />1:1 Sony Metal Master 46 &amp; live reels</sub>
    </td>
    <td align="center" width="25%">
      <img src="docs/screenshots/sound-adjustment.png" alt="Sound Adjustment DSP Suite" width="210" /><br />
      <sub><b>Sound Adjustment</b><br />DSEE Ultimate™, DC Phase &amp; Vinyl</sub>
    </td>
    <td align="center" width="25%">
      <img src="docs/screenshots/song-menu.png" alt="Sony-Style Animated Song Action Modal" width="210" /><br />
      <sub><b>Library &amp; Queues</b><br />Playlists, drag-reorder &amp; smooth modals</sub>
    </td>
  </tr>
</table>
</div>

---

## Highlights for Everyday Listeners

- **Instant Local Library & Smart Filtering** — Pick one or multiple music folders (with Android Storage Access Framework support and full Japanese/CJK/global metadata rendering). Search multi-token across titles, artists, albums, genres, formats, and years, and open the **Sort & Filter** modal across Songs, Albums, Artists, Favorites, and Hi-Res (`Added`, `Title / A–Z`, `Artist`, `Album`, `Track #`, `Tracks`, `Year`, `Duration`, `Audio Quality` ↑/↓ + `Hi-Res / Lossless / DSD / Favorites` filters).
- **Deep Song Information & Live Telemetry** — Inspect full wrapped render paths, bitrate, channels, file size, embedded cover specs, Track/Disc numbers, Release Date, Album Artist, Composer, Label/Publisher, ISRC, ReplayGain, Dynamic Range, and Encoder tags directly in-app.
- **TPS-L2 Classic Cassette Player & Home-Screen Widgets** — On phones, flip into a 1:1 SVG **Sony TPS-L2** cassette deck with 8 switchable heritage Sony tapes (`CHF`, `BHF`, `AHF`, `UCX`, `UCX-S`, `Metal-ES`, `Metal Master`, `UX Master`), hardware **Volume Rocker Deck Controls** (`+`/`−` play/pause, skip, hold 7× FF/REW, chord HOT LINE, eject), and live Android home-screen widgets.
- **Playlists, Drag-to-Reorder Queue & Quick Actions** — Long-press, right-click, or tap `⋮` on any track to Play Next, queue, favorite, create custom playlists, or inspect deep audio metadata.
- **Timed Lyrics & Word Sync** — Drop `.lrc`, enhanced `.elrc`, or `.ttml` files alongside your tracks for gold word-by-word highlighting, tap-to-seek, and `±0.1 s` offset nudging.
- **Sony Headphone Integration & HOT LINE** — Transparent studio renders, accurate universal battery reporting for both over-ear headsets (`WH-1000XM5/XM6`, `ULT WEAR`) and TWS earbuds (`WF-1000XM5`, `LinkBuds` L/R + Case), live codec/NC/Ambient controls, **Noise Canceling Optimizer** calibration, and **TPS-L2 HOT LINE** toggling Sony headphones directly into Ambient Sound and restoring your prior NC/Off state.
- **Zero-Pause Output Switching & Session Resume** — Automatically recovers playback without pausing when switching Bluetooth, 3.5 mm, or USB DAC outputs; persists your last played song and exact playback position across restarts while keeping fresh launches cleanly idle.
- **Persistent Background Playback, Taskbar & Lock-Screen Controls** — Native Windows SMTC + taskbar thumbnail controls and an Android foreground media service with lock-screen artwork, Play/Pause, Next/Previous, **Shuffle**, **Repeat (`Off / All / Once`)**, timeline scrubbing, and resilient MP3 bit-reservoir recovery.
- **Seamless Auto-Updates** — Quietly checks GitHub Releases on launch and presents an obsidian scrollable update prompt with a golden sound-pulse updater on both Windows (automatic handoff) and Android (native APK upgrade prompt).

---

## Architecture & Signal Path

For audiophiles who care about what happens to every bit between storage and headphones, Walkman separates the audio engine completely from the UI thread and supports **true bit-transparent bypass** alongside a **64-bit (`f64`) real-time DSP suite**.

```mermaid
flowchart LR
    A["Storage\nFLAC · WAV · AIFF · ALAC\nDSF · DFF (DSD64–512) · MP3 · AAC"] --> B{"Source Type"}
    B -- "Native 1-Bit DSD\n(DSD-Capable DAC)" --> C["RawDsd Bit-Exact Stream\nWindows ASIO Native DSD\nWASAPI Exclusive DoP v1.1\nAndroid 14+ Bit-Perfect USB DoP"]
    B -- "DSD on Non-DSD Output\n(Auto Near-DSD)" --> D["64-bit Sinc FIR Near-DSD\n352.8 kHz DXD → 176.4 → 88.2 kHz\n+6 dB SACD Ref · Peak Guard"]
    B -- "PCM" --> E{"Direct Source?"}
    D --> E
    E -- "Yes (Bit-Exact)" --> F["Zero-Modification\nPass-Through"]
    E -- "No (DSP Active)" --> G["64-bit f64 DSP Engine\n10-Band EQ · DSEE Ultimate™\nDC Phase · Vinyl · Dynamic Norm\nΔΣ DSD Remastering"]
    F --> H["WASAPI Exclusive / ASIO /\nShared PCM / Android Oboe"]
    G --> H
```

---

## Audiophile Specifications

| Stage | Technical Implementation |
| :--- | :--- |
| **Supported Formats** | `FLAC`, `WAV`, `AIFF`, `ALAC`, `MP3`, `AAC`, `Ogg Vorbis`, plus `DSF` & uncompressed `DFF` |
| **PCM Resolution** | **8 kHz – 384 kHz**, **16-bit / 24-bit** integer native path; strict sample-rate matching prevents silent OS resampling |
| **Native DSD Playback** | Automatic zero-settings **1-bit Native DSD64 / DSD128 / DSD256 / DSD512** (separate from Sound → DSD Remastering): **Windows ASIO Native DSD** (`ASIOSTDSDInt8`), **Windows WASAPI Exclusive DoP v1.1** (`176.4 / 352.8 / 705.6 kHz`), and **Android 14+ Bit-Perfect USB DAC DoP** (`MIXER_BEHAVIOR_BIT_PERFECT`), with automatic **Near-DSD DXD (`352.8 → 176.4 → 88.2 kHz`)** fallback + embedded `.dsf` ID3v2 tags & cover art |
| **WASAPI Exclusive (Windows)** | Direct hardware endpoint negotiation with verified 16-bit & 24-bit (including 24-in-32 container `wValidBitsPerSample`) packing — never silently downgrades to shared mode |
| **Direct Source Mode** | Guaranteed bit-exact bypass verified by unit tests (`dsp::tests::direct_source_is_bit_exact_bypass`) |
| **Gapless Playback** | Same-stream background track handoff (`0 ms` pause interval) with independent background queue progression |
| **10-Band Equalizer** | `31 · 62 · 125 · 250 · 500 · 1k · 2k · 4k · 8k · 16k Hz` in `0.5 dB` steps (`±10 dB`) with 6 Sony Walkman factory curves (`Bright`, `Excited`, `Mellow`, `Relaxed`, `Vocal`, `Flat`) + 2 custom curves + 3 saveable complete Sound Adjustment presets |
| **DC Phase Linearizer** | 6 selectable low-frequency analog-amplifier phase models (`Type A` / `Type B` × `LOW` / `STANDARD` / `HIGH`) with `f64` biquad states |
| **DSEE Ultimate™** | Real-time harmonic spectral envelope reconstruction for compressed/CD-rate sources (bit-silent on digital silence) |
| **Vinyl Processor** | 4 selectable turntable acoustic resonance profiles (`Standard`, `Arm Resonance`, `Turntable`, `Surface Noise`) |
| **DSD Remastering & ClearAudio+** | **One Engine, Two Output Paths:** genuine real-time **5th-order 1-bit `ΔΣ` modulator** (`DSD64 / DSD128 / DSD256`, `-6.02 dB` SACD headroom, `-135 dBFS` TPDF dither) outputting raw 1-bit Native DSD / DoP directly to DSD-capable DACs, or reconstructing cleanly through a 2-stage Kaiser (`β = 12`) FIR filter (`< -110 dBFS` noise floor) on Bluetooth, speakers & standard headphones — plus one-tap ClearAudio+ |
| **Dynamic Normalizer** | Loudness-tracking level stabilization across disparate album masters |
| **Source Analysis** | Built-in real-time FFT spectrum, effective bit-depth inspection, peak meter, and bandwidth readout |
| **Volume Architecture** | Iconic 120-step tactile rotary Walkman volume dial with optional **IEM Volume Limit** protection |

---

## Downloads

Grab the latest signed release from [**GitHub Releases**](https://github.com/ExelecAKL/OpenWalkman/releases/latest):

| Platform | Package | Recommended For |
| :--- | :--- | :--- |
| **Windows (x64)** | `Walkman-Setup.exe` | **Recommended** — Stylized Walkman installer with Start Menu & Desktop shortcuts + automatic in-app updates |
| **Windows (x64)** | `Walkman-Windows-x64.msi` | Standard per-user MSI installer (no admin elevation required) |
| **Windows (x64)** | `Walkman-Windows-x64.zip` | Portable zero-install bundle |
| **Android (ARM64)** | `Walkman-Android-arm64.apk` | Android 9+ phones & DAPs (includes persistent background service, lock-screen controls & both home-screen widgets) |

> **Windows Exclusive Mode Tip:** Lower your DAC or headphone amplifier volume before enabling **WASAPI Exclusive** — exclusive hardware streams bypass the Windows mixer volume.

---

## Keyboard & Gesture Controls

| Shortcut / Gesture | Action |
| :--- | :--- |
| `Space` · `←` / `→` | Play / Pause · Previous / Next track |
| `↑` / `↓` | Fine 120-step volume control |
| `H` · `B` · `Q` · `F` | Home · Library · Play Queue · Favorites |
| `S` · `D` · `L` · `I` · `V` | Sound & EQ · Connected Device · Lyrics · Song Info · Volume Dial |
| `O` · `Esc` / `Backspace` | Import files · Navigate back / dismiss modal |
| `Hold Esc` (PC) | Instant Walkman Sound Pulse exit (no confirmation prompt) |
| `F11` / `Alt+Enter` | Toggle borderless PC fullscreen / windowed mode |
| Swipe album art left / right | Fluid spring carousel track switching with next/prev peek |
| Swipe up / down on Now Playing | Open Sound Adjustment / Open Library |
| Long-press / Right-click / `⋮` | Open Song Action Sheet |

---

## Building from Source

OpenWalkman builds cleanly with stable Rust and zero JavaScript toolchains:

```bash
# Run core audio engine & DSP unit tests
cargo test --locked --lib
cargo test --locked --manifest-path native/Cargo.toml --lib

# Launch Walkman on Desktop (Windows / Linux)
cargo run --locked --release --manifest-path native/Cargo.toml --bin wm-native
```

- **Windows Release Packaging & Installers:** Run `./tools/package.ps1 -Release`, build `installer/windows/Product.wxs` with WiX v4, and compile `setup/Cargo.toml` for `Walkman-Setup.exe`.
- **Android ARM64 APK:** With Android SDK, NDK, and JDK configured, run `./tools/build-android-apk.ps1` to produce a zipaligned v2+v3 signed `dist/Walkman-Android-arm64.apk`.

For technical deep-dives, see [Verification Notes](docs/verification.md) and [Design & Asset Reference](docs/reference.md).

---

## License

OpenWalkman's original source code is open-sourced under the **[MIT License](LICENSE)**.
Third-party Rust crates and fonts are documented in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md), and trademark / non-code asset boundaries are detailed in [NOTICE](NOTICE).

---

## Credits & Attribution

<div align="center">

<br />

<img src="docs/screenshots/sony-wordmark.png" alt="SONY" width="128" />

<br /><br />

**All design heritage, Walkman® industrial inspiration, acoustic philosophy, and visual craftsmanship are respectfully credited to Sony Corporation.**

*Walkman®, Sony®, DSEE Ultimate™, ClearAudio+™, LDAC™, and SST™ are registered trademarks or trademarks of Sony Group Corporation and Sony Corporation. OpenWalkman is an independent, non-commercial open-source tribute project and is not affiliated with, endorsed by, or sponsored by Sony Corporation.*

</div>
