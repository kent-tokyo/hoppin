#!/usr/bin/env python3
"""Run the same Apache Hop pipelines in Apache Hop and in Hoppin and time both.

The script writes one .hpl file per task. Hop runs the file with hop-run.sh;
Hoppin imports the same file with `hoppin hop import` and runs the result.
Runs alternate, each in a fresh process, and both outputs must hold the same
rows, otherwise the script stops. Needs the Python package xlsxwriter.

  python3 benchmarks/compare_hop.py --hop /path/to/hop \
    --hoppin target/release/hoppin \
    --generator target/release/examples/gen_sales \
    --rows 1000000 --runs 5 --output /tmp/hop.json
"""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import sys
import tempfile
from xml.sax.saxutils import escape

sys.path.insert(0, str(Path(__file__).resolve().parent))
from compare_builds import sha256, timed_run  # noqa: E402

COLUMNS = ['伝票番号', '売上日', '店舗', '商品名', '数量', '単価', '金額', '備考']
NUMBERS = {'数量', '単価', '金額'}


def transform(name, kind, body, copies=1):
    return (f'<transform><name>{name}</name><type>{kind}</type><distribute>Y</distribute>'
            f'<copies>{copies}</copies><partitioning><method>none</method><schema_name/></partitioning>'
            f'{body}<attributes/><GUI><xloc>100</xloc><yloc>100</yloc></GUI></transform>')


def field(name, kind, extra=''):
    mask = '<format>0</format>' if kind == 'Integer' else '<format/>'
    return (f'<field><name>{name}</name><type>{kind}</type>{mask}<currency/><decimal/><group/>'
            f'<length>-1</length><precision>-1</precision><trim_type>none</trim_type>{extra}</field>')


def csv_input(name, file, columns, encoding='UTF-8', typed=True):
    fields = ''.join(field(c, 'Integer' if typed and c in NUMBERS else 'String') for c in columns)
    return transform(name, 'CSVInput', f'<filename>${{DIR}}/{file}</filename><separator>,</separator>'
                     '<enclosure>"</enclosure><header>Y</header><buffer_size>50000</buffer_size>'
                     '<lazy_conversion>N</lazy_conversion><add_filename_result>N</add_filename_result>'
                     f'<parallel>N</parallel><newline_possible>N</newline_possible><encoding>{encoding}</encoding>'
                     f'<fields>{fields}</fields>')


def csv_output(name, columns):
    """columns: (name, type) pairs"""
    fields = ''.join(field(c, k, '<nullif/>') for c, k in columns)
    return transform(name, 'TextFileOutput', '<separator>,</separator><enclosure>"</enclosure>'
                     '<enclosure_forced>N</enclosure_forced><enclosure_fix_disabled>N</enclosure_fix_disabled>'
                     '<header>Y</header><footer>N</footer><format>UNIX</format><compression>None</compression>'
                     '<encoding>UTF-8</encoding><create_parent_folder>Y</create_parent_folder>'
                     '<file><name>${OUT}</name><extention/><append>N</append><split>N</split><haspartno>N</haspartno>'
                     '<add_date>N</add_date><add_time>N</add_time><pad>N</pad><fast_dump>N</fast_dump>'
                     f'<splitevery/></file><fields>{fields}</fields>')


def typed(columns):
    return [(c, 'Integer' if c in NUMBERS else 'String') for c in columns]


def texts(columns):
    return [(c, 'String') for c in columns]


def pipeline(name, transforms, hops):
    order = ''.join(f'<hop><from>{a}</from><to>{b}</to><enabled>Y</enabled></hop>' for a, b in hops)
    parameters = ''.join(f'<parameter><name>{p}</name><default_value/><description/></parameter>'
                         for p in ('DIR', 'OUT'))
    return ('<?xml version="1.0" encoding="UTF-8"?>\n<pipeline><info>'
            f'<name>{escape(name)}</name><name_sync_with_filename>N</name_sync_with_filename>'
            f'<pipeline_type>Normal</pipeline_type><parameters>{parameters}</parameters></info><notepads/>'
            f'<order>{order}</order>{"".join(transforms)}<transform_error_handling/><attributes/></pipeline>\n')


def tasks(rows, excel_rows):
    """(key, label, rows, pipeline text, output extension, row order matters)"""
    source = csv_input('in', 'sales.utf-8.csv', COLUMNS)
    out = csv_output('out', typed(COLUMNS))
    yield ('startup', 'Start-up (one row)', 1, pipeline('startup', [
        csv_input('in', 'one.csv', ['番号', '顧客']), csv_output('out', texts(['番号', '顧客']))], [('in', 'out')]), 'csv', True)
    yield ('convert', 'CSV, CP932 → UTF-8', rows, pipeline('convert', [
        csv_input('in', 'sales.cp932.csv', COLUMNS, 'MS932', typed=False), csv_output('out', texts(COLUMNS))],
        [('in', 'out')]), 'csv', True)
    excel_fields = ''.join(field(c, 'Integer' if c in NUMBERS else 'String', '<repeat>N</repeat>')
                           for c in COLUMNS)
    yield ('excel_read', 'Excel → CSV', excel_rows, pipeline('excel_read', [
        transform('in', 'ExcelInput', '<header>Y</header><noempty>Y</noempty><stoponempty>N</stoponempty>'
                  '<limit>0</limit><accept_filenames>N</accept_filenames><file><name>${DIR}/sales.xlsx</name><filemask/>'
                  '<exclude_filemask/><file_required>N</file_required><include_subfolders>N</include_subfolders></file>'
                  f'<fields>{excel_fields}</fields><sheets><sheet><name>Sheet1</name><startrow>0</startrow>'
                  '<startcol>0</startcol></sheet></sheets><strict_types>N</strict_types><error_ignored>N</error_ignored>'
                  '<error_line_skipped>N</error_line_skipped><spreadsheet_type>SAX_POI</spreadsheet_type>'),
        out], [('in', 'out')]), 'csv', True)
    sort = ''.join(f'<field><name>{c}</name><ascending>Y</ascending><case_sensitive>Y</case_sensitive>'
                   '<collator_enabled>N</collator_enabled><collator_strength>0</collator_strength>'
                   '<presorted>N</presorted></field>' for c in ('店舗', '伝票番号'))
    yield ('sort', 'Sort by two text columns', rows, pipeline('sort', [source, transform(
        'sort', 'SortRows', '<directory>${java.io.tmpdir}</directory><prefix>out</prefix>'
        '<sort_size>1000000</sort_size><free_memory/><compress>N</compress><compress_variable/>'
        f'<unique_rows>N</unique_rows><fields>{sort}</fields>'), out],
        [('in', 'sort'), ('sort', 'out')]), 'csv', True)
    yield ('group', 'Group by two columns, sum and count', rows, pipeline('group', [source, transform(
        'group', 'MemoryGroupBy', '<give_back_row>N</give_back_row><group><field><name>店舗</name></field>'
        '<field><name>商品名</name></field></group><fields><field><aggregate>売上</aggregate><subject>金額</subject>'
        '<type>SUM</type><valuefield/></field><field><aggregate>件数</aggregate><subject>伝票番号</subject>'
        '<type>COUNT_ALL</type><valuefield/></field></fields>'),
        csv_output('out', texts(['店舗', '商品名']) + [('売上', 'Integer'), ('件数', 'Integer')])],
        [('in', 'group'), ('group', 'out')]), 'csv', False)
    yield ('lookup', 'Look up a 100,000-row master', rows, pipeline('lookup', [
        source, csv_input('master', 'master.csv', ['番号', '顧客']), transform(
            'lookup', 'StreamLookup', '<from>master</from><input_sorted>N</input_sorted>'
            '<preserve_memory>N</preserve_memory><sorted_list>N</sorted_list><integer_pair>N</integer_pair>'
            '<lookup><key><name>伝票番号</name><field>番号</field></key><value><name>顧客</name><rename>顧客名</rename>'
            '<default>なし</default><type>String</type></value></lookup>'),
        csv_output('out', typed(COLUMNS) + [('顧客名', 'String')])],
        [('in', 'lookup'), ('master', 'lookup'), ('lookup', 'out')]), 'csv', True)
    condition = ('<send_true_to>calc</send_true_to><send_false_to/><compare><condition><negated>N</negated>'
                 '<leftvalue>数量</leftvalue><function>&gt;=</function><rightvalue/><value><name>constant</name>'
                 '<type>Integer</type><text>5</text><length>-1</length><precision>0</precision><isnull>N</isnull>'
                 '<mask>####0;-####0</mask></value></condition></compare>')

    def calculation(name, kind, a, b=''):
        return (f'<calculation><field_name>{name}</field_name><calc_type>{kind}</calc_type><field_a>{a}</field_a>'
                f'<field_b>{b}</field_b><field_c/><value_type>Integer</value_type><value_length>-1</value_length>'
                '<value_precision>-1</value_precision><remove>N</remove><conversion_mask/><decimal_symbol/>'
                '<grouping_symbol/><currency_symbol/></calculation>')
    yield ('filter', 'Filter and calculate', rows, pipeline('filter', [
        source, transform('filter', 'FilterRows', condition), transform(
            'calc', 'Calculator', '<failIfNoFile>Y</failIfNoFile>' + calculation('検算', 'MULTIPLY', '数量', '単価')
            + calculation('差額', 'SUBTRACT', '検算', '金額') + calculation('合計', 'ADD', '検算', '数量')),
        csv_output('out', typed(COLUMNS) + [(c, 'Integer') for c in ('検算', '差額', '合計')])],
        [('in', 'filter'), ('filter', 'calc'), ('calc', 'out')]), 'csv', True)


def fingerprint(path, ordered):
    """Digest of the parsed rows, so that only different values count."""
    digest, count = hashlib.sha256(), 0
    with path.open(encoding='utf-8', newline='') as stream:
        rows = ('\x1f'.join(row) + '\x1e' for row in csv.reader(stream))
        digest.update(next(rows, '').encode())
        for count, row in enumerate(rows if ordered else sorted(rows), 1):
            digest.update(row.encode())
    return digest.hexdigest(), count


def write_workbook(source, target):
    """A workbook as Excel saves it: shared strings and number cells."""
    import xlsxwriter
    with source.open(encoding='utf-8', newline='') as stream, xlsxwriter.Workbook(str(target)) as book:
        sheet = book.add_worksheet('Sheet1')
        for y, row in enumerate(csv.reader(stream)):
            for x, value in enumerate(row):
                if y and COLUMNS[x] in NUMBERS:
                    sheet.write_number(y, x, int(value))
                else:
                    sheet.write_string(y, x, value)


def execute(args, root):
    hoppin, generator, hop = (str(Path(p).resolve()) for p in (args.hoppin, args.generator, args.hop))
    for encoding in ('utf-8', 'cp932'):
        subprocess.run([generator, str(args.rows), encoding, str(root / f'sales.{encoding}.csv')],
                       check=True, capture_output=True)
    subprocess.run([generator, str(args.excel_rows), 'utf-8', str(root / 'excel.csv')], check=True, capture_output=True)
    write_workbook(root / 'excel.csv', root / 'sales.xlsx')
    with (root / 'master.csv').open('w', encoding='utf-8', newline='\n') as stream:
        stream.write('番号,顧客\n')
        stream.writelines(f'A-{i * 10:08},顧客{i:06}\n' for i in range(100_000))
    (root / 'one.csv').write_text('番号,顧客\n1,東京\n', encoding='utf-8')
    # Hop writes its log and audit files here, not into its installation.
    os.environ.update(HOP_AUDIT_FOLDER=str(root / 'audit'), HOP_OPTIONS=args.hop_options)
    # Java options meant for other programs would change Hop's speed.
    for name in ('JAVA_TOOL_OPTIONS', '_JAVA_OPTIONS'):
        os.environ.pop(name, None)
    engines = ('hop', 'hoppin')
    results = []
    selected = [t for t in tasks(args.rows, args.excel_rows) if not args.only or t[0] in args.only]
    for key, label, count, text, extension, ordered in selected:
        hpl = root / f'{key}.hpl'
        hpl.write_text(text, encoding='utf-8')
        subprocess.run([hoppin, 'hop', 'import', str(hpl), '-o', str(root / f'{key}.hoppin.toml')],
                       cwd=root, check=True, capture_output=True)
        outputs = {e: root / f'{key}.{e}.{extension}' for e in engines}
        commands = {
            'hop': [f'{hop}/hop-run.sh', '-r', 'local', '-l', 'Minimal', '-f', str(hpl),
                    '-p', f'DIR={root},OUT={outputs["hop"]}'],
            'hoppin': [hoppin, 'run', '--param', f'DIR={root}', '--param', f'OUT={outputs["hoppin"]}',
                       str(root / f'{key}.hoppin.toml')]}
        samples = {e: [] for e in engines}
        expected = None
        for turn in range(args.warmup + args.runs):
            for engine in engines if turn % 2 == 0 else reversed(engines):
                outputs[engine].unlink(missing_ok=True)
                seconds, rss = timed_run(commands[engine], root)
                found = fingerprint(outputs[engine], ordered)
                expected = expected or found
                if found != expected:
                    raise ValueError(f'{label}: the rows of {engine} differ: {found[1]} rows, expected {expected[1]}')
                if turn >= args.warmup:
                    samples[engine].append({'seconds': round(seconds, 4), 'peak_rss_bytes': rss})
        medians = {e: statistics.median(s['seconds'] for s in samples[e]) for e in engines}
        results.append({'task': key, 'label': label, 'rows': count, 'output_rows': expected[1],
                        'rows_sha256': expected[0], 'pipeline_sha256': sha256(hpl),
                        'engines': {e: {'median_seconds': medians[e], 'median_peak_rss_bytes': statistics.median(
                            s['peak_rss_bytes'] for s in samples[e]), 'samples': samples[e]} for e in engines}})
        print(f'{label}: Hop {medians["hop"]:.2f} s, Hoppin {medians["hoppin"]:.2f} s', file=sys.stderr)
    version = subprocess.run([hoppin, '--version'], capture_output=True, text=True, check=True).stdout.strip()
    return {'platform': platform.platform(), 'cpus': os.cpu_count(), 'hoppin': version,
            'hoppin_binary_sha256': sha256(Path(hoppin)), 'hop_options': args.hop_options,
            'runs': args.runs, 'warmup': args.warmup, 'results': results}


def markdown(report):
    lines = ['| Task | Rows | Hop | Hoppin | Hop / Hoppin | Same, without start-up | Hop memory | Hoppin memory |',
             '|---|---:|---:|---:|---:|---:|---:|---:|']
    start = {e: v['median_seconds'] for r in report['results'] if r['task'] == 'startup' for e, v in r['engines'].items()}
    for r in report['results']:
        hop, hoppin = r['engines']['hop'], r['engines']['hoppin']
        net = '–'
        # A task no slower than start-up alone leaves nothing to divide by.
        if start and r['task'] != 'startup' and hoppin['median_seconds'] > start['hoppin']:
            net = f'{(hop["median_seconds"] - start["hop"]) / (hoppin["median_seconds"] - start["hoppin"]):.1f}×'
        lines.append(f'| {r["label"]} | {r["rows"]:,} | {hop["median_seconds"]:.2f} s | {hoppin["median_seconds"]:.2f} s '
                     f'| {hop["median_seconds"] / hoppin["median_seconds"]:.1f}× | {net} | {hop["median_peak_rss_bytes"] / 1048576:.0f} MiB '
                     f'| {hoppin["median_peak_rss_bytes"] / 1048576:.0f} MiB |')
    return '\n'.join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--hop', required=True, help='folder of the Apache Hop client (with hop-run.sh)')
    parser.add_argument('--hoppin', required=True)
    parser.add_argument('--generator', required=True, help='the built gen_sales example')
    parser.add_argument('--rows', type=int, default=1_000_000)
    parser.add_argument('--excel-rows', type=int, default=100_000)
    parser.add_argument('--runs', type=int, default=5)
    parser.add_argument('--warmup', type=int, default=1)
    parser.add_argument('--hop-options', default='-Xmx2048m', help="Java options for Hop (default: Hop's own default)")
    parser.add_argument('--only', action='append', help='run only this task (repeatable)')
    parser.add_argument('--work-dir', default=tempfile.gettempdir())
    parser.add_argument('--output', type=Path, required=True, help='JSON report; must not exist')
    args = parser.parse_args()
    if args.output.exists():
        parser.error(f'{args.output} already exists')
    with tempfile.TemporaryDirectory(prefix='hoppin-hop-', dir=args.work_dir) as temp:
        report = execute(args, Path(temp))
    args.output.write_text(json.dumps(report, indent=2, ensure_ascii=False) + '\n', encoding='utf-8')
    print(markdown(report))


if __name__ == '__main__':
    main()
