# Typed CSV round trip: 10 million rows

Measured on 2026-12-20 in Japan, on Apple M4 / 16 GiB, macOS 27.2.1 arm64 and Python 3.13.6. The optimized executable reports `hoppin 0.8.4` and was built from commit `a26b7789fede70b5a8e7452adb0542de43262ba2`; it is not a published 0.8.5 release. Its binary SHA-256 matches the executable used for the separate standard-deviation benchmark. Other applications were running.

Each input row contains an ID starting at 9,007,199,254,740,993, a Japanese region and a signed integer amount. Hoppin reads UTF-8 CSV, casts the ID and amount to integer, and writes CSV. There is one warmup and three measured runs, each in a fresh process. The wall time includes startup, reading, conversion and writing; generation and verification are outside the timed interval. Peak RSS is per process from `wait4` and does not include the OS file cache.

| Measure | Result |
|---|---:|
| Rows per run | 10,000,000 |
| Input bytes | 291,418,552 |
| Median wall time | 2.659 s |
| Median peak RSS | 12.95 MiB |
| Output byte length and SHA-256 | Equal to input on all four runs |

The source and output hashes, binary hash, exact times and memory measurements are in [the JSON record](csv-roundtrip-10m-2026-12-20.json). Matching all bytes verifies this dataset's values and order, including the IDs beyond 2^53; it does not establish correctness for other data or general performance. This is not a comparison against the 0.8.3 Python collection benchmark or a Snowflake benchmark.

To repeat with a selected local binary and an existing scratch directory:

```sh
python3 benchmarks/csv_roundtrip_10m.py \
  --binary /path/to/hoppin --revision COMMIT \
  --work-dir /path/to/scratch --output /path/to/new-results.json
```

The executable must be built separately. `--revision` is supplied by the operator and is not independently verified by the script. The temporary input and output are removed after the run; the output JSON must not already exist. On macOS and Linux `wait4` supplies per-process peak RSS. Check available disk space before running; the script checks an estimated margin, but other processes can consume space concurrently.
