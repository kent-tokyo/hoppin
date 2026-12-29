#!/usr/bin/env python3
"""Check that join regressions are caught, in a disposable checkout."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
JOIN = "crates/hoppin-engine/src/join/merge.rs"
CASES = [
    (JOIN,
     'let keep_left = matches!(how, JoinType::Left | JoinType::Full);',
     'let keep_left = matches!(how, JoinType::Left);'),
    (JOIN,
     '(*chunk, *at) = (0, 0);',
     '(*chunk, *at) = (0, 1);'),
]
for relative, before, after in CASES:
    path = ROOT / relative
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after), encoding="utf-8")
        result = subprocess.run(
            ["formal/join/run.sh"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source, encoding="utf-8")
    # A test that writes the cases may stop the run before the model does.
    if result.returncode == 0 or not any(w in result.stdout for w in ("mismatched", "panicked")):
        print(result.stdout)
        sys.exit(f"Mutation was not detected: {before}")
    print(f"Detected: {relative}: {before}", flush=True)
