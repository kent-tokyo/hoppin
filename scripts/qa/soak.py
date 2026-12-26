#!/usr/bin/env python3
"""Run Hoppin continuously and check it stays correct. Manual, Linux or macOS.

  python3 scripts/qa/soak.py --hoppin target/release/hoppin --hours 72 --out soak.json

`hoppin serve` runs a schedule every 5 minutes while `hoppin run` loops over
file, sort (with temporary files), group-by and SQLite loads. Each result is
checked (row counts and totals). The server's memory and open files, and
leftover temporary files, are sampled every minute. Halfway the server is
killed and started again: the history must keep every earlier run.

The report states the hours that actually ran. A run shorter than 72 hours is
not a 72-hour test. Scheduled runs need at least 0.2 hours.
"""
import argparse
import json
import os
import platform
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

ROWS = 200_000
TOTAL = sum(i % 7 for i in range(ROWS))
SOURCE = '[[steps]]\nname = "in"\ntype = "csv-input"\nfile = "in.csv"\n'
JOBS = {
    'copy': SOURCE + '[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "copy.csv"\n',
    'sort': SOURCE + '[[steps]]\nname = "s"\ntype = "sort"\ncolumns = ["name"]\nmemory = "1MB"\n'
            '[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "sort.csv"\n',
    'group': SOURCE + '[[steps]]\nname = "g"\ntype = "group-by"\ngroup = ["v"]\n'
             'aggregates = { n = "count()", total = "sum(v)" }\n'
             '[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "group.csv"\n',
    'sqlite': SOURCE + '[[steps]]\nname = "out"\ntype = "db-output"\n'
              'url = "sqlite://load.db?mode=rwc"\ntable = "t"\ntruncate = true\n',
}


def verify(work, job):
    if job == 'sqlite':
        with sqlite3.connect(work / 'load.db') as db:
            return db.execute('SELECT COUNT(*), SUM(CAST(v AS INTEGER)) FROM t').fetchone() == (ROWS, TOTAL)
    with open(work / f'{job}.csv') as f:
        next(f)
        rows = [line.rstrip('\n').split(',') for line in f]
    if job == 'group':
        return sum(int(r[1]) for r in rows) == ROWS and sum(int(r[2]) for r in rows) == TOTAL
    return len(rows) == ROWS and sum(int(r[2]) for r in rows) == TOTAL


class Server:
    def __init__(self, hoppin, work):
        self.hoppin, self.work = hoppin, work
        with socket.socket() as s:
            s.bind(('127.0.0.1', 0))
            self.port = s.getsockname()[1]
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        self.log = open(work / 'serve.log', 'a')
        self.start()

    def start(self):
        env = {k: v for k, v in os.environ.items() if k != 'HOPPIN_SERVE_TOKEN'}
        self.process = subprocess.Popen(
            [self.hoppin, 'serve', '--port', str(self.port), '--folder', str(self.work), '--no-keychain', '--no-ai'],
            stdout=self.log, stderr=self.log, env=env)
        for _ in range(300):
            try:
                self.get('/api/schedules')
                return
            except OSError:
                time.sleep(0.1)
        raise RuntimeError('hoppin serve did not answer')

    def get(self, path):
        with self.opener.open(f'http://127.0.0.1:{self.port}{path}', timeout=30) as r:
            return json.load(r)

    def post(self, path, body):
        text = isinstance(body, str)
        request = urllib.request.Request(f'http://127.0.0.1:{self.port}{path}',
                                         (body if text else json.dumps(body)).encode(),
                                         {'Content-Type': 'text/plain' if text else 'application/json'})
        try:
            with self.opener.open(request, timeout=30) as r:
                return json.load(r)
        except urllib.error.HTTPError as e:
            raise RuntimeError(f'{path}: {e.code} {e.read().decode(errors="replace")}') from None

    def sample(self):
        proc = Path(f'/proc/{self.process.pid}')
        if proc.exists():
            rss = next(int(x.split()[1]) for x in (proc / 'status').read_text().splitlines() if x.startswith('VmRSS'))
            return {'rss_kib': rss, 'open_files': len(list((proc / 'fd').iterdir()))}
        out = subprocess.run(['ps', '-o', 'rss=', '-p', str(self.process.pid)], capture_output=True, text=True)
        return {'rss_kib': int(out.stdout or 0), 'open_files': None}

    def stop(self, kill=False):
        self.process.kill() if kill else self.process.terminate()
        self.process.wait()


def history(work):
    with sqlite3.connect(work / '.hoppin' / 'history.sqlite') as db:
        return db.execute('SELECT id, answer FROM runs ORDER BY id').fetchall()


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument('--hoppin', required=True)
    args.add_argument('--hours', type=float, required=True)
    args.add_argument('--out', required=True)
    a = args.parse_args()
    hoppin = str(Path(a.hoppin).resolve())
    work = Path(tempfile.mkdtemp(prefix='hoppin-soak-'))
    temporary = work / 'tmp'
    temporary.mkdir()
    with open(work / 'in.csv', 'w') as f:
        f.write('id,name,v\n')
        f.writelines(f'{i},row{(i * 7919) % ROWS},{i % 7}\n' for i in range(ROWS))
    for job, text in JOBS.items():
        (work / f'{job}.toml').write_text(f'name = "{job}"\n' + text)
    with sqlite3.connect(work / 'load.db') as db:
        db.execute('CREATE TABLE t (id INTEGER, name TEXT, v INTEGER)')

    server = Server(hoppin, work)
    parsed = server.post('/api/pipeline/parse', (work / 'copy.toml').read_text().replace('copy.csv', 'scheduled.csv'))
    server.post('/api/schedules', {'name': 'soak', 'enabled': True, 'when': {'every': 'minutes', 'minutes': 5},
                                   'pipeline': parsed['pipeline']})
    start = time.time()
    end = start + a.hours * 3600
    runs, failures, samples = 0, [], []
    next_sample, restarted, before_restart = 0.0, False, []
    while time.time() < end:
        job = list(JOBS)[runs % len(JOBS)]
        done = subprocess.run([hoppin, 'run', str(work / f'{job}.toml')], cwd=work, capture_output=True, text=True,
                              env={**os.environ, 'TMPDIR': str(temporary)})
        runs += 1
        if done.returncode != 0 or not verify(work, job):
            failures.append({'run': runs, 'job': job, 'code': done.returncode, 'error': done.stderr[-500:]})
        if time.time() >= next_sample:
            next_sample = time.time() + 60
            left = len(list(temporary.iterdir())) + len(list(work.glob('.*.tmp')))
            samples.append({'hours': round((time.time() - start) / 3600, 3), **server.sample(), 'temporary_files': left})
        if not restarted and time.time() > start + a.hours * 1800:
            restarted = True
            before_restart = history(work)
            server.stop(kill=True)
            server.start()
    seconds = time.time() - start
    server.stop()
    kept = dict(history(work))
    lost = [i for i, _ in before_restart if i not in kept]
    bad = []
    for run_id, answer in kept.items():
        answer = json.loads(answer) if answer else None
        if not answer or answer.get('state') != 'ok' or answer.get('problem'):
            bad.append({'id': run_id, 'problem': (answer or {}).get('problem')})
    # Runs the kill or the final stop cut off are expected to be marked so.
    unexpected = [b for b in bad if 'stopped while' not in json.dumps(b)]
    expected = int(seconds // 300) - 2
    report = {
        'hours': round(seconds / 3600, 3), 'is_72_hour_test': seconds >= 72 * 3600,
        'machine': f'{platform.system()} {platform.machine()}, {os.cpu_count()} CPUs',
        'version': subprocess.run([hoppin, '--version'], capture_output=True, text=True).stdout.strip(),
        'runs': runs, 'failed_runs': failures, 'scheduled_runs': len(kept), 'scheduled_failures': unexpected,
        'history_lost_on_restart': lost, 'temporary_files_at_end': len(list(temporary.iterdir())),
        'samples': samples,
    }
    ok = (not failures and not unexpected and not lost and not report['temporary_files_at_end']
          and len(kept) >= max(expected, 0))
    report['passed'] = ok
    Path(a.out).write_text(json.dumps(report, indent=1))
    rss = [s['rss_kib'] for s in samples]
    print(f"{'PASS' if ok else 'FAIL'}: {report['hours']} h, {runs} runs ({len(failures)} failed), "
          f"{len(kept)} scheduled ({len(unexpected)} failed), server {min(rss)}-{max(rss)} KiB")
    if ok:
        shutil.rmtree(work)
    else:
        print(f'kept {work}')
    sys.exit(0 if ok else 1)


if __name__ == '__main__':
    main()
