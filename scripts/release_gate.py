#!/usr/bin/env python3
"""Decide whether the Release workflow may publish.

    python3 scripts/release_gate.py JOBS.json ATTEMPT

JOBS.json is the answer of `.../actions/runs/{id}/attempts/{n}/jobs`. A job that
ran and did not succeed stops the release. A wheel or Windows zip job for which
GitHub found no runner is run again by release-retry.yml; from attempt
PARTIAL_FROM_ATTEMPT on, the release goes ahead without it, and the file is
added when a later attempt builds it. The Rust tests on the 3 OS are never
left out.
"""
import json
import sys

# 0: never publish without every file.
PARTIAL_FROM_ATTEMPT = 3
# Jobs that may be added later. These are the `name:` of the calling jobs.
LATER = ('wheels / ', 'Windows zip / ')
GATE = 'release gate'


def decide(jobs, attempt, partial_from=PARTIAL_FROM_ATTEMPT):
    """Returns (may publish, lines that say why)."""
    failed, missing = [], []
    for job in jobs:
        if job['name'] == GATE or job['status'] != 'completed':
            continue
        if job['conclusion'] in ('success', 'skipped'):
            continue
        (failed if job.get('runner_name') else missing).append(job['name'])
    required = [name for name in missing if not name.startswith(LATER)]
    lines = [f'failed: {name}' for name in failed] + [f'no runner: {name}' for name in missing]
    if failed or required:
        return False, lines
    if not missing:
        return True, ['every job passed']
    if partial_from and attempt >= partial_from:
        return True, lines + [f'attempt {attempt}: publishing without these, they are added later']
    return False, lines + [f'attempt {attempt}: waiting for another try']


def main():
    path, attempt = sys.argv[1], int(sys.argv[2])
    with open(path, encoding='utf-8') as file:
        data = json.load(file)
    ok, lines = decide(data['jobs'] if isinstance(data, dict) else data, attempt)
    print('\n'.join(lines))
    sys.exit(0 if ok else 1)


if __name__ == '__main__':
    main()
