#!/usr/bin/env python3
"""Check that gate regressions are caught, in a disposable checkout."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
GATE = "crates/hoppin-engine/src/reliability/gate.rs"
CASES = [
    (GATE,
     'state.min.is_some_and(|x| value < x) || state.max.is_some_and(|x| value > x);',
     'state.min.is_some_and(|x| value <= x) || state.max.is_some_and(|x| value > x);'),
    (GATE,
     'state.value / Decimal::from(self.rows)',
     '(state.value / Decimal::from(self.rows)).round_dp(4)'),
]
for relative, before, after in CASES:
    path = ROOT / relative
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after), encoding="utf-8")
        result = subprocess.run(
            ["formal/gate/run.sh"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source, encoding="utf-8")
    # A test that writes the cases may stop the run before the model does.
    if result.returncode == 0 or not any(w in result.stdout for w in ("mismatched", "panicked")):
        print(result.stdout)
        sys.exit(f"Mutation was not detected: {before}")
    print(f"Detected: {relative}: {before}", flush=True)
