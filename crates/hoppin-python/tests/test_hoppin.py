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


def test_dataframes():
    t = hoppin.read_excel(JA_XLSX)
    pd = pytest.importorskip("pandas")
    assert isinstance(t.to_pandas(), pd.DataFrame)
    pl = pytest.importorskip("polars")
    assert t.to_polars().shape == (5, 7)
    pa = pytest.importorskip("pyarrow")
    assert t.to_arrow().schema.field("数量").type == pa.int64()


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
        "SALES_NO": "string", "AMOUNT": "string", "区分": "string", "取込区分": "string"}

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
