#!/usr/bin/env python3
"""Refait crates/face/src/clips.bin à partir de BoopFace Embedded.

    git clone https://github.com/CX-ArtLab/BoopFace
    scripts/vendor-face.py BoopFace/embedded/lib/BoopFace/src

Garde seulement les expressions utilisées. Format, petit-boutiste : pour chaque
expression, dans l'ordre d'EXPRESSIONS, un u16 (nombre d'images) puis 20 i16 par
image, tels que BoopFace les définit.
"""
import re, struct, sys
from pathlib import Path

# Même ordre que l'énumération `Clip` de crates/face/src/lib.rs.
EXPRESSIONS = ["idle", "bored", "affirm", "success", "failure", "surprise", "love", "sleep", "wake", "wink", "think"]

source = Path(sys.argv[1])
engine = (source / "BoopFace.cpp").read_text()
names = re.findall(r'"([a-z-]+)"', re.search(r"NAMES\[\] = \{(.*?)\};", engine, re.S).group(1))
first_new, first_more = names.index("observe"), names.index("fly-left")

def clips(header, table):
    text = (source / header).read_text()
    arrays = {name: [int(v) for v in re.findall(r"-?\d+", body)]
              for name, body in re.findall(r"int16_t (\w+)\[\] = \{(.*?)\};", text, re.S)}
    body = re.search(table + r"\[[^\]]*\] = \{(.*?)\n\};", text, re.S).group(1)
    return [arrays[name] if name in arrays else [] for name in re.findall(r"\{\s*(\w+)\s*,", body)]

def padded(header, table, count):
    """Les expressions calculées par le moteur manquent en fin de table."""
    found = clips(header, table)
    return found + [[]] * (count - len(found))

every = (padded("BoopFaceWebMotion.h", "CLIPS", first_new)
         + padded("BoopFaceWebMotionNew.h", "NEW_CLIPS", first_more - first_new)
         + clips("BoopFaceWebMotionMore.h", "MORE_CLIPS"))
out = bytearray()
for name in EXPRESSIONS:
    values = every[names.index(name)]
    assert values and len(values) % 20 == 0, name
    out += struct.pack("<H", len(values) // 20) + struct.pack(f"<{len(values)}h", *values)
    print(f"{name:10} {len(values) // 20:4} images")
Path(__file__).resolve().parent.parent.joinpath("crates/face/src/clips.bin").write_bytes(out)
print(len(out), "octets")
