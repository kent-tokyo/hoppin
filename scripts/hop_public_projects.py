#!/usr/bin/env python3
"""Measure how many real Apache Hop projects Hoppin can import.

    hop_public_projects.py DIR --hoppin PATH [--list repos.txt]
        [--exclude HOP_SOURCE_DIR] [--json report.json]

Every folder directly under DIR is one project. With --list, the listed
public repositories ("owner/name [commit]" per line) are fetched into DIR
first: only .hpl, .hwf and .json files, without symlinks. They are other
people's files; nothing in them is run.

The report says how much imports, why the rest does not, and which reasons
to fix first to complete the most projects. --exclude removes files that are
copies of Hop's own samples and tests.
"""

import argparse
import collections
import hashlib
import json
import os
import re
import subprocess
import sys

REPO = re.compile(r"^[A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9_][A-Za-z0-9_.-]*$")
SHA = re.compile(r"^[0-9a-f]{40}$")

# The first pattern that matches a reason names its cause.
CAUSES = [
    ("not planned (SSH, Git, engine internals)",
     r"^(SSH|Git\w*|PipelineLogging|WorkflowLogging|ExecInfo\w*|Janino|UserDefinedJavaClass)\b"),
    ("script to rewrite", r"ScriptValueMod|JavaScript|Formula|\bfunction \w*\(\)"),
    ("incomplete in the Hop file",
     r"is empty|does not exist|is not connected|needs the same number|no rows reach"),
    ("converted definition is rejected", r"cannot be read|not a valid definition"),
    ("transform or action Hoppin lacks", r"^[A-Za-z0-9_ .-]+$"),
    ("setting Hoppin does not support yet", r""),
]


def digest(path):
    with open(path, "rb") as file:
        return hashlib.sha256(re.sub(rb"\s+", b"", file.read())).hexdigest()


def hop_files(root):
    for folder, _, names in os.walk(root):
        for name in names:
            path = os.path.join(folder, name)
            if name.endswith((".hpl", ".hwf")) and not os.path.islink(path):
                yield path


def fetch(listing, root):
    env = dict(os.environ, GIT_LFS_SKIP_SMUDGE="1", GIT_TERMINAL_PROMPT="0")
    os.makedirs(root, exist_ok=True)
    with open(listing, encoding="utf-8") as file:
        lines = [line.split() for line in file if line.strip() and line[0] != "#"]
    for words in lines:
        repo, commit = words[0], words[1] if len(words) > 1 else "HEAD"
        if not REPO.match(repo) or not (commit == "HEAD" or SHA.match(commit)):
            sys.exit(f"not a repository line: {' '.join(words)}")
        target = os.path.join(root, repo.replace("/", "__"))
        if os.path.isdir(target):
            continue
        git = ["git", "-C", target, "-c", "core.symlinks=false"]
        steps = [
            ["git", "init", "-q", target],
            git + ["remote", "add", "origin", f"https://github.com/{repo}"],
            git + ["sparse-checkout", "set", "--no-cone", "*.hpl", "*.hwf", "*.json"],
            git + ["fetch", "-q", "--depth", "1", "--filter=blob:limit=200k", "origin", commit],
            git + ["checkout", "-q", "FETCH_HEAD"],
        ]
        for step in steps:
            try:
                done = subprocess.run(step, env=env, timeout=120, stdin=subprocess.DEVNULL,
                                      capture_output=True).returncode == 0
            except subprocess.TimeoutExpired:
                done = False
            if not done:
                print(f"could not fetch {repo}", file=sys.stderr)
                break


def reasons(entry):
    """What keeps a file from importing by itself, with names taken out.

    Empty for a file that only waits for the files it runs.
    """
    texts = list(entry.get("needs") or [])
    for note in entry.get("status_notes") or []:
        if note.startswith("cannot import:"):
            # The lines after it show how to write the missing part.
            texts.append(note.removeprefix("cannot import:").strip())
            break
        if not note.startswith("runs ") and note != "cannot import yet:":
            texts.append(note)
    found = set()
    for text in texts:
        if text.startswith("rewrite or not"):
            parts = re.split(r", (?=[^,()]*\()", text)
        else:
            parts = [text]
        for part in parts:
            part = part.replace("rewrite or not planned: ", "")
            typed = re.search(r"\(([A-Za-z0-9_ .-]+)\)(.*)", part)
            if part.startswith("no rows reach"):
                found.add("no rows reach a step (no hop leads to it)")
            elif typed:
                detail = re.sub(r'`[^`]*`|"[^"]*"', "_", typed[2])[:70].rstrip(": ")
                found.add(f"{typed[1]}{detail}")
            else:
                found.add(re.sub(r'`[^`]*`|"[^"]*"', "_", part)[:70])
    return found


def cause(reason):
    return next(name for name, pattern in CAUSES if re.search(pattern, reason))


def analyze(hoppin, root, excluded):
    """Unique files: (project, ready, clean, reasons)."""
    seen, rows = set(), []
    for project in sorted(os.listdir(root)):
        folder = os.path.join(root, project)
        if not os.path.isdir(folder) or os.path.islink(folder):
            continue
        try:
            output = subprocess.run([hoppin, "hop", "analyze", folder, "--json"],
                                    capture_output=True, timeout=300).stdout
            files = json.loads(output)["files"]
        except (subprocess.TimeoutExpired, ValueError, KeyError):
            print(f"could not analyze {project}", file=sys.stderr)
            continue
        for entry in files:
            path = entry["path"]
            if not os.path.isabs(path):
                path = os.path.join(folder, path)
            if not os.path.isfile(path) or os.path.islink(path):
                continue
            key = digest(path)
            if key in excluded or key in seen:
                continue
            seen.add(key)
            ready = entry["status"].startswith("ready")
            rows.append((project, ready, entry["status"] == "ready",
                         set() if ready else reasons(entry)))
    return rows


def report(rows, smallest=3):
    projects = collections.defaultdict(list)
    for project, ready, _, why in rows:
        projects[project].append(why)
    sized = {name: files for name, files in projects.items() if len(files) >= smallest}
    need = {name: set().union(*files) for name, files in sized.items()}
    complete = {name for name in sized if all(row[1] for row in rows if row[0] == name)}
    full = len(complete)

    files, within, alone = (collections.Counter() for _ in range(3))
    by_cause = collections.Counter()
    for _, ready, _, why in rows:
        if ready:
            continue
        files.update(why)
        by_cause.update({cause(reason) for reason in why})
    for why in need.values():
        within.update(why)
        if len(why) == 1:
            alone.update(why)

    # Add the cheapest set of missing reasons that completes projects.
    have, done, path = set(), {n for n, why in need.items() if not why} | complete, []
    while len(done) < len(need):
        options = {frozenset(why - have) for name, why in need.items() if name not in done}

        def worth(extra):
            new = sum(name not in done and why <= have | extra for name, why in need.items())
            return new / len(extra), -len(extra), sorted(extra)

        best = max(options, key=worth)
        have |= best
        done |= {name for name, why in need.items() if why <= have}
        path.append({"reasons_fixed": len(have), "full_projects": len(done),
                     "add": sorted(best)})

    ready = sum(row[1] for row in rows)
    return {
        "files": len(rows),
        "importable": ready,
        "without_warnings": sum(row[2] for row in rows),
        "projects": len(sized),
        "full_projects": full,
        "causes": by_cause.most_common(),
        "reasons": [
            {"reason": reason, "cause": cause(reason), "files": count,
             "projects": within[reason], "completes_alone": alone[reason]}
            for reason, count in sorted(
                files.items(), key=lambda r: (-alone[r[0]], -r[1], r[0]))
        ],
        "path": path,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("root")
    parser.add_argument("--hoppin", required=True)
    parser.add_argument("--list")
    parser.add_argument("--exclude", action="append", default=[])
    parser.add_argument("--json")
    args = parser.parse_args()
    if args.list:
        fetch(args.list, args.root)
    excluded = {digest(path) for root in args.exclude for path in hop_files(root)}
    rows = analyze(os.path.abspath(args.hoppin), os.path.abspath(args.root), excluded)
    if not rows:
        sys.exit("no Hop files found")
    result = report(rows)
    if args.json:
        with open(args.json, "w", encoding="utf-8") as file:
            json.dump(result, file, indent=1, ensure_ascii=False)
    share = lambda n: f"{n} ({100 * n / result['files']:.1f}%)"
    print(f"unique files      {result['files']}")
    print(f"importable        {share(result['importable'])}")
    print(f"without warnings  {share(result['without_warnings'])}")
    print(f"full projects     {result['full_projects']} of {result['projects']} (3 files or more)")
    print("\nfiles blocked, by cause (a file can have several)")
    for name, count in result["causes"]:
        print(f"  {count:5}  {name}")
    print("\nreasons: projects completed by it alone / projects / files")
    for r in result["reasons"][:25]:
        print(f"  {r['completes_alone']:3} {r['projects']:3} {r['files']:4}  {r['reason']}")
    print("\nreasons to fix -> full projects")
    for target in (32, 35, 40, 50):
        step = next((s for s in result["path"] if s["full_projects"] >= target), None)
        if step:
            print(f"  {step['reasons_fixed']:4} -> {step['full_projects']}")


if __name__ == "__main__":
    main()
