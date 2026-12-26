#!/usr/bin/env python3
"""Where a release is: tag, GitHub Release, Windows zip, crates.io and PyPI.

    python3 scripts/release_status.py              the version of this checkout
    python3 scripts/release_status.py --issues     also open and close the issue

With `--issues` (release-status.yml, needs `gh` and the whole history), a
version that is still incomplete after LATE_HOURS gets an issue, assigned to
the repository's owner, which is updated on later runs and closed when
everything is out.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request

sys.path.insert(0, str(Path(__file__).resolve().parent))
from release_pypi import PLATFORMS, platform  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
REPO = os.environ.get('GITHUB_REPOSITORY', 'kent-tokyo/hoppin')
LATE_HOURS = 3
TITLE = re.compile(r'^Release v(\d+\.\d+\.\d+) is incomplete$')


def fetch(url):
    """The JSON at url, or None when it does not exist."""
    headers = {'User-Agent': 'hoppin-release (github.com/kent-tokyo/hoppin)'}
    token = os.environ.get('GH_TOKEN')
    if token and url.startswith('https://api.github.com/'):
        headers['Authorization'] = f'Bearer {token}'
    try:
        with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=60) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return None
        raise


def status(version, get=fetch):
    """A list of (what, done, detail)."""
    api = f'https://api.github.com/repos/{REPO}'
    tag = get(f'{api}/git/ref/tags/v{version}')
    release = get(f'{api}/releases/tags/v{version}')
    assets = [asset['name'] for asset in (release or {}).get('assets', [])]
    crate = get(f'https://crates.io/api/v1/crates/hoppin/{version}')
    pypi = get(f'https://pypi.org/pypi/hoppin/{version}/json')
    files = [file['filename'] for file in (pypi or {}).get('urls', [])]
    wheels = {platform(name) for name in files} - {None}
    missing = [tag_name for tag_name in PLATFORMS if tag_name not in wheels]
    if not any(name.endswith('.tar.gz') for name in files):
        missing.append('source distribution')
    zip_name = f'hoppin-{version}-windows-x64.zip'
    return [
        ('Git tag', tag is not None, f'v{version}'),
        ('GitHub Release', release is not None, ''),
        ('Windows zip', zip_name in assets, ''),
        ('crates.io', crate is not None, ''),
        ('PyPI', not missing, f'missing: {", ".join(missing)}' if missing else ''),
    ]


def table(version, rows):
    lines = [f'Hoppin {version}', '', '| Where | State |', '|---|---|']
    lines += [f'| {what} | {"done" if done else "**not yet**"} {detail} |' for what, done, detail in rows]
    return '\n'.join(lines)


def action(done, hours, has_issue):
    """What to do about the issue: 'open', 'update', 'close' or None."""
    if done:
        return 'close' if has_issue else None
    if has_issue:
        return 'update'
    return 'open' if hours >= LATE_HOURS else None


def gh(*args):
    return subprocess.run(['gh', *args], check=True, capture_output=True, text=True).stdout


def bump_hours(now=None):
    """Hours since the commit that set the version of this checkout."""
    seconds = subprocess.check_output(
        ['git', 'log', '--first-parent', '-m', '-1', '--format=%ct', '-G', '^version = ', '--', 'Cargo.toml'],
        cwd=ROOT, text=True).split()[0]
    return ((now or time.time()) - int(seconds)) / 3600


def version_of(cargo_toml):
    return re.search(r'^version = "(.+)"', cargo_toml, re.M)[1]


def update_issues(version, rows):
    done = all(row[1] for row in rows)
    found = json.loads(gh('issue', 'list', '--repo', REPO, '--state', 'open', '--limit', '100',
                          '--json', 'number,title'))
    open_issues = {TITLE.match(issue['title'])[1]: str(issue['number'])
                   for issue in found if TITLE.match(issue['title'])}
    number = open_issues.pop(version, None)
    body = table(version, rows) + (
        '\n\nRe-run the failed jobs of the Release run (or of Release Python) to finish it.'
        ' This issue is updated by release-status.yml and closes by itself.')
    what = action(done, bump_hours(), number is not None)
    if what == 'open':
        gh('issue', 'create', '--repo', REPO, '--title', f'Release v{version} is incomplete',
           '--body', body, '--assignee', REPO.split('/')[0])
    elif what == 'update':
        gh('issue', 'edit', number, '--repo', REPO, '--body', body)
    elif what == 'close':
        gh('issue', 'close', number, '--repo', REPO, '--comment', f'{version} is out everywhere.')
    if done:
        for older, old_number in open_issues.items():
            gh('issue', 'close', old_number, '--repo', REPO, '--comment',
               f'{older} was superseded by {version}, which is out everywhere.')


def main():
    version = version_of((ROOT / 'Cargo.toml').read_text(encoding='utf-8'))
    rows = status(version)
    report = table(version, rows)
    print(report)
    if os.environ.get('GITHUB_STEP_SUMMARY'):
        with open(os.environ['GITHUB_STEP_SUMMARY'], 'a', encoding='utf-8') as summary:
            summary.write(report + '\n')
    if '--issues' in sys.argv:
        update_issues(version, rows)


if __name__ == '__main__':
    main()
