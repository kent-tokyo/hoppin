"""Regenerates the generated Excel fixtures. Run from this directory:

    python3 generate.py

Needs openpyxl and xlsxwriter. `ja_basic.*`, `merged_layout.xls` and `encrypted_agile.xlsx` need LibreOffice and
msoffcrypto-tool; see README.md. Files from Apache POI are not generated.
"""
import datetime
import re
import zipfile

import openpyxl
import xlsxwriter
from openpyxl.styles import Font
from openpyxl.utils.datetime import CALENDAR_MAC_1904

ERA_FORMATS = [
    '[$-ja-JP-x-gannen]ggge"年"m"月"d"日";@',
    '[$-411]ggge"年"m"月"d"日"',
    'ggge"年"m"月"d"日"',
    'yyyy"年"m"月"d"日"',
    '[DBNum1][$-411]yyyy"年"m"月"d"日"',
]


def sales(path, epoch=None):
    """The sales sheet. Saved through LibreOffice as ja_basic.xlsx/.xls/.ods
    (LibreOffice drops the gannen format of G2, which then reads as a number)."""
    wb = openpyxl.Workbook()
    if epoch:
        wb.epoch = epoch
    ws = wb.active
    ws.title = "売上明細"
    ws.append(["日付", "得意先", "商品名", "数量", "金額"])
    for i in range(1, 6):
        ws.append([datetime.datetime(2026, 11, i), f"株式会社テスト{i}", "髙橋の﨑ラーメン①", i, i * 1000.5])
    ws["G1"] = "和暦"
    for row, fmt in enumerate(ERA_FORMATS, start=2):
        c = ws.cell(row=row, column=7, value=datetime.datetime(2019, 5, 1))
        c.number_format = fmt
    wb.save(path)


def two_tables(path):
    """A title, two tables side by side and a total row."""
    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "報告"
    ws["A1"] = "12月営業報告"
    for r, row in enumerate(
        [
            ["商品", "数量", "売上", None, "支店", "売上"],
            ["商品A", 10, 1000, None, "東京", 3000],
            ["商品B", 20, 2000, None, "大阪", 5000],
            ["合計", 30, 3000],
        ],
        start=3,
    ):
        for c, value in enumerate(row, start=1):
            ws.cell(row=r, column=c, value=value)
    wb.save(path)


def rewrite(src, dst, fn):
    """Copies a zip, passing each part through fn(name, data), which returns
    the new data or a (new name, data) pair."""
    with zipfile.ZipFile(src) as zi, zipfile.ZipFile(dst, "w", zipfile.ZIP_DEFLATED) as zo:
        for it in zi.infolist():
            new = fn(it.filename, zi.read(it.filename))
            name, data = new if isinstance(new, tuple) else (it.filename, new)
            zo.writestr(name, data)


def strict(name, data):
    # Strict OOXML namespaces, as Excel's "Strict Open XML" save option writes.
    if not name.endswith((".xml", ".rels")):
        return data
    s = data.decode()
    s = s.replace("http://schemas.openxmlformats.org/spreadsheetml/2006/main", "http://purl.oclc.org/ooxml/spreadsheetml/main")
    s = s.replace("http://schemas.openxmlformats.org/officeDocument/2006/relationships", "http://purl.oclc.org/ooxml/officeDocument/relationships")
    s = s.replace("http://schemas.openxmlformats.org/drawingml/2006/main", "http://purl.oclc.org/ooxml/drawingml/main")
    if name == "xl/workbook.xml":
        s = s.replace("<workbook ", '<workbook conformance="strict" ', 1)
    return s.encode()


def phonetic(name, data):
    # Furigana (rPh) in the shared strings, as Japanese Excel writes.
    if name != "xl/sharedStrings.xml":
        return data
    s = data.decode().replace(
        '<si><t xml:space="preserve">得意先</t></si>',
        '<si><t xml:space="preserve">得意先</t><rPh sb="0" eb="3"><t>トクイサキ</t></rPh><phoneticPr fontId="1"/></si>',
        1,
    )
    assert "rPh" in s
    return s.encode()


def no_refs(name, data):
    # Cells and rows without r="A1" references (some generators omit them).
    if not name.startswith("xl/worksheets/sheet"):
        return data
    s = data.decode()
    s = re.sub(r' r="[A-Z]+\d+"', "", s)
    s = re.sub(r'<row r="\d+"', "<row", s)
    s = re.sub(r"<dimension[^>]*/>", "", s)
    return s.encode()


def abs_paths(name, data):
    # Absolute relationship targets.
    if name != "xl/_rels/workbook.xml.rels":
        return data
    s = data.decode()
    s = s.replace('Target="worksheets/', 'Target="/xl/worksheets/')
    s = s.replace('Target="sharedStrings', 'Target="/xl/sharedStrings')
    return s.encode()


def part_case(name, data):
    # A part name in a different letter case than its relationship.
    if name == "xl/worksheets/sheet1.xml":
        return ("xl/worksheets/Sheet1.xml", data)
    return data


def high_ratio(src, dst):
    # One header cell and a million empty styled cells: a compression ratio
    # above POI's zip-bomb limit, in a 41 KB file.
    body = "<row>" + '<c s="0"/>' * 50 + "</row>"
    sheet = (
        '<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
        '<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row>' + body * 20000 + "</sheetData></worksheet>"
    )
    with zipfile.ZipFile(src) as zi, zipfile.ZipFile(dst, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as zo:
        for it in zi.infolist():
            data = sheet if it.filename == "xl/worksheets/sheet1.xml" else zi.read(it.filename)
            zo.writestr(it, data)


def disguised():
    # .xls files that are not Excel workbooks, as web systems export them.
    with open("fake_html.xls", "wb") as f:
        f.write(
            '<html><head><meta charset="Shift_JIS"></head><body><table>'
            "<tr><td>日付</td><td>金額</td></tr><tr><td>2026/11/01</td><td>1000</td></tr>"
            "</table></body></html>".encode("cp932")
        )
    with open("fake_spreadsheetml.xls", "w", encoding="utf-8") as f:
        f.write(
            '<?xml version="1.0"?>\n<?mso-application progid="Excel.Sheet"?>\n'
            '<Workbook xmlns="urn:schemas-microsoft-com:office:spreadsheet" xmlns:ss="urn:schemas-microsoft-com:office:spreadsheet">\n'
            ' <Worksheet ss:Name="売上"><Table>\n'
            '  <Row><Cell><Data ss:Type="String">日付</Data></Cell><Cell><Data ss:Type="String">金額</Data></Cell></Row>\n'
            '  <Row><Cell><Data ss:Type="DateTime">2026-11-01T00:00:00.000</Data></Cell><Cell><Data ss:Type="Number">1000</Data></Cell></Row>\n'
            " </Table></Worksheet></Workbook>\n"
        )
    with open("fake_csv_sjis.xls", "wb") as f:
        f.write("日付,金額\r\n2026/11/01,1000\r\n".encode("cp932"))


def report_layout(path):
    # A Japanese business report: title rows above the table, merged title,
    # a note row, then the header and data.
    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "11月"
    ws["A1"] = "売上明細表（2026年11月）"
    ws["A1"].font = Font(bold=True, size=14)
    ws.merge_cells("A1:E1")
    ws["A2"] = "作成日: 2026/12/01"
    ws.append([])
    ws.append(["伝票番号", "日付", "得意先名", "数量", "金額（税込）"])
    rows = [
        ("0001", datetime.datetime(2026, 11, 1), "株式会社サンプル", 3, 1650),
        ("0002", datetime.datetime(2026, 11, 2), "髙橋商店", 1, 550.5),
        ("0003", datetime.datetime(2026, 11, 30), "（株）テスト", 10, 11000),
    ]
    for r in rows:
        ws.append(list(r))
    for row in ws.iter_rows(min_row=5, max_row=7, min_col=2, max_col=2):
        for c in row:
            c.number_format = "yyyy/m/d"
    ws.append([])
    ws.append(["合計", None, None, 14, "=SUM(E5:E7)"])
    wb.save(path)


def cjk_dates(path):
    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "dates"
    ws.append(["format", "value"])
    d = datetime.datetime(2019, 5, 1)
    for fmt in [
        'ggge"年"m"月"d"日"',
        '[$-411]ggge"年"m"月"d"日"',
        '[$-ja-JP-x-gannen]ggge"年"m"月"d"日";@',
        '[DBNum1][$-411]yyyy"年"m"月"d"日"',
        '[$-804]yyyy"年"m"月"d"日"',
        '[$-404]e/m/d',
        'yyyy"년" m"월" d"일"',
        'yyyy"年"m"月"d"日" h"時"mm"分"',
    ]:
        ws.append([fmt, d])
        ws.cell(row=ws.max_row, column=2).number_format = fmt
    ws.append(["h:mm", datetime.time(9, 30)])
    ws.cell(row=ws.max_row, column=2).number_format = "h:mm"
    wb.save(path)


def merged_layout(path):
    # A report with a two-row header (merged headings), merged region names,
    # a hidden row and column, and formulas saved with their values.
    wb = xlsxwriter.Workbook(path)
    ws = wb.add_worksheet("支店別")
    ws.merge_range("A1:F1", "支店別売上（2026年11月）")
    for rng, text in [("A3:A4", "地域"), ("B3:B4", "支店"), ("C3:D3", "売上"),
                      ("E3:E4", "予算"), ("F3:F4", "内部メモ")]:
        ws.merge_range(rng, text)
    ws.write("C4", "数量")
    ws.write("D4", "金額")
    data = [("東京", 10, 1000), ("横浜", 5, 500), ("千葉", 2, 200),
            ("大阪", 8, 800), ("京都", 3, 300)]
    for i, (branch, qty, amount) in enumerate(data):
        r = 5 + i
        ws.write(f"B{r}", branch)
        ws.write(f"C{r}", qty)
        ws.write(f"D{r}", amount)
        ws.write_formula(f"E{r}", f"=D{r}*1.2", None, amount * 1.2)
        ws.write(f"F{r}", f"memo{i + 1}")
    ws.merge_range("A5:A7", "関東")
    ws.merge_range("A8:A9", "関西")
    ws.set_row(6, None, None, {"hidden": True})  # row 7: 千葉
    ws.set_column("F:F", None, None, {"hidden": True})
    ws.write("A10", "合計")
    ws.write_formula("C10", "=SUM(C5:C9)", None, 28)
    ws.write_formula("D10", "=SUM(D5:D9)", None, 2800)
    wb.close()


def monthly_sheets(path):
    # One sheet per month with the same columns, an empty sheet, and a
    # summary sheet with other columns.
    wb = openpyxl.Workbook()
    first = True
    for name, rows in [
        ("2026-10", [(datetime.datetime(2026, 10, 1), "りんご", 120),
                     (datetime.datetime(2026, 10, 31), "みかん", 80)]),
        ("空", []),
        ("2026-11", [(datetime.datetime(2026, 11, 2), "ぶどう", 300.5)]),
    ]:
        ws = wb.active if first else wb.create_sheet()
        first = False
        ws.title = name
        if rows:
            ws.append(["日付", "商品", "金額"])
        for r in rows:
            ws.append(list(r))
            ws.cell(row=ws.max_row, column=1).number_format = "yyyy/m/d"
    ws = wb.create_sheet("集計")
    ws.append(["月", "合計"])
    ws.append(["2026-10", 200])
    wb.save(path)


def zero_padded(path):
    """Codes stored as numbers with a format that shows leading zeros."""
    wb = openpyxl.Workbook()
    ws = wb.active
    ws.append(["コード", "数量"])
    for r, (code, count) in enumerate([(12, 3), (345, 40), (1234567, 5)], 2):
        ws.append([code, count])
        ws.cell(r, 1).number_format = "000000"
    wb.save(path)


if __name__ == "__main__":
    zero_padded("zero_padded.xlsx")
    merged_layout("merged_layout.xlsx")
    monthly_sheets("monthly_sheets.xlsx")
    two_tables("two_tables.xlsx")
    report_layout("report_layout.xlsx")
    cjk_dates("cjk_dates.xlsx")
    sales("date1904.xlsx", CALENDAR_MAC_1904)
    # The rewrites start from the LibreOffice-saved ja_basic.xlsx.
    rewrite("ja_basic.xlsx", "strict.xlsx", strict)
    rewrite("ja_basic.xlsx", "phonetic.xlsx", phonetic)
    rewrite("ja_basic.xlsx", "tool_quirks_no_refs.xlsx", no_refs)
    rewrite("ja_basic.xlsx", "tool_quirks_abs_paths.xlsx", abs_paths)
    rewrite("ja_basic.xlsx", "tool_quirks_part_case.xlsx", part_case)
    high_ratio("ja_basic.xlsx", "high_ratio.xlsx")
    disguised()
    # merged_layout.xls: soffice --headless --convert-to xls merged_layout.xlsx
