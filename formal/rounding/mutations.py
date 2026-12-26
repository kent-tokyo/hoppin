#!/usr/bin/env python3
"""Check that rounding regressions are caught, in a disposable checkout."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
FUNCS = "crates/hoppin-engine/src/funcs.rs"
CASES = [
    (FUNCS, "MidpointAwayFromZero => over >= half,", "MidpointAwayFromZero => over > half,"),
    (FUNCS, "MidpointTowardZero => over > half,", "MidpointTowardZero => over >= half,"),
    (FUNCS, "AwayFromZero => !rest.is_zero(),", "AwayFromZero => over > half,"),
    (FUNCS, "true if d.is_sign_negative() => toward_zero.checked_sub(f),", "true if d.is_sign_negative() => toward_zero.checked_add(f),"),
]
for relative, before, after in CASES:
    path = ROOT / relative
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after), encoding="utf-8")
        result = subprocess.run(
            ["formal/rounding/run.sh"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source, encoding="utf-8")
    if result.returncode == 0 or "mismatched" not in result.stdout:
        print(result.stdout)
        sys.exit(f"Mutation was not detected: {before}")
    print(f"Detected: {relative}: {before}", flush=True)
