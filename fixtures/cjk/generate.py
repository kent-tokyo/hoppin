"""Regenerate the encoded fixtures from the UTF-8 sources.

Uses Python's own codecs, so the fixtures are an independent check of
Hoppin's decoders. Run: python3 fixtures/cjk/generate.py
"""
import pathlib

HERE = pathlib.Path(__file__).parent
TARGETS = {
    "ja.csv": ["cp932", "utf-8-sig", "utf-16-le"],
    "ja-eucjp.csv": ["euc_jp"],
    "zh-hans.csv": ["gb18030", "utf-8-sig"],
    "zh-hant.csv": ["big5"],
    "ko.csv": ["cp949", "utf-16-be"],
}
NAMES = {"utf-8-sig": "utf-8-bom", "utf-16-le": "utf-16le", "utf-16-be": "utf-16be",
         "euc_jp": "euc-jp"}

for src, codecs in TARGETS.items():
    text = (HERE / src).read_text(encoding="utf-8")
    stem = src[: -len(".csv")]
    for codec in codecs:
        data = text.encode(codec)
        if codec == "utf-16-le":
            data = b"\xff\xfe" + data
        if codec == "utf-16-be":
            data = b"\xfe\xff" + data
        out = HERE / "encoded" / f"{stem}.{NAMES.get(codec, codec)}.csv"
        out.parent.mkdir(exist_ok=True)
        out.write_bytes(data)
        print(out.relative_to(HERE))
