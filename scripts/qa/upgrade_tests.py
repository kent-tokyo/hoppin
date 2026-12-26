#!/usr/bin/env python3
"""Check that what an older Hoppin left in a folder works with a newer one. Manual, Linux or macOS.

  python3 scripts/qa/upgrade_tests.py --old /path/to/old/hoppin --new target/release/hoppin

The old version builds the folder: definitions, an incremental checkpoint, a
schedule, a saved connection, a run history and, where it has them, users. The
new version then has to show all of it and go on from it: no row read twice,
no run lost, the schedule firing, the old password signing in. Last, the old
version opens the folder again, to say whether going back is possible.

Build an old version from its tag:
  git worktree add --detach /tmp/v0.8.12 v0.8.12
  (cd /tmp/v0.8.12 && cargo build --release -p hoppin --locked)
"""
import argparse
import http.cookiejar
import json
import os
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

COPY = ('name = "copy"\n[[steps]]\nname = "in"\ntype = "csv-input"\nfile = "in.csv"\n'
        '[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "copy.csv"\n')
INCREMENTAL = ('name = "inc"\n[[steps]]\nname = "in"\ntype = "db-input"\nurl = "sqlite://source.db"\n'
               'table = "s"\nincremental = "id"\n'
               '[[steps]]\nname = "out"\ntype = "db-output"\nurl = "sqlite://target.db?mode=rwc"\ntable = "t"\n')
WORKFLOW = ('name = "flow"\n[[actions]]\nname = "copy"\ntype = "pipeline"\nfile = "copy.toml"\n')

failed = []


def check(what, ok, detail=''):
    print(f"  {'ok  ' if ok else 'FAIL'} {what}" + ('' if ok else f': {detail}'))
    if not ok:
        failed.append(what)


def cli(hoppin, work, *args):
    return subprocess.run([hoppin, *args], cwd=work, capture_output=True, text=True, timeout=600)


class Server:
    def __init__(self, hoppin, work):
        with socket.socket() as s:
            s.bind(('127.0.0.1', 0))
            self.port = s.getsockname()[1]
        self.opener = urllib.request.build_opener(
            urllib.request.ProxyHandler({}), urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
        help_text = cli(hoppin, work, 'serve', '--help').stdout
        flags = [f for f in ('--no-keychain', '--no-ai') if f in help_text]
        env = {k: v for k, v in os.environ.items() if k != 'HOPPIN_SERVE_TOKEN'}
        self.log = open(work / 'serve.log', 'a')
        self.process = subprocess.Popen([hoppin, 'serve', '--port', str(self.port), '--folder', str(work), *flags],
                                        cwd=work, stdout=self.log, stderr=self.log, env=env)
        for _ in range(300):
            try:
                self.call('/api/health')
                return
            except (OSError, RuntimeError):
                time.sleep(0.1)
        raise RuntimeError(f'{hoppin}: serve did not answer')

    def call(self, path, body=None):
        text = isinstance(body, str)
        data = None if body is None else (body if text else json.dumps(body)).encode()
        request = urllib.request.Request(f'http://127.0.0.1:{self.port}{path}', data,
                                         {'Content-Type': 'text/plain' if text else 'application/json',
                                          'Origin': f'http://127.0.0.1:{self.port}'})
        try:
            with self.opener.open(request, timeout=60) as r:
                answer = r.read()
                return json.loads(answer) if answer else None
        except urllib.error.HTTPError as e:
            raise RuntimeError(f'{path}: {e.code} {e.read().decode(errors="replace")}') from None

    def run(self, pipeline):
        started = self.call('/api/pipeline/run', {'pipeline': pipeline, 'secrets': []})['id']
        for _ in range(600):
            status = self.call(f'/api/pipeline/run/{started}')
            if status['done']:
                return status['answer']
            time.sleep(0.1)
        raise RuntimeError('the run did not end')

    def stop(self):
        self.process.terminate()
        self.process.wait()
        self.log.close()


def add_source_rows(work, first, last):
    with sqlite3.connect(work / 'source.db') as db:
        db.execute('CREATE TABLE IF NOT EXISTS s (id INTEGER PRIMARY KEY, v TEXT)')
        db.executemany('INSERT INTO s VALUES (?, ?)', [(i, f'v{i}') for i in range(first, last + 1)])


def target(work):
    with sqlite3.connect(work / 'target.db') as db:
        return db.execute('SELECT COUNT(*), COUNT(DISTINCT id) FROM t').fetchone()


def history_ids(server):
    return {r['id'] for r in server.call('/api/pipeline/runs')['runs']}


def schedules(server):
    answer = server.call('/api/schedules')
    return answer['schedules'] if isinstance(answer, dict) else answer


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument('--old', required=True)
    args.add_argument('--new', required=True)
    a = args.parse_args()
    old, new = str(Path(a.old).resolve()), str(Path(a.new).resolve())
    work = Path(tempfile.mkdtemp(prefix='hoppin-upgrade-'))
    versions = [cli(h, work, '--version').stdout.strip() for h in (old, new)]
    print(f'{versions[0]} -> {versions[1]}')

    (work / 'in.csv').write_text('id,name\n1,あい\n2,b\n')
    for name, text in (('copy.toml', COPY), ('inc.toml', INCREMENTAL), ('flow.hoppin.toml', WORKFLOW)):
        (work / name).write_text(text)
    add_source_rows(work, 1, 5)
    with sqlite3.connect(work / 'target.db') as db:
        db.execute('CREATE TABLE t (id INTEGER, v TEXT)')

    done = cli(old, work, 'run', 'inc.toml')
    check('old: incremental run', done.returncode == 0 and target(work) == (5, 5), done.stderr)

    server = Server(old, work)
    parsed = server.call('/api/pipeline/parse', COPY)['pipeline']
    check('old: manual run', server.run(parsed)['state'] == 'ok')
    server.call('/api/schedules', {'name': 'every 5 minutes', 'enabled': True,
                                   'when': {'every': 'minutes', 'minutes': 5},
                                   'pipeline': parsed})
    server.call('/api/connections', {'name': 'shop', 'url': 'sqlite://source.db'})
    old_ids = history_ids(server)
    old_schedules = schedules(server)
    server.stop()

    users_help = cli(old, work, 'users', '--help')
    password = None
    if users_help.returncode == 0 and 'users add' in users_help.stdout:
        added = cli(old, work, 'users', 'add', 'admin1', '--admin')
        found = re.search(r'First password: (\S+)', added.stdout)
        check('old: user added', found is not None, added.stderr)
        password = found and found.group(1)

    print('new version:')
    add_source_rows(work, 6, 8)
    done = cli(new, work, 'run', 'inc.toml')
    check('incremental run reads only the new rows', done.returncode == 0 and target(work) == (8, 8),
          f'{target(work)} {done.stderr}')
    done = cli(new, work, 'run', 'flow.hoppin.toml')
    check('workflow runs', done.returncode == 0 and (work / 'copy.csv').exists(), done.stderr)

    server = Server(new, work)
    if password:
        try:
            server.call('/api/schedules')
            check('a user is asked for', False, 'answered without signing in')
        except RuntimeError as e:
            check('a user is asked for', ' 401 ' in str(e), e)
        server.call('/api/sign-in', {'name': 'admin1', 'password': password})
        server.call('/api/password', {'old': password, 'new': 'upgrade-test-password-1'})
        check('the old password signs in', True)
    ids = history_ids(server)
    check('no past run is lost', old_ids <= ids, f'{old_ids - ids}')
    listed = schedules(server)
    check('the schedule is kept', [s['name'] for s in listed] == [s['name'] for s in old_schedules], listed)
    check('its pipeline can be opened', 'steps' in json.dumps(server.call(f"/api/schedules/{listed[0]['id']}")))
    saved = [c['name'] for c in server.call('/api/connections')['connections']]
    check('the saved connection is kept', saved == ['shop'], saved)
    export = server.call('/api/pipeline/runs/export?format=json')
    check('the history can be exported', export is not None)
    status = server.run(server.call('/api/pipeline/parse', COPY)['pipeline'])
    check('a run from the editor works', status['state'] == 'ok', status)
    seen = history_ids(server)
    for _ in range(3300):
        fired = history_ids(server) - seen
        if fired:
            break
        time.sleep(0.1)
    check('the schedule starts a run', bool(fired), 'none within 330 s')
    seen = history_ids(server)
    server.stop()

    again = Server(old, work)
    try:
        if password:
            again.call('/api/sign-in', {'name': 'admin1', 'password': 'upgrade-test-password-1'})
        back = history_ids(again)
        print(f'  info going back: the old version lists {len(back)} of {len(seen)} runs')
    except RuntimeError as e:
        print(f'  info going back: {e}')
    again.stop()

    if failed:
        print(f'FAIL ({len(failed)}); kept {work}')
        sys.exit(1)
    print('PASS')
    shutil.rmtree(work)


if __name__ == '__main__':
    main()
