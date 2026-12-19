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
import threading
import time
from pathlib import Path


def run(command, sample_memory=False):
    if sample_memory:
        import psutil
        peak = [0]
        observed_cpu = {}
        stop = threading.Event()
        started = time.perf_counter_ns()
        process = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

        def sample():
            try:
                root = psutil.Process(process.pid)
            except psutil.NoSuchProcess:
                return
            while not stop.is_set():
                try:
                    processes = [root] + root.children(recursive=True)
                    rss = 0
                    for child in processes:
                        try:
                            rss += child.memory_info().rss
                            times = child.cpu_times()
                            key = (child.pid, child.create_time())
                            observed_cpu[key] = max(observed_cpu.get(key, 0.0), times.user + times.system)
                        except (psutil.NoSuchProcess, psutil.AccessDenied):
                            pass
                    peak[0] = max(peak[0], rss)
                except (psutil.NoSuchProcess, psutil.AccessDenied):
                    break
                stop.wait(0.05)

        sampler = threading.Thread(target=sample, daemon=True)
        sampler.start()
        _, stderr = process.communicate()
        elapsed = (time.perf_counter_ns() - started) / 1_000_000_000
        stop.set()
        sampler.join()
        if process.returncode:
            sys.stderr.buffer.write(stderr)
            raise RuntimeError(f"command failed with exit status {process.returncode}")
        return elapsed, peak[0], sum(observed_cpu.values())
    started = time.perf_counter_ns()
    result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    elapsed = (time.perf_counter_ns() - started) / 1_000_000_000
    if result.returncode:
        sys.stderr.buffer.write(result.stderr)
        raise RuntimeError(f"command failed with exit status {result.returncode}")
    return elapsed, None, None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('config', type=Path)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--runs', type=int, default=7)
    parser.add_argument('--warmup', type=int, default=1)
    parser.add_argument('--seed', type=int, default=20261219)
    parser.add_argument('--sample-memory', action='store_true', help='sample process-tree RSS and CPU with psutil')
    args = parser.parse_args()
    if args.runs < 1 or args.warmup < 0:
        parser.error('runs must be positive and warmup must be non-negative')
    if args.output.exists():
        parser.error('output already exists; choose a new path')
    if args.sample_memory:
        try:
            import psutil  # noqa: F401
        except ImportError:
            parser.error('--sample-memory requires psutil')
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
    memory_samples = {v['name']: [] for v in variants}
    cpu_samples = {v['name']: [] for v in variants}
    order = list(variants)
    rng.shuffle(order)
    for round_number in range(args.warmup + args.runs):
        shift = round_number % len(order)
        round_order = order[shift:] + order[:shift]
        for variant in round_order:
            elapsed, peak_rss, cpu_seconds = run(variant['command'], args.sample_memory)
            run(variant['verify'])
            execution_order.append({'round': round_number + 1, 'variant': variant['name'],
                                    'warmup': round_number < args.warmup, 'seconds': elapsed})
            if round_number >= args.warmup:
                samples[variant['name']].append(elapsed)
                if peak_rss is not None:
                    memory_samples[variant['name']].append(peak_rss)
                    cpu_samples[variant['name']].append(cpu_seconds)
            print(f'{round_number + 1} {variant["name"]} {elapsed:.3f}s', flush=True)
    report = {'input_sha256': digest.hexdigest(), 'input_bytes': os.path.getsize(config['input']),
              'warmup': args.warmup, 'runs': args.runs, 'seed': args.seed,
              'execution_order': execution_order, 'sample_memory': args.sample_memory,
              'peak_rss_bytes': memory_samples if args.sample_memory else None,
              'sampled_cpu_seconds': cpu_samples if args.sample_memory else None,
              'variants': {name: {'seconds': values, 'median_seconds': statistics.median(values),
                                  'min_seconds': min(values), 'max_seconds': max(values)}
                           for name, values in samples.items()}}
    with args.output.open('x') as output:
        json.dump(report, output, indent=2)
        output.write('\n')


if __name__ == '__main__':
    main()
