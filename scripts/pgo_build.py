#!/usr/bin/env python3
"""Build `hoppin` with profile-guided optimization (PGO).

    python3 scripts/pgo_build.py build

builds an instrumented binary, runs it over generated data (the training
run), and rebuilds with the recorded profile. The result is at
target/release/hoppin (hoppin.exe on Windows). PGO changes speed only, not
output. It needs `rustup component add llvm-tools`.

    python scripts/pgo_build.py train BINARY     training run for a CLI binary
    python scripts/pgo_build.py train-python     training run for the installed
                                                 `hoppin` package (maturin --pgo)
"""
import contextlib
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
ROWS = 200_000

HEADER = ['注文番号', '受注日', '支店', '品名', '個数', '価格', '金額', '担当', '備考']
BRANCHES = ['札幌', '名古屋', '京都', '福岡', '広島', '横浜']
ITEMS = ['ノート A4', 'ボールペン（黒）', '封筒 角2', 'クリアファイル', '付箋, 大', '電卓', 'はさみ']
NOTES = ['', '', '', '至急', '"要確認"', '分納, 2回', '①㈱髙﨑']


def write_data(folder):
    """Sales-like rows: few and many distinct values, quotes, dates, decimals."""
    lines = [','.join(HEADER)]
    seed = 12345
    for n in range(ROWS):
        seed = (seed * 1103515245 + 12345) % 2147483648
        r = seed >> 8
        qty, price = 1 + r % 40, 50 + (r >> 5) % 5000
        row = [f'N{n:08d}', f'2026-{1 + r % 12:02d}-{1 + (r >> 4) % 28:02d}',
               BRANCHES[r % len(BRANCHES)], ITEMS[(r >> 3) % len(ITEMS)], str(qty),
               f'{price}.{r % 100:02d}' if r % 3 == 0 else str(price), str(qty * price),
               f'{(r >> 7) % 300:05d}', NOTES[(r >> 9) % len(NOTES)]]
        lines.append(','.join('"%s"' % v.replace('"', '""') if ',' in v or '"' in v else v for v in row))
    text = '\n'.join(lines) + '\n'
    (folder / 'in.csv').write_bytes(text.encode('utf-8'))
    (folder / 'in.cp932.csv').write_bytes(text.encode('cp932'))
    db = sqlite3.connect(folder / 'train.db')
    db.execute('CREATE TABLE sales (id TEXT, day TEXT, branch TEXT, item TEXT, qty INTEGER, price REAL, amount INTEGER)')
    db.executemany('INSERT INTO sales VALUES (?, ?, ?, ?, ?, ?, ?)',
                   ((f'N{n:08d}', '2026-12-01', BRANCHES[n % 6], ITEMS[n % 7], n % 40, n / 8, n * 3)
                    for n in range(ROWS // 2)))
    db.commit()
    db.close()


def step(name, kind, **settings):
    lines = ['[[steps]]', f'name = "{name}"', f'type = "{kind}"']
    lines += [f'{key} = {value}' for key, value in settings.items()]
    return '\n'.join(lines) + '\n'


def write_pipelines(folder):
    """Definitions that cover the usual steps; returns their file names, in run order."""
    csv_in = step('in', 'csv-input', file='"in.csv"')
    out = step('out', 'csv-output', file='"out.csv"')
    typed = csv_in + step('types', 'cast', columns='{ "個数" = "integer", "価格" = "decimal(12,2)", "金額" = "integer" }')
    definitions = {
        'excel-write': typed + step('out', 'excel-output', file='"book.xlsx"'),
        'excel-read': step('in', 'excel-input', file='"book.xlsx"') + out,
        'pass': csv_in + out,
        'calc': typed + step('f', 'filter', condition='"個数 >= 5 and 支店 <> \'京都\'"')
                + step('c', 'calc', columns='{ "税込" = "round(金額 * 1.1)", "月" = "format_date(to_date(受注日), \'yyyyMM\')", "名" = "trim(担当) || \'様\'" }') + out,
        'group': typed + step('g', 'group-by', group='["支店", "品名"]',
                              aggregates='{ "売上" = "sum(金額)", "件数" = "count()", "日数" = "count_distinct(受注日)" }') + out,
        'sort-few': typed + step('s', 'sort', columns='["支店", "品名"]') + out,
        'sort-many': typed + step('s', 'sort', columns='["支店", "注文番号 desc"]') + out,
        'json': typed + step('out', 'json-output', file='"out.json"'),
        'parquet': typed + step('out', 'parquet-output', file='"out.parquet"'),
        'sqlite-read': step('in', 'db-input', url='"sqlite://train.db"', table='"sales"') + out,
    }
    for name, text in definitions.items():
        (folder / f'{name}.toml').write_text(f'format = 1\nname = "{name}"\n{text}', encoding='utf-8')
    return [f'{name}.toml' for name in definitions]


@contextlib.contextmanager
def work_folder():
    # Windows cannot delete a file that is still open (a pooled database
    # connection), so left-over temporary files are not an error.
    folder = Path(tempfile.mkdtemp())
    try:
        yield folder
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def train(binary):
    binary = str(Path(binary).resolve())
    with work_folder() as folder:
        write_data(folder)
        commands = [['run', name] for name in write_pipelines(folder)]
        commands += [
            ['inspect', 'in.csv'], ['inspect', 'in.cp932.csv'], ['inspect', 'book.xlsx'],
            ['convert', 'in.csv', 'utf8.csv'], ['convert', 'in.cp932.csv', 'from932.csv'],
            ['convert', '--to', 'cp932', '--cp932-compat', 'in.csv', 'to932.csv'],
            ['convert', 'in.csv', 'converted.xlsx'], ['convert', 'book.xlsx', 'from-xlsx.csv'],
        ]
        for command in commands:
            done = subprocess.run([binary, *command], cwd=folder, capture_output=True)
            # 2: some rows were rejected, which is a normal result.
            if done.returncode not in (0, 2):
                sys.exit(f'training run failed: {command}\n{done.stderr.decode(errors="replace")}')


def train_python():
    import hoppin

    before = Path.cwd()
    with work_folder() as folder:
        write_data(folder)
        os.chdir(folder)
        try:
            for name in write_pipelines(folder):
                hoppin.run(name)
            len(hoppin.scan_csv('in.csv').collect())
            len(hoppin.scan_excel('book.xlsx').collect())
        finally:
            os.chdir(before)


def llvm_profdata():
    sysroot = subprocess.check_output(['rustc', '--print', 'sysroot'], text=True).strip()
    for tool in Path(sysroot, 'lib', 'rustlib').glob('*/bin/llvm-profdata*'):
        return str(tool)
    found = shutil.which('llvm-profdata')
    if not found:
        sys.exit('llvm-profdata not found: run `rustup component add llvm-tools`')
    return found


def build():
    tool = llvm_profdata()
    target = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')).resolve()
    binary = target / 'release' / ('hoppin.exe' if os.name == 'nt' else 'hoppin')
    profiles = target / 'pgo-profiles'
    shutil.rmtree(profiles, ignore_errors=True)
    profiles.mkdir(parents=True)
    merged = profiles / 'merged.profdata'
    # The encoded form keeps a path with spaces as one flag.
    flags = os.environ.get('RUSTFLAGS', '').split()

    def cargo(extra):
        env = dict(os.environ, CARGO_ENCODED_RUSTFLAGS='\x1f'.join(flags + [extra]))
        # Released binaries carry the optional connections.
        subprocess.run(['cargo', 'build', '--release', '--locked', '-p', 'hoppin',
                        '--features', 'ldap,mongodb,javascript'],
                       cwd=ROOT, env=env, check=True)

    cargo(f'-Cprofile-generate={profiles}')
    train(binary)
    subprocess.run([tool, 'merge', '-o', str(merged), str(profiles)], check=True)
    cargo(f'-Cprofile-use={merged}')
    print(binary)


if __name__ == '__main__':
    args = sys.argv[1:]
    if args == ['build']:
        build()
    elif len(args) == 2 and args[0] == 'train':
        train(args[1])
    elif args == ['train-python']:
        train_python()
    else:
        sys.exit(__doc__)
