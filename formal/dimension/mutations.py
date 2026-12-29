#!/usr/bin/env python3
"""Check that dimension regressions are caught, in a disposable checkout."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
DIM = "crates/hoppin-engine/src/dimension.rs"
CASES = [
    (DIM,
     'if versioned && !in_order(&cur.from, &date, &end) {',
     'if versioned && date.is_empty() {'),
    (DIM,
     'cur.to = date.clone();',
     'cur.to = end.clone();'),
    (DIM,
     'v.from.as_str() <= date.as_str() && date.as_str() < v.to.as_str()',
     'v.from.as_str() <= date.as_str() && date.as_str() <= v.to.as_str()'),
]
for relative, before, after in CASES:
    path = ROOT / relative
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after), encoding="utf-8")
        result = subprocess.run(
            ["formal/dimension/run.sh"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source, encoding="utf-8")
    # A test that writes the cases may stop the run before the model does.
    if result.returncode == 0 or not any(w in result.stdout for w in ("mismatched", "panicked")):
        print(result.stdout)
        sys.exit(f"Mutation was not detected: {before}")
    print(f"Detected: {relative}: {before}", flush=True)
