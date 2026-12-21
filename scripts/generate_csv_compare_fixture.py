#!/usr/bin/env python3
"""Create reproducible CSV inputs for the large web comparison test."""

import argparse
from pathlib import Path


def generate(directory: Path, rows: int) -> None:
    if rows < 9:
        raise ValueError("rows must be at least 9")
    directory.mkdir(parents=True, exist_ok=False)
    missing = rows * 2 // 9
    changed = rows * 5 // 9
    with (directory / "before.csv").open("w", encoding="utf-8", newline="", buffering=1024 * 1024) as output:
        output.write("id,region,value\n")
        for index in range(rows):
            output.write(f"{index},r,x\n")
    with (directory / "after.csv").open("w", encoding="utf-8", newline="", buffering=1024 * 1024) as output:
        output.write("id,region,value\n")
        for index in range(rows - 1, -1, -1):
            if index == missing:
                continue
            output.write(f"{index},r,{'changed' if index == changed else 'x'}\n")
        output.write(f"{rows},r,x\n")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="new directory for before.csv and after.csv")
    parser.add_argument("--rows", type=int, default=10_000_000)
    args = parser.parse_args()
    generate(args.directory, args.rows)


if __name__ == "__main__":
    main()
