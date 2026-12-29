#!/usr/bin/env python3
"""Check that key regressions are caught, in a disposable checkout."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
SORT = "crates/hoppin-engine/src/blocking/sort.rs"
CASES = [
    (SORT, "if t.contains('\\u{1f}') {", "if false {"),
    (SORT, "s.push('t');", "s.push('n');"),
    (SORT, "s.push('\\u{1f}');\n", "\n"),
]
for relative, before, after in CASES:
    path = ROOT / relative
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after), encoding="utf-8")
        result = subprocess.run(
            ["formal/keys/run.sh"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source, encoding="utf-8")
    # The unit test beside the cases may stop the run first.
    if result.returncode == 0 or not any(w in result.stdout for w in ("mismatched", "panicked")):
        print(result.stdout)
        sys.exit(f"Mutation was not detected: {before}")
    print(f"Detected: {relative}: {before}", flush=True)
