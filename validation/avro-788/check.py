"""Check a fresh run against the recorded behavior, including ID order."""

import csv
import hashlib
import json
import sys
from pathlib import Path

if not __debug__:
    raise SystemExit("Run without -O to enable assertions")
mode = sys.argv[1]
if mode not in ("before", "after"):
    raise SystemExit("Expected before or after")
manifest = json.loads(Path("manifest.json").read_text())
log = Path("run.txt").read_text().splitlines()
with Path(__file__).with_name("results.csv").open() as f:
    results = {row["case"]: row for row in csv.DictReader(f)}
assert len(results) == 16 and results.keys() == manifest.keys()
for case, spec in manifest.items():
    ids = spec["ids"]
    counts = spec["counts"]
    row = results[case]
    assert (
        None not in row
        and row["sha256"]
        and row["blocks"] == ("|".join(map(str, counts)) or "header")
    )
    assert len(ids) == int(row["expected"])
    assert (
        hashlib.sha256(Path(case + ".avro").read_bytes()).hexdigest() == spec["sha256"]
    )
    prefix = ids[: sum(counts[: counts.index(0)])] if 0 in counts else ids
    expected = prefix if mode == "before" else ids
    assert case + " hoppin Ok(())" in log, case
    with Path(case + ".csv").open(encoding="utf-8-sig") as f:
        reader = csv.reader(f)
        assert next(reader) == ["id"]
        actual = [int(value) for value, in reader]
    assert actual == expected and len(actual) == int(row["hoppin_" + mode]), case
    for ext, column in (("rust", "reader"), ("typed", "typed")):
        assert len(expected) == int(row[column + "_" + mode])
        assert json.loads(Path(case + "." + ext).read_text()) == expected, (case, ext)
    if mode == "after":
        assert case + " after_none None None" in log, case
print("Verified 16 cases for hoppin, Reader and into_deser_iter (" + mode + ")")
