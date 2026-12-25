"""Hoppin from Python: run pipelines and workflows, read files into tables,
and build pipelines step by step.

    import hoppin

    hoppin.run("sales.toml", params={"YM": "202611"})

    t = hoppin.read_excel("売上明細表_202611.xlsx", sheet="明細")
    df = t.to_pandas()

    (hoppin.scan_csv("orders.csv")
        .filter("amount >= 0")
        .group_by(["branch"], total="sum(amount)", orders="count()")
        .write_csv("totals.csv"))

Every step runs in Hoppin's engine (Rust); Python only describes the
pipeline. Apache Hop files import too:

    p = hoppin.import_hop("sales.hpl")
    p.validate()
    p.run(params={"YM": "202611"})

See docs/python.md.
"""

from __future__ import annotations

import itertools
import os
import tempfile
import warnings
from typing import Any, Iterable, Iterator, Mapping, Optional, Sequence, Union

from . import _hoppin
from ._hoppin import HoppinError, __version__

__all__ = [
    "HopImport",
    "HoppinError",
    "Pipeline",
    "RejectedRowsWarning",
    "Table",
    "__version__",
    "analyze_hop",
    "import_hop",
    "read_csv",
    "read_db",
    "read_excel",
    "read_json",
    "read_parquet",
    "read_xml",
    "run",
    "scan_csv",
    "scan_db",
    "scan_excel",
    "scan_json",
    "scan_parquet",
    "scan_xml",
    "source",
]

PathLike = Union[str, "os.PathLike[str]"]


class RejectedRowsWarning(UserWarning):
    """A run finished, but some rows were rejected and not written."""


def _on_rejected(on_rejected: str) -> str:
    if on_rejected not in ("warn", "ignore", "raise"):
        raise ValueError(f'on_rejected is "warn", "ignore" or "raise", not {on_rejected!r}')
    return on_rejected


def _rejected(r: Optional[dict], on_rejected: str) -> None:
    """Warns or raises when a finished run left rows out."""
    n = (r or {}).get("rows_rejected", 0)
    if not n or on_rejected == "ignore":
        return
    first = next((f": {x['where']}: {x['reason']}" for x in r.get("rejects", [])), "")
    message = f"{n} rows were rejected{first}"
    if on_rejected == "raise":
        raise HoppinError(message)
    warnings.warn(message, RejectedRowsWarning, stacklevel=3)


def _params(params: Optional[Mapping[str, Any]]) -> Optional[list]:
    if params is None:
        return None
    return [(str(k), str(v)) for k, v in params.items()]


def run(
    path: PathLike,
    params: Optional[Mapping[str, Any]] = None,
    env_file: Optional[PathLike] = None,
    full: bool = False,
    check: bool = True,
    on_rejected: str = "warn",
) -> dict:
    """Runs a pipeline or workflow definition file, like ``hoppin run``.

    ``params`` gives values for ``${NAME}`` (before environment variables,
    ``env_file`` and the defaults in the file). ``full`` reads every row of
    incremental database inputs. Returns what the run did: rows read and
    written, each step's counts, rejected rows (pipelines) or each action's
    outcome (workflows). A failed run raises :class:`HoppinError`; with
    ``check=False`` a failed workflow returns its result with ``ok`` false
    instead.

    The result's ``status`` is ``"success"``, ``"rejected_rows"`` (finished,
    but some rows were not written) or ``"failed"``. ``on_rejected`` says
    what else rejected rows do: ``"warn"`` (a :class:`RejectedRowsWarning`),
    ``"ignore"``, or ``"raise"``. With ``"raise"`` a pipeline writes nothing;
    a workflow raises after it ran, and what it wrote stays.
    """
    strict = _on_rejected(on_rejected) == "raise"
    r = _hoppin.run_file(os.fspath(path), _params(params), _fspath(env_file), full, strict)
    if check and not r["ok"]:
        failed = [a for a in r.get("actions", []) if not a["ok"]]
        detail = f": {failed[-1]['name']}: {failed[-1]['message']}" if failed else ""
        raise HoppinError(f"the workflow {os.fspath(path)} failed{detail}")
    _rejected(r, on_rejected)
    return r


def _fspath(p: Optional[PathLike]) -> Optional[str]:
    return None if p is None else os.fspath(p)


class Table:
    """Rows read by Hoppin: column names, their Hoppin types and the rows.

    Values are Python ``int``, ``float``, ``bool``, ``str``,
    ``decimal.Decimal`` (exact decimals), ``datetime.date``,
    ``datetime.datetime`` or ``None``.
    """

    def __init__(self, columns: Sequence[str], types: Sequence[str], rows: Sequence[tuple],
                 report: Optional[dict] = None):
        self.columns = list(columns)
        self.types = list(types)
        self._rows: Optional[list] = list(rows)
        self._arrow = None
        #: What the run that made the table did (see :func:`run`).
        self.report = report

    @classmethod
    def _of_arrow(cls, table, types: Sequence[str], report: Optional[dict]) -> "Table":
        """A table kept as a ``pyarrow.Table`` (rows made only when asked)."""
        t = cls(table.column_names, types, (), report)
        t._rows = None
        t._arrow = table
        return t

    @property
    def rows(self) -> list:
        """The rows, as tuples."""
        if self._rows is None:
            cols = [c.to_pylist() for c in self._arrow.columns]
            self._rows = list(zip(*cols)) if cols else []
        return self._rows

    def __len__(self) -> int:
        return self._arrow.num_rows if self._rows is None else len(self._rows)

    @property
    def shape(self) -> tuple:
        return (len(self), len(self.columns))

    @property
    def schema(self) -> dict:
        """Column name to Hoppin type (``integer``, ``decimal(12,2)``, ...)."""
        return dict(zip(self.columns, self.types))

    def __iter__(self) -> Iterator[dict]:
        """Each row as a dict."""
        for r in self.rows:
            yield dict(zip(self.columns, r))

    def __getitem__(self, key: Union[str, int]) -> Any:
        """``t["amount"]``: a column's values; ``t[0]``: a row as a dict."""
        if isinstance(key, str):
            try:
                i = self.columns.index(key)
            except ValueError:
                raise KeyError(f"no column {key!r}; columns: {', '.join(self.columns)}") from None
            return [r[i] for r in self.rows]
        return dict(zip(self.columns, self.rows[key]))

    def column(self, name: str) -> list:
        return self[name]

    def head(self, n: int = 5) -> "Table":
        if self._rows is None:
            return Table._of_arrow(self._arrow.slice(0, n), self.types, None)
        return Table(self.columns, self.types, self._rows[:n])

    def to_dict(self) -> dict:
        """``{column: [values]}`` (what ``pandas.DataFrame`` and
        ``polars.DataFrame`` take)."""
        return {c: [r[i] for r in self.rows] for i, c in enumerate(self.columns)}

    def to_dicts(self) -> list:
        """One dict per row."""
        return list(self)

    def to_pandas(self, dtype_backend: str = "numpy_nullable"):
        """A ``pandas.DataFrame`` (needs pandas). Integer columns become
        pandas' nullable ``Int64`` and boolean columns ``boolean``, so an
        empty value stays ``<NA>`` and large integers keep every digit
        (plain pandas would turn such a column into floats). Exact decimals
        stay ``decimal.Decimal``; timestamps become ``datetime64``.

        ``dtype_backend="pyarrow"`` (needs pyarrow) keeps every column as
        pandas' Arrow types instead (``int64[pyarrow]``,
        ``decimal128(12, 2)[pyarrow]`` ...): exact, and fast even for
        decimal and date columns, which otherwise become Python objects."""
        import pandas as pd

        if dtype_backend not in ("numpy_nullable", "pyarrow"):
            raise ValueError(
                f"dtype_backend={dtype_backend!r}: use 'numpy_nullable' (the default) or 'pyarrow'")
        if dtype_backend == "pyarrow":
            return self.to_arrow().to_pandas(types_mapper=pd.ArrowDtype)
        if self._rows is None:
            import pyarrow as pa

            nullable = {pa.int64(): pd.Int64Dtype(), pa.bool_(): pd.BooleanDtype()}
            return self._arrow.to_pandas(types_mapper=nullable.get)
        data = {}
        for i, (c, t) in enumerate(zip(self.columns, self.types)):
            values = [r[i] for r in self.rows]
            if t == "integer":
                data[c] = pd.array(values, dtype="Int64")
            elif t == "boolean":
                data[c] = pd.array(values, dtype="boolean")
            elif t == "float":
                data[c] = pd.array([float("nan") if v is None else v for v in values],
                                   dtype="float64")
            elif t == "timestamp":
                data[c] = pd.to_datetime(pd.Series(values, dtype="object"))
            else:
                data[c] = pd.Series(values, dtype="object")
        return pd.DataFrame(data, columns=self.columns)

    def _exact(self, i: int, t: str) -> str:
        """A decimal type wide enough for the column's values (a database
        may not report a column's scale)."""
        d = _decimal(t)
        if not d:
            return t
        p, sc = d
        for r in self.rows:
            v = r[i]
            if v is None:
                continue
            exp = v.as_tuple().exponent
            frac = -exp if isinstance(exp, int) and exp < 0 else 0
            sc = max(sc, frac)
            p = max(p, len(v.as_tuple().digits) - frac + sc)
        return f"decimal({p},{sc})"

    def to_polars(self):
        """A ``polars.DataFrame`` (needs polars), typed from the Hoppin
        types (``Int64``, ``Decimal``, ``Date``, ``Datetime`` ...)."""
        import polars as pl

        if self._rows is None:
            return pl.from_arrow(self._arrow)
        schema = {c: _polars_type(pl, self._exact(i, t)) for i, (c, t) in
                  enumerate(zip(self.columns, self.types))}
        return pl.DataFrame(self.to_dict(), schema=schema, strict=False)

    def to_arrow(self):
        """A ``pyarrow.Table`` (needs pyarrow), typed from the Hoppin types
        (``int64``, ``decimal128``, ``date32``, ``timestamp[us]`` ...)."""
        import pyarrow as pa

        if self._rows is None:
            return self._arrow
        schema = pa.schema([(c, _arrow_type(pa, self._exact(i, t))) for i, (c, t) in
                            enumerate(zip(self.columns, self.types))])
        return pa.Table.from_pydict(self.to_dict(), schema=schema)

    def _first(self, n: int) -> list:
        return self.head(n).rows

    def __repr__(self) -> str:
        cols = [f"{c} {t}" for c, t in zip(self.columns, self.types)]
        lines = [f"<hoppin.Table {len(self)} rows: {', '.join(cols)}>"]
        for r in self._first(5):
            lines.append("  " + " | ".join("" if v is None else str(v) for v in r))
        if len(self) > 5:
            lines.append("  ...")
        return "\n".join(lines)

    def _repr_html_(self) -> str:
        """The first 10 rows as an HTML table (Jupyter)."""
        from html import escape

        head = "".join(f"<th>{escape(c)}<br><small>{escape(t)}</small></th>"
                       for c, t in zip(self.columns, self.types))
        body = "".join(
            "<tr>" + "".join(f"<td>{'' if v is None else escape(str(v))}</td>" for v in r)
            + "</tr>" for r in self._first(10))
        more = f"<p>{len(self):,} rows</p>" if len(self) > 10 else ""
        return f"<table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table>{more}"


def _pyarrow():
    """pyarrow when version 14 or later is installed (the Arrow PyCapsule
    interface), else ``None``."""
    try:
        import pyarrow as pa
    except ImportError:
        return None
    try:
        major = int(pa.__version__.split(".")[0])
    except ValueError:
        return None
    return pa if major >= 14 else None


def _reader(stream):
    """A ``pyarrow.RecordBatchReader`` over an Arrow stream."""
    pa = _pyarrow()
    if pa is None:
        raise ImportError("Arrow batches need pyarrow 14 or later: pip install -U pyarrow")
    if hasattr(pa.RecordBatchReader, "from_stream"):
        return pa.RecordBatchReader.from_stream(stream)
    return pa.RecordBatchReader._import_from_c_capsule(stream.__arrow_c_stream__())


def _arrow_error():
    return _pyarrow().ArrowException


def _hoppin_error(e: Exception) -> HoppinError:
    """The run's own message from an error that came through Arrow."""
    msg = str(e)
    return HoppinError(msg[len("External error: "):] if msg.startswith("External error: ") else msg)


def _read_all(stream):
    try:
        return _reader(stream).read_all()
    except _arrow_error() as e:
        raise _hoppin_error(e) from None


def _decimal(t: str) -> Optional[tuple]:
    if t.startswith("decimal(") and t.endswith(")"):
        p, _, sc = t[8:-1].partition(",")
        return int(p), int(sc or 0)
    return None


def _arrow_type(pa, t: str):
    d = _decimal(t)
    if d:
        return pa.decimal128(*d) if d[0] <= 38 else pa.decimal256(*d)
    return {"integer": pa.int64(), "float": pa.float64(), "boolean": pa.bool_(),
            "date": pa.date32(), "timestamp": pa.timestamp("us")}.get(t, pa.string())


def _polars_type(pl, t: str):
    d = _decimal(t)
    if d:
        return pl.Decimal(min(d[0], 38), d[1])
    return {"integer": pl.Int64, "float": pl.Float64, "boolean": pl.Boolean,
            "date": pl.Date, "timestamp": pl.Datetime("us")}.get(t, pl.Utf8)


# --- building pipelines ------------------------------------------------

_ids = itertools.count(1)


def _key(k: str) -> str:
    return '"' + k.replace("\\", "\\\\").replace('"', '\\"') + '"'


def _toml(v: Any) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return repr(v)
    if isinstance(v, str):
        out = []
        for ch in v:
            if ch == "\\":
                out.append("\\\\")
            elif ch == '"':
                out.append('\\"')
            elif ch == "\n":
                out.append("\\n")
            elif ch == "\t":
                out.append("\\t")
            elif ch == "\r":
                out.append("\\r")
            elif ord(ch) < 0x20 or ord(ch) == 0x7F:
                out.append(f"\\u{ord(ch):04x}")
            else:
                out.append(ch)
        return '"' + "".join(out) + '"'
    if isinstance(v, os.PathLike):
        return _toml(os.fspath(v))
    if isinstance(v, Mapping):
        return "{ " + ", ".join(f"{_key(str(k))} = {_toml(x)}" for k, x in v.items()) + " }"
    if isinstance(v, (list, tuple)):
        return "[" + ", ".join(_toml(x) for x in v) + "]"
    raise TypeError(f"cannot write {type(v).__name__} {v!r} into a pipeline definition")


def _settings(kw: Mapping[str, Any]) -> dict:
    """Python keyword names to definition keys (``header_row`` -> ``header-row``),
    leaving out ``None``."""
    return {k.replace("_", "-"): v for k, v in kw.items() if v is not None}


class Pipeline:
    """A pipeline being built. Every method returns a new pipeline, so one
    pipeline can be continued in several ways. Nothing runs until
    :meth:`collect`, a ``write_...`` method or :meth:`run`."""

    def __init__(self, steps=(), hops=(), last: Optional[str] = None,
                 params: Optional[Mapping[str, Any]] = None, base_dir: Optional[str] = None):
        self._steps = list(steps)  # (name, type, settings)
        self._hops = list(hops)  # (from, to, when)
        self._last = last
        self._params = dict(params or {})
        self._base = base_dir or os.getcwd()

    # -- generic ----------------------------------------------------------

    def step(self, type: str, name: Optional[str] = None, **settings: Any) -> "Pipeline":
        """Adds any step type after the last step, with its settings as
        keyword arguments (``header_row=1`` is written ``header-row = 1``).
        See docs/pipelines.md for the step types."""
        return self._add(type, name, _settings(settings), link=self._last is not None)

    def _add(self, type: str, name: Optional[str], settings: dict, link: bool = True,
             inputs: Sequence[str] = ()) -> "Pipeline":
        name = name or f"{type} {next(_ids)}"
        if any(s[0] == name for s in self._steps):
            raise HoppinError(f"two steps are named {name!r}; give another name")
        steps = self._steps + [(name, type, settings)]
        hops = list(self._hops)
        if link and self._last is not None:
            hops.append((self._last, name, None))
        for i in inputs:
            hops.append((i, name, None))
        return Pipeline(steps, hops, name, self._params, self._base)

    def _merge(self, other: "Pipeline") -> "Pipeline":
        """This pipeline with the steps of ``other`` that it does not have yet."""
        names = {s[0]: s for s in self._steps}
        steps = list(self._steps)
        for s in other._steps:
            if s[0] in names:
                if names[s[0]] != s:
                    raise HoppinError(f"two different steps are named {s[0]!r}")
                continue
            steps.append(s)
        hops = list(self._hops) + [h for h in other._hops if h not in self._hops]
        return Pipeline(steps, hops, self._last, {**other._params, **self._params}, self._base)

    def params(self, **values: Any) -> "Pipeline":
        """Default values for ``${NAME}`` in the settings."""
        return Pipeline(self._steps, self._hops, self._last, {**self._params, **values}, self._base)

    # -- transforms ---------------------------------------------------------

    def filter(self, condition: str, name: Optional[str] = None) -> "Pipeline":
        """Keeps the rows where ``condition`` is true: ``"amount >= 0 and
        kind in ('A', 'B')"``."""
        return self._add("filter", name, {"condition": condition})

    def select(self, *columns: str, name: Optional[str] = None) -> "Pipeline":
        return self._add("select", name, {"columns": _names(columns)})

    def remove(self, *columns: str, name: Optional[str] = None) -> "Pipeline":
        return self._add("remove", name, {"columns": _names(columns)})

    def rename(self, columns: Optional[Mapping[str, str]] = None, name: Optional[str] = None,
               **more: str) -> "Pipeline":
        """``rename({"金額": "AMOUNT"})`` or ``rename(old="new")``."""
        return self._add("rename", name, {"columns": {**(columns or {}), **more}})

    def calc(self, columns: Optional[Mapping[str, str]] = None, name: Optional[str] = None,
             **more: str) -> "Pipeline":
        """Sets columns from expressions: ``calc(tax="round(amount * 0.1)")``."""
        return self._add("calc", name, {"columns": {**(columns or {}), **more}})

    def cast(self, columns: Optional[Mapping[str, str]] = None, name: Optional[str] = None,
             **more: str) -> "Pipeline":
        """``cast(amount="decimal(12,2)", day="date")``."""
        return self._add("cast", name, {"columns": {**(columns or {}), **more}})

    def constant(self, columns: Optional[Mapping[str, str]] = None, name: Optional[str] = None,
                 **more: str) -> "Pipeline":
        return self._add("constant", name, {"columns": {**(columns or {}), **more}})

    def if_null(self, columns: Optional[Mapping[str, str]] = None, all: Optional[str] = None,
                name: Optional[str] = None) -> "Pipeline":
        return self._add("if-null", name, _settings({"columns": columns, "all": all}))

    def sort(self, *columns: str, memory: Optional[str] = None,
             name: Optional[str] = None) -> "Pipeline":
        """``sort("branch", "amount desc")``."""
        return self._add("sort", name, _settings({"columns": _names(columns), "memory": memory}))

    def group_by(self, group: Union[str, Sequence[str], None] = None,
                 aggregates: Optional[Mapping[str, str]] = None, name: Optional[str] = None,
                 memory: Optional[str] = None, **more: str) -> "Pipeline":
        """``group_by(["branch"], total="sum(amount)", orders="count()")``."""
        if isinstance(group, str):
            group = [group]
        return self._add("group-by", name, _settings({
            "group": list(group) if group else None,
            "aggregates": {**(aggregates or {}), **more},
            "memory": memory,
        }))

    def unique(self, *columns: str, name: Optional[str] = None) -> "Pipeline":
        return self._add("unique", name, _settings({"columns": _names(columns) or None}))

    def join(self, other: "Pipeline", keys: Union[str, Sequence[str], None] = None,
             how: str = "inner", right_keys: Union[str, Sequence[str], None] = None,
             name: Optional[str] = None) -> "Pipeline":
        """Joins this pipeline's rows (left) with ``other``'s (right) on
        ``keys``; ``how`` is ``inner``, ``left``, ``right``, ``full`` or
        ``cross``."""
        _need_last(self, "join")
        _need_last(other, "join")
        both = self._merge(other)
        settings = _settings({
            "left": self._last,
            "right": other._last,
            "keys": _list(keys),
            "right-keys": _list(right_keys),
            "how": how,
        })
        return both._add("join", name, settings, link=False, inputs=[self._last, other._last])

    def lookup(self, other: "Pipeline", keys: Union[str, Sequence[str], Mapping[str, str]],
               values: Union[Sequence[str], Mapping[str, str]], defaults: Optional[Mapping[str, str]] = None,
               name: Optional[str] = None) -> "Pipeline":
        """Adds ``values`` from ``other`` (a lookup table) to each row by
        ``keys``."""
        _need_last(self, "lookup")
        _need_last(other, "lookup")
        both = self._merge(other)
        settings = _settings({
            "from": other._last,
            "keys": _list(keys) if not isinstance(keys, Mapping) else dict(keys),
            "values": list(values) if not isinstance(values, Mapping) else dict(values),
            "defaults": defaults,
        })
        return both._add("lookup", name, settings, link=False, inputs=[self._last, other._last])

    def append(self, other: "Pipeline", name: Optional[str] = None) -> "Pipeline":
        """All rows of this pipeline, then all rows of ``other`` (the same
        columns)."""
        _need_last(self, "append")
        _need_last(other, "append")
        both = self._merge(other)
        return both._add("append", name, {"head": self._last, "tail": other._last}, link=False,
                         inputs=[self._last, other._last])

    # -- definition ---------------------------------------------------------

    def to_toml(self, name: Optional[str] = None) -> str:
        """The pipeline definition, as ``hoppin run`` reads it."""
        out = ["format = 1"]
        if name:
            out.append(f"name = {_toml(name)}")
        if self._params:
            out.append("")
            out.append("[parameters]")
            for k, v in self._params.items():
                out.append(f"{_key(k)} = {_toml(str(v))}")
        for sname, stype, settings in self._steps:
            out.append("")
            out.append("[[steps]]")
            out.append(f"name = {_toml(sname)}")
            out.append(f"type = {_toml(stype)}")
            for k, v in settings.items():
                out.append(f"{_key(k)} = {_toml(v)}")
        for frm, to, when in self._hops:
            out.append("")
            out.append("[[hops]]")
            out.append(f"from = {_toml(frm)}")
            out.append(f"to = {_toml(to)}")
            if when:
                out.append(f"when = {_toml(when)}")
        return "\n".join(out) + "\n"

    def save(self, path: PathLike, name: Optional[str] = None) -> None:
        """Writes the definition to a file. Relative paths in it stay
        relative to the folder Python ran in, so save it there (or use
        absolute paths) to run it with ``hoppin run``."""
        with open(path, "w", encoding="utf-8") as f:
            f.write(self.to_toml(name))

    def check(self, params: Optional[Mapping[str, Any]] = None) -> dict:
        """Opens the inputs and checks every step's columns without
        writing anything: ``{step: {column: type}}``."""
        p = self._add("pass", "__hoppin_end", {}) if self._last is not None else self
        steps = _hoppin.check_toml(p.to_toml(), self._base, _params(params))
        return {name: dict(cols) for name, _type, cols in steps if name != "__hoppin_end"}

    @property
    def columns(self) -> dict:
        """Columns after the last step: ``{column: type}``."""
        _need_last(self, "columns")
        return self.check()[self._last]

    # -- running ------------------------------------------------------------

    def run(self, params: Optional[Mapping[str, Any]] = None, on_rejected: str = "warn") -> dict:
        """Runs the pipeline as it is (it should end in an output step).
        ``on_rejected``: as in :func:`run`."""
        strict = _on_rejected(on_rejected) == "raise"
        r = _hoppin.run_toml(self.to_toml(), self._base, _params(params), strict)
        _rejected(r, on_rejected)
        return r

    def collect(self, params: Optional[Mapping[str, Any]] = None) -> Table:
        """Runs the pipeline and returns the rows of its last step. The rows
        are handed over in memory (no temporary file): as Arrow batches
        when pyarrow 14 or later is installed (fast ``to_pandas()``,
        ``to_polars()`` and ``to_arrow()``), else as Python values."""
        _need_last(self, "collect")
        if _pyarrow() is not None:
            stream = self.arrow_stream(params)
            table = _read_all(stream)
            report = stream.report()
            _rejected(report, "warn")
            return Table._of_arrow(table, stream.types, report)
        p = self._collector()
        columns, types, rows, report = _hoppin.collect_toml(
            p.to_toml(), self._base, "__hoppin_collect", _params(params))
        _rejected(report, "warn")
        return Table(columns, types, rows, report)

    def _collector(self) -> "Pipeline":
        return self._add("parquet-output", "__hoppin_collect", {"file": "__hoppin_collect.parquet"})

    def arrow_stream(self, params: Optional[Mapping[str, Any]] = None,
                     batch_size: int = 65536) -> "_hoppin.ArrowStream":
        """Runs the pipeline and returns the rows of its last step as an
        Arrow stream (the Arrow PyCapsule interface, ``__arrow_c_stream__``):
        ``pyarrow.table(s)``, ``polars.DataFrame(s)``, DuckDB and other
        Arrow libraries read it without copying values through Python. The
        pipeline runs while the stream is read; read it once."""
        _need_last(self, "stream")
        return _hoppin.stream_toml(self._collector().to_toml(), self._base, "__hoppin_collect",
                                   _params(params), batch_size)

    def iter_batches(self, params: Optional[Mapping[str, Any]] = None,
                     batch_size: int = 65536) -> Iterator[Any]:
        """Runs the pipeline and yields the rows of its last step as
        ``pyarrow.RecordBatch`` es of up to ``batch_size`` rows, as they
        come: only a few batches are in memory at a time (needs pyarrow 14
        or later). Stopping early stops the pipeline."""
        reader = _reader(self.arrow_stream(params, batch_size))
        try:
            while True:
                try:
                    batch = reader.read_next_batch()
                except StopIteration:
                    return
                except _arrow_error() as e:
                    raise _hoppin_error(e) from None
                yield batch
        finally:
            reader.close()

    def collect_arrow(self, params: Optional[Mapping[str, Any]] = None):
        """Runs the pipeline and returns the rows of its last step as a
        ``pyarrow.Table`` (needs pyarrow 14 or later)."""
        return _read_all(self.arrow_stream(params))

    def collect_polars(self, params: Optional[Mapping[str, Any]] = None):
        """Runs the pipeline and returns the rows of its last step as a
        ``polars.DataFrame`` (needs polars; uses pyarrow when installed)."""
        import polars as pl

        if _pyarrow() is not None:
            return pl.from_arrow(self.collect_arrow(params))
        return pl.DataFrame(self.arrow_stream(params))

    def _write(self, type: str, file: PathLike, settings: dict, params, name) -> dict:
        _need_last(self, "write")
        p = self._add(type, name, {"file": os.fspath(file), **_settings(settings)})
        return p.run(params)

    def write_csv(self, file: PathLike, encoding: Optional[str] = None,
                  delimiter: Optional[str] = None, params=None, name=None, **settings) -> dict:
        """Writes the rows to a CSV file (``encoding="cp932"`` for Shift_JIS)."""
        return self._write("csv-output", file, {"encoding": encoding, "delimiter": delimiter, **settings},
                           params, name)

    def write_excel(self, file: PathLike, sheet: Optional[str] = None, params=None, name=None,
                    **settings) -> dict:
        return self._write("excel-output", file, {"sheet": sheet, **settings}, params, name)

    def write_json(self, file: PathLike, format: Optional[str] = None, params=None, name=None,
                   **settings) -> dict:
        """``format="lines"`` (one object per line) or ``"array"``."""
        return self._write("json-output", file, {"format": format, **settings}, params, name)

    def write_parquet(self, file: PathLike, compression: Optional[str] = None, params=None,
                      name=None) -> dict:
        return self._write("parquet-output", file, {"compression": compression}, params, name)

    def write_db(self, url: str, table: str, mode: Optional[str] = None,
                 keys: Union[str, Sequence[str], None] = None, truncate: Optional[bool] = None,
                 params=None, name=None, **settings) -> dict:
        """Loads the rows into a database table in one transaction.
        ``mode`` is ``append`` (default), ``upsert``, ``update``,
        ``delete`` or ``insert-new``; ``keys`` default to the primary key.
        Put the password in an environment variable: ``url =
        "postgres://app:${PG_PASSWORD}@db/sales"``."""
        _need_last(self, "write_db")
        p = self._add("db-output", name, _settings({
            "url": url, "table": table, "mode": mode, "keys": _list(keys), "truncate": truncate,
            **settings,
        }))
        return p.run(params)

    def __repr__(self) -> str:
        chain = " -> ".join(f"{n} ({t})" for n, t, _ in self._steps)
        return f"<hoppin.Pipeline {chain or 'empty'}>"


def _names(columns: Iterable[Any]) -> list:
    out = []
    for c in columns:
        if isinstance(c, (list, tuple)):
            out.extend(c)
        else:
            out.append(c)
    return out


def _list(v: Union[str, Sequence[str], None]) -> Optional[list]:
    if v is None:
        return None
    if isinstance(v, str):
        return [v]
    return list(v)


def _need_last(p: Pipeline, what: str) -> None:
    if p._last is None:
        raise HoppinError(f"{what}: the pipeline has no steps yet; start with hoppin.scan_csv(...) or another input")


# --- inputs ------------------------------------------------------------


def source(type: str, name: Optional[str] = None, **settings: Any) -> Pipeline:
    """A pipeline starting with any input step type (``source("rest-input",
    url=...)``)."""
    return Pipeline().step(type, name=name, **settings)


def _file_source(type: str, file: PathLike, name: Optional[str], settings: dict) -> Pipeline:
    return Pipeline()._add(type, name, {"file": os.fspath(file), **_settings(settings)}, link=False)


def scan_csv(file: PathLike, encoding: Optional[str] = None, delimiter: Optional[str] = None,
             header: Optional[bool] = None, name: Optional[str] = None, **settings: Any) -> Pipeline:
    """A pipeline reading a CSV or text file. ``encoding`` (``utf-8``,
    ``cp932``, ``euc-kr``, ...), ``delimiter`` and ``header`` are detected
    when left out. Every column is text: add :meth:`Pipeline.cast` for
    numbers and dates."""
    return _file_source("csv-input", file, name,
                        {"encoding": encoding, "delimiter": delimiter, "header": header, **settings})


def scan_excel(file: PathLike, sheet: Optional[str] = None, header_row: Optional[int] = None,
               range: Optional[str] = None, name: Optional[str] = None, **settings: Any) -> Pipeline:
    """A pipeline reading an Excel sheet (``.xlsx``, ``.xlsm``, ``.xls``,
    ``.xlsb``, ``.ods``); the first sheet when ``sheet`` is left out."""
    return _file_source("excel-input", file, name,
                        {"sheet": sheet, "header_row": header_row, "range": range, **settings})


def scan_json(file: PathLike, format: Optional[str] = None, path: Optional[str] = None,
              name: Optional[str] = None, **settings: Any) -> Pipeline:
    """A pipeline reading JSON (``format="lines"`` or ``"array"``,
    detected); ``path`` is where the array of rows is (``data.items``)."""
    return _file_source("json-input", file, name, {"format": format, "path": path, **settings})


def scan_parquet(file: PathLike, columns: Optional[Sequence[str]] = None,
                 name: Optional[str] = None) -> Pipeline:
    return _file_source("parquet-input", file, name, {"columns": _list(columns)})


def scan_xml(file: PathLike, loop: str, fields: Mapping[str, str],
             name: Optional[str] = None) -> Pipeline:
    """A pipeline reading XML: one row per ``loop`` element, columns from
    ``fields`` (``{"id": "@id", "city": "address/city"}``)."""
    return _file_source("xml-input", file, name, {"loop": loop, "fields": dict(fields)})


def scan_db(url: str, query: Optional[str] = None, table: Optional[str] = None,
            name: Optional[str] = None, **settings: Any) -> Pipeline:
    """A pipeline reading a database query or table (PostgreSQL, MySQL /
    MariaDB, SQLite, SQL Server, Oracle). Keep passwords out of code:
    ``"postgres://app:${PG_PASSWORD}@db/sales"`` reads the environment
    variable."""
    if (query is None) == (table is None):
        raise HoppinError("scan_db needs either query=... or table=...")
    return Pipeline()._add("db-input", name, _settings({"url": url, "query": query, "table": table,
                                                         **settings}), link=False)


def read_csv(file: PathLike, **kw: Any) -> Table:
    """Reads a CSV file into a :class:`Table` (see :func:`scan_csv`)."""
    return scan_csv(file, **kw).collect()


def read_excel(file: PathLike, **kw: Any) -> Table:
    """Reads an Excel sheet into a :class:`Table` (see :func:`scan_excel`)."""
    return scan_excel(file, **kw).collect()


def read_json(file: PathLike, **kw: Any) -> Table:
    return scan_json(file, **kw).collect()


def read_parquet(file: PathLike, **kw: Any) -> Table:
    return scan_parquet(file, **kw).collect()


def read_xml(file: PathLike, loop: str, fields: Mapping[str, str], **kw: Any) -> Table:
    return scan_xml(file, loop, fields, **kw).collect()


def read_db(url: str, query: Optional[str] = None, table: Optional[str] = None, **kw: Any) -> Table:
    return scan_db(url, query=query, table=table, **kw).collect()


# -- Apache Hop -------------------------------------------------------------


class HopImport:
    """An Apache Hop ``.hpl`` or ``.hwf`` file converted to a Hoppin
    definition in memory (see :func:`import_hop`). A workflow brings every
    pipeline and workflow it runs (``files``)."""

    def __init__(self, path: str, files: list, problems: list):
        self.path = path
        #: Every converted file: ``{"hop_file", "file", "kind", "toml", "notes"}``,
        #: the imported file first. ``file`` is where :meth:`save` writes it.
        self.files = [
            {"hop_file": os.fspath(src), "file": os.fspath(dst), "kind": kind, "toml": toml,
             "notes": list(notes)}
            for src, dst, kind, toml, notes in files
        ]
        #: Files a workflow runs that could not be imported: ``[(file, message)]``.
        self.problems = [(os.fspath(f), m) for f, m in problems]
        self._saved = False

    @property
    def kind(self) -> str:
        """``"pipeline"`` or ``"workflow"``."""
        return self.files[0]["kind"]

    @property
    def toml(self) -> str:
        """The imported file's Hoppin definition (TOML)."""
        return self.files[0]["toml"]

    @property
    def notes(self) -> list:
        """Settings of the imported file that were not carried over or
        behave differently (the same notes ``hoppin hop import`` prints)."""
        return self.files[0]["notes"]

    @property
    def file(self) -> str:
        """Where :meth:`save` writes the definition (``sales.hpl`` ->
        ``sales.hoppin.toml`` in the same folder)."""
        return self.files[0]["file"]

    def validate(self, params: Optional[Mapping[str, Any]] = None) -> dict:
        """Checks the converted definitions without running them: every
        pipeline opens its inputs and checks each step's columns. Returns
        ``{"ok", "problems", "notes", "columns"}``: ``problems`` lists what
        stops a run (``[(file, message)]``), ``notes`` what was not carried
        over (``[(file, note)]``), ``columns`` the imported pipeline's
        columns after each step (``{step: {column: type}}``)."""
        problems = list(self.problems)
        notes = []
        columns: dict = {}
        for i, f in enumerate(self.files):
            notes.extend((f["hop_file"], n) for n in f["notes"])
            try:
                if f["kind"] == "pipeline":
                    steps = _hoppin.check_toml(f["toml"], _folder(f["hop_file"]), _params(params))
                    if i == 0:
                        columns = {name: dict(cols) for name, _type, cols in steps}
                else:
                    _hoppin.check_workflow_toml(f["toml"])
            except HoppinError as e:
                problems.append((f["hop_file"], str(e)))
        return {"ok": not problems, "problems": problems, "notes": notes, "columns": columns}

    def save(self, force: bool = False) -> str:
        """Writes the definitions next to the Hop files, as ``hoppin hop
        import`` does (``sales.hpl`` -> ``sales.hoppin.toml``), with the
        notes as a comment on top. An existing file is kept unless
        ``force``. Returns the imported file's definition path."""
        for f in self.files:
            dst = f["file"]
            if os.path.exists(dst) and not force:
                if f is self.files[0]:
                    raise HoppinError(f"{dst} already exists; use save(force=True) to replace it")
                continue
            text = f["toml"]
            if f["notes"]:
                head = f"# Imported from {os.path.basename(f['hop_file'])}. Not carried over:\n"
                head += "".join(f"#   {n}\n" for n in f["notes"])
                text = head + text
            with open(dst, "w", encoding="utf-8") as out:
                out.write(text)
        self._saved = True
        return self.file

    def run(self, params: Optional[Mapping[str, Any]] = None, check: bool = True,
            on_rejected: str = "warn") -> dict:
        """Runs the converted pipeline (in memory; relative paths are
        relative to the Hop file's folder) or workflow (which runs the
        files it names, so :meth:`save` it first). Returns what the run did,
        like :func:`run`."""
        if self.kind == "pipeline":
            strict = _on_rejected(on_rejected) == "raise"
            r = _hoppin.run_toml(self.toml, _folder(self.path), _params(params), strict)
            _rejected(r, on_rejected)
            return r
        if not self._saved:
            raise HoppinError(
                f"{os.path.basename(self.path)} is a workflow, and a workflow runs the "
                "definition files it names: call save() first to write them next to the "
                "Hop files, then run()"
            )
        return run(self.file, params=params, check=check, on_rejected=on_rejected)

    def __repr__(self) -> str:
        extra = f", {len(self.files) - 1} more files" if len(self.files) > 1 else ""
        return (f"<HopImport {self.kind} {os.path.basename(self.path)}: "
                f"{len(self.notes)} notes{extra}, {len(self.problems)} problems>")


_READY = ("ready", "ready_with_warnings")


class HopAnalysis:
    """What :func:`analyze_hop` found in an Apache Hop project: each
    pipeline and workflow with its migration status, and what keeps the
    others from importing (the same report as ``hoppin hop analyze``)."""

    def __init__(self, path: str, report: dict):
        self.path = path
        #: The whole report, as ``hoppin hop analyze --json`` writes it.
        self.report = report
        #: One dict per file: ``path``, ``kind`` (pipeline / workflow),
        #: ``name``, ``steps``, ``status`` (ready, ready_with_warnings,
        #: partial, planned, unsupported), ``notes`` (why it is not simply
        #: ready), ``needs`` and ``warnings``.
        self.files = [
            {
                "path": f["path"],
                "kind": f["kind"],
                "name": f["name"],
                "steps": f["steps"],
                "status": f["status"],
                "notes": list(f["status_notes"]),
                "needs": list(f["needs"]),
                "warnings": list(f["warnings"]),
                "warning_details": list(f.get("warning_details", [])),
                "dependencies": list(f.get("dependencies", [])),
            }
            for f in report["files"]
        ]
        #: Files that could not be read: ``[(path, message)]``.
        self.unreadable = [(u["path"], u["error"]) for u in report["unreadable"]]

    def counts(self) -> dict:
        """Files per status: ``{"ready": 12, "partial": 3, ...}``."""
        out: dict = {}
        for f in self.files:
            out[f["status"]] = out.get(f["status"], 0) + 1
        return out

    @property
    def rate(self) -> float:
        """Share of parsed files that import, retained for compatibility."""
        if not self.files:
            return 0.0
        return sum(f["status"] in _READY for f in self.files) / len(self.files)

    @property
    def all_files_rate(self) -> Optional[float]:
        """Importable files divided by all files, including unreadable files."""
        total = len(self.files) + len(self.unreadable)
        return sum(f["status"] in _READY for f in self.files) / total if total else None

    @property
    def parsed_files_rate(self) -> Optional[float]:
        """Importable files divided by parsed files, or None if none parsed."""
        return self.rate if self.files else None

    @property
    def warning_free_rate(self) -> Optional[float]:
        """Files ready without warnings divided by all files."""
        total = len(self.files) + len(self.unreadable)
        return sum(f["status"] == "ready" for f in self.files) / total if total else None

    def ready(self) -> list:
        """Paths of the files that import (with or without warnings)."""
        return [f["path"] for f in self.files if f["status"] in _READY]

    def blockers(self, top: Optional[int] = 20) -> list:
        """What keeps files from importing, most files first:
        ``[(cause, number of files, [paths])]``. A cause is one transform
        or action with its reason, for example ``"Mask fields (MaskFields):
        ..."``; a workflow that only waits for its pipelines lists
        ``"runs a file that does not import"``."""
        found: dict = {}
        for f in self.files:
            if f["status"] in _READY:
                continue
            causes = set()
            for n in f["notes"] + f["needs"]:
                if n.endswith(":") or n.startswith("[[") or n.startswith("from ="):
                    continue
                if n.startswith("runs "):
                    causes.add("runs a file that does not import")
                    continue
                causes.add(n)
            for c in causes:
                found.setdefault(c, []).append(f["path"])
        out = sorted(((c, len(p), p) for c, p in found.items()), key=lambda x: (-x[1], x[0]))
        return out[:top] if top else out

    def dependency_blockers(self, path: str) -> list:
        """Find local causes behind an analyzed file's blocked dependencies.

        Each result contains the blocked ``path``, its ``status``, local
        ``reasons``, and the shortest dependency ``chain`` from ``path``.
        Only resolved files inside this analysis are followed; missing and
        variable-dependent references remain in each file's warnings.
        Cycles are visited once. Raises KeyError for an unknown path.
        """
        from collections import deque

        files = {f["path"]: f for f in self.files}
        if path not in files:
            raise KeyError(path)
        queue = deque([(path, [path])])
        visited = {path}
        found = []
        while queue:
            current, chain = queue.popleft()
            file = files[current]
            if file["status"] in _READY:
                continue
            reasons = [n for n in file["notes"] + file["needs"]
                       if not n.startswith("runs ") and not n.endswith(":")
                       and not n.startswith("[[") and not n.startswith("from =")]
            if reasons:
                found.append({"path": current, "status": file["status"],
                              "reasons": list(dict.fromkeys(reasons)), "chain": chain})
            for dependency in file["dependencies"]:
                child = dependency["path"]
                if child in files and child not in visited:
                    visited.add(child)
                    queue.append((child, chain + [child]))
        return found

    def dependency_impact(self) -> list:
        """Count blocked parent files reaching each local cause.

        Counts overlap and do not predict how many files a single fix will
        unblock. ``sole_reported`` counts files whose reachable reported
        causes contain only this reason. Unresolved references and hidden
        blockers can still prevent import.
        """
        causes = {}
        sole = {}
        for f in self.files:
            if f["status"] in _READY:
                continue
            reasons = {reason for entry in self.dependency_blockers(f["path"])
                       for reason in entry["reasons"]}
            for reason in reasons:
                causes.setdefault(reason, set()).add(f["path"])
                if len(reasons) == 1:
                    sole.setdefault(reason, set()).add(f["path"])
        return [{"reason": reason, "files": len(paths), "paths": sorted(paths),
                 "sole_reported": len(sole.get(reason, set()))}
                for reason, paths in sorted(causes.items(), key=lambda item: (-len(item[1]), item[0]))]

    def unsupported_types(self, top: Optional[int] = 20) -> list:
        """Transform and action types without an equivalent, by file count.

        Each result has kind, type_id, files, uses and support. Counts include
        every parsed file using the type, including files with other blockers.
        Different types can occur in the same file. Unsupported settings of
        an otherwise supported type are reported by blockers().
        """
        entries = []
        for kind, key in (("transform", "transforms"), ("action", "actions")):
            for item in self.report[key]:
                if item["support"]["status"] != "equivalent":
                    entries.append({"kind": kind, **item})
        entries.sort(key=lambda item: (-item["files"], -item["uses"],
                                       item["kind"], item["type_id"]))
        return entries[:top] if top else entries

    def to_pandas(self):
        """The files as a pandas DataFrame (one row per file)."""
        import pandas as pd

        rows = [{**f, "notes": "\n".join(f["notes"]), "needs": "\n".join(f["needs"]),
                 "warnings": "\n".join(f["warnings"])} for f in self.files]
        return pd.DataFrame(rows, columns=["path", "kind", "name", "steps", "status",
                                           "notes", "needs", "warnings"])

    def import_all(self, save: bool = False, force: bool = False,
                   env_file: Optional[PathLike] = None) -> list:
        """Imports every file that is ready (with or without warnings):
        ``[(path, HopImport or error message)]``. With ``save``, writes each
        definition next to its Hop file (an existing one is kept unless
        ``force``)."""
        base = self.path if os.path.isdir(self.path) else os.path.dirname(self.path)
        out = []
        for rel in self.ready():
            full = os.path.join(base, rel)
            try:
                imp = import_hop(full, env_file=env_file)
                if save:
                    imp.save(force=force)
                out.append((rel, imp))
            except HoppinError as e:
                out.append((rel, str(e)))
        return out

    def _repr_html_(self) -> str:
        import html

        c = self.counts()
        all_rate = "n/a" if self.all_files_rate is None else f"{self.all_files_rate:.1%}"
        rows = "".join(
            f"<tr><td>{html.escape(k)}</td><td style='text-align:right'>{v}</td></tr>"
            for k, v in sorted(c.items(), key=lambda kv: -kv[1])
        )
        top = "".join(
            f"<tr><td>{html.escape(cause)}</td><td style='text-align:right'>{n}</td></tr>"
            for cause, n, _ in self.blockers(10)
        )
        return (
            f"<div><b>{html.escape(os.path.basename(self.path) or self.path)}</b>: "
            f"{len(self.files) + len(self.unreadable)} total files, {all_rate} import; "
            f"{len(self.files)} files, {self.rate:.1%} import of parsed files"
            f"<table><tr><th>status</th><th>files</th></tr>{rows}</table>"
            + (f"<table><tr><th>blocker</th><th>files</th></tr>{top}</table>" if top else "")
            + "</div>"
        )

    def __repr__(self) -> str:
        all_rate = "n/a" if self.all_files_rate is None else f"{self.all_files_rate:.1%}"
        return (f"<HopAnalysis {os.path.basename(self.path) or self.path}: "
                f"{len(self.files) + len(self.unreadable)} total files, {all_rate} import; "
                f"{len(self.files)} files, {self.rate:.1%} import of parsed files>")


def analyze_hop(path: PathLike, env_file: Optional[PathLike] = None) -> HopAnalysis:
    """Analyses an Apache Hop project folder (or one ``.hpl`` / ``.hwf``
    file) without writing anything, like ``hoppin hop analyze``: each file's
    migration status, and :meth:`HopAnalysis.blockers` for what to fix
    first. :meth:`HopAnalysis.import_all` then converts the files that are
    ready."""
    import json

    p = os.fspath(path)
    envs = [os.fspath(env_file)] if env_file is not None else None
    return HopAnalysis(p, json.loads(_hoppin.analyze_hop(p, envs)))


def _folder(path: str) -> str:
    return os.path.dirname(os.path.abspath(path))


def import_hop(path: PathLike, env_file: Optional[PathLike] = None) -> HopImport:
    """Converts an Apache Hop pipeline (``.hpl``) or workflow (``.hwf``) to
    a Hoppin definition, like ``hoppin hop import`` but without writing
    anything. ``env_file`` is a Hop environment file (JSON) whose variables
    become parameters. Then :meth:`HopImport.validate`,
    :meth:`HopImport.run` or :meth:`HopImport.save`."""
    p = os.fspath(path)
    envs = [os.fspath(env_file)] if env_file is not None else None
    files, problems = _hoppin.import_hop(p, envs)
    return HopImport(p, files, problems)
