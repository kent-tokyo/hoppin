#!/usr/bin/env python3
"""Draw the charts of README.md and README.ja.md from the JSON records.

  python3 benchmarks/charts.py      # writes benchmarks/charts/*.svg
"""
import json
from pathlib import Path
from xml.sax.saxutils import escape

HERE = Path(__file__).resolve().parent
THEMES = {
    'light': {'surface': '#ffffff', 'ink': '#191919', 'muted': '#666666', 'axis': '#c2c2c2',
              'hoppin': '#257de0', 'other': '#a3a3a3'},
    'dark': {'surface': '#191919', 'ink': '#efefef', 'muted': '#9c9c9c', 'axis': '#474747',
             'hoppin': '#338ced', 'other': '#7a7a7a'},
}
FONT = "system-ui, -apple-system, 'Segoe UI', 'Hiragino Sans', 'Noto Sans CJK JP', 'Yu Gothic UI', sans-serif"
WIDTH, LEFT, RIGHT, BAR, ROW = 760, 250, 84, 16, 56


def text(x, y, value, fill, size=13, weight=400, anchor='start'):
    return (f'<text x="{x:.0f}" y="{y:.0f}" fill="{fill}" font-size="{size}" font-weight="{weight}" '
            f'text-anchor="{anchor}">{escape(value)}</text>')


def bar(x, y, width, fill):
    """Square at the baseline, rounded at the end."""
    width = max(width, 2)
    r = min(4, width / 2)
    return (f'<path d="M{x} {y}h{width - r:.1f}a{r} {r} 0 0 1 {r} {r}v{BAR - 2 * r}a{r} {r} 0 0 1 -{r} {r}'
            f'h-{width - r:.1f}z" fill="{fill}"/>')


def chart(title, subtitle, names, rows, unit, theme):
    """rows: (label, note, other value, Hoppin value)"""
    c = THEMES[theme]
    top, height = 104, 104 + ROW * len(rows) + 8
    scale = (WIDTH - LEFT - RIGHT) / max(max(r[2:]) for r in rows)
    summary = '; '.join(f'{r[0]}: {names[0]} {r[2]:{unit[1]}}{unit[0]}, {names[1]} {r[3]:{unit[1]}}{unit[0]}' for r in rows)
    parts = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {height}" width="{WIDTH}" height="{height}" '
             f'role="img" aria-label="{escape(title + ". " + summary, {chr(34): "&quot;"})}" font-family="{FONT}">',
             f'<rect width="{WIDTH}" height="{height}" fill="{c["surface"]}"/>',
             text(16, 30, title, c['ink'], 18, 600), text(16, 52, subtitle, c['muted'])]
    x = 16
    for name, fill in ((names[1], c['hoppin']), (names[0], c['other'])):
        parts += [f'<rect x="{x}" y="70" width="12" height="12" rx="3" fill="{fill}"/>', text(x + 18, 81, name, c['ink'])]
        x += 40 + 8 * len(name)
    for i, (label, note, other, hoppin) in enumerate(rows):
        y = top + i * ROW
        parts += [text(16, y + 15, label, c['ink'], 14), text(16, y + 33, note, c['muted'], 13)]
        for value, fill, dy in ((hoppin, c['hoppin'], 0), (other, c['other'], BAR + 2)):
            parts += [bar(LEFT, y + dy, value * scale, fill),
                      text(LEFT + max(value * scale, 2) + 6, y + dy + 13, f'{value:{unit[1]}}{unit[0]}', c['ink'])]
    parts += [f'<path d="M{LEFT} {top - 6}V{height - 12}" stroke="{c["axis"]}"/>', '</svg>\n']
    return '\n'.join(parts)


def load(name):
    return {r['task']: r for r in json.loads((HERE / name).read_text(encoding='utf-8'))['results']}


def rows_label(count, language):
    if language == 'ja':
        return f'{count // 10_000:,} 万行'
    return f'{count // 1_000_000}M rows'


def chart_rows(records, other, labels, language, key):
    """One bar pair per label, with how many times faster or smaller Hoppin is."""
    result = []
    for task, names in labels.items():
        engines = records[task]['engines']
        divide = 1048576 if key == 'median_peak_rss_bytes' else 1
        theirs, ours = engines[other][key] / divide, engines['hoppin'][key] / divide
        ratio = theirs / ours
        ratio = f'{ratio:.0f}' if ratio >= 10 else f'{ratio:.1f}'
        if key == 'median_seconds':
            note = f'{ratio}× faster' if language == 'en' else f'{ratio} 倍速い'
        else:
            note = f'1/{ratio} of the memory' if language == 'en' else f'メモリは {ratio} 分の 1'
        result.append((names[language == 'ja'], note, theirs, ours))
    return result


HOP = {'excel_read': ('Excel to CSV, 100K rows', 'Excel → CSV（10 万行）'),
       'convert': ('CSV, CP932 to UTF-8', 'CSV、CP932 → UTF-8'), 'filter': ('Filter and calculate', '絞り込みと計算'),
       'lookup': ('Look up a 100K-row master', '10 万行のマスタを参照'), 'group': ('Group, sum and count', '集計（合計と件数）'),
       'sort': ('Sort by two text columns', '文字列 2 列でソート')}
FAUCET = {'csv': ('CSV to JSON Lines', 'CSV → JSON Lines'), 'sqlite': ('SQLite to JSON Lines', 'SQLite → JSON Lines')}
CHARTS = [
    ('hop-time', 'hop-2026-12-26-0.8.18.json', 'hop', HOP, 'median_seconds', (
        ('Same .hpl file, {rows}: time', 'Median of five runs in seconds, start-up included. Shorter is better.'),
        ('同じ .hpl ファイル、{rows}の処理時間', '5 回の中央値（秒）、起動を含む。短いほど速い')),
     ('Apache Hop 2.20', 'Hoppin 0.8.18'), (' s', '.2f')),
    ('hop-memory', 'hop-2026-12-26-0.8.18.json', 'hop', HOP, 'median_peak_rss_bytes', (
        ('Same .hpl file, {rows}: peak memory', 'Median of five runs in MiB. Shorter is better.'),
        ('同じ .hpl ファイル、{rows}のピークメモリ', '5 回の中央値（MiB）。短いほど少ない')),
     ('Apache Hop 2.20', 'Hoppin 0.8.18'), (' MiB', ',.0f')),
    ('faucet-time', 'faucet-2026-12-26.json', 'faucet', FAUCET, 'median_seconds', (
        ('Export to JSON Lines, {rows}: time', 'Median of five runs in seconds, start-up included. Shorter is better.'),
        ('JSON Lines への出力、{rows}の処理時間', '5 回の中央値（秒）、起動を含む。短いほど速い')),
     ('Faucet 1.19.0', 'Hoppin 0.8.17'), (' s', '.2f')),
]


def main():
    folder = HERE / 'charts'
    folder.mkdir(exist_ok=True)
    for name, record, other, labels, key, texts, programs, unit in CHARTS:
        records = load(record)
        count = max(records[task]['rows'] for task in labels)
        for language, (title, subtitle) in zip(('en', 'ja'), texts):
            rows = chart_rows(records, other, labels, language, key)
            for theme in THEMES:
                (folder / f'{name}.{language}.{theme}.svg').write_text(
                    chart(title.format(rows=rows_label(count, language)), subtitle, programs, rows, unit, theme),
                    encoding='utf-8')


if __name__ == '__main__':
    main()
