#!/usr/bin/env python3
"""Run the same transformations in Hoppin, Polars and DuckDB and time them.

Each task reads a CSV file, transforms it and writes a CSV file. Hoppin runs
it with its own steps and with a `sql` step, Polars with a lazy query and
DuckDB with one `COPY (SELECT ...)`. The `calculate` task also runs as a
Hoppin `javascript` step. Every run is a fresh process, the engines alternate,
and all outputs must hold the same rows (in the same order where the task
sorts), otherwise the script stops. Needs the Python packages polars and
duckdb, which are used only here. Linux and macOS.

  python3 benchmarks/compare_engines.py \
    --generator target/release/examples/gen_sales \
    --hoppin target/release/hoppin \
    --rows 1000000 --runs 5 --output /tmp/engines.json
"""
import argparse
import csv
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from compare_builds import sha256, timed_run  # noqa: E402

NUMBERS = ('数量', '単価', '金額')
HEAD = '''format = 1
name = "bench"
[[steps]]
name = "in"
type = "csv-input"
file = "sales.csv"
header = true
[[steps]]
name = "types"
type = "cast"
columns = { "数量" = "integer", "単価" = "integer", "金額" = "integer" }
'''
MASTER = '''[[steps]]
name = "master"
type = "csv-input"
file = "master.csv"
header = true
'''
OUT = '''[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
'''
POLARS = '''import polars as pl
s = pl.scan_csv("sales.csv", infer_schema_length=0).with_columns(pl.col("数量", "単価", "金額").cast(pl.Int64))
m = pl.scan_csv("master.csv", infer_schema_length=0)
({query}).sink_csv("out.csv")
'''
DUCKDB = '''import duckdb
c = duckdb.connect()
c.execute("CREATE VIEW sales AS SELECT * REPLACE (CAST(数量 AS BIGINT) AS 数量, CAST(単価 AS BIGINT) AS 単価, "
          "CAST(金額 AS BIGINT) AS 金額) FROM read_csv('sales.csv', header=true, all_varchar=true)")
c.execute("CREATE VIEW master AS SELECT * FROM read_csv('master.csv', header=true, all_varchar=true)")
c.execute("""COPY ({query}) TO 'out.csv' (HEADER)""")
'''


def steps(*blocks):
    """Hoppin steps in a row, after the input and its types."""
    return HEAD + ''.join(blocks) + OUT


def step(name, kind, body):
    return f'[[steps]]\nname = "{name}"\ntype = "{kind}"\n{body}\n'


def graph(extra_steps, edges):
    hops = ''.join(f'[[hops]]\nfrom = "{a}"\nto = "{b}"\n' for a, b in edges)
    return HEAD + extra_steps + OUT + hops


def sql(query, joined=False):
    body = f'sql = """{query}"""' + ('\nwith = "master"' if joined else '')
    q = step('q', 'sql', body)
    if joined:
        return graph(MASTER + q, [('in', 'types'), ('types', 'q'), ('master', 'q'), ('q', 'out')])
    return steps(q)


# name: (label, ordered, Hoppin steps, SQL for Hoppin, Polars expression, SQL for DuckDB)
def tasks():
    condition = "数量 >= 5 AND 店舗 <> '仙台店'"
    yield ('filter', 'Filter rows', False,
           steps(step('f', 'filter', 'condition = "数量 >= 5 and 店舗 <> \'仙台店\'"')),
           f'SELECT * FROM types WHERE {condition}',
           's.filter((pl.col("数量") >= 5) & (pl.col("店舗") != "仙台店"))',
           f'SELECT * FROM sales WHERE {condition}')
    case = "金額 + 数量 * 10 AS 合計, CASE WHEN 金額 >= 50000 THEN '大' ELSE '小' END AS 区分"
    yield ('calculate', 'Calculate two columns', False,
           steps(step('c', 'calc', 'columns = { "合計" = "金額 + 数量 * 10", "区分" = "if(金額 >= 50000, \'大\', \'小\')" }')),
           f'SELECT *, {case} FROM types',
           's.with_columns((pl.col("金額") + pl.col("数量") * 10).alias("合計"), '
           'pl.when(pl.col("金額") >= 50000).then(pl.lit("大")).otherwise(pl.lit("小")).alias("区分"))',
           f'SELECT *, {case} FROM sales')
    group = 'SELECT 店舗, 商品名, SUM(金額) AS 売上, COUNT(*) AS 件数 FROM {} GROUP BY 店舗, 商品名 ORDER BY 店舗, 商品名'
    yield ('group', 'Group by two columns', True,
           steps(step('g', 'group-by', 'group = ["店舗", "商品名"]\n'
                      'aggregates = { "売上" = "sum(金額)", "件数" = "count()" }')),
           group.format('types'),
           's.group_by("店舗", "商品名").agg(pl.col("金額").sum().alias("売上"), pl.len().alias("件数"))'
           '.sort("店舗", "商品名")',
           group.format('sales'))
    order = 'SELECT * FROM {} ORDER BY 店舗, 商品名, 伝票番号'
    yield ('sort', 'Sort by three text columns', True,
           steps(step('s', 'sort', 'columns = ["店舗", "商品名", "伝票番号"]')),
           order.format('types'),
           's.sort("店舗", "商品名", "伝票番号")',
           order.format('sales'))
    join = 'SELECT s.*, m.顧客名 FROM {} AS s LEFT JOIN master AS m ON s.伝票番号 = m.伝票番号'
    yield ('join', 'Left join a 100,000-row table', False,
           graph(MASTER + step('j', 'join', 'left = "types"\nright = "master"\nkeys = ["伝票番号"]\nhow = "left"')
                 # The join keeps the key of both sides.
                 + step('r', 'remove', 'columns = ["伝票番号_1"]'),
                 [('in', 'types'), ('types', 'j'), ('master', 'j'), ('j', 'r'), ('r', 'out')]),
           join.format('types'),
           's.join(m, on="伝票番号", how="left")',
           join.format('sales'))
    distinct = 'SELECT DISTINCT 店舗, 商品名, 数量 FROM {}'
    yield ('distinct', 'Distinct values of three columns', False,
           steps(step('p', 'select', 'columns = ["店舗", "商品名", "数量"]'), step('u', 'unique', '')),
           distinct.format('types'),
           's.select("店舗", "商品名", "数量").unique()',
           distinct.format('sales'))
    window = ('SELECT *, LAG(金額) OVER (PARTITION BY 店舗 ORDER BY 伝票番号) AS 前回 FROM {} '
              'ORDER BY 店舗, 伝票番号')
    yield ('window', 'Previous value per group', True,
           steps(step('s', 'sort', 'columns = ["店舗", "伝票番号"]'),
                 step('w', 'window', 'columns = { "前回" = "lag(金額)" }\ngroup = ["店舗"]')),
           window.format('types'),
           's.sort("店舗", "伝票番号").with_columns(pl.col("金額").shift(1).over("店舗").alias("前回"))',
           window.format('sales'))


JAVASCRIPT = steps(step('j', 'javascript', '''script = """
var goukei = 金額 + 数量 * 10;
var kubun = 金額 >= 50000 ? '大' : '小';
"""
outputs = [{ variable = "goukei", column = "合計", type = "integer" }, { variable = "kubun", column = "区分", type = "string" }]'''))


def read_rows(path, ordered):
    with path.open(encoding='utf-8', newline='') as stream:
        rows = list(csv.reader(stream))
    return rows[:1] + rows[1:] if ordered else rows[:1] + sorted(rows[1:])


def prepare(root, args):
    subprocess.run([args.generator, str(args.rows), 'utf-8', str(root / 'sales.csv')],
                   check=True, capture_output=True)
    with (root / 'master.csv').open('w', encoding='utf-8', newline='') as stream:
        writer = csv.writer(stream, lineterminator='\n')
        writer.writerow(['伝票番号', '顧客名'])
        writer.writerows([f'A-{i * 7:08}', f'顧客{i}'] for i in range(min(100_000, args.rows // 7)))


def commands(root, task):
    name, _, ordered, native, query, polars, duck = task
    files = {'hoppin': ('native.toml', native), 'hoppin sql': ('sql.toml', sql(query, name == 'join')),
             'polars': ('polars_task.py', POLARS.format(query=polars)),
             'duckdb': ('duckdb_task.py', DUCKDB.format(query=duck))}
    if name == 'calculate':
        files['hoppin javascript'] = ('js.toml', JAVASCRIPT)
    result = {}
    for engine, (file, text) in files.items():
        (root / file).write_text(text, encoding='utf-8')
        result[engine] = [sys.executable, file] if file.endswith('.py') else [HOPPIN, 'run', file]
    return result


def measure(root, label, run, ordered, args):
    samples = {engine: [] for engine in run}
    expected = None
    for turn in range(args.warmup + args.runs):
        for engine in list(run) if turn % 2 == 0 else list(reversed(run)):
            (root / 'out.csv').unlink(missing_ok=True)
            seconds, rss = timed_run(run[engine], root)
            if turn == 0:
                actual = read_rows(root / 'out.csv', ordered)
                if expected is None:
                    expected = actual
                elif actual != expected:
                    raise ValueError(f'{label}: the output of {engine} differs')
            if turn >= args.warmup:
                samples[engine].append({'seconds': round(seconds, 4), 'peak_rss_bytes': rss})
    result = {engine: {'median_seconds': statistics.median(s['seconds'] for s in taken),
                       'median_peak_rss_bytes': statistics.median(s['peak_rss_bytes'] for s in taken),
                       'samples': taken} for engine, taken in samples.items()}
    print(f'{label}: ' + ', '.join(f'{e} {r["median_seconds"]:.2f} s' for e, r in result.items()), file=sys.stderr)
    return result, len(expected) - 1


def main():
    global HOPPIN
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--hoppin', required=True)
    parser.add_argument('--generator', required=True, help='the built gen_sales example')
    parser.add_argument('--rows', type=int, default=1_000_000)
    parser.add_argument('--runs', type=int, default=5)
    parser.add_argument('--warmup', type=int, default=1)
    parser.add_argument('--only', action='append', help='run only this task (repeatable)')
    parser.add_argument('--work-dir', default=tempfile.gettempdir())
    parser.add_argument('--output', type=Path, required=True, help='JSON report; must not exist')
    args = parser.parse_args()
    if args.output.exists():
        parser.error(f'{args.output} already exists')
    import duckdb
    import polars
    HOPPIN = str(Path(args.hoppin).resolve())
    with tempfile.TemporaryDirectory(prefix='hoppin-engines-', dir=args.work_dir) as temp:
        root = Path(temp)
        prepare(root, args)
        results = []
        for task in tasks():
            name, label, ordered = task[:3]
            if args.only and name not in args.only:
                continue
            engines, output_rows = measure(root, label, commands(root, task), ordered, args)
            results.append({'task': name, 'label': label, 'rows': args.rows, 'output_rows': output_rows,
                            'engines': engines})
        # Start-up: the same tools on a one-row file.
        small = argparse.Namespace(**{**vars(args), 'rows': 1})
        prepare(root, small)
        first = next(tasks())
        engines, output_rows = measure(root, 'Start-up (one row)', commands(root, first), False, args)
        results.append({'task': 'startup', 'label': 'Start-up (one row)', 'rows': 1, 'output_rows': output_rows,
                        'engines': engines})
    version = subprocess.run([HOPPIN, '--version'], capture_output=True, text=True, check=True).stdout.strip()
    report = {'platform': platform.platform(), 'cpus': os.cpu_count(), 'python': platform.python_version(),
              'hoppin': version, 'hoppin_binary_sha256': sha256(Path(HOPPIN)), 'polars': polars.__version__,
              'duckdb': duckdb.__version__, 'runs': args.runs, 'warmup': args.warmup, 'results': results}
    args.output.write_text(json.dumps(report, indent=2, ensure_ascii=False) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()
