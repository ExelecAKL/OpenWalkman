# Third-Party Open-Source Licenses

OpenWalkman's original Rust, Java, and packaging source code is licensed under the [MIT License](LICENSE). This project incorporates and links against the following open-source libraries and fonts, each governed by its respective license:

## Core Audio & DSP Crates

| Crate | License | Usage |
| :--- | :--- | :--- |
| [symphonia](https://github.com/pdeljanov/Symphonia) | MPL-2.0 | Pure-Rust audio demuxing & decoding (`FLAC`, `WAV`, `AIFF`, `ALAC`, `MP3`, `AAC`, `Vorbis`) |
| [lofty](https://github.com/Serial-ATA/lofty-rs) | MIT / Apache-2.0 | Audio metadata & embedded artwork parsing (`ID3v2`, `Vorbis Comments`, `MP4`, `FLAC`) |
| [cpal](https://github.com/RustAudio/cpal) | Apache-2.0 | Cross-platform shared audio output (WASAPI / Android Oboe / ALSA / CoreAudio) |
| [rubato](https://github.com/HEnquist/rubato) | MIT | High-precision FFT sample-rate conversion (`FftFixedInOut`) |
| [rustfft](https://github.com/ejmahler/RustFFT) | MIT / Apache-2.0 | Real-time FFT spectrum analysis & quantitative DSP verification |

## Graphics, UI & Platform Integration Crates

| Crate | License | Usage |
| :--- | :--- | :--- |
| [eframe / egui / epaint / egui_glow](https://github.com/emilk/egui) | MIT / Apache-2.0 | Immediate-mode native OpenGL/wgpu UI & custom shader rendering |
| [winit](https://github.com/rust-windowing/winit) | Apache-2.0 | Cross-platform windowing, fullscreen management & Android NativeActivity |
| [image](https://github.com/image-rs/image) | MIT / Apache-2.0 | Decoding & resizing album covers, APNG device renders, and cached portraits |
| [windows / windows-sys](https://github.com/microsoft/windows-rs) | MIT / Apache-2.0 | Windows WASAPI Exclusive, COM/ASIO, SMTC media controls, Bluetooth & WinHTTP |
| [jni](https://github.com/jni-rs/jni-rs) | MIT / Apache-2.0 | Android JNI bridge for `WmActivity`, `WmMediaService`, widgets & USB DoP |
| [rfd](https://github.com/PolyMeilex/rfd) | MIT | Native OS file & folder dialogs on desktop |
| [serde / serde_json](https://github.com/serde-rs/json) | MIT / Apache-2.0 | Library, settings, playlist, and metadata serialization |
| [roxmltree](https://github.com/RazrFalcon/roxmltree) | MIT / Apache-2.0 | Timed `.ttml` XML lyric parsing |
| [directories](https://github.com/dirs-dev/directories-rs) | MIT / Apache-2.0 | Standard OS application data paths |

## Fonts & Packaging Tooling

| Component | License | Notes |
| :--- | :--- | :--- |
| [Roboto](https://github.com/googlefonts/roboto-2) | Apache-2.0 | Fallback proportional typography |
| [WiX Toolset v5](https://wixtoolset.org/) | MS-RL / Open Source | Windows `.msi` installer generation (build-time only) |

> See [NOTICE](NOTICE) for trademark disclosures and the scope of non-code third-party visual/font assets.
