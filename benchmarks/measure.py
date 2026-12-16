"""Run a command; print wall time (s) and peak memory (MB) of the child.

Portable between macOS and Linux (no GNU time needed).
Usage: python3 benchmarks/measure.py CMD ARGS...
"""
import resource
import subprocess
import sys
import time

start = time.perf_counter()
proc = subprocess.run(sys.argv[1:], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
elapsed = time.perf_counter() - start
peak = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
peak_mb = peak / 1048576 if sys.platform == "darwin" else peak / 1024
print(f"{elapsed:.2f} s\t{peak_mb:.1f} MB\t{proc.returncode}")
