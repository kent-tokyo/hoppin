#!/usr/bin/env python3
"""Runs one pipeline again and again in `hoppin serve` and watches its memory.

    python3 scripts/soak.py target/release/hoppin --minutes 10

Linux only (memory is read from /proc). Exit status 1 when a run fails or the
memory keeps growing: the median of the last quarter of the samples is more
than --allow-mib above the median of the second quarter (the first quarter is
the warm-up). Every sample goes to --csv.
"""

import argparse
import json
import socket
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

PIPELINE = """
name = "soak"
[[steps]]
name = "read"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "keep"
type = "filter"
condition = "amount > 10"
[[steps]]
name = "order"
type = "sort"
columns = ["name", "id"]
[[steps]]
name = "write"
type = "csv-output"
file = "out.csv"
"""


def memory_mib(pid):
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith("VmRSS:"):
            return int(line.split()[1]) / 1024
    raise RuntimeError("hoppin serve has stopped")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("hoppin")
    parser.add_argument("--minutes", type=float, default=10)
    parser.add_argument("--rows", type=int, default=100_000)
    parser.add_argument("--allow-mib", type=float, default=30)
    parser.add_argument("--csv", default="soak.csv")
    args = parser.parse_args()

    binary = str(Path(args.hoppin).resolve())
    with tempfile.TemporaryDirectory() as folder:
        rows = (f"{i},名前{i % 997},{i % 1000}\n" for i in range(args.rows))
        Path(folder, "in.csv").write_text("id,name,amount\n" + "".join(rows), "utf-8")
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        server = subprocess.Popen(
            [binary, "serve", "--port", str(port), "--folder", folder,
             "--no-auth", "--no-history", "--no-keychain", "--no-ai"],
            stdout=subprocess.DEVNULL,
        )
        try:
            return soak(args, f"http://127.0.0.1:{port}", server.pid)
        finally:
            server.terminate()
            server.wait()


def soak(args, base, pid):
    def call(path, body=None, kind="application/json"):
        request = urllib.request.Request(base + path, body, {"Content-Type": kind})
        with urllib.request.urlopen(request, timeout=60) as answer:
            return json.load(answer)

    for attempt in range(100):
        try:
            parsed = call("/api/pipeline/parse", PIPELINE.encode(), "text/plain")
            break
        except OSError:
            if attempt == 99:
                raise
            time.sleep(0.1)
    if not parsed.get("pipeline"):
        sys.exit(f"the pipeline was not read: {parsed}")
    body = json.dumps({"pipeline": parsed["pipeline"]}).encode()

    start = time.monotonic()
    samples = []
    while time.monotonic() - start < args.minutes * 60 or len(samples) < 8:
        run = call("/api/pipeline/run", body)["id"]
        while not (status := call(f"/api/pipeline/run/{run}"))["done"]:
            time.sleep(0.05)
        answer = status["answer"]
        if answer["problem"] or not answer["written"]:
            sys.exit(f"run {len(samples) + 1} did not succeed: {answer}")
        samples.append((time.monotonic() - start, memory_mib(pid)))

    Path(args.csv).write_text(
        "seconds,rss_mib\n" + "".join(f"{t:.1f},{m:.1f}\n" for t, m in samples)
    )
    quarter = len(samples) // 4
    early = statistics.median(m for _, m in samples[quarter : 2 * quarter])
    late = statistics.median(m for _, m in samples[-quarter:])
    print(f"{len(samples)} runs, memory {early:.1f} MiB then {late:.1f} MiB")
    if late - early > args.allow_mib:
        print(f"memory grew by more than {args.allow_mib} MiB", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
