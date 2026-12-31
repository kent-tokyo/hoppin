# Hoppin performance by release

Written by the `Performance history` workflow after each release, on a
GitHub-hosted Linux runner. Each release is timed in turns with the one
before it on the same machine, so **compare the change in brackets**; the
seconds of different releases come from different machines.

Seconds are the median, with the fastest and slowest run in brackets. Each
release is built with its own training run, and two builds of the same
source can differ by about 5%, so a change that small says nothing, and the
changes of several releases must not be added up.

## inspect utf-8

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.252 (0.247–0.260) | +1%, runs overlap (0.8.41) | 22 MiB |
| 0.8.41 | 2026-12-31 | 0.413 | +9% (0.8.40) | 22 MiB |
| 0.8.40 | 2026-12-31 | 0.344 | +7% (0.8.39) | 21 MiB |
| 0.8.39 | 2026-12-31 | 0.238 | -0% (0.8.38) | 21 MiB |
| 0.8.38 | 2026-12-31 | 0.364 | +1% (0.8.37) | 21 MiB |
| 0.8.37 | 2026-12-30 | 0.387 | +1% (0.8.36) | 21 MiB |

## inspect cp932

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.266 (0.252–0.328) | -1%, runs overlap (0.8.41) | 23 MiB |
| 0.8.41 | 2026-12-31 | 0.413 | +5% (0.8.40) | 22 MiB |
| 0.8.40 | 2026-12-31 | 0.410 | -1% (0.8.39) | 22 MiB |
| 0.8.39 | 2026-12-31 | 0.252 | -2% (0.8.38) | 22 MiB |
| 0.8.38 | 2026-12-31 | 0.371 | -2% (0.8.37) | 21 MiB |
| 0.8.37 | 2026-12-30 | 0.425 | +4% (0.8.36) | 22 MiB |

## convert utf-8 → utf-8

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.290 (0.170–0.291) | +0%, runs overlap (0.8.41) | 20 MiB |
| 0.8.41 | 2026-12-31 | 0.282 | +2% (0.8.40) | 20 MiB |
| 0.8.40 | 2026-12-31 | 0.542 | +3% (0.8.39) | 20 MiB |
| 0.8.39 | 2026-12-31 | 0.445 | +1% (0.8.38) | 20 MiB |
| 0.8.38 | 2026-12-31 | 0.272 | +3% (0.8.37) | 19 MiB |
| 0.8.37 | 2026-12-30 | 0.271 | +3% (0.8.36) | 20 MiB |

## convert cp932 → utf-8

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.288 (0.287–0.292) | -0%, runs overlap (0.8.41) | 20 MiB |
| 0.8.41 | 2026-12-31 | 0.307 | +10% (0.8.40) | 20 MiB |
| 0.8.40 | 2026-12-31 | 0.561 | +7% (0.8.39) | 20 MiB |
| 0.8.39 | 2026-12-31 | 0.460 | +6% (0.8.38) | 20 MiB |
| 0.8.38 | 2026-12-31 | 0.283 | +6% (0.8.37) | 20 MiB |
| 0.8.37 | 2026-12-30 | 0.252 | -13% (0.8.36) | 20 MiB |

## convert utf-8 → cp932

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.319 (0.287–0.334) | +0%, runs overlap (0.8.41) | 20 MiB |
| 0.8.41 | 2026-12-31 | 0.445 | -3% (0.8.40) | 20 MiB |
| 0.8.40 | 2026-12-31 | 0.672 | +6% (0.8.39) | 20 MiB |
| 0.8.39 | 2026-12-31 | 0.532 | +0% (0.8.38) | 20 MiB |
| 0.8.38 | 2026-12-31 | 0.448 | +2% (0.8.37) | 19 MiB |
| 0.8.37 | 2026-12-30 | 0.472 | -1% (0.8.36) | 20 MiB |

## convert xlsx → csv

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.483 (0.474–0.531) | -3%, runs overlap (0.8.41) | 19 MiB |
| 0.8.41 | 2026-12-31 | 0.731 | +1% (0.8.40) | 19 MiB |
| 0.8.40 | 2026-12-31 | 0.743 | +4% (0.8.39) | 19 MiB |
| 0.8.39 | 2026-12-31 | 0.618 | +5% (0.8.38) | 19 MiB |
| 0.8.38 | 2026-12-31 | 0.681 | +1% (0.8.37) | 18 MiB |
| 0.8.37 | 2026-12-30 | 0.723 | -2% (0.8.36) | 19 MiB |

## convert csv → xlsx

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.284 (0.281–0.287) | +0%, runs overlap (0.8.41) | 25 MiB |
| 0.8.41 | 2026-12-31 | 0.424 | +3% (0.8.40) | 24 MiB |
| 0.8.40 | 2026-12-31 | 0.433 | -0% (0.8.39) | 24 MiB |
| 0.8.39 | 2026-12-31 | 0.326 | +3% (0.8.38) | 24 MiB |
| 0.8.38 | 2026-12-31 | 0.404 | +1% (0.8.37) | 24 MiB |
| 0.8.37 | 2026-12-30 | 0.418 | -1% (0.8.36) | 24 MiB |

## run: SQLite → csv

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.619 (0.581–0.655) | +3%, runs overlap (0.8.41) | 38 MiB |
| 0.8.41 | 2026-12-31 | 0.753 | -3% (0.8.40) | 39 MiB |
| 0.8.40 | 2026-12-31 | 1.049 | +0% (0.8.39) | 37 MiB |
| 0.8.39 | 2026-12-31 | 0.880 | +1% (0.8.38) | 37 MiB |
| 0.8.38 | 2026-12-31 | 0.767 | +1% (0.8.37) | 37 MiB |
| 0.8.37 | 2026-12-30 | 0.771 | +3% (0.8.36) | 24 MiB |

## run: sort by two text columns, few values

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.712 (0.684–0.740) | +0%, runs overlap (0.8.41) | 242 MiB |
| 0.8.41 | 2026-12-31 | 0.834 | -40% (0.8.40) | 240 MiB |
| 0.8.40 | 2026-12-31 | 1.549 | -0% (0.8.39) | 316 MiB |
| 0.8.39 | 2026-12-31 | 1.474 | +3% (0.8.38) | 320 MiB |
| 0.8.38 | 2026-12-31 | 1.392 | -4% (0.8.37) | 317 MiB |
| 0.8.37 | 2026-12-30 | 1.294 | -2% (0.8.36) | 318 MiB |

## run: sort by two text columns, all different

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.727 (0.707–0.754) | +1%, runs overlap (0.8.41) | 224 MiB |
| 0.8.41 | 2026-12-31 | 0.883 | -30% (0.8.40) | 223 MiB |
| 0.8.40 | 2026-12-31 | 1.480 | +0% (0.8.39) | 328 MiB |
| 0.8.39 | 2026-12-31 | 1.383 | +2% (0.8.38) | 319 MiB |
| 0.8.38 | 2026-12-31 | 1.341 | -3% (0.8.37) | 315 MiB |
| 0.8.37 | 2026-12-30 | 1.253 | -6% (0.8.36) | 319 MiB |

## run: group by two columns

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.266 (0.254–0.275) | +1%, runs overlap (0.8.41) | 32 MiB |
| 0.8.41 | 2026-12-31 | 0.354 | +8% (0.8.40) | 31 MiB |
| 0.8.40 | 2026-12-31 | 0.330 | -0% (0.8.39) | 30 MiB |
| 0.8.39 | 2026-12-31 | 0.286 | +11% (0.8.38) | 31 MiB |
| 0.8.38 | 2026-12-31 | 0.352 | +7% (0.8.37) | 30 MiB |
| 0.8.37 | 2026-12-30 | 0.328 | -13% (0.8.36) | 31 MiB |

## run: filter and calculate

| Version | Date | Seconds | Change from the one before | Peak memory |
|---|---|---:|---:|---:|
| 0.8.42 | 2026-12-31 | 0.447 (0.441–0.458) | +1%, runs overlap (0.8.41) | 47 MiB |
| 0.8.41 | 2026-12-31 | 0.608 | +3% (0.8.40) | 47 MiB |
| 0.8.40 | 2026-12-31 | 0.813 | -1% (0.8.39) | 47 MiB |
| 0.8.39 | 2026-12-31 | 0.644 | -1% (0.8.38) | 48 MiB |
| 0.8.38 | 2026-12-31 | 0.585 | -1% (0.8.37) | 46 MiB |
| 0.8.37 | 2026-12-30 | 0.603 | -36% (0.8.36) | 37 MiB |
