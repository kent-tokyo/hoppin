"""Check a wheel installed into a clean interpreter: both result paths, and an
ETL run."""
import argparse
from decimal import Decimal
from importlib.util import find_spec
import os
import sqlite3
import tempfile

import hoppin


def numbers(rows):
    return hoppin.source(
        "data-grid", columns=["id", "name", "amount"], rows=rows,
    ).cast(id="integer", amount="decimal(12,2)")


def check_arrow(pipeline, expected):
    import polars as pl
    import pyarrow as pa

    table = pipeline.collect_arrow()
    assert table.schema.types == [pa.int64(), pa.string(), pa.decimal128(12, 2)]
    assert table.to_pylist() == [dict(zip(table.column_names, row)) for row in expected]
    assert pipeline.collect().to_arrow().equals(table)
    assert [batch.num_rows for batch in pipeline.iter_batches(batch_size=2)] == [2, 1]
    frame = pipeline.collect_polars()
    assert isinstance(frame, pl.DataFrame) and frame.rows() == expected

    stream = pipeline.arrow_stream(batch_size=2)
    if hasattr(pa.RecordBatchReader, "from_stream"):
        reader = pa.RecordBatchReader.from_stream(stream)
    else:
        reader = pa.RecordBatchReader._import_from_c_capsule(stream.__arrow_c_stream__())
    with reader:
        assert reader.read_all().equals(table)
    assert stream.report()["ok"]

    empty = pipeline.filter("id < 0").collect_arrow()
    assert empty.num_rows == 0 and empty.schema == table.schema

    batches = numbers([["1", "東京", "1.25"]] * 4_096).iter_batches(batch_size=2)
    assert next(batches).num_rows == 2
    batches.close()
    assert pipeline.collect_arrow().equals(table)


def check_etl():
    """CSV to an Excel file, and that file into a database, as a user would."""
    before = os.getcwd()
    folder = tempfile.mkdtemp()
    os.chdir(folder)
    try:
        with open("sales.csv", "w", encoding="utf-8") as file:
            file.write("id,branch,amount\n9007199254740993,東京,1200\n2,大阪,-300\n3,東京,5\n")
        db = sqlite3.connect("sales.db")
        db.execute("CREATE TABLE sales (id INTEGER, branch TEXT, amount INTEGER)")
        db.commit()
        db.close()
        definitions = {
            "to_excel": [
                ("in", "csv-input", 'file = "sales.csv"'),
                ("types", "cast", 'columns = { "id" = "integer", "amount" = "integer" }'),
                ("keep", "filter", 'condition = "amount > 0"'),
                ("out", "excel-output", 'file = "sales.xlsx"'),
            ],
            "to_db": [
                ("in", "excel-input", 'file = "sales.xlsx"'),
                ("out", "db-output", 'url = "sqlite://sales.db"\ntable = "sales"'),
            ],
        }
        for name, steps in definitions.items():
            text = f'format = 1\nname = "{name}"\n'
            for step, kind, settings in steps:
                text += f'[[steps]]\nname = "{step}"\ntype = "{kind}"\n{settings}\n'
            with open(f"{name}.toml", "w", encoding="utf-8") as file:
                file.write(text)
            result = hoppin.run(f"{name}.toml")
            assert result["ok"] and result["rows_written"] == 2, result
        db = sqlite3.connect("sales.db")
        rows = db.execute("SELECT id, branch, amount FROM sales ORDER BY id").fetchall()
        db.close()
        assert rows == [(3, "東京", 5), (9007199254740993, "東京", 1200)], rows
    finally:
        os.chdir(before)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("backend", choices=["values", "arrow", "etl"])
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    assert hoppin.__version__ == args.version, hoppin.__version__
    if args.backend == "etl":
        check_etl()
        return
    pipeline = numbers([
        ["9007199254740993", "東京", "1.25"],
        ["", "大阪", ""],
        ["42", "上海", "-2.50"],
    ])
    expected = [
        (9007199254740993, "東京", Decimal("1.25")),
        (None, "大阪", None),
        (42, "上海", Decimal("-2.50")),
    ]
    if args.backend == "values":
        assert find_spec("pyarrow") is None, "test the wheel without PyArrow installed"
        assert pipeline.collect().rows == expected
    else:
        check_arrow(pipeline, expected)


if __name__ == "__main__":
    main()
