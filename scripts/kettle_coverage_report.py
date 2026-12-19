#!/usr/bin/env python3
"""Save a reproducible Pentaho trial-conversion report and file manifest."""

import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import subprocess

STATUSES = {"importable", "importable_with_notes", "not_importable", "unreadable"}


def generate(binary, corpus, corpus_revision, hoppin_revision):
    corpus = corpus.resolve(strict=True)
    if not corpus.is_dir():
        raise ValueError("corpus must be a directory")
    result = subprocess.run([str(binary.resolve(strict=True)), "kettle", "analyze", "--json", str(corpus)],
                            check=True, capture_output=True, text=True, encoding="utf-8")
    report = json.loads(result.stdout)
    files = report["files"]
    paths = set()
    counts = Counter()
    manifest = []
    for item in files:
        name = item["path"]
        if name in paths:
            raise ValueError(f"duplicate path: {name}")
        paths.add(name)
        relative = Path(name)
        if relative.is_absolute() or ".." in relative.parts:
            raise ValueError(f"unsafe path: {name}")
        path = (corpus / relative).resolve(strict=True)
        if not path.is_relative_to(corpus) or not path.is_file():
            raise ValueError(f"file is outside corpus: {name}")
        if path.suffix.lower() not in {".ktr", ".kjb"}:
            raise ValueError(f"unexpected file type: {name}")
        status = item["status"]
        if status not in STATUSES:
            raise ValueError(f"unknown status for {name}: {status}")
        counts[status] += 1
        digest = hashlib.sha256()
        try:
            with path.open("rb") as source:
                for chunk in iter(lambda: source.read(1024 * 1024), b""):
                    digest.update(chunk)
            checksum = digest.hexdigest()
        except OSError:
            if status != "unreadable":
                raise
            checksum = None
        manifest.append({"path": name, "sha256": checksum, "status": status})
    expected = set()
    for root, _, names in os.walk(corpus, followlinks=False):
        for name in names:
            path = Path(root) / name
            if not path.is_symlink() and path.is_file() and path.suffix.lower() in {".ktr", ".kjb"}:
                expected.add(str(path.relative_to(corpus)))
    if paths != expected:
        raise ValueError(f"analyzed file list differs from corpus: missing={sorted(expected - paths)}, extra={sorted(paths - expected)}")
    total = len(files)
    parsed = total - counts["unreadable"]
    ready = counts["importable"] + counts["importable_with_notes"]
    summary = {
        "assessment": "trial_conversion_not_execution",
        "hoppin_revision": hoppin_revision,
        "corpus_revision": corpus_revision,
        "total_files": total,
        "parsed_files": parsed,
        "counts": {name: counts[name] for name in sorted(STATUSES)},
        "importable_all_rate": ready / total if total else None,
        "importable_parsed_rate": ready / parsed if parsed else None,
        "warning_free_all_rate": counts["importable"] / total if total else None,
    }
    return report, sorted(manifest, key=lambda item: item["path"]), summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hoppin", type=Path, required=True)
    parser.add_argument("--corpus", type=Path, required=True)
    parser.add_argument("--corpus-revision", required=True)
    parser.add_argument("--hoppin-revision", required=True)
    parser.add_argument("--output", type=Path, required=True, help="new output directory")
    args = parser.parse_args()
    report, manifest, summary = generate(args.hoppin, args.corpus, args.corpus_revision, args.hoppin_revision)
    args.output.mkdir(parents=True, exist_ok=False)
    for name, value in (("report.json", report), ("manifest.json", manifest), ("summary.json", summary)):
        (args.output / name).write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    lines = ["# Pentaho trial-conversion coverage", "", "This records import planning, not output equivalence.", "",
             f"Hoppin: `{summary['hoppin_revision']}`; corpus: `{summary['corpus_revision']}`.", "",
             f"Files: {summary['total_files']}; parsed: {summary['parsed_files']}; "
             f"importable: {summary['counts']['importable'] + summary['counts']['importable_with_notes']}.", "",
             "| Status | Files |", "|---|---:|"]
    for name, count in summary["counts"].items():
        lines.append(f"| {name} | {count} |")
    lines += ["", "Rates and per-file hashes are recorded in summary.json and manifest.json."]
    (args.output / "summary.md").write_text("\n".join(lines) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
