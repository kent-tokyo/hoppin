#!/usr/bin/env python3
"""Check that spill regressions are caught, in a disposable checkout."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
AGG = "crates/hoppin-engine/src/blocking/aggregate.rs"
SPILL = "crates/hoppin-engine/src/spill.rs"
CASES = [
    (SPILL,
     '(Value::Float(x), Value::Float(y)) => float_cmp(*x, *y),',
     '(Value::Float(x), Value::Float(y)) => x.total_cmp(y),'),
    (SPILL,
     ') != Ordering::Greater =>\n                {',
     ') == Ordering::Less =>\n                {'),
    (AGG,
     '(State::Count(a), State::Count(b)) => *a += b,',
     '(State::Count(a), State::Count(b)) => *a = b,'),
    (AGG,
     '(State::Concat(a), State::Concat(b)) => a.extend(b),',
     '(State::Concat(a), State::Concat(_)) => a.truncate(1),'),
]
for relative, before, after in CASES:
    path = ROOT / relative
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after), encoding="utf-8")
        result = subprocess.run(
            ["formal/spill/run.sh"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source, encoding="utf-8")
    # A test that writes the cases may stop the run before the model does.
    if result.returncode == 0 or not any(w in result.stdout for w in ("mismatched", "panicked")):
        print(result.stdout)
        sys.exit(f"Mutation was not detected: {before}")
    print(f"Detected: {relative}: {before}", flush=True)
