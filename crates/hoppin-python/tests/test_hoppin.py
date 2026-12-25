"""Tests of the Python package (run with pytest after `maturin develop`)."""

import datetime
import decimal
import os
import pathlib

import pytest

import hoppin

ROOT = pathlib.Path(__file__).resolve().parents[3]
JA_CSV = ROOT / "fixtures" / "cjk" / "ja.csv"
JA_XLSX = ROOT / "fixtures" / "excel" / "ja_basic.xlsx"


def test_read_csv_detects_encoding_and_keeps_text():
    t = hoppin.read_csv(JA_CSV)
    assert t.columns[:3] == ["伝票番号", "売上日", "店舗"]
    assert len(t) == 5
    assert t["伝票番号"][0] == "A-0001"
    assert t[2]["商品名"] == "カレー, 中辛"
    assert t.schema["金額"] == "string"


def test_read_excel_gives_typed_values():
    t = hoppin.read_excel(JA_XLSX)
    row = t[0]
    assert row["数量"] == 1
    assert row["金額"] == decimal.Decimal("1000.5")
    assert row["日付"] == datetime.datetime(2026, 11, 1)
    assert row["column_6"] is None


def test_pipeline_builder_filter_calc_group():
    p = (
        hoppin.scan_csv(JA_CSV)
        .cast(金額="decimal(12,0)")
        .filter("金額 >= 1000")
        .calc(税込="round(金額 * 1.1)")
        .select("伝票番号", "金額", "税込")
    )
    assert p.columns == {"伝票番号": "string", "金額": "decimal(12,0)", "税込": "decimal(38,0)"}
    t = p.collect()
    assert t["伝票番号"] == ["A-0001", "A-0002", "A-0003", "A-0005"]
    assert t["税込"][0] == decimal.Decimal("3300")
    assert t.report["rows_read"] == 5
    g = p.group_by(None, total="sum(金額)", n="count()").collect()
    assert g.to_dicts() == [{"total": decimal.Decimal("8550"), "n": 4}]


def test_join_and_branches_share_steps():
    orders = hoppin.scan_csv(JA_CSV).select("伝票番号", "金額")
    notes = hoppin.scan_csv(JA_CSV).select("伝票番号", "備考")
    t = orders.join(notes, keys="伝票番号", how="left").collect()
    assert t.columns == ["伝票番号", "金額", "伝票番号_1", "備考"]
    assert len(t) == 5
    # Two continuations of one pipeline do not change it.
    a = orders.filter("伝票番号 = 'A-0001'")
    b = orders.filter("伝票番号 = 'A-0002'")
    assert len(a.collect()) == 1 and len(b.collect()) == 1
    assert len(orders.collect()) == 5


def test_write_csv_and_run_the_saved_definition(tmp_path):
    out = tmp_path / "out.csv"
    p = hoppin.scan_csv(JA_CSV).select("伝票番号", "店舗")
    r = p.write_csv(out)
    assert r["rows_written"] == 5
    assert out.read_text(encoding="utf-8").splitlines()[0] == "伝票番号,店舗"

    again = tmp_path / "again.csv"
    defn = tmp_path / "copy.toml"
    p.step("csv-output", file=str(again)).save(defn, name="copy")
    r = hoppin.run(defn)
    assert r["kind"] == "pipeline" and r["rows_written"] == 5
    assert again.read_text(encoding="utf-8") == out.read_text(encoding="utf-8")


def test_parameters(tmp_path):
    src = tmp_path / "in.csv"
    src.write_text("a,b\n1,x\n2,y\n", encoding="utf-8")
    p = hoppin.scan_csv(tmp_path / "${NAME}.csv").params(NAME="in")
    assert len(p.collect()) == 2
    assert len(p.collect(params={"NAME": "in"})) == 2


def test_round_trip_types_and_tables(tmp_path):
    src = tmp_path / "t.csv"
    src.write_text("d,n,s\n2026-01-02,1.50,\n,2.25,z\n", encoding="utf-8")
    t = hoppin.scan_csv(src).cast(d="date", n="decimal(5,2)").collect()
    assert t["d"] == [datetime.date(2026, 1, 2), None]
    assert t["n"] == [decimal.Decimal("1.50"), decimal.Decimal("2.25")]
    assert t.to_dict()["s"] == [None, "z"]
    assert "2 rows" in repr(t)


def test_workflow_result(tmp_path):
    (tmp_path / "wf.toml").write_text(
        'format = 1\n[[actions]]\nname = "hello"\ntype = "log"\ntext = "hi"\n',
        encoding="utf-8",
    )
    r = hoppin.run(tmp_path / "wf.toml")
    assert r["kind"] == "workflow" and r["ok"]
    assert r["actions"][0]["name"] == "hello"


def test_errors_are_friendly(tmp_path):
    with pytest.raises(hoppin.HoppinError, match="does not exist"):
        hoppin.read_csv(tmp_path / "missing.csv")
    with pytest.raises(hoppin.HoppinError, match="no steps"):
        hoppin.Pipeline().collect()
    with pytest.raises(hoppin.HoppinError, match="query=... or table="):
        hoppin.scan_db("sqlite://x.db")
    with pytest.raises(KeyError, match="no column"):
        hoppin.read_csv(JA_CSV)["nope"]


BIG = 9007199254740993  # 2**53 + 1: a float cannot hold it


@pytest.fixture(params=["arrow", "values"])
def backend(request, monkeypatch):
    """Runs a test with rows handed over as Arrow batches (pyarrow 14 or
    later installed) and as Python values (without pyarrow)."""
    if request.param == "values":
        monkeypatch.setattr(hoppin, "_pyarrow", lambda: None)
    elif hoppin._pyarrow() is None:
        pytest.skip("pyarrow 14 or later is not installed")
    return request.param


def _typed(tmp_path):
    """A table with every Hoppin type and empty values in each column."""
    f = tmp_path / "typed.csv"
    f.write_text(
        "id,amount,day,at,flag,ratio,name\n"
        f"{BIG},123456789012345.67,2026-11-30,2026-11-30 23:59:58.123456,true,0.5,a\n"
        ",,,,,,\n"
        "-9223372036854775808,-0.01,1999-01-01,2000-02-29 00:00:00,false,-1.25,東京\n",
        encoding="utf-8",
    )
    return (
        hoppin.scan_csv(f)
        .cast(id="integer", amount="decimal(20,2)", day="date", at="timestamp",
              flag="boolean", ratio="float")
        .collect()
    )


def test_types_round_trip_into_python(tmp_path, backend):
    t = _typed(tmp_path)
    assert t.schema == {"id": "integer", "amount": "decimal(20,2)", "day": "date",
                        "at": "timestamp", "flag": "boolean", "ratio": "float",
                        "name": "string"}
    assert t[0] == {
        "id": BIG,
        "amount": decimal.Decimal("123456789012345.67"),
        "day": datetime.date(2026, 11, 30),
        "at": datetime.datetime(2026, 11, 30, 23, 59, 58, 123456),
        "flag": True,
        "ratio": 0.5,
        "name": "a",
    }
    assert all(v is None for k, v in t[1].items() if k != "name")
    assert t[2]["id"] == -(2**63)
    assert t[2]["amount"] == decimal.Decimal("-0.01")
    assert t[2]["name"] == "東京"


def test_pandas_keeps_big_integers_and_nulls(tmp_path, backend):
    pd = pytest.importorskip("pandas")
    df = _typed(tmp_path).to_pandas()
    assert str(df["id"].dtype) == "Int64"
    assert df["id"][0] == BIG
    assert df["id"][1] is pd.NA
    assert df["id"][2] == -(2**63)
    assert str(df["flag"].dtype) == "boolean" and df["flag"][1] is pd.NA
    assert df["amount"][0] == decimal.Decimal("123456789012345.67")
    assert df["amount"][1] is None
    assert df["at"][0] == pd.Timestamp("2026-11-30 23:59:58.123456")
    assert pd.isna(df["at"][1])
    assert df["day"][0] == datetime.date(2026, 11, 30)
    assert pd.isna(df["ratio"][1])


def test_polars_types(tmp_path, backend):
    pl = pytest.importorskip("polars")
    df = _typed(tmp_path).to_polars()
    assert df.schema["id"] == pl.Int64
    assert df["id"].to_list() == [BIG, None, -(2**63)]
    assert df.schema["amount"] == pl.Decimal(20, 2)
    assert df["amount"][0] == decimal.Decimal("123456789012345.67")
    assert df.schema["day"] == pl.Date and df.schema["at"] == pl.Datetime("us")
    assert df["at"][0] == datetime.datetime(2026, 11, 30, 23, 59, 58, 123456)
    assert df["flag"].to_list() == [True, None, False]


def test_arrow_types(tmp_path, backend):
    pa = pytest.importorskip("pyarrow")
    t = _typed(tmp_path).to_arrow()
    assert t.schema.field("id").type == pa.int64()
    assert t.column("id").to_pylist() == [BIG, None, -(2**63)]
    assert t.schema.field("amount").type == pa.decimal128(20, 2)
    assert t.column("amount").to_pylist()[0] == decimal.Decimal("123456789012345.67")
    assert t.schema.field("day").type == pa.date32()
    assert t.schema.field("at").type == pa.timestamp("us")
    assert t.column("name").to_pylist() == ["a", None, "東京"]


def test_excel_to_pandas():
    pd = pytest.importorskip("pandas")
    df = hoppin.read_excel(JA_XLSX).to_pandas()
    assert isinstance(df, pd.DataFrame) and df.shape == (5, 7)


def test_sqlite(tmp_path):
    db = tmp_path / "s.db"
    url = f"sqlite://{db}"
    import sqlite3

    con = sqlite3.connect(db)
    con.execute("create table orders (no text primary key, store text)")
    con.commit()
    con.close()
    r = hoppin.scan_csv(JA_CSV).select("伝票番号", "店舗").rename(伝票番号="no", 店舗="store") \
        .write_db(url, "orders")
    assert r["rows_written"] == 5
    t = hoppin.read_db(url, query="select no, store from orders order by no")
    assert t["no"][0] == "A-0001"


def test_version():
    assert hoppin.__version__.count(".") == 2
    assert os.fspath(ROOT)


HOP = ROOT / "fixtures" / "hop" / "convert"


def _hop_copy(tmp_path):
    for f in HOP.iterdir():
        if f.is_file():
            (tmp_path / f.name).write_bytes(f.read_bytes())
    return tmp_path


def test_import_hop_pipeline_validate_and_run(tmp_path):
    d = _hop_copy(tmp_path)
    p = hoppin.import_hop(d / "売上変換.hpl")
    assert p.kind == "pipeline"
    assert 'file = "out/売上_${YM}.csv"' in p.toml
    assert not (d / "売上変換.hoppin.toml").exists()  # nothing written

    v = p.validate()
    assert v["ok"], v["problems"]
    assert v["columns"]["取込区分"] == {
        "SALES_NO": "string", "AMOUNT": "integer", "区分": "string", "取込区分": "string"}

    r = p.run(params={"YM": "202611"})
    assert r["ok"] and r["rows_written"] > 0
    assert (d / "out" / "売上_202611.csv").exists()

    assert p.save() == os.fspath(d / "売上変換.hoppin.toml")
    with pytest.raises(hoppin.HoppinError, match="force=True"):
        p.save()
    p.save(force=True)


def test_import_hop_validate_reports_problems(tmp_path):
    d = _hop_copy(tmp_path)
    (d / "売上_202611.csv").unlink()
    v = hoppin.import_hop(d / "売上変換.hpl").validate(params={"YM": "202611"})
    assert not v["ok"]
    assert "売上_202611.csv" in v["problems"][0][1]


def test_import_hop_workflow_saves_then_runs(tmp_path):
    d = _hop_copy(tmp_path)
    w = hoppin.import_hop(d / "月次処理.hwf")
    assert w.kind == "workflow"
    assert [os.path.basename(f["hop_file"]) for f in w.files] == ["月次処理.hwf", "売上変換.hpl"]
    assert w.validate()["ok"]
    with pytest.raises(hoppin.HoppinError, match="save"):
        w.run()
    w.save()
    assert (d / "売上変換.hoppin.toml").exists()
    r = w.run()
    assert r["ok"] and r["kind"] == "workflow"
    assert (d / "done" / "売上_202611.csv").exists()


def test_import_hop_missing_file():
    with pytest.raises(hoppin.HoppinError):
        hoppin.import_hop(HOP / "ない.hpl")


# Databases from Python: set HOPPIN_TEST_MYSQL_URL / _MARIADB_URL /
# _POSTGRES_URL (CI's db.yml does).
DB_URLS = [
    pytest.param(os.environ.get(f"HOPPIN_TEST_{n}_URL"), id=n.lower(),
                 marks=pytest.mark.skipif(not os.environ.get(f"HOPPIN_TEST_{n}_URL"),
                                          reason=f"HOPPIN_TEST_{n}_URL not set"))
    for n in ("MYSQL", "MARIADB", "POSTGRES")
]


def _sql(url, sql):
    """Runs SQL statements through a db-query step."""
    (hoppin.source("data-grid", columns=["x"], rows=[["1"]])
        .step("db-query", url=url, query=sql, execute=True)
        .run())


@pytest.mark.parametrize("url", DB_URLS)
def test_database_write_read_and_rollback(url, tmp_path, backend):
    _sql(url, "DROP TABLE IF EXISTS py_types; "
              "CREATE TABLE py_types (id BIGINT PRIMARY KEY, amount DECIMAL(20,2), "
              "day DATE, at TIMESTAMP NULL, name VARCHAR(20))")
    f = tmp_path / "in.csv"
    f.write_text("id,amount,day,at,name\n"
                 f"{BIG},123456789012345.67,2026-11-30,2026-11-30 23:59:58,東京\n"
                 "1,,,,\n", encoding="utf-8")
    src = hoppin.scan_csv(f).cast(id="integer", amount="decimal(20,2)", day="date",
                                  at="timestamp")
    assert src.write_db(url, "py_types")["rows_written"] == 2
    t = hoppin.read_db(url, query="SELECT id, amount, day, at, name FROM py_types ORDER BY id")
    assert t[0] == {"id": 1, "amount": None, "day": None, "at": None, "name": None}
    assert t[1] == {"id": BIG, "amount": decimal.Decimal("123456789012345.67"),
                    "day": datetime.date(2026, 11, 30),
                    "at": datetime.datetime(2026, 11, 30, 23, 59, 58), "name": "東京"}
    if _has("pandas"):
        assert t.to_pandas()["id"][1] == BIG
    if _has("pyarrow"):  # the database does not report DECIMAL's scale
        assert t.to_arrow().column("amount").to_pylist()[1] == \
            decimal.Decimal("123456789012345.67")

    # A load that fails (a key that is already there) leaves the table as it was.
    g = tmp_path / "dup.csv"
    g.write_text("id,name\n2,new\n1,dup\n", encoding="utf-8")
    with pytest.raises(hoppin.HoppinError):
        hoppin.scan_csv(g).cast(id="integer").write_db(url, "py_types")
    t = hoppin.read_db(url, query="SELECT id FROM py_types ORDER BY id")
    assert t["id"] == [1, BIG]

    upd = tmp_path / "upd.csv"
    upd.write_text("id,name\n1,大阪\n3,名古屋\n", encoding="utf-8")
    r = hoppin.scan_csv(upd).cast(id="integer").write_db(url, "py_types", mode="upsert")
    assert r["rows_written"] == 2
    t = hoppin.read_db(url, query="SELECT id, name FROM py_types ORDER BY id")
    assert t["name"] == ["大阪", "名古屋", "東京"]
    _sql(url, "DROP TABLE py_types")


def _has(module):
    import importlib.util

    return importlib.util.find_spec(module) is not None


def _numbers(tmp_path, n=10):
    f = tmp_path / "n.csv"
    f.write_text("n,name\n" + "".join(f"{i},r{i}\n" for i in range(1, n + 1)), encoding="utf-8")
    return hoppin.scan_csv(f).cast(n="integer")


def test_iter_batches_come_as_the_pipeline_runs(tmp_path):
    pa = pytest.importorskip("pyarrow")
    if hoppin._pyarrow() is None:
        pytest.skip("pyarrow 14 or later is not installed")
    batches = list(_numbers(tmp_path).iter_batches(batch_size=3))
    assert [b.num_rows for b in batches] == [3, 3, 3, 1]
    assert all(isinstance(b, pa.RecordBatch) for b in batches)
    assert batches[0].schema.field("n").type == pa.int64()
    assert pa.Table.from_batches(batches).column("n").to_pylist() == list(range(1, 11))
    # Stopping early stops the pipeline; the next run is unaffected.
    for b in _numbers(tmp_path, 100_000).iter_batches(batch_size=10):
        break
    assert _numbers(tmp_path).collect_arrow().num_rows == 10


def test_arrow_stream_for_other_libraries(tmp_path):
    pa = pytest.importorskip("pyarrow")
    if hoppin._pyarrow() is None:
        pytest.skip("pyarrow 14 or later is not installed")
    s = _numbers(tmp_path).arrow_stream()
    assert s.columns == ["n", "name"] and s.types == ["integer", "string"]
    assert s.report() is None
    t = pa.table(s)
    assert t.num_rows == 10
    assert s.report()["ok"] is True
    with pytest.raises(hoppin.HoppinError, match="read already"):
        pa.table(s)


def test_collect_arrow_and_polars(tmp_path):
    pl = pytest.importorskip("polars")
    if hoppin._pyarrow() is None:
        pytest.skip("pyarrow 14 or later is not installed")
    p = _numbers(tmp_path)
    assert p.collect_arrow().column("name").to_pylist()[-1] == "r10"
    df = p.collect_polars()
    assert isinstance(df, pl.DataFrame) and df.schema["n"] == pl.Int64
    assert df["n"].sum() == 55


def test_stream_errors_reach_python(tmp_path):
    if hoppin._pyarrow() is None:
        pytest.skip("pyarrow 14 or later is not installed")
    # The pipeline stops after some batches were handed over.
    p = _numbers(tmp_path, 50).step("abort", threshold=40, message="too many rows")
    with pytest.raises(hoppin.HoppinError, match="^row 42: .*too many rows"):
        list(p.iter_batches(batch_size=5))
    with pytest.raises(hoppin.HoppinError, match="too many rows"):
        p.collect()


def test_to_pandas_with_arrow_types(tmp_path, backend):
    pd = pytest.importorskip("pandas")
    pytest.importorskip("pyarrow")
    df = _typed(tmp_path).to_pandas(dtype_backend="pyarrow")
    assert str(df["id"].dtype) == "int64[pyarrow]"
    assert df["id"][0] == BIG and df["id"][1] is pd.NA
    assert str(df["amount"].dtype).startswith("decimal128(20, 2)")
    with pytest.raises(ValueError, match="dtype_backend"):
        _typed(tmp_path).to_pandas(dtype_backend="numpy")


def test_table_shows_in_jupyter(tmp_path, backend):
    t = _numbers(tmp_path, 12).collect()
    html = t._repr_html_()
    assert "<th>n<br><small>integer</small></th>" in html
    assert html.count("<tr>") == 11 and "12 rows" in html
    assert len(t) == 12 and t.shape == (12, 2) and t.head(2).rows == [(1, "r1"), (2, "r2")]


def test_analyze_hop_project(tmp_path):
    import shutil

    d = tmp_path / "proj"
    shutil.copytree(HOP.parent / "sales-project", d)
    a = hoppin.analyze_hop(d)
    by_path = {f["path"]: f for f in a.files}
    load_sales = by_path["pipelines/01-load-sales.hpl"]
    assert load_sales["status"] == "ready_with_warnings"
    assert any("Excel reader SAX_POI" in note for note in load_sales["notes"])
    assert by_path["pipelines/02-monthly-summary.hpl"]["status"] == "partial"
    assert a.counts() == {"unsupported": 1, "ready_with_warnings": 1, "partial": 1}
    assert abs(a.rate - 1 / 3) < 1e-9
    assert a.ready() == ["pipelines/01-load-sales.hpl"]
    causes = {c: n for c, n, _ in a.blockers()}
    assert any("GOOGLEBIGQUERY" in c for c in causes), causes
    assert "files, 33.3% import" in repr(a) and "<table>" in a._repr_html_()

    done = a.import_all(save=True)
    assert [p for p, _ in done] == ["pipelines/01-load-sales.hpl"]
    assert isinstance(done[0][1], hoppin.HopImport)
    assert (d / "pipelines" / "01-load-sales.hoppin.toml").exists()



def test_hop_coverage_includes_unreadable():
    report = {"files": [{"path": "ok.hpl", "kind": "pipeline", "name": "ok",
                        "steps": 0, "status": "ready_with_warnings",
                        "status_notes": [], "needs": [], "warnings": []}],
              "unreadable": [{"path": "broken.hpl", "error": "invalid XML"}]}
    analysis = hoppin.HopAnalysis("project", report)
    assert analysis.rate == 1.0
    assert analysis.parsed_files_rate == 1.0
    assert analysis.all_files_rate == 0.5
    assert analysis.warning_free_rate == 0.0
    empty = hoppin.HopAnalysis("empty", {"files": [], "unreadable": []})
    assert empty.all_files_rate is None
    assert empty.parsed_files_rate is None
    assert empty.warning_free_rate is None


def test_unsupported_types_rank_distinct_files():
    report = {
        "files": [], "unreadable": [],
        "transforms": [
            {"type_id": "A", "uses": 20, "files": 2, "support": {"status": "planned"}},
            {"type_id": "B", "uses": 5, "files": 4, "support": {"status": "unsupported"}},
            {"type_id": "C", "uses": 30, "files": 10, "support": {"status": "equivalent"}},
        ],
        "actions": [
            {"type_id": "D", "uses": 8, "files": 4, "support": {"status": "planned"}},
        ],
    }
    a = hoppin.HopAnalysis("project", report)
    assert [(x["kind"], x["type_id"]) for x in a.unsupported_types()] == [
        ("action", "D"), ("transform", "B"), ("transform", "A"),
    ]
    assert a.unsupported_types(1)[0]["files"] == 4
    assert len(a.unsupported_types(0)) == 3


def test_analyze_hop_to_pandas(tmp_path):
    pytest.importorskip("pandas")
    df = hoppin.analyze_hop(HOP.parent / "sales-project").to_pandas()
    assert list(df.columns)[:5] == ["path", "kind", "name", "steps", "status"]
    assert len(df) == 3


def test_analyze_hop_missing_folder(tmp_path):
    with pytest.raises(hoppin.HoppinError):
        hoppin.analyze_hop(tmp_path / "nope")


def test_dependency_blockers_follow_cycles_and_local_causes():
    def file(path, status, notes=(), dependencies=()):
        return {"path": path, "kind": "workflow", "name": path, "steps": 1,
                "status": status, "status_notes": list(notes), "needs": [],
                "warnings": [], "dependencies": [
                    {"path": child, "action": child, "status": "partial"}
                    for child in dependencies]}

    report = {"files": [
        file("a", "partial", ["runs b (action), which is partial"], ["b"]),
        file("b", "partial", ["local setting unsupported"], ["a", "c"]),
        file("c", "unsupported", ["runs b (action), which is partial", "bad plugin"]),
        file("ready", "ready")], "unreadable": []}
    a = hoppin.HopAnalysis("project", report)
    assert a.dependency_blockers("a") == [
        {"path": "b", "status": "partial", "reasons": ["local setting unsupported"],
         "chain": ["a", "b"]},
        {"path": "c", "status": "unsupported", "reasons": ["bad plugin"],
         "chain": ["a", "b", "c"]},
    ]
    assert a.dependency_blockers("ready") == []
    impact = {item["reason"]: item["paths"] for item in a.dependency_impact()}
    assert impact["local setting unsupported"] == ["a", "b"]
    assert impact["bad plugin"] == ["a", "b", "c"]
    sole = {item["reason"]: item["sole_reported"] for item in a.dependency_impact()}
    assert sole == {"local setting unsupported": 0, "bad plugin": 1}
    with pytest.raises(KeyError):
        a.dependency_blockers("missing")


def test_rejected_rows_are_told(tmp_path):
    (tmp_path / "in.csv").write_text("n\n1\nx\n", encoding="utf-8")
    definition = tmp_path / "p.toml"
    definition.write_text(
        'name = "p"\n'
        '[[steps]]\nname = "in"\ntype = "csv-input"\nfile = "in.csv"\n'
        '[[steps]]\nname = "types"\ntype = "cast"\ncolumns = { n = "integer" }\n'
        '[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "out.csv"\n',
        encoding="utf-8",
    )
    with pytest.warns(hoppin.RejectedRowsWarning):
        r = hoppin.run(definition)
    assert r["ok"] and r["status"] == "rejected_rows" and r["rows_rejected"] == 1
    assert hoppin.run(definition, on_rejected="ignore")["status"] == "rejected_rows"
    (tmp_path / "out.csv").unlink()
    with pytest.raises(hoppin.HoppinError):
        hoppin.run(definition, on_rejected="raise")
    assert not (tmp_path / "out.csv").exists()
    with pytest.raises(ValueError):
        hoppin.run(definition, on_rejected="stop")
    workflow = tmp_path / "w.toml"
    workflow.write_text('[[actions]]\nname = "load"\ntype = "pipeline"\nfile = "p.toml"\n', encoding="utf-8")
    with pytest.warns(hoppin.RejectedRowsWarning):
        w = hoppin.run(workflow)
    assert (w["status"], w["rows_rejected"], w["actions"][0]["rows_rejected"]) == ("rejected_rows", 1, 1)
