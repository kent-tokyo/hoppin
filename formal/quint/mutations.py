"""Break the resume code in ways the replay must notice, one at a time."""

import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
RECOVERY = "crates/hoppin-engine/src/recovery.rs"
WRITER = "crates/hoppin-engine/src/db_step/writer.rs"
# What the replay prints when a state differs, and when a step is impossible.
DIVERGED = "Specification and implementation states diverge"

INCREMENTAL = "crates/hoppin-engine/src/incremental.rs"

# (replay, file, text, replacement)
CASES = [
    # The marker is saved in a transaction of its own, before the rows.
    ("recovery", WRITER, "            begin + 1,\n", "            begin,\n"),
    # A second marker replaces the first instead of being refused.
    ("recovery", WRITER, '"INSERT INTO hoppin_recovery_commits', '"INSERT OR REPLACE INTO hoppin_recovery_commits'),
    # ready.json is there before it is complete.
    ("recovery", RECOVERY, 'dir.join("ready.json.tmp")', 'dir.join("ready.json")'),
    # A resume takes a run that was not finished saving.
    ("recovery", RECOVERY, 'let bytes = std::fs::read(dir.join("ready.json"))',
     'let bytes = std::fs::read(dir.join("ready.json")).or_else(|_| std::fs::read(dir.join("ready.json.tmp")))'),
    # Every output shares one marker.
    ("recovery", RECOVERY, 'let marker = format!("{}:{index}", run.run_id);',
     'let marker = format!("{}:{}", run.run_id, index * 0);'),
    # Losing the race for an output is reported as a failure.
    ("recovery", RECOVERY, "            Err(error) => match committed_identity(url, marker) {",
     "            Err(error) => match Ok::<Option<String>, String>(None) {"),
    # The window does not reach back.
    ("atomic", INCREMENTAL, "lower_settings.lookback = lookback.clone();", "lower_settings.lookback = None;"),
    # A full page closes the window.
    ("atomic", INCREMENTAL, "rows.len() < batch_size", "rows.len() <= batch_size"),
    # Rows after the end of the window are read too.
    ("atomic", INCREMENTAL, 'predicates.push(format!("NOT ({condition})"));', "let _ = condition;"),
    # The position in memory does not follow the pages.
    ("atomic", INCREMENTAL, "        since = Some(mark);\n", "        since = None;\n"),
    # A saved page of a window looks like the start of one.
    ("atomic", INCREMENTAL, "active.start_only = false;", "active.start_only = true;"),
    # The start of a window looks like a page that was written.
    ("atomic", INCREMENTAL, "is_some_and(|window| window.start_only)", "is_some_and(|_| false)"),
]
for replay, relative, before, after in CASES:
    path = ROOT / relative
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        sys.exit(f"Missing or ambiguous mutation anchor: {relative}: {before}")
    try:
        path.write_text(source.replace(before, after), encoding="utf-8")
        result = subprocess.run(
            ["formal/quint/run.sh", "replay", replay],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
    finally:
        path.write_text(source, encoding="utf-8")
    if result.returncode == 0 or DIVERGED not in result.stdout:
        print(result.stdout)
        sys.exit(f"Mutation was not detected: {before}")
    print(f"Detected: {relative}: {before.strip()}", flush=True)
