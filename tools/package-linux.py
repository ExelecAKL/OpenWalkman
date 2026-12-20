"""Verify the ELF entry point and package a native Linux build with its assets."""
import argparse
import os
from pathlib import Path
import struct
import tarfile

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("binary", type=Path)
args = parser.parse_args()
binary = args.binary.resolve()
data = binary.read_bytes()
if data[:6] != b"\x7fELF\x02\x01":
    raise RuntimeError("Expected a little-endian ELF64 executable")
machine, = struct.unpack_from("<H", data, 18)
entry, phoff, shoff = struct.unpack_from("<QQQ", data, 24)
phsize, nph, shsize, nsh, ndx = struct.unpack_from("<5H", data, 54)
segments = [struct.unpack_from("<II6Q",data,phoff + i * phsize) for i in range(nph)]
assert machine == 62 and entry != 0
assert any(kind == 1 and flags & 1 and va <= entry < va + size
           for kind, flags, _, va, _, size, _, _ in segments)
for kind, _, off, _, _, size, _, _ in segments:
    if kind == 3:
        interpreter = data[off:off + size].rstrip(b"\0").decode()
        print("ELF loader", interpreter)
        assert interpreter == "/lib64/ld-linux-x86-64.so.2"
        break
else:
    raise ValueError("ELF interpreter missing")

sections = [struct.unpack_from("<II4QII2Q",data,shoff + i * shsize) for i in range(nsh)]
dynamic = next(section for section in sections if section[1] == 6)
names = sections[dynamic[6]][4]
deps = []
for p in range(dynamic[4], dynamic[4] + dynamic[5], dynamic[9]):
    tag, value = struct.unpack_from("<QQ", data, p)
    if tag == 1:
        deps.append(data[names+value:data.index(b"\0",names+value)].decode())
print("ELF dependencies", deps)
assert "libasound.so.2" in deps and "libc.so.6" in deps
assert all("/" not in name and "\\" not in name for name in deps)

dest = root / "dist/WM-Music-Linux-x64.tar.gz"
dest.parent.mkdir(exist_ok=True)
def permissions(member):
    member.mode = 0o755 if member.isdir() or member.name.endswith("/wm-native") else 0o644
    member.uid = member.gid = 0
    member.uname = member.gname = ""
    return member

with tarfile.open(dest, "w:gz", compresslevel=2) as package:
    for src in [binary, root / "native/assets", root / "README.md", root / "docs"]:
        package.add(src, arcname="WM Music/" + src.name, filter=permissions)
with tarfile.open(dest) as archive:
    assert archive.extractfile("WM Music/wm-native").read() == data
    assert archive.getmember("WM Music/wm-native").mode & 0o111
    assert archive.getmember("WM Music/assets/fonts/SSTRg.TTF").size > 0
print("Packaged", dest, os.stat(dest).st_size)
