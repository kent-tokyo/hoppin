#!/usr/bin/env python3
"""Add one release's timings to the performance history and redraw its page.

The report is the one compare_builds.py writes for two builds named after
their versions: the release and the one before it, taking turns on the same
machine. So the change is that of the code; the seconds of different releases
come from different runner machines.

  python3 benchmarks/perf_history.py --report bench.json --version 0.8.37 \
    --previous 0.8.36 --date 2026-12-31 --commit abc1234 --dir history
"""
import argparse
import json
from pathlib import Path

# Versions shown on the page; history.json keeps them all.
SHOWN = 20


def entry(report, version, previous, date, commit):
    tasks = {}
    for result in report['results']:
        new, old = result['builds'][version], result['builds'][previous]
        spread = {}
        for prefix, build in (('', new), ('previous_', old)):
            taken = [sample['seconds'] for sample in build.get('samples', [])]
            if taken:
                spread[f'{prefix}fastest'], spread[f'{prefix}slowest'] = min(taken), max(taken)
        tasks[result['task']] = {
            **spread,
            'rows': result['rows'],
            'seconds': new['median_seconds'],
            'previous_seconds': old['median_seconds'],
            'peak_rss_bytes': new['median_peak_rss_bytes'],
        }
    return {'version': version, 'previous': previous, 'date': date, 'commit': commit,
            'cpus': report['cpus'], 'tasks': tasks}


def number(version):
    return tuple(int(part) for part in version.split('.'))


def seconds(t):
    """The median, with the fastest and slowest run where they were kept."""
    if 'fastest' not in t:
        return f"{t['seconds']:.3f}"
    return f"{t['seconds']:.3f} ({t['fastest']:.3f}–{t['slowest']:.3f})"


def change(t):
    """The change from the release before. Where the runs of the two releases
    overlap, the difference is no larger than one release's own."""
    percent = (t['seconds'] / t['previous_seconds'] - 1) * 100
    text = f'{percent:+.0f}%'
    if 'fastest' in t and 'previous_fastest' in t:
        if t['fastest'] <= t['previous_slowest'] and t['previous_fastest'] <= t['slowest']:
            text += ', runs overlap'
    return text


def page(entries):
    lines = [
        '# Hoppin performance by release',
        '',
        'Written by the `Performance history` workflow after each release, on a',
        'GitHub-hosted Linux runner. Each release is timed in turns with the one',
        'before it on the same machine, so **compare the change in brackets**; the',
        'seconds of different releases come from different machines.',
        '',
        'Seconds are the median, with the fastest and slowest run in brackets. Each',
        'release is built with its own training run, and two builds of the same',
        'source can differ by about 5%, so a change that small says nothing, and the',
        'changes of several releases must not be added up.',
    ]
    shown = sorted(entries, key=lambda e: number(e['version']), reverse=True)[:SHOWN]
    tasks = list(dict.fromkeys(task for e in shown for task in e['tasks']))
    for task in tasks:
        lines += ['', f'## {task}', '',
                  '| Version | Date | Seconds | Change from the one before | Peak memory |',
                  '|---|---|---:|---:|---:|']
        for e in shown:
            t = e['tasks'].get(task)
            if t:
                lines.append(
                    f"| {e['version']} | {e['date']} | {seconds(t)} "
                    f"| {change(t)} ({e['previous']}) "
                    f"| {t['peak_rss_bytes'] / 1048576:.0f} MiB |")
    return '\n'.join(lines) + '\n'


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    for name in ('report', 'version', 'previous', 'date', 'commit', 'dir'):
        parser.add_argument(f'--{name}', required=True)
    args = parser.parse_args()
    directory = Path(args.dir)
    history = directory / 'history.json'
    entries = json.loads(history.read_text(encoding='utf-8')) if history.exists() else []
    report = json.loads(Path(args.report).read_text(encoding='utf-8'))
    entries = [e for e in entries if e['version'] != args.version]
    entries.append(entry(report, args.version, args.previous, args.date, args.commit))
    history.write_text(json.dumps(entries, indent=1, ensure_ascii=False) + '\n', encoding='utf-8')
    (directory / 'README.md').write_text(page(entries), encoding='utf-8')


if __name__ == '__main__':
    main()
