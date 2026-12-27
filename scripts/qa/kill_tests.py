#!/usr/bin/env python3
"""Kill `hoppin run` in the middle of a load and check what is left. Manual, Linux or macOS.

  python3 scripts/qa/kill_tests.py --hoppin target/release/hoppin \\
      --postgres postgres://postgres:hoppin@127.0.0.1:5432/hoppin \\
      --mysql mysql://root:hoppin@127.0.0.1:3306/hoppin --out kill.json

The target holds 1,000 old rows. A load replacing them is killed (SIGKILL) at
moments spread over its run. The target must then hold all old or all new
rows, and the same load must work when run again.
"""
import argparse
import csv
import json
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

OLD, NEW = 1_000, 300_000
KILLS = 12


def run(hoppin, work, name, timeout=600):
    return subprocess.run([hoppin, 'run', name], cwd=work, capture_output=True, text=True, timeout=timeout)


def pipeline(work, name, source, output):
    (work / f'{name}.toml').write_text(
        f'name = "{name}"\n[[steps]]\nname = "i"\n{source}\n[[steps]]\nname = "o"\n{output}\n')
    return f'{name}.toml'


def sql(hoppin, work, url, statement):
    (work / 'sql.toml').write_text(
        f'name = "s"\n[[actions]]\nname = "s"\ntype = "sql"\nurl = "{url}"\nsql = """\n{statement}\n"""\n')
    done = run(hoppin, work, 'sql.toml')
    if done.returncode != 0:
        raise RuntimeError(done.stderr + done.stdout)


def count_db(hoppin, work, url):
    pipeline(work, 'count', f'type = "db-input"\nurl = "{url}"\nquery = "SELECT COUNT(*) AS n FROM hq_k"',
             'type = "csv-output"\nfile = "count.csv"')
    done = run(hoppin, work, 'count.toml')
    if done.returncode != 0:
        raise RuntimeError(done.stderr)
    with open(work / 'count.csv') as f:
        return int(next(csv.DictReader(f))['n'])


def count_file(path):
    with open(path) as f:
        return sum(1 for _ in f) - 1


def case(hoppin, work, target):
    """`target` is `csv`, `sqlite` or a database URL."""
    source = 'type = "csv-input"\nfile = "new.csv"'
    if target == 'csv':
        load = pipeline(work, 'load', source, 'type = "csv-output"\nfile = "out.csv"')

        def reset():
            (work / 'out.csv').write_text('id,v\n' + ''.join(f'{i},old\n' for i in range(OLD)))

        def count():
            return count_file(work / 'out.csv')
    else:
        url = 'sqlite://k.db?mode=rwc' if target == 'sqlite' else target
        load = pipeline(work, 'load', source, f'type = "db-output"\nurl = "{url}"\ntable = "hq_k"\ntruncate = true')
        if target == 'sqlite':
            def reset():
                with sqlite3.connect(work / 'k.db') as db:
                    db.executescript('DROP TABLE IF EXISTS hq_k; CREATE TABLE hq_k (id INTEGER, v TEXT)')
                    db.executemany('INSERT INTO hq_k VALUES (?, ?)', [(i, 'old') for i in range(OLD)])

            def count():
                with sqlite3.connect(work / 'k.db') as db:
                    return db.execute('SELECT COUNT(*) FROM hq_k').fetchone()[0]
        else:
            seed = pipeline(work, 'seed', 'type = "csv-input"\nfile = "old.csv"',
                            f'type = "db-output"\nurl = "{url}"\ntable = "hq_k"')

            def reset():
                sql(hoppin, work, url, 'DROP TABLE IF EXISTS hq_k')
                sql(hoppin, work, url, 'CREATE TABLE hq_k (id INTEGER, v VARCHAR(10))')
                done = run(hoppin, work, seed)
                if done.returncode != 0:
                    raise RuntimeError(done.stderr)

            def count():
                return count_db(hoppin, work, url)

    reset()
    started = time.time()
    done = run(hoppin, work, load)
    if done.returncode != 0 or count() != NEW:
        raise RuntimeError(f'the load does not work at all: {done.stderr}')
    whole = time.time() - started
    result = {'seconds': round(whole, 2), 'kills': 0, 'kept_old': 0, 'had_new': 0, 'broken': [],
              'rerun_failed': [], 'slowest_rerun_seconds': 0.0}
    for k in range(KILLS):
        reset()
        process = subprocess.Popen([hoppin, 'run', load], cwd=work, stdout=subprocess.DEVNULL,
                                   stderr=subprocess.DEVNULL)
        try:
            process.wait(timeout=whole * (k + 0.5) / KILLS)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
            result['kills'] += 1
        rows = count()
        if rows == OLD:
            result['kept_old'] += 1
        elif rows == NEW:
            result['had_new'] += 1
        else:
            result['broken'].append(rows)
        began = time.time()
        again = run(hoppin, work, load)
        result['slowest_rerun_seconds'] = max(result['slowest_rerun_seconds'], round(time.time() - began, 2))
        if again.returncode != 0 or count() != NEW:
            result['rerun_failed'].append(again.stderr.strip()[-300:])
    result['files_left'] = sorted(p.name for p in work.iterdir() if p.name.startswith('.') or '.tmp' in p.name)
    for p in result['files_left']:
        (work / p).unlink()
    return result


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument('--hoppin', required=True)
    args.add_argument('--postgres')
    args.add_argument('--mysql')
    args.add_argument('--out', required=True)
    a = args.parse_args()
    hoppin = str(Path(a.hoppin).resolve())
    work = Path(tempfile.mkdtemp(prefix='hoppin-kill-'))
    (work / 'new.csv').write_text('id,v\n' + ''.join(f'{i},new\n' for i in range(NEW)))
    (work / 'old.csv').write_text('id,v\n' + ''.join(f'{i},old\n' for i in range(OLD)))
    targets = {'csv file': 'csv', 'sqlite': 'sqlite', 'postgres': a.postgres, 'mysql': a.mysql}
    report = {}
    for name, target in targets.items():
        if target:
            report[name] = case(hoppin, work, target)
            print(f'{name:10} {report[name]}', flush=True)
    Path(a.out).write_text(json.dumps(report, indent=1))
    bad = [n for n, r in report.items() if r['broken'] or r['rerun_failed']]
    print('PASS' if not bad else f'FAIL: {bad}')
    sys.exit(1 if bad else 0)


if __name__ == '__main__':
    main()
