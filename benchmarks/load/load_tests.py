"""Shared load tests for database targets (roadmap Phase 5).

For each database URL given in the environment (SQLite always runs):

  HOPPIN_TEST_POSTGRES_URL, HOPPIN_TEST_MYSQL_URL, HOPPIN_TEST_SQLSERVER_URL,
  HOPPIN_TEST_ORACLE_URL

it loads N generated rows into a table with a Japanese name and Chinese column
names (`売上明細`: 订单号, 客户, 金额 DECIMAL(18,4), 日期), then checks:

  load         row count and exact SUM(金额) equal the source (Python Decimal)
  duplicates   an upsert whose source has the same key twice stops and
               changes nothing
  abort        a truncate-and-reload killed halfway (SIGKILL) leaves the old
               rows (count and total unchanged)
  incremental  reading with `incremental` gives all rows, then 0 on a rerun,
               then only rows added since
  memory       peak RSS of every hoppin run

Usage: python3 benchmarks/load/load_tests.py [ROWS] [--hoppin PATH] [--only sqlite,postgres,...]
Results: benchmarks/load/README.md. Writes benchmarks/results/load-<rows>.md (not committed) and prints it.
"""
import argparse
import decimal
import os
import random
import re
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

D = decimal.Decimal
ROOT = Path(__file__).resolve().parents[2]
TABLE = "売上明細"
COLS = ["订单号", "客户", "金额", "日期"]


def quote(kind, name):
    if kind in ("mysql",):
        return f"`{name}`"
    if kind == "sqlserver":
        return f"[{name}]"
    return f'"{name}"'


def ddl(kind):
    q = lambda n: quote(kind, n)
    text = {"sqlserver": "NVARCHAR(40)", "oracle": "VARCHAR2(40 CHAR)"}.get(kind, "VARCHAR(40)")
    big = "NUMBER(19)" if kind == "oracle" else "BIGINT"
    dec = "NUMBER(18,4)" if kind == "oracle" else "DECIMAL(18,4)"
    tail = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4" if kind == "mysql" else ""
    return (
        f"CREATE TABLE {q(TABLE)} ({q('订单号')} {big} NOT NULL PRIMARY KEY, "
        f"{q('客户')} {text}, {q('金额')} {dec} NOT NULL, {q('日期')} DATE){tail}"
    )


class Runner:
    def __init__(self, hoppin, work):
        self.hoppin = hoppin
        self.work = work
        self.n = 0

    def file(self, name, text):
        p = self.work / name
        p.write_text(text, encoding="utf-8")
        return p

    def run(self, args, kill_after=None):
        """(exit code, stdout+stderr, seconds, peak MB)."""
        start = time.perf_counter()
        p = subprocess.Popen([self.hoppin, *args], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        if kill_after is not None:
            time.sleep(kill_after)
            try:
                os.kill(p.pid, signal.SIGKILL)  # not p.send_signal: its poll() may reap the child
            except ProcessLookupError:
                pass
        out = p.stdout.read().decode("utf-8", "replace")
        _, status, usage = os.wait4(p.pid, 0)
        p.returncode = os.waitstatus_to_exitcode(status)
        secs = time.perf_counter() - start
        peak = usage.ru_maxrss / (1048576 if sys.platform == "darwin" else 1024)
        return p.returncode, out, secs, peak

    def toml(self, text):
        self.n += 1
        return self.file(f"p{self.n}.hoppin.toml", text)

    def sql(self, url, statement, ok_to_fail=False):
        f = self.toml(
            f'[[actions]]\nname = "sql"\ntype = "sql"\nurl = {toml_str(url)}\nsql = {toml_str(statement)}\n'
        )
        code, out, _, _ = self.run(["run", str(f)])
        if code != 0 and not ok_to_fail:
            raise SystemExit(f"SQL failed: {statement}\n{out}")

    def query(self, url, sql):
        code, out, _, _ = self.run(["db", "export", "--url", url, "--query", sql])
        if code != 0:
            raise SystemExit(f"query failed: {sql}\n{out}")
        return [line.split(",") for line in out.strip().splitlines()[1:]]


def toml_str(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def generate(path, rows, start=1, amount=None):
    """Writes the CSV; returns the exact total of 金额."""
    rnd = random.Random(start)
    names = ["山田 太郎", "王小明", "김민준", "𠮷野家", "髙橋", "Ｍｉｘｅｄ　幅"]
    total = D(0)
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(",".join(COLS) + "\n")
        for i in range(start, start + rows):
            if amount is not None:
                a = D(amount)
            elif i % 100_000 == 7:
                a = D("99999999999999.9999")  # the largest DECIMAL(18,4)
            elif i % 100_000 == 8:
                a = D("-99999999999999.9999")
            else:
                a = D(rnd.randrange(-10_000_000, 1_000_000_000)) / D(10_000)
            total += a
            f.write(f"{i},{names[i % len(names)]}{i % 997},{a},2026-{i % 12 + 1:02d}-{i % 28 + 1:02d}\n")
    return total


def pipeline(url, csv, mode="truncate"):
    out = "truncate = true" if mode == "truncate" else f'mode = "{mode}"\nkeys = ["订单号"]'
    return (
        f'[[steps]]\nname = "in"\ntype = "csv-input"\nfile = {toml_str(str(csv))}\n'
        f'[[steps]]\nname = "types"\ntype = "cast"\n'
        f'columns = {{ "订单号" = "integer", "金额" = "decimal(18,4)", "日期" = "date" }}\n'
        f'[[steps]]\nname = "out"\ntype = "db-output"\nurl = {toml_str(url)}\ntable = "{TABLE}"\n{out}\n'
    )


def count_sum(r, url, kind):
    q = lambda n: quote(kind, n)
    rows = r.query(url, f"SELECT COUNT(*), SUM({q('金额')}) FROM {q(TABLE)}")
    c, s = rows[0]
    return int(c), (D(s) if s else D(0))


def test_db(r, kind, url, rows, results):
    print(f"== {kind}: {rows:,} rows", flush=True)
    r.sql(url, f"DROP TABLE {quote(kind, TABLE)}", ok_to_fail=True)
    r.sql(url, ddl(kind))
    src = r.work / "source.csv"
    if not src.exists():
        results.setdefault("expected", generate(src, rows))
    expected = results["expected"]

    # Load.
    code, out, secs, peak = r.run(["run", str(r.toml(pipeline(url, src)))])
    c, s = count_sum(r, url, kind)
    # SQLite has no exact decimal type: DECIMAL values are stored as REAL,
    # so its SUM can be off in the last digits; compare to 4 places there.
    if kind == "sqlite":
        s = s.quantize(D("0.0001"))
    ok = code == 0 and c == rows and s == expected
    results[kind] = [("load", ok, secs, peak, f"{c:,} rows, total {s}" if ok else out[-500:])]
    if not ok:
        print(out, f"count {c}, total {s} vs {expected}")

    # Duplicate keys in an upsert: stop, nothing changes.
    dup = r.file("dup.csv", ",".join(COLS) + "\n1,重复,1.0000,2026-01-01\n1,重复,2.0000,2026-01-02\n")
    code, out, secs, peak = r.run(["run", str(r.toml(pipeline(url, dup, "upsert")))])
    c2, s2 = count_sum(r, url, kind)
    ok = code != 0 and (c2, s2) == (c, s) and "more than once" in out
    results[kind].append(("duplicates", ok, secs, peak, "stopped, unchanged" if ok else out[-300:]))

    # Truncate and reload, killed halfway: the old rows stay. A run that
    # finished before the kill must have loaded every new row; anything in
    # between would be a partial load.
    rep = r.work / "replacement.csv"
    if not rep.exists():
        generate(rep, rows, amount="1")
    load_secs = results[kind][0][2]
    code, out, secs, peak = r.run(["run", str(r.toml(pipeline(url, rep)))], kill_after=load_secs * 0.5)
    c3, s3 = count_sum(r, url, kind)
    if code == 0:
        ok, detail = (c3, s3) == (rows, D(rows)), "finished before the kill, all new rows"
    else:
        ok, detail = (c3, s3) == (c, s), f"killed after {secs:.1f} s, old rows unchanged"
    results[kind].append(("abort", ok, secs, peak, detail if ok else f"exit {code}, {c3} rows, {s3}"))
    if code == 0:
        # Put the original rows back for the next tests.
        r.run(["run", str(r.toml(pipeline(url, src)))])

    # Incremental: all, then none, then only the new rows.
    inc_out = r.work / f"inc-{kind}.csv"
    inc = r.toml(
        f'[[steps]]\nname = "in"\ntype = "db-input"\nurl = {toml_str(url)}\ntable = "{TABLE}"\nincremental = "订单号"\n'
        f'[[steps]]\nname = "out"\ntype = "csv-output"\nfile = {toml_str(str(inc_out))}\n'
    )
    state = Path(str(inc).replace(".hoppin.toml", ".state.json"))
    if state.exists():
        state.unlink()
    reads = []
    peaks = []
    t = 0.0
    for step in range(3):
        if step == 2:
            q = lambda n: quote(kind, n)
            day = "DATE '2026-12-17'" if kind in ("postgres", "mysql", "oracle") else "'2026-12-17'"
            text = "N" if kind == "sqlserver" else ""
            for i in range(1, 4):
                r.sql(url, f"INSERT INTO {q(TABLE)} ({q('订单号')}, {q('客户')}, {q('金额')}, {q('日期')}) "
                           f"VALUES ({rows + i}, {text}'追加{i}', 0.0001, {day})")
        code, out, secs, peak = r.run(["run", str(inc)])
        t += secs
        peaks.append(peak)
        m = re.search(r"([\d,]+) rows read", out)
        reads.append(int(m.group(1).replace(",", "")) if code == 0 and m else -1)
    ok = reads == [rows, 0, 3]
    results[kind].append(("incremental", ok, t, max(peaks), f"read {reads[0]:,} → {reads[1]} → {reads[2]}" if ok else f"{reads}: {out[-300:]}"))
    for name, ok, secs, peak, note in results[kind]:
        print(f"  {name:12} {'ok' if ok else 'FAILED':6} {secs:7.2f} s {peak:7.1f} MB  {note}", flush=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("rows", nargs="?", type=int, default=1_000_000)
    ap.add_argument("--hoppin", default=str(ROOT / "target" / "release" / "hoppin"))
    ap.add_argument("--only", default="")
    a = ap.parse_args()
    work = Path(tempfile.mkdtemp(prefix="hoppin-load-"))
    r = Runner(a.hoppin, work)
    dbs = [("sqlite", f"sqlite://{work / 'load.db'}?mode=rwc")]
    for kind, var in [("postgres", "HOPPIN_TEST_POSTGRES_URL"), ("mysql", "HOPPIN_TEST_MYSQL_URL"),
                      ("sqlserver", "HOPPIN_TEST_SQLSERVER_URL"), ("oracle", "HOPPIN_TEST_ORACLE_URL")]:
        if os.environ.get(var):
            dbs.append((kind, os.environ[var]))
    if a.only:
        dbs = [d for d in dbs if d[0] in a.only.split(",")]
    results = {}
    for kind, url in dbs:
        test_db(r, kind, url, a.rows, results)
    lines = [f"# Load tests, {a.rows:,} rows", "",
             "| Database | Test | Result | Time | Peak memory | Detail |", "|---|---|---|---:|---:|---|"]
    failed = False
    for kind, _ in dbs:
        for name, ok, secs, peak, note in results[kind]:
            failed |= not ok
            lines.append(f"| {kind} | {name} | {'ok' if ok else 'FAILED'} | {secs:.2f} s | {peak:.1f} MB | {note} |")
    out = ROOT / "benchmarks" / "results"
    out.mkdir(exist_ok=True)
    (out / f"load-{a.rows}.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print("\n".join(lines))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
