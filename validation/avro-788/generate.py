import hashlib
import json
import zlib
from pathlib import Path


def encode_nonnegative(x):
    """Avro zigzag and varint encoding for the nonnegative values used here."""
    assert x >= 0
    x *= 2
    b = bytearray()
    while x >= 128:
        b.append(128 | (x & 127))
        x >>= 7
    return bytes(b) + bytes([x])


def string(s):
    b = s.encode()
    return encode_nonnegative(len(b)) + b


sync = bytes.fromhex("ce1e5d1234567890abcdef1234567890")
schema = '{"type":"record","name":"Row","fields":[{"name":"id","type":"int"}]}'
cases = {
    "control": [[1, 2], [3, 4]],
    "first": [[], [42]],
    "middle": [[1, 2], [], [3, 4]],
    "double": [[1], [], [], [2]],
    "last": [[1, 2], []],
    "only": [[]],
    "header": [],
    "bulk": [list(range(1, 101)), [], list(range(101, 301))],
}
manifest = {}
for codec in ["null", "deflate"]:
    for case, blocks in cases.items():
        data = (
            b"Obj\x01"
            + encode_nonnegative(2)
            + string("avro.schema")
            + string(schema)
            + string("avro.codec")
            + string(codec)
            + encode_nonnegative(0)
            + sync
        )
        for ids in blocks:
            payload = b"".join(map(encode_nonnegative, ids))
            if codec == "deflate":
                payload = zlib.compress(payload, wbits=-15)
            data += (
                encode_nonnegative(len(ids))
                + encode_nonnegative(len(payload))
                + payload
                + sync
            )
        name = codec + "_" + case
        Path(name + ".avro").write_bytes(data)
        manifest[name] = dict(
            ids=sum(blocks, []),
            counts=list(map(len, blocks)),
            sha256=hashlib.sha256(data).hexdigest(),
        )
Path("manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
