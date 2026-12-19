#!/usr/bin/env python3
"""Compare Snowflake aggregate pushdown with the ordinary Hoppin executor."""
import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import time
import uuid

from compare_projection import digest, positive


def pipeline(source, target):
    return f'''format = 1
[[steps]]
name = "read"
type = "db-input"
url = "snowflake://"
table = "{source}"
[[steps]]
name = "aggregate"
type = "group-by"
group = ["K"]
[steps.aggregates]
ROW_COUNT = "count()"
NONNULL = "count(TXT)"
DISTINCT_AMT = "count_distinct(AMT)"
TOTAL = "sum(AMT)"
[[steps]]
name = "write"
type = "db-output"
url = "snowflake://"
table = "{target}"
'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', required=True, type=Path)
    parser.add_argument('--java', required=True, type=Path)
    parser.add_argument('--jdbc-classpath', required=True)
    parser.add_argument('--rows', type=positive, default=1000000)
    parser.add_argument('--runs', type=positive, default=7)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    for name in ('HOPPIN_SNOWFLAKE_ACCOUNT', 'HOPPIN_SNOWFLAKE_USER',
                 'HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH', 'HOPPIN_SNOWFLAKE_ROLE',
                 'HOPPIN_SNOWFLAKE_WAREHOUSE', 'HOPPIN_SNOWFLAKE_DATABASE',
                 'HOPPIN_SNOWFLAKE_SCHEMA'):
        if not os.environ.get(name):
            parser.error(f'set {name}')
    if not args.binary.is_file() or not args.java.is_file():
        parser.error('--binary and --java must name existing files')
    out = args.output.open('x', encoding='utf-8')
    run_id = uuid.uuid4().hex.upper()
    source, fast, base = (f'HOPPIN_GB_{run_id}_{s}' for s in ('SRC', 'FAST', 'BASE'))
    command = [str(args.java), '--add-opens=java.base/java.nio=ALL-UNNAMED',
               '-cp', args.jdbc_classpath, 'ProjectionSql']
    report = {'rows': args.rows, 'warmup': 1, 'runs': args.runs,
              'warehouse': os.environ['HOPPIN_SNOWFLAKE_WAREHOUSE'],
              'binary_sha256': digest(args.binary), 'results': [], 'complete': False}
    created, paths, cleanup_errors = [], [], []
    creating = None

    def save():
        out.seek(0)
        json.dump(report, out, indent=2, ensure_ascii=False)
        out.write('\n')
        out.truncate()
        out.flush()

    def sql(query):
        result = subprocess.run(command + [query], capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(f'Snowflake SQL failed: {result.stderr.strip()}')
        return result.stdout.strip()

    try:
        columns = 'K NUMBER(10,0), ROW_COUNT NUMBER(38,0), NONNULL NUMBER(38,0), DISTINCT_AMT NUMBER(38,0), TOTAL NUMBER(38,2)'
        for table, definition in ((source, 'K NUMBER(10,0), AMT NUMBER(18,2), TXT VARCHAR(200)'), (fast, columns), (base, columns)):
            creating = table
            sql(f'CREATE TABLE {table} ({definition})')
            created.append(table)
            creating = None
        generator = (f'INSERT INTO {source} SELECT MOD(N,100)::NUMBER(10,0), '
                     'IFF(MOD(N,17)=0,NULL,MOD(N,10000)/100)::NUMBER(18,2), '
                     "IFF(MOD(N,13)=0,NULL,'商品-' || MOD(N,100)::VARCHAR) "
                     f'FROM (SELECT SEQ4() AS N FROM TABLE(GENERATOR(ROWCOUNT=>{args.rows})))')
        sql(generator)
        report['generator'] = generator.replace(source, '<source>')
        source_count, group_count = map(int, sql(f'SELECT COUNT(*), COUNT(DISTINCT K) FROM {source}').split('\t'))
        if source_count != args.rows:
            raise RuntimeError(f'incorrect source count: {source_count}')
        report['groups'] = group_count
        for mode, target in (('pushdown', fast), ('baseline', base)):
            path = args.output.parent / f'{run_id}-{mode}.toml'
            with path.open('x', encoding='utf-8') as file:
                file.write(pipeline(source, target))
            paths.append(path)
        save()
        for round_no in range(args.runs + 1):
            order = ('pushdown', 'baseline') if round_no % 2 == 0 else ('baseline', 'pushdown')
            for mode in order:
                target, path = (fast, paths[0]) if mode == 'pushdown' else (base, paths[1])
                sql(f'DELETE FROM {target}')
                env = dict(os.environ, HOPPIN_SNOWFLAKE_PUSHDOWN='1')
                if mode == 'pushdown':
                    env['HOPPIN_SNOWFLAKE_AGGREGATE_PUSHDOWN'] = '1'
                else:
                    env.pop('HOPPIN_SNOWFLAKE_AGGREGATE_PUSHDOWN', None)
                start = time.perf_counter()
                result = subprocess.run([str(args.binary), 'run', '--json', str(path)], capture_output=True, text=True, env=env)
                seconds = time.perf_counter() - start
                if result.returncode:
                    raise RuntimeError(f'{mode} failed: {result.stderr.strip()} {result.stdout.strip()}')
                summary = json.loads(result.stdout)
                if (summary.get('rows_read') != args.rows or summary.get('rows_written') != group_count
                        or summary.get('rows_rejected') != 0):
                    raise RuntimeError(f'{mode}: incorrect pipeline counts: {summary}')
                used = 'Snowflake pushdown: aggregation executed' in result.stderr
                if used != (mode == 'pushdown'):
                    raise RuntimeError(f'{mode}: unexpected execution path: {result.stderr.strip()}')
                report['results'].append({'round': round_no, 'warmup': round_no == 0,
                                          'variant': mode, 'seconds': seconds})
                save()
                print(json.dumps(report['results'][-1]), flush=True)
            difference = sql(f'SELECT COUNT(*) FROM ((SELECT * FROM {fast} MINUS SELECT * FROM {base}) UNION ALL (SELECT * FROM {base} MINUS SELECT * FROM {fast}))')
            if difference != '0':
                raise RuntimeError(f'output differs: {difference}')
        for mode in ('pushdown', 'baseline'):
            times = [r['seconds'] for r in report['results'] if not r['warmup'] and r['variant'] == mode]
            report[mode] = {'median_seconds': statistics.median(times), 'min_seconds': min(times), 'max_seconds': max(times)}
        report['complete'] = True
    finally:
        if creating is not None:
            cleanup_errors.append(f'creation of {creating} was not confirmed; inspect it before removing it')
        for table in reversed(created):
            try:
                sql(f'DROP TABLE IF EXISTS {table}')
            except Exception as error:
                cleanup_errors.append(f'table {table}: {error}')
        for path in paths:
            path.unlink(missing_ok=True)
        report['cleanup_errors'] = cleanup_errors
        save()
        out.close()
        if cleanup_errors:
            print('Cleanup failed: ' + '; '.join(cleanup_errors), file=sys.stderr)
    return bool(cleanup_errors)


if __name__ == '__main__':
    sys.exit(main())
