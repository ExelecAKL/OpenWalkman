#!/usr/bin/env python3
"""
Extracts all official transparent Sony audio peripheral images from:
  1. Sony Music Center 7.7.0 APK (`a_device_image_*` drawables)
  2. Local `.reference/portraits/` (WH-1000XM6, WF-1000XM6, WF-1000XM5)

Auto-trims transparent padding, scales cleanly to max 240x240 preserving aspect
ratio and alpha, saves as WebP into `native/assets/devices/` and mirrors into
`native/assets-android/devices/`, and writes `index.json` for fast model + color lookup.
"""
import io
import json
import os
import re
import shutil
import subprocess
import zipfile
from collections import deque
from pathlib import Path
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SDK_AAPT2 = ROOT / ".tools" / "android" / "build-tools" / "35.0.0" / "aapt2.exe"
MC_APK = ROOT / "com.sony.songpal_7.7.0-7070051_minAPI28(arm64-v8a,armeabi-v7a)(nodpi)_apkmirror.com.apk"
PORTRAITS_DIR = ROOT / ".reference" / "portraits"

OUT_PC = ROOT / "native" / "assets" / "devices"
OUT_ANDROID = ROOT / "native" / "assets-android" / "devices"

COLOR_SUFFIXES = {
    "black", "white", "silver", "blue", "red", "gray", "grey", "green",
    "gold", "cream", "orange", "pink", "yellow", "beige", "brown", "violet",
    "purple", "navy", "copper", "bronze", "sand",
}

# Canonical aliases mapping Bluetooth friendly names / internal Sony YY codes -> model key
ALIASES = {
    # WH-1000X series
    "yy2954": "wh_1000xm5",
    "wh1000xm5": "wh_1000xm5",
    "wh-1000xm5": "wh_1000xm5",
    "wh1000xm6": "wh_1000xm6",
    "wh-1000xm6": "wh_1000xm6",
    "yy2984": "wh_1000xm6",
    "wh1000xm4": "wh_1000xm4",
    "wh-1000xm4": "wh_1000xm4",
    "wh1000xm3": "wh_1000xm3",
    "wh-1000xm3": "wh_1000xm3",
    "wh1000xm2": "wh_1000xm2",
    "wh-1000xm2": "wh_1000xm2",
    # WF-1000X series
    "wf1000xm6": "wf_1000xm6",
    "wf-1000xm6": "wf_1000xm6",
    "wf1000xm5": "wf_1000xm5",
    "wf-1000xm5": "wf_1000xm5",
    "yy2963": "wf_1000xm5",
    "wf1000xm4": "wf_1000xm4",
    "wf-1000xm4": "wf_1000xm4",
    "wf1000xm3": "wf_1000xm3",
    "wf-1000xm3": "wf_1000xm3",
    # LinkBuds series
    "yy2950": "linkbuds_s",
    "linkbuds s": "linkbuds_s",
    "wf-ls900n": "linkbuds_s",
    "wfls900n": "linkbuds_s",
    "yy2957": "linkbuds_uc",
    "linkbuds uc": "linkbuds_uc",
    "yy2969": "linkbuds",
    "wf-l900": "linkbuds",
    "wfl900": "linkbuds",
    "linkbuds fit": "linkbuds_s",
    "linkbuds open": "linkbuds",
    # ULT series
    "yy7862e": "ult_field_1",
    "ult field 1": "ult_field_1",
    "srs-ult10": "ult_field_1",
    "srsult10": "ult_field_1",
    "yy7857e": "ult_field_7",
    "ult field 7": "ult_field_7",
    "srs-ult70": "ult_field_7",
    "srsult70": "ult_field_7",
    "yy7858e": "ult_tower_10",
    "ult tower 10": "ult_tower_10",
    "srs-ult1000": "ult_tower_10",
    "srsult1000": "ult_tower_10",
    # Family fallbacks for newer post-7.7.0 models (overridden automatically if Sound Connect catalog is provided)
    "wh-ch720n": "wh_ch700n",
    "whch720n": "wh_ch700n",
    "wh-ch710n": "wh_ch700n",
    "whch710n": "wh_ch700n",
    "wh-ch520": "wh_ch700n",
    "whch520": "wh_ch700n",
    "wh-ch510": "wh_ch700n",
    "whch510": "wh_ch700n",
    "ult wear": "wh_xb910n",
    "wh-ult900n": "wh_xb910n",
    "whult900n": "wh_xb910n",
    "wf-c700n": "wf_c500",
    "wfc700n": "wf_c500",
    "wf-c710n": "wf_c500",
    "wfc710n": "wf_c500",
    "wf-c510": "wf_c500",
    "wfc510": "wf_c500",
}

RENAME_BASE = {
    "yy2954": "wh_1000xm5",
    "yy2950": "linkbuds_s",
    "yy2957": "linkbuds_uc",
    "yy2969": "linkbuds",
    "yy7862e": "ult_field_1",
    "yy7857e": "ult_field_7",
    "yy7858e": "ult_tower_10",
}


def strip_white_backdrop(im: Image.Image) -> Image.Image:
    """Removes solid white studio backdrops (including enclosed headband interior holes)
    using Porter-Duff interior-color de-matting so edges melt seamlessly into dark surfaces
    with zero white fringe or halo."""
    im = im.convert("RGBA")
    w, h = im.size
    px = im.load()
    visited = [[False] * w for _ in range(h)]
    bg = [[False] * w for _ in range(h)]
    q = deque()

    def is_bg_seed(r, g, b, a):
        if a < 16:
            return True
        mx, mn = max(r, g, b), min(r, g, b)
        return mn >= 232 and (mx - mn) <= 18

    for x in range(w):
        for y in (0, h - 1):
            if is_bg_seed(*px[x, y]):
                visited[y][x] = True
                bg[y][x] = True
                q.append((x, y))
    for y in range(h):
        for x in (0, w - 1):
            if not visited[y][x] and is_bg_seed(*px[x, y]):
                visited[y][x] = True
                bg[y][x] = True
                q.append((x, y))

    while q:
        cx, cy = q.popleft()
        for nx, ny in ((cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)):
            if 0 <= nx < w and 0 <= ny < h and not visited[ny][nx]:
                if is_bg_seed(*px[nx, ny]):
                    visited[ny][nx] = True
                    bg[ny][nx] = True
                    q.append((nx, ny))

    # Also detect enclosed pure-white studio holes (e.g. inside headphone headband arch)
    for y in range(1, h - 1):
        for x in range(1, w - 1):
            if visited[y][x]:
                continue
            r, g, b, a = px[x, y]
            if a > 200 and min(r, g, b) >= 244 and (max(r, g, b) - min(r, g, b)) <= 10:
                comp = []
                cq = deque([(x, y)])
                visited[y][x] = True
                while cq:
                    cx, cy = cq.popleft()
                    comp.append((cx, cy))
                    for nx, ny in ((cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)):
                        if 0 <= nx < w and 0 <= ny < h and not visited[ny][nx]:
                            if is_bg_seed(*px[nx, ny]):
                                visited[ny][nx] = True
                                cq.append((nx, ny))
                if len(comp) >= 48:
                    for cx, cy in comp:
                        bg[cy][cx] = True

    # Compute exact Manhattan distance from background (0 = bg, 1..4 = boundary transition band)
    dist = [[99] * w for _ in range(h)]
    dq = deque()
    for y in range(h):
        for x in range(w):
            if bg[y][x]:
                dist[y][x] = 0
                dq.append((x, y))
    while dq:
        cx, cy = dq.popleft()
        nd = dist[cy][cx] + 1
        if nd > 5:
            continue
        for nx, ny in ((cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)):
            if 0 <= nx < w and 0 <= ny < h and dist[ny][nx] > nd:
                dist[ny][nx] = nd
                dq.append((nx, ny))

    # Snapshot original pixels before modifying
    orig = [[px[x, y] for x in range(w)] for y in range(h)]

    for y in range(h):
        for x in range(w):
            d = dist[y][x]
            if d == 0:
                px[x, y] = (0, 0, 0, 0)
            elif d <= 3:
                # Sample clean interior pixels (dist >= 4) within a 5px radius to recover true matte color F
                sr = sg = sb = cnt = 0
                for oy in range(max(0, y - 4), min(h, y + 5)):
                    for ox in range(max(0, x - 4), min(w, x + 5)):
                        if dist[oy][ox] >= 4:
                            or_, og, ob, oa = orig[oy][ox]
                            if oa > 200:
                                sr += or_
                                sg += og
                                sb += ob
                                cnt += 1
                r, g, b, a = orig[y][x]
                if cnt > 0:
                    fr, fg, fb = sr / cnt, sg / cnt, sb / cnt
                    lum_c = 0.299 * r + 0.587 * g + 0.114 * b
                    lum_f = 0.299 * fr + 0.587 * fg + 0.114 * fb
                    if lum_c > lum_f + 4.0 and lum_f < 245.0:
                        # Solve Porter-Duff C = alpha * F + (1 - alpha) * 255 for alpha,
                        # and replace color with true interior F so zero white fringe remains!
                        est_a = (255.0 - lum_c) / max(255.0 - lum_f, 12.0)
                        if d == 1:
                            est_a *= 0.85
                        new_a = int(max(0.0, min(1.0, est_a)) * a)
                        if new_a < 10:
                            px[x, y] = (0, 0, 0, 0)
                        else:
                            px[x, y] = (int(fr), int(fg), int(fb), new_a)
                    elif d == 1 and lum_c > 200.0:
                        px[x, y] = (int(fr), int(fg), int(fb), int(a * 0.45))
                elif d == 1:
                    px[x, y] = (0, 0, 0, 0)
    return im


def process_image(raw: bytes, max_side: int = 340, remove_white_bg: bool = False) -> bytes:
    im = Image.open(io.BytesIO(raw)).convert("RGBA")
    if remove_white_bg:
        im = strip_white_backdrop(im)
    bbox = im.getbbox()
    if bbox:
        pad = 4
        x0 = max(0, bbox[0] - pad)
        y0 = max(0, bbox[1] - pad)
        x1 = min(im.width, bbox[2] + pad)
        y1 = min(im.height, bbox[3] + pad)
        im = im.crop((x0, y0, x1, y1))
    if max(im.width, im.height) > max_side:
        im.thumbnail((max_side, max_side), Image.Resampling.LANCZOS)
    buf = io.BytesIO()
    im.save(buf, format="WEBP", quality=86, method=5, lossless=False)
    return buf.getvalue()


def main():
    if OUT_PC.exists():
        shutil.rmtree(OUT_PC)
    OUT_PC.mkdir(parents=True, exist_ok=True)

    # 1. Map resource names -> res/*.png inside Sony Music Center APK
    dump = subprocess.check_output(
        [str(SDK_AAPT2), "dump", "resources", str(MC_APK)],
        text=True,
        errors="ignore",
    )
    lines = dump.splitlines()
    res_map = {}
    for i, line in enumerate(lines):
        m = re.search(r"resource 0x[0-9a-f]+ drawable/(a_device_image_[^\s]+)", line)
        if not m:
            continue
        name = m.group(1)
        for j in range(i + 1, min(i + 8, len(lines))):
            if "resource 0x" in lines[j]:
                break
            fm = re.search(r"\(file\) (res/[^\s]+)", lines[j])
            if fm and fm.group(1).endswith((".png", ".webp")):
                res_map[name] = fm.group(1)
                break

    models: dict[str, dict[str, str]] = {}
    written = 0
    total_bytes = 0

    def register(model_key: str, color_key: str, out_stem: str, webp_bytes: bytes):
        nonlocal written, total_bytes
        filename = f"{out_stem}.webp"
        (OUT_PC / filename).write_bytes(webp_bytes)
        models.setdefault(model_key, {})[color_key] = filename
        written += 1
        total_bytes += len(webp_bytes)

    with zipfile.ZipFile(MC_APK) as z:
        for res_name, inner_path in sorted(res_map.items()):
            short = res_name.removeprefix("a_device_image_")
            if short == "this_device":
                continue
            parts = short.rsplit("_", 1)
            if len(parts) == 2 and parts[1] in COLOR_SUFFIXES:
                base, color = parts[0], parts[1]
            else:
                base, color = short, "default"
            canonical = RENAME_BASE.get(base, base)
            stem = f"{canonical}_{color}" if color != "default" else canonical
            if canonical in models and color in models[canonical]:
                continue
            raw = z.read(inner_path)
            webp = process_image(raw)
            register(canonical, color, stem, webp)

    # 2. Add official transparent WH-1000XM6, WF-1000XM6, WF-1000XM5 renders from .reference/portraits
    portrait_extras = [
        ("wh_1000xm6", "black", "wh_1000xm6_black", "a.png"),
        ("wh_1000xm6", "silver", "wh_1000xm6_silver", "c.png"),
        ("wh_1000xm6", "gray", "wh_1000xm6_gray", "c.png"),
        ("wf_1000xm6", "black", "wf_1000xm6_black", "wf6a.png"),
        ("wf_1000xm6", "silver", "wf_1000xm6_silver", "wf6b.png"),
        ("wf_1000xm5", "black", "wf_1000xm5_black", "wf5spin.png"),
    ]
    for model_key, color_key, stem, src_name in portrait_extras:
        src = PORTRAITS_DIR / src_name
        if src.is_file():
            webp = process_image(src.read_bytes(), remove_white_bg=True)
            register(model_key, color_key, stem, webp)

    index = {
        "models": models,
        "aliases": ALIASES,
    }
    index_bytes = json.dumps(index, separators=(",", ":"), sort_keys=True).encode("utf-8")
    (OUT_PC / "index.json").write_bytes(index_bytes)
    total_bytes += len(index_bytes)

    # 3. Mirror directly to native/assets-android/devices
    if OUT_ANDROID.exists():
        shutil.rmtree(OUT_ANDROID)
    shutil.copytree(OUT_PC, OUT_ANDROID)

    print(
        f"Extracted {written} transparent Sony peripheral WebP renders across "
        f"{len(models)} models ({total_bytes / 1024 / 1024:.2f} MB total)."
    )


if __name__ == "__main__":
    main()
