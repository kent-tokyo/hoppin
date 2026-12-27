#!/usr/bin/env python3
"""Run the same load several times at once and check the table. Manual, Linux or macOS.

  python3 scripts/qa/concurrency_tests.py --hoppin target/release/hoppin \\
      --postgres postgres://postgres:hoppin@127.0.0.1:5432/hoppin \\
      --mysql mysql://root:hoppin@127.0.0.1:3306/hoppin --out concurrency.json

Each case starts several `hoppin run` processes together, several rounds, then
counts the table's rows and keys. The tables are named `hq_*` and dropped.
"""
import argparse
import csv
import json
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

# MySQL reads the whole table for each row when `keys` has no index, so its
# loads are smaller.
ROWS = {'postgres': 20_000, 'mysql': 3_000, 'sqlserver': 3_000, 'oracle': 3_000}
PARALLEL = 4


def sh(hoppin, work, *args):
    return subprocess.run([hoppin, *args], cwd=work, capture_output=True, text=True, timeout=600)


def sql(hoppin, work, url, statements):
    # One action for each statement: Oracle takes no `;`.
    for statement in statements.split('\n;\n'):
        (work / 'sql.toml').write_text(
            f'name = "s"\n[[actions]]\nname = "s"\ntype = "sql"\nurl = "{url}"\nsql = """\n{statement}\n"""\n')
        done = sh(hoppin, work, 'run', 'sql.toml')
        if done.returncode != 0:
            raise RuntimeError(done.stderr + done.stdout)


def table_rows(hoppin, work, url, table):
    """(rows, distinct ids, the values of `v` that are in the table)."""
    (work / 'read.toml').write_text(
        f'name = "r"\n[[steps]]\nname = "i"\ntype = "db-input"\nurl = "{url}"\nquery = "SELECT id, v FROM {table}"\n'
        '[[steps]]\nname = "o"\ntype = "csv-output"\nfile = "read.csv"\n')
    done = sh(hoppin, work, 'run', 'read.toml')
    if done.returncode != 0:
        raise RuntimeError(done.stderr)
    with open(work / 'read.csv') as f:
        rows = [{k.lower(): v for k, v in r.items()} for r in csv.DictReader(f)]
    return len(rows), len({r['id'] for r in rows}), Counter(r['v'] for r in rows)


def together(hoppin, work, commands):
    started = [subprocess.Popen([hoppin, *c], cwd=work, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
               for c in commands]
    results = []
    for p in started:
        out, err = p.communicate(timeout=600)
        results.append((p.returncode, err.strip().splitlines()[-1][:300] if p.returncode else ''))
    return results


def load(work, name, url, source, table, extra):
    (work / f'{name}.toml').write_text(
        f'name = "{name}"\n[[steps]]\nname = "i"\ntype = "csv-input"\nfile = "{source}"\n'
        f'[[steps]]\nname = "o"\ntype = "db-output"\nurl = "{url}"\ntable = "{table}"\n{extra}\n')
    return ['run', f'{name}.toml']


def case(hoppin, work, url, rows_each, what, extra='', primary_key=False, existing=False, rounds=5):
    """Each process loads its own file: the same ids, `v` telling them apart."""
    worst = {'duplicated_keys': 0, 'wrong_rows': 0, 'mixed': 0}
    failures, errors = 0, set()
    for _ in range(rounds):
        key = 'id INTEGER PRIMARY KEY' if primary_key else 'id INTEGER'
        sql(hoppin, work, url, f'DROP TABLE IF EXISTS hq_t\n;\nCREATE TABLE hq_t ({key}, v VARCHAR(10))')
        if existing:
            sql(hoppin, work, url, 'INSERT INTO hq_t SELECT id, v FROM hq_seed')
        commands = [load(work, f'p{n}', url, f'f{n}.csv', 'hq_t', extra) for n in range(PARALLEL)]
        results = together(hoppin, work, commands)
        ok = [n for n, (code, _) in enumerate(results) if code == 0]
        failures += PARALLEL - len(ok)
        errors.update(e for code, e in results if code)
        rows, ids, values = table_rows(hoppin, work, url, 'hq_t')
        worst['duplicated_keys'] = max(worst['duplicated_keys'], rows - ids)
        expected = rows_each * len(ok) if what == 'append' else rows_each if ok else (rows_each if existing else 0)
        worst['wrong_rows'] = max(worst['wrong_rows'], abs(rows - expected))
        # A replaced or upserted table holds the rows of one load, not a blend.
        if what != 'append' and len([v for v, n in values.items() if n]) > 1:
            worst['mixed'] += 1
    if what == 'append':
        worst['duplicated_keys'] = 0
    return {'rounds': rounds, 'failed_runs': failures, 'errors': sorted(errors)[:3], **worst}


def period_replace(hoppin, work, url, rows_each, rounds=5):
    """`hoppin db load` replacing the same month from several files."""
    for n in range(PARALLEL):
        (work / f'm{n}_202611.csv').write_text('id,v,d\n' + ''.join(f'{i},p{n},2026-11-15\n' for i in range(rows_each)))
    result = {'rounds': rounds, 'failed_runs': 0, 'errors': set(), 'duplicated_keys': 0, 'wrong_rows': 0, 'mixed': 0}
    for _ in range(rounds):
        sql(hoppin, work, url, 'DROP TABLE IF EXISTS hq_t\n;\nCREATE TABLE hq_t (id INTEGER, v VARCHAR(10), d DATE)')
        results = together(hoppin, work, [
            ['db', 'load', '--url', url, '--table', 'hq_t', '--date-column', 'd', '--columns', 'id,v,d',
             '--period', '2026-11', '--execute', f'm{n}_202611.csv'] for n in range(PARALLEL)])
        result['failed_runs'] += sum(code != 0 for code, _ in results)
        result['errors'].update(e for code, e in results if code)
        rows, ids, values = table_rows(hoppin, work, url, 'hq_t')
        result['duplicated_keys'] = max(result['duplicated_keys'], rows - ids)
        result['wrong_rows'] = max(result['wrong_rows'], abs(rows - rows_each))
        result['mixed'] += len(values) > 1
    result['errors'] = sorted(result['errors'])[:3]
    return result


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument('--hoppin', required=True)
    args.add_argument('--postgres')
    args.add_argument('--mysql')
    args.add_argument('--sqlserver')
    args.add_argument('--oracle')
    args.add_argument('--out', required=True)
    a = args.parse_args()
    hoppin = str(Path(a.hoppin).resolve())
    work = Path(tempfile.mkdtemp(prefix='hoppin-concurrency-'))
    report = {}
    for name, url in (('postgres', a.postgres), ('mysql', a.mysql), ('sqlserver', a.sqlserver),
                      ('oracle', a.oracle)):
        if not url:
            continue
        for n in range(PARALLEL):
            (work / f'f{n}.csv').write_text('id,v\n' + ''.join(f'{i},p{n}\n' for i in range(ROWS[name])))
        sql(hoppin, work, url, 'DROP TABLE IF EXISTS hq_seed\n;\nCREATE TABLE hq_seed (id INTEGER, v VARCHAR(10))')
        commands = [load(work, 'seed', url, 'f0.csv', 'hq_seed', '')]
        together(hoppin, work, commands)
        keys = 'keys = ["id"]'
        cases = {
            'append': dict(what='append'),
            'truncate': dict(what='replace', extra='truncate = true', existing=True),
            'upsert, no primary key': dict(what='upsert', extra=f'mode = "upsert"\n{keys}'),
            'upsert, primary key': dict(what='upsert', extra=f'mode = "upsert"\n{keys}', primary_key=True),
            'upsert, existing rows': dict(what='upsert', extra=f'mode = "upsert"\n{keys}', existing=True),
            'insert-new, no primary key': dict(what='upsert', extra=f'mode = "insert-new"\n{keys}'),
        }
        report[name] = {}
        for label, options in cases.items():
            report[name][label] = result = case(hoppin, work, url, ROWS[name], **options)
            print(f'{name:8} {label:28} {result}', flush=True)
        if name in ('postgres', 'mysql'):
            report[name]['period replace'] = result = period_replace(hoppin, work, url, ROWS[name])
            print(f'{name:8} {"period replace":28} {result}', flush=True)
        sql(hoppin, work, url, 'DROP TABLE IF EXISTS hq_t\n;\nDROP TABLE IF EXISTS hq_seed\n;\nDROP TABLE IF EXISTS hoppin_load_history')
    Path(a.out).write_text(json.dumps(report, indent=1))
    broken = [(n, c) for n, cases in report.items() for c, r in cases.items()
              if r['duplicated_keys'] or r['wrong_rows'] or r['mixed']]
    print('PASS' if not broken else f'FAIL: {broken}')
    sys.exit(1 if broken else 0)


if __name__ == '__main__':
    main()
