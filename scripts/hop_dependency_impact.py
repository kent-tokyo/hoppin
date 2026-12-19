#!/usr/bin/env python3
"""Rank blocked Hop files by their resolved upstream workflow dependencies.

Input is the JSON from `hoppin hop analyze --json`. This is a graph impact
estimate, not proof that changing any one file makes an ancestor importable.
"""

import argparse
from collections import defaultdict, deque
import json
from pathlib import Path

READY = {"ready", "ready_with_warnings"}
STATUSES = READY | {"partial", "planned", "unsupported"}


def dependency_impact(report):
    files = {}
    for item in report["files"]:
        path = item["path"]
        if path in files:
            raise ValueError(f"duplicate analyzed path: {path}")
        if item["status"] not in STATUSES:
            raise ValueError(f"unknown status for {path}: {item['status']}")
        files[path] = item

    reverse = defaultdict(set)
    direct_blocked = defaultdict(set)
    unresolved = []
    for parent, item in files.items():
        for dep in item.get("dependencies", []):
            child = dep["path"]
            if child not in files:
                unresolved.append({"parent": parent, "path": child, "action": dep.get("action", "")})
                continue
            if files[child]["status"] not in READY:
                direct_blocked[parent].add(child)
                if item["status"] not in READY:
                    reverse[child].add(parent)

    ranked = []
    for candidate in sorted(reverse):
        visited = {candidate}
        queue = deque([candidate])
        in_cycle = False
        while queue:
            child = queue.popleft()
            for parent in sorted(reverse[child]):
                if parent == candidate:
                    in_cycle = True
                if parent not in visited:
                    visited.add(parent)
                    queue.append(parent)
        parents = sorted(visited - {candidate})
        if not parents and not in_cycle:
            continue
        # Other blocked direct children expose compound blockers. The analysis
        # may reveal only the first local failure, and unresolved references are
        # not necessarily present in the dependency graph at all.
        affected = []
        for parent in parents:
            item = files[parent]
            affected.append({
                "path": parent,
                "status": item["status"],
                "other_direct_blockers": sorted(direct_blocked[parent] - visited),
                "local_needs": item.get("needs", []),
                "local_notes": [n for n in item.get("status_notes", []) if not n.startswith("runs ")],
                "warnings": item.get("warnings", []),
            })
        item = files[candidate]
        ranked.append({
            "path": candidate,
            "status": item["status"],
            "in_cycle": in_cycle,
            "direct_parents": sorted(reverse[candidate] - {candidate}),
            "affected_parent_count": len(parents),
            "affected_parents": affected,
            "needs": item.get("needs", []),
            "notes": item.get("status_notes", []),
            "warnings": item.get("warnings", []),
        })
    ranked.sort(key=lambda entry: (-entry["affected_parent_count"], entry["path"]))
    unresolved.sort(key=lambda entry: (entry["parent"], entry["path"], entry["action"]))
    return {
        "scope": "resolved blocked workflow dependencies; affected counts are potential impact, not proven imports",
        "analyzed_files": len(files),
        "unreadable_files": len(report.get("unreadable", [])),
        "unresolved_graph_edges": unresolved,
        "candidates": ranked,
    }


def markdown(result):
    lines = ["# Hop dependency impact", "", result["scope"] + ".", "",
             f"Analyzed files: {result['analyzed_files']}; unreadable: {result['unreadable_files']}; "
             f"references to files outside this report: {len(result['unresolved_graph_edges'])}.", "",
             "Counts are unique blocked ancestor files. Other blockers, missing or variable-dependent "
             "references, cycles, and unreported later import failures can prevent recovery.", "",
             "| Blocked file | Status | In cycle | Potential affected ancestors | Direct parents |",
             "|---|---|---|---:|---:|"]
    for c in result["candidates"]:
        path = c["path"].replace("|", "\\|").replace("\n", " ")
        lines.append(f"| `{path}` | {c['status']} | {'yes' if c['in_cycle'] else 'no'} | {c['affected_parent_count']} | {len(c['direct_parents'])} |")
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path, help="hoppin hop analyze --json output")
    parser.add_argument("--output", type=Path, required=True, help="JSON result")
    parser.add_argument("--markdown", type=Path, help="optional Markdown ranking")
    args = parser.parse_args()
    result = dependency_impact(json.loads(args.report.read_text(encoding="utf-8")))
    args.output.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    if args.markdown:
        args.markdown.write_text(markdown(result), encoding="utf-8")


if __name__ == "__main__":
    main()
