#!/usr/bin/env python3
"""Writes the EBCDIC tables of fixed-width input from ICU's mapping files.

Download ibm-37_P100-1995.ucm, ibm-1047_P100-1995.ucm,
ibm-930_P120-1999.ucm and ibm-939_P120-1999.ucm from
icu4c/source/data/mappings of unicode-org/icu (Unicode License) and run:

    python3 scripts/ebcdic_tables.py <folder with the files>
"""
import pathlib
import re
import struct
import sys

PAGES = {
    "037": "ibm-37_P100-1995",
    "1047": "ibm-1047_P100-1995",
    "930": "ibm-930_P120-1999",
    "939": "ibm-939_P120-1999",
}
LINE = re.compile(r"<U([0-9A-F]{4})>\s+((?:\\x[0-9A-F]{2})+)\s+\|([03])")


def read(path):
    single, double = {}, {}
    for line in path.read_text().splitlines():
        m = LINE.match(line)
        if m:
            code = bytes.fromhex(m[2].replace("\\x", ""))
            table = single if len(code) == 1 else double
            table[int.from_bytes(code, "big")] = int(m[1], 16)
    return single, double


def main():
    source = pathlib.Path(sys.argv[1])
    out = pathlib.Path(__file__).parent.parent / "crates/hoppin-engine/src/formats/ebcdic"
    doubles = []
    for page, name in PAGES.items():
        single, double = read(source / f"{name}.ucm")
        # 0xFFFF: the byte has no character.
        data = b"".join(struct.pack(">H", single.get(i, 0xFFFF)) for i in range(256))
        (out / f"cp{page}.bin").write_bytes(data)
        if double:
            doubles.append(double)
    # The two Japanese pages share their double-byte characters.
    assert all(d == doubles[0] for d in doubles)
    data = b"".join(struct.pack(">HH", c, u) for c, u in sorted(doubles[0].items()))
    (out / "japanese_dbcs.bin").write_bytes(data)


if __name__ == "__main__":
    main()
