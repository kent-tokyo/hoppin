# hoppin (Python)

Python package for [Hoppin](https://github.com/kent-tokyo/hoppin), a lightweight, fast ETL tool in a single binary.

```python
import hoppin

hoppin.run("sales.toml", params={"YM": "202611"})

t = hoppin.read_excel("sales_202611.xlsx", sheet="Detail")
df = t.to_pandas()

(hoppin.scan_csv("orders.csv")
    .filter("amount >= 0")
    .group_by(["branch"], total="sum(amount)", orders="count()")
    .write_csv("totals.csv"))
```

Hoppin is built to prevent lost and duplicated rows, with its critical logic checked by formal methods (TLA+ and Lean 4): [what is checked](https://github.com/kent-tokyo/hoppin/blob/main/docs/data-integrity.md).

Hoppin reads CSV, Excel, JSON, Parquet and databases and loads Snowflake, PostgreSQL, MySQL, SQL Server, Oracle and SQLite, with no JVM. It also imports Apache Hop pipelines.

Website: [hoppin-data.com](https://hoppin-data.com/)

See [docs/python.md](https://github.com/kent-tokyo/hoppin/blob/main/docs/python.md).
