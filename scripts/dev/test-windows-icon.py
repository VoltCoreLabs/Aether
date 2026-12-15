"""Verify the icon group and exact generated PNG payloads in the Windows EXE."""
from pathlib import Path
import struct
import sys

exe = Path(sys.argv[1]).read_bytes()


def number(offset, fmt="<I"):
    return struct.unpack_from(fmt, exe, offset)[0]


pe = number(60)
sections = pe + 24 + number(pe + 20, "<H")
base = next(number(i + 20) for i in range(sections, sections + 40 * number(pe + 6, "<H"), 40)
            if exe[i:i + 8].rstrip(b"\0") == b".rsrc")


def entries(offset):
    count = sum(struct.unpack_from("<HH", exe, offset + 12))
    return {number(i): base + (number(i + 4) & 0x7fffffff)
            for i in range(offset + 16, offset + 16 + 8 * count, 8)}


resources = entries(base)
if not {3, 14} <= resources.keys():
    sys.exit("Missing RT_ICON or RT_GROUP_ICON")

ico = Path(sys.argv[2]).read_bytes()
sizes = set()
for i in range(6, 6 + 16 * struct.unpack_from("<H", ico, 4)[0], 16):
    size, offset = struct.unpack_from("<II", ico, i + 8)
    if ico[offset:offset + size] not in exe[base:]:
        sys.exit("Missing generated icon payload")
    sizes.add(ico[i] or 256)
if sizes != {16, 24, 32, 48, 64, 128, 256}:
    sys.exit(f"Unexpected sizes: {sizes}")
print("Embedded Windows icon:", sorted(sizes))
