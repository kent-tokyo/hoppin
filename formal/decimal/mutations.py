#!/usr/bin/env python3
"""Check that decimal regressions are caught, in a disposable checkout."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
CORE = "crates/hoppin-core/src/sql/coerce.rs"
EXPR = "crates/hoppin-engine/src/expr.rs"
CASES = [
    (CORE,
     "let int = int.trim_start_matches('0');\n    let frac = frac.trim_end_matches('0');",
     "let int = int.trim_start_matches('0');\n    let frac = &frac[..frac.len().min(28)];"),
    (CORE,
     'if negative && !(int.is_empty() && frac.is_empty()) {',
     'if negative {'),
    (EXPR,
     '.then_with(|| fa.cmp(fb));',
     '.then_with(|| fa.len().cmp(&fb.len()));'),
    (EXPR,
     '(true, true) => mag.reverse(),',
     '(true, true) => mag,'),
]
for relative, before, after in CASES:
    path = ROOT / relative
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after), encoding="utf-8")
        result = subprocess.run(
            ["formal/decimal/run.sh"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source, encoding="utf-8")
    # A test that writes the cases may stop the run before the model does.
    if result.returncode == 0 or not any(w in result.stdout for w in ("mismatched", "panicked")):
        print(result.stdout)
        sys.exit(f"Mutation was not detected: {before}")
    print(f"Detected: {relative}: {before}", flush=True)
