"""Generate branded Walkman obsidian/gold WiX MSI bitmaps and Windows .ico."""
from pathlib import Path
import struct
import zlib

root = Path(__file__).resolve().parents[1]
out = root / "installer" / "windows" / "media"
out.mkdir(parents=True, exist_ok=True)


def read_png_rgba(path: Path):
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    pos = 8
    w = h = bd = ct = 0
    idat = bytearray()
    while pos < len(data):
        ln, tag = struct.unpack(">I4s", data[pos : pos + 8])
        chunk = data[pos + 8 : pos + 8 + ln]
        pos += 12 + ln
        if tag == b"IHDR":
            w, h, bd, ct, _, _, _ = struct.unpack(">IIBBBBB", chunk)
        elif tag == b"IDAT":
            idat.extend(chunk)
        elif tag == b"IEND":
            break
    raw = zlib.decompress(bytes(idat))
    bpp = {6: 4, 2: 3, 4: 2, 0: 1}[ct]
    stride = w * bpp
    recon = bytearray(h * stride)
    src = 0
    for y in range(h):
        ftype = raw[src]
        src += 1
        row_start = y * stride
        for x in range(stride):
            v = raw[src]
            src += 1
            a = recon[row_start + x - bpp] if x >= bpp else 0
            b = recon[row_start - stride + x] if y > 0 else 0
            c = recon[row_start - stride + x - bpp] if (x >= bpp and y > 0) else 0
            if ftype == 1:
                v = (v + a) & 0xFF
            elif ftype == 2:
                v = (v + b) & 0xFF
            elif ftype == 3:
                v = (v + ((a + b) >> 1)) & 0xFF
            elif ftype == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                v = (v + pr) & 0xFF
            recon[row_start + x] = v
    rgba = bytearray(w * h * 4)
    for i in range(w * h):
        if bpp == 4:
            rgba[i * 4 : i * 4 + 4] = recon[i * 4 : i * 4 + 4]
        elif bpp == 3:
            rgba[i * 4 : i * 4 + 3] = recon[i * 3 : i * 3 + 3]
            rgba[i * 4 + 3] = 255
    return w, h, bytes(rgba)


def write_bmp24(path: Path, w: int, h: int, rgb: bytearray):
    row_pad = (4 - (w * 3) % 4) % 4
    img_size = (w * 3 + row_pad) * h
    header = struct.pack("<2sIHHI", b"BM", 54 + img_size, 0, 0, 54)
    dib = struct.pack("<IIIHHIIIIII", 40, w, h, 1, 24, 0, img_size, 2835, 2835, 0, 0)
    body = bytearray()
    for y in range(h - 1, -1, -1):
        base = y * w * 3
        for x in range(w):
            r, g, b = rgb[base + x * 3 : base + x * 3 + 3]
            body.extend((b, g, r))
        body.extend(b"\x00" * row_pad)
    path.write_bytes(header + dib + body)


def blit_mark(buf: bytearray, W: int, H: int, mw: int, mh: int, mrgba: bytes, cx: float, cy: float, tw: float):
    th = tw * mh / mw
    x0 = int(cx - tw * 0.5)
    y0 = int(cy - th * 0.5)
    for py in range(max(0, y0), min(H, int(y0 + th))):
        v = (py - y0) / th
        sy = min(mh - 1, int(v * mh))
        for px in range(max(0, x0), min(W, int(x0 + tw))):
            u = (px - x0) / tw
            sx = min(mw - 1, int(u * mw))
            i = (sy * mw + sx) * 4
            mr, mg, mb, ma = mrgba[i], mrgba[i + 1], mrgba[i + 2], mrgba[i + 3]
            if ma == 0:
                continue
            a = ma / 255.0
            j = (py * W + px) * 3
            buf[j] = int(buf[j] * (1 - a) + mr * a)
            buf[j + 1] = int(buf[j + 1] * (1 - a) + mg * a)
            buf[j + 2] = int(buf[j + 2] * (1 - a) + mb * a)


def paint_obsidian_stage(W: int, H: int, cx: float, cy: float, ring_r: float, mw: int, mh: int, mrgba: bytes, logo_w: float):
    buf = bytearray(W * H * 3)
    for y in range(H):
        for x in range(W):
            dx = (x - cx) / max(W, H)
            dy = (y - cy) / max(W, H)
            d2 = dx * dx + dy * dy
            glow = pow(2.71828, -d2 * 18.0) * 28.0
            r = min(255, int(7 + glow * 1.0))
            g = min(255, int(8 + glow * 0.78))
            b = min(255, int(11 + glow * 0.35))
            j = (y * W + x) * 3
            buf[j], buf[j + 1], buf[j + 2] = r, g, b
    # Glowing-dot Sound Pulse ring.
    pitch = 12
    for gy in range(6, H, pitch):
        for gx in range(6, W, pitch):
            dist = ((gx - cx) ** 2 + (gy - cy) ** 2) ** 0.5
            c1 = max(0.0, 1.0 - abs(dist - ring_r) / 26.0)
            c2 = max(0.0, 1.0 - abs(dist - ring_r * 0.65) / 22.0) * 0.45
            v = min(1.0, c1 * c1 + c2 * c2)
            if v < 0.04:
                continue
            rad = 1.0 + 1.8 * v
            for oy in range(-3, 4):
                for ox in range(-3, 4):
                    px, py = gx + ox, gy + oy
                    if 0 <= px < W and 0 <= py < H:
                        dd = (ox * ox + oy * oy) ** 0.5
                        a = max(0.0, 1.0 - dd / (rad + 1.6)) * v
                        if a > 0.01:
                            j = (py * W + px) * 3
                            buf[j] = min(255, int(buf[j] + 255 * a * 0.85))
                            buf[j + 1] = min(255, int(buf[j + 1] + 245 * a * 0.82))
                            buf[j + 2] = min(255, int(buf[j + 2] + 225 * a * 0.75))
    blit_mark(buf, W, H, mw, mh, mrgba, cx, cy, logo_w)
    return buf


mw, mh, mrgba = read_png_rgba(root / "native" / "assets" / "mark.png")
# WiX Standard Dialog (493x312) — left obsidian Walkman panel (164px) + clean right panel.
dlg = paint_obsidian_stage(493, 312, 82.0, 148.0, 66.0, mw, mh, mrgba, 92.0)
for y in range(312):
    for x in range(164, 493):
        j = (y * 493 + x) * 3
        dlg[j], dlg[j + 1], dlg[j + 2] = 248, 248, 248
    j = (y * 493 + 163) * 3
    dlg[j], dlg[j + 1], dlg[j + 2] = 195, 160, 92
write_bmp24(out / "dialog.bmp", 493, 312, dlg)

# WiX Standard Top Banner (493x58) — obsidian ribbon with Walkman emblem on right.
ban = paint_obsidian_stage(493, 58, 446.0, 29.0, 44.0, mw, mh, mrgba, 46.0)
for x in range(493):
    j = (57 * 493 + x) * 3
    ban[j], ban[j + 1], ban[j + 2] = 180, 145, 82
write_bmp24(out / "banner.bmp", 493, 58, ban)

# Build valid PNG-compressed Windows .ico from native/assets/icon.png.
icon_png = (root / "native" / "assets" / "icon.png").read_bytes()
iw, ih, _ = read_png_rgba(root / "native" / "assets" / "icon.png")
ico_hdr = struct.pack("<HHH", 0, 1, 1)
ico_entry = struct.pack(
    "<BBBBHHII",
    0 if iw >= 256 else iw,
    0 if ih >= 256 else ih,
    0,
    0,
    1,
    32,
    len(icon_png),
    6 + 16,
)
(out / "wm.ico").write_bytes(ico_hdr + ico_entry + icon_png)
print("Generated WiX media:", [p.name for p in out.iterdir()])
