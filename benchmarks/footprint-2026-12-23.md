# Start-up, idle server and a 10 GB file: Hoppin 0.8.11, 2026-12-23

| What | Result | Roadmap target |
|---|---:|---:|
| Convert a 10.1 GB CSV file, CP932 → UTF-8 | 42.2 s, 14 MiB peak memory | at most 512 MB |
| Start of the command (`hoppin --version`) | 2.9 ms | at most 100 ms |
| Start of `hoppin serve` until the first page is delivered | 7 ms | at most 1 s |
| Memory of the idle server after 5 seconds | 21 MiB | at most 80 MB |

- Hoppin: tag `v0.8.11`, plain release build
- Machine: Linux cloud VM, 4 CPUs (Xeon 2.30 GHz), 16 GB
- Large file: 152,000,000 rows, 10,078,089,630 bytes of CP932 in,
  12,206,170,103 bytes of UTF-8 out; three runs of `hoppin convert` took
  38.0, 42.2 and 44.7 s, about 240 MB of input per second at the median. The
  SHA-256 of the output was checked against the same rows written as UTF-8.
  The memory is the highest of the three runs.
- Start-up: median of 20 runs. Server: median of five runs with an empty
  working folder.

All samples are in [the JSON record](footprint-2026-12-23.json).

## Limits

- The 10 GB file was not converted with any other program.
- The speed depends on the disk: input and output together are larger than the
  memory of the machine.
- The server was idle, with no run history, schedules or saved connections.
- The page is the first response of the server; the time a browser needs to
  draw it is not included.

## Repeat

Needs Linux and about 35 GB of free disk space.

```sh
python3 benchmarks/footprint.py --hoppin target/release/hoppin \
  --generator target/release/examples/gen_sales --output footprint.json
```
