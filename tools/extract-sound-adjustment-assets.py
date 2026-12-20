#!/usr/bin/env python3
"""
Extract authentic Sony Walkman NW-A300 Sound Adjustment v3.0.2 icons
from 'SONY Sound Adjustment v3.0.2 APK - NW-300A.zip' (SoundEffectApp.apk)
into native/assets/ui/ and native/assets-android/ui/.
"""
import io
import os
import zipfile
from pathlib import Path
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
ZIP_PATH = ROOT / "SONY Sound Adjustment v3.0.2 APK - NW-300A.zip"
OUT_DIRS = [
    ROOT / "native" / "assets" / "ui",
    ROOT / "native" / "assets-android" / "ui",
]

TARGETS = [
    "ic_se_setting_direct_icon.png",
    "ic_se_setting_dsee_ai_tutorial.png",
    "ic_se_setting_dc_phase_linearizer_tutorial.png",
    "ic_se_setting_dynamic_normalizer_tutorial.png",
    "ic_se_setting_vinyl_processor.png",
    "ic_se_setting_clear_audio_plus_tutorial.png",
    "ic_se_setting_dsd_remastering.png",
    "ic_se_setting_saved_sound_settings.png",
    "btn_se_setting_equalizer_minus_icx1302.png",
    "btn_se_setting_equalizer_plus_icx1302.png",
]

DPI_PRIORITY = [
    "drawable-xxxhdpi",
    "drawable-xxhdpi",
    "drawable-xhdpi",
    "drawable-hdpi",
    "drawable-nodpi",
    "drawable/",
]


def rank_entry(path: str) -> int:
    for i, tag in enumerate(DPI_PRIORITY):
        if tag in path:
            return i
    return len(DPI_PRIORITY)


def main() -> None:
    if not ZIP_PATH.is_file():
        raise FileNotFoundError(f"Missing Sound Adjustment archive: {ZIP_PATH}")

    for d in OUT_DIRS:
        d.mkdir(parents=True, exist_ok=True)

    with zipfile.ZipFile(ZIP_PATH, "r") as outer:
        apk_bytes = outer.read("SoundEffectApp.apk")

    extracted = 0
    with zipfile.ZipFile(io.BytesIO(apk_bytes), "r") as apk:
        names = apk.namelist()
        for fname in TARGETS:
            matches = [n for n in names if n.endswith("/" + fname)]
            if not matches:
                print(f"WARN: {fname} not found in SoundEffectApp.apk")
                continue
            matches.sort(key=rank_entry)
            best = matches[0]
            raw = apk.read(best)
            im = Image.open(io.BytesIO(raw)).convert("RGBA")
            if im.width > 600:
                nh = round(im.height * 600 / im.width)
                im = im.resize((600, nh), Image.Resampling.LANCZOS)
            for out_dir in OUT_DIRS:
                out_path = out_dir / fname
                im.save(out_path, "PNG", optimize=True)
            sz = (OUT_DIRS[0] / fname).stat().st_size
            print(
                f"OK  {fname:48s} {im.size[0]:3d}x{im.size[1]:3d}  {sz/1024:5.1f} KB"
            )
            extracted += 1

    print(f"Extracted {extracted}/{len(TARGETS)} Sound Adjustment UI icons to desktop & Android asset dirs.")


if __name__ == "__main__":
    main()
