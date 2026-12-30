#!/usr/bin/env python3
"""Time `fuzzy-lookup` (Levenshtein, up to 3 edits) in two or more Hoppin builds.

2,000 company names with up to two typos are looked up in 20,000, once with
Japanese and once with Chinese names, keeping the closest match or all of up
to five. All builds must write byte-identical files. The report also counts
how many master names the length check leaves as candidates: two texts whose
lengths differ by more than 3 cannot be within 3 edits.

  python3 benchmarks/compare_fuzzy.py \
    --build 0.8.34=/path/to/old/hoppin --build next=target/release/hoppin \
    --runs 5 --output /tmp/fuzzy.json
"""
import argparse
from collections import Counter
import json
import os
from pathlib import Path
import platform
import random
import statistics
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from compare_builds import sha256, timed_run  # noqa: E402

MAX_DISTANCE = 3
# (places, middle characters, trades, company prefix)
NAMES = {
    'Japanese': ('東京大阪京都横浜名古屋札幌福岡神戸仙台広島',
                 'アイウエオカキクケコサシスセソタチツテトナニヌネノ',
                 '商事物産工業製作所電機建設運輸食品化学興産', '株式会社'),
    'Chinese': ('北京上海广州深圳杭州南京成都重庆天津武汉',
                '华泰恒盛宏达鑫源瑞丰金龙天成永兴盈科嘉诚博远信达',
                '贸易科技实业制造电器建设运输食品化工投资', '有限公司'),
}
PIPELINE = '''format = 1
name = "fuzzy"
[[steps]]
name = "master"
type = "csv-input"
file = "master.csv"
header = true
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
header = true
[[steps]]
name = "match"
type = "fuzzy-lookup"
from = "master"
column = "q"
lookup-column = "name"
algorithm = "levenshtein"
mode = "{mode}"
max = {max}
max-matches = 5
score-column = "d"
values = [{{ column = "code", name = "code" }}]
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
[[hops]]
from = "in"
to = "match"
[[hops]]
from = "master"
to = "match"
[[hops]]
from = "match"
to = "out"
'''


def prepare(root, language):
    places, middle, trades, company = NAMES[language]
    random.seed(1)

    def name():
        return (random.choice([company, '']) + places[random.randrange(0, 20, 2):][:2]
                + ''.join(random.choice(middle) for _ in range(random.randint(2, 6)))
                + trades[random.randrange(0, 20, 2):][:2])

    def typo(text):
        chars = list(text)
        for _ in range(random.randint(0, 2)):
            chars[random.randrange(len(chars))] = random.choice(middle)
        return ''.join(chars)

    master = [name() for _ in range(20_000)]
    queries = [typo(random.choice(master)) for _ in range(2_000)]
    (root / 'master.csv').write_text(
        'name,code\n' + ''.join(f'{n},{i}\n' for i, n in enumerate(master)), encoding='utf-8')
    (root / 'in.csv').write_text(
        'id,q\n' + ''.join(f'{i},{q}\n' for i, q in enumerate(queries)), encoding='utf-8')
    lengths = Counter(len(n) for n in master)
    kept = sum(count for q in queries for length, count in lengths.items()
               if abs(length - len(q)) <= MAX_DISTANCE)
    return {'pairs': len(queries) * len(master), 'pairs_within_length': kept}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--build', action='append', required=True, help='name=path of a hoppin binary')
    parser.add_argument('--runs', type=int, default=5)
    parser.add_argument('--work-dir', default=tempfile.gettempdir())
    parser.add_argument('--output', type=Path, required=True, help='JSON report; must not exist')
    args = parser.parse_args()
    if args.output.exists():
        parser.error(f'{args.output} already exists')
    builds = {name: str(Path(path).resolve()) for name, path in (b.split('=', 1) for b in args.build)}
    results = []
    with tempfile.TemporaryDirectory(prefix='hoppin-fuzzy-', dir=args.work_dir) as temp:
        root = Path(temp)
        for language in NAMES:
            candidates = prepare(root, language)
            for mode in ('closest', 'all'):
                (root / 'fuzzy.toml').write_text(PIPELINE.format(mode=mode, max=MAX_DISTANCE), encoding='utf-8')
                samples = {name: [] for name in builds}
                expected = None
                for turn in range(args.runs):
                    for name in list(builds) if turn % 2 == 0 else list(reversed(builds)):
                        (root / 'out.csv').unlink(missing_ok=True)
                        seconds, rss = timed_run([builds[name], 'run', 'fuzzy.toml'], root)
                        actual = sha256(root / 'out.csv')
                        expected = expected or actual
                        if actual != expected:
                            raise ValueError(f'{language} {mode}: the output of {name} differs')
                        samples[name].append({'seconds': round(seconds, 4), 'peak_rss_bytes': rss})
                timed = {name: {'median_seconds': statistics.median(s['seconds'] for s in taken),
                                'samples': taken} for name, taken in samples.items()}
                results.append({'names': language, 'mode': mode, 'output_sha256': expected,
                                **candidates, 'builds': timed})
                print(f'{language} {mode}: ' + ', '.join(
                    f'{n} {b["median_seconds"]:.2f} s' for n, b in timed.items()), file=sys.stderr)
    report = {'platform': platform.platform(), 'cpus': os.cpu_count(), 'runs': args.runs,
              'builds': {name: {'version': subprocess.run([path, '--version'], capture_output=True, text=True,
                                                          check=True).stdout.strip(),
                                'binary_sha256': sha256(Path(path))} for name, path in builds.items()},
              'results': results}
    args.output.write_text(json.dumps(report, indent=2, ensure_ascii=False) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()
