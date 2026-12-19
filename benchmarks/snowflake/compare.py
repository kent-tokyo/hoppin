#!/usr/bin/env python3
"""Run alternating benchmark commands and verify the result of every run.

The JSON configuration contains `input`, and a `variants` array. Each variant
has `name`, `command` and `verify` fields. Commands are arrays of arguments;
the verifier must exit nonzero when the loaded results are incorrect. All
connection settings should be passed through the environment, never the config.
"""
import argparse
import hashlib
import json
import os
import random
import statistics
import subprocess
import sys
import time
from pathlib import Path


def run(command):
    started = time.perf_counter_ns()
    result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    elapsed = (time.perf_counter_ns() - started) / 1_000_000_000
    if result.returncode:
        sys.stderr.buffer.write(result.stderr)
        raise RuntimeError(f"command failed with exit status {result.returncode}")
    return elapsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('config', type=Path)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--runs', type=int, default=7)
    parser.add_argument('--warmup', type=int, default=1)
    parser.add_argument('--seed', type=int, default=20261219)
    args = parser.parse_args()
    if args.runs < 1 or args.warmup < 0:
        parser.error('runs must be positive and warmup must be non-negative')
    if args.output.exists():
        parser.error('output already exists; choose a new path')
    config = json.loads(args.config.read_text())
    variants = config['variants']
    if len(variants) < 2 or len({v['name'] for v in variants}) != len(variants):
        parser.error('at least two uniquely named variants are required')
    for v in variants:
        for key in ('command', 'verify'):
            if not isinstance(v[key], list) or not v[key] or not all(isinstance(x, str) for x in v[key]):
                parser.error(f'{v["name"]}: {key} must be a nonempty argument array')
    digest = hashlib.sha256()
    with open(config['input'], 'rb') as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b''):
            digest.update(chunk)
    rng = random.Random(args.seed)
    samples = {v['name']: [] for v in variants}
    execution_order = []
    order = list(variants)
    rng.shuffle(order)
    for round_number in range(args.warmup + args.runs):
        shift = round_number % len(order)
        round_order = order[shift:] + order[:shift]
        for variant in round_order:
            elapsed = run(variant['command'])
            run(variant['verify'])
            execution_order.append({'round': round_number + 1, 'variant': variant['name'],
                                    'warmup': round_number < args.warmup, 'seconds': elapsed})
            if round_number >= args.warmup:
                samples[variant['name']].append(elapsed)
            print(f'{round_number + 1} {variant["name"]} {elapsed:.3f}s', flush=True)
    report = {'input_sha256': digest.hexdigest(), 'input_bytes': os.path.getsize(config['input']),
              'warmup': args.warmup, 'runs': args.runs, 'seed': args.seed,
              'execution_order': execution_order,
              'variants': {name: {'seconds': values, 'median_seconds': statistics.median(values),
                                  'min_seconds': min(values), 'max_seconds': max(values)}
                           for name, values in samples.items()}}
    with args.output.open('x') as output:
        json.dump(report, output, indent=2)
        output.write('\n')


if __name__ == '__main__':
    main()
