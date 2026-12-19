#!/usr/bin/env python3
"""Measure and check one-group population/sample standard deviation.

Uses the sequence 0..n-1, whose variance has a closed-form solution. The input
and output live in a temporary directory and are removed after the run.
"""
import argparse
import csv
from decimal import Decimal, localcontext
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import statistics
import subprocess
import sys
import tempfile
import time

PIPELINE = '''format = 1
name = "standard deviation benchmark"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
header = true
[[steps]]
name = "aggregate"
type = "group-by"
aggregates = { n = "count()", population = "stddev(value)", sample = "stddev_sample(value)" }
[[steps]]
name = "output"
type = "csv-output"
file = "output.csv"
'''


def reference(rows):
    if rows < 2:
        raise ValueError("at least two rows are required")
    with localcontext() as context:
        context.prec = 50
        n = Decimal(rows)
        variance = (n * n - 1) / 12
        return float(variance.sqrt()), float((variance * n / (n - 1)).sqrt())


def timed_run(binary, pipeline, log):
    start = time.perf_counter()
    with log.open("wb") as stream:
        process = subprocess.Popen([str(binary), "run", str(pipeline)], stdout=stream, stderr=subprocess.STDOUT)
        _, status, usage = os.wait4(process.pid, 0)
        process.returncode = os.waitstatus_to_exitcode(status)
    elapsed = time.perf_counter() - start
    if process.returncode:
        raise RuntimeError(f"hoppin exited {process.returncode}: {log.read_text(errors='replace')[-3000:]}")
    # wait4 ru_maxrss is bytes on macOS, KiB on Linux.
    rss_bytes = usage.ru_maxrss if sys.platform == "darwin" else usage.ru_maxrss * 1024
    return elapsed, rss_bytes


def execute(binary, rows, runs, revision):
    if not sys.platform.startswith("linux") and sys.platform != "darwin":
        raise ValueError("per-process peak RSS requires macOS or Linux")
    expected_pop, expected_sample = reference(rows)
    if runs < 1:
        raise ValueError("runs must be positive")
    version = subprocess.run([str(binary), "--version"], check=True, capture_output=True,
                             text=True, encoding="utf-8").stdout.strip()
    with tempfile.TemporaryDirectory(prefix="hoppin-stddev-benchmark-") as temp:
        root = Path(temp)
        data = root / "input.csv"
        digest = hashlib.sha256()
        with data.open("wb") as output:
            header = b"value\n"
            output.write(header)
            digest.update(header)
            for start in range(0, rows, 10000):
                chunk = "".join(f"{i}\n" for i in range(start, min(start + 10000, rows))).encode()
                output.write(chunk)
                digest.update(chunk)
        pipeline = root / "pipeline.toml"
        pipeline.write_text(PIPELINE, encoding="utf-8")
        result_path = root / "output.csv"
        samples = []
        for iteration in range(runs + 1):
            result_path.unlink(missing_ok=True)
            elapsed, peak = timed_run(binary, pipeline, root / "run.log")
            with result_path.open(newline="", encoding="utf-8-sig") as stream:
                result = list(csv.DictReader(stream))
            if len(result) != 1 or int(result[0]["n"]) != rows:
                raise ValueError(f"unexpected row count: {result}")
            actual_pop, actual_sample = float(result[0]["population"]), float(result[0]["sample"])
            if not all(math.isfinite(value) for value in (actual_pop, actual_sample)):
                raise ValueError("non-finite standard deviation")
            if not math.isclose(actual_pop, expected_pop, rel_tol=1e-8, abs_tol=1e-10) or not math.isclose(actual_sample, expected_sample, rel_tol=1e-8, abs_tol=1e-10):
                raise ValueError(f"standard deviation mismatch: {result}")
            if iteration:
                samples.append({"seconds": elapsed, "peak_rss_bytes": peak, "population": actual_pop,
                                "sample": actual_sample, "population_abs_error": abs(actual_pop - expected_pop),
                                "sample_abs_error": abs(actual_sample - expected_sample)})
        return {"hoppin_revision": revision, "hoppin_version": version,
                "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
                "platform": platform.platform(), "machine": platform.machine(), "python": platform.python_version(),
                "rows": rows, "input_sha256": digest.hexdigest(), "warmups": 1, "runs": samples,
                "expected_population": expected_pop, "expected_sample": expected_sample,
                "median_seconds": statistics.median(s["seconds"] for s in samples),
                "median_peak_rss_bytes": statistics.median(s["peak_rss_bytes"] for s in samples),
                "relative_tolerance": 1e-8, "absolute_tolerance": 1e-10}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hoppin", type=Path, required=True)
    parser.add_argument("--revision", required=True, help="source commit used to build the binary")
    parser.add_argument("--rows", type=int, default=10_000_000)
    parser.add_argument("--runs", type=int, default=3, help="measured runs, after one warmup")
    parser.add_argument("--output", type=Path, required=True, help="new JSON output file")
    args = parser.parse_args()
    if args.output.exists():
        parser.error("output already exists")
    result = execute(args.hoppin.resolve(strict=True), args.rows, args.runs, args.revision)
    with args.output.open("x", encoding="utf-8") as output:
        json.dump(result, output, ensure_ascii=False, indent=2)
        output.write("\n")


if __name__ == "__main__":
    main()
