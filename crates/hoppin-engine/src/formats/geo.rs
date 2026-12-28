//! GeoJSON and GeoPackage: the properties as columns and each shape as WKT
//! text in a `geometry` column, like shapefiles. Coordinates are written as
//! stored; no projection is applied. Read only.

use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, Write};
use std::path::Path;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use rusqlite::types::ValueRef;
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};

use super::records::{self, Cell, Columns};

/// Deeper collections are damage.
const DEPTH: u32 = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeoJsonOptions {
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeoPackageOptions {
    pub table: Option<String>,
    pub columns: Vec<String>,
}

/// One or more positions (x, y and maybe z, m), as text.
type Line = Vec<Vec<String>>;

enum Geometry {
    Point(Vec<String>),
    LineString(Line),
    Polygon(Vec<Line>),
    MultiPoint(Line),
    MultiLineString(Vec<Line>),
    MultiPolygon(Vec<Vec<Line>>),
    Collection(Vec<Geometry>),
}

fn position(p: &[String]) -> String {
    p.join(" ")
}

fn line(l: &[Vec<String>]) -> String {
    format!(
        "({})",
        l.iter().map(|p| position(p)).collect::<Vec<_>>().join(", ")
    )
}

fn lines(ls: &[Line]) -> String {
    format!(
        "({})",
        ls.iter().map(|l| line(l)).collect::<Vec<_>>().join(", ")
    )
}

/// ` Z`, ` M` or ` ZM`, after the first position.
fn dimensions(g: &Geometry, m_only: bool) -> &'static str {
    let first = match g {
        Geometry::Point(p) => Some(p),
        Geometry::LineString(l) | Geometry::MultiPoint(l) => l.first(),
        Geometry::Polygon(ls) | Geometry::MultiLineString(ls) => ls.first().and_then(|l| l.first()),
        Geometry::MultiPolygon(ps) => ps.first().and_then(|p| p.first()).and_then(|l| l.first()),
        Geometry::Collection(_) => None,
    };
    match first.map(Vec::len) {
        Some(3) if m_only => " M",
        Some(3) => " Z",
        Some(4) => " ZM",
        _ => "",
    }
}

fn wkt(g: &Geometry, m_only: bool) -> String {
    let d = dimensions(g, m_only);
    let (tag, body) = match g {
        Geometry::Point(p) => (
            "POINT",
            (!p.is_empty()).then(|| format!("({})", position(p))),
        ),
        Geometry::LineString(l) => ("LINESTRING", (!l.is_empty()).then(|| line(l))),
        Geometry::Polygon(ls) => ("POLYGON", (!ls.is_empty()).then(|| lines(ls))),
        Geometry::MultiPoint(l) => (
            "MULTIPOINT",
            (!l.is_empty()).then(|| {
                let each: Vec<String> = l.iter().map(|p| format!("({})", position(p))).collect();
                format!("({})", each.join(", "))
            }),
        ),
        Geometry::MultiLineString(ls) => ("MULTILINESTRING", (!ls.is_empty()).then(|| lines(ls))),
        Geometry::MultiPolygon(ps) => (
            "MULTIPOLYGON",
            (!ps.is_empty()).then(|| {
                let each: Vec<String> = ps.iter().map(|p| lines(p)).collect();
                format!("({})", each.join(", "))
            }),
        ),
        Geometry::Collection(gs) => (
            "GEOMETRYCOLLECTION",
            (!gs.is_empty()).then(|| {
                let each: Vec<String> = gs.iter().map(|g| wkt(g, m_only)).collect();
                format!("({})", each.join(", "))
            }),
        ),
    };
    match body {
        Some(body) => format!("{tag}{d} {body}"),
        None => format!("{tag} EMPTY"),
    }
}

// GeoJSON

fn json_position(v: &serde_json::Value) -> Result<Vec<String>, String> {
    let a = v.as_array().ok_or("a position is a list of numbers")?;
    if a.is_empty() {
        return Ok(Vec::new());
    }
    if !(2..=4).contains(&a.len()) {
        return Err("a position has 2 to 4 numbers".into());
    }
    a.iter()
        .map(|n| match n {
            serde_json::Value::Number(n) => Ok(n.to_string()),
            _ => Err("a coordinate is not a number".to_string()),
        })
        .collect()
}

fn each<T>(
    v: &serde_json::Value,
    f: impl Fn(&serde_json::Value) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    v.as_array()
        .ok_or("coordinates are lists")?
        .iter()
        .map(f)
        .collect()
}

fn json_geometry(v: &serde_json::Value, depth: u32) -> Result<Geometry, String> {
    let ty = v
        .get("type")
        .and_then(|t| t.as_str())
        .ok_or("a geometry without a `type`")?;
    if ty == "GeometryCollection" {
        if depth >= DEPTH {
            return Err("collections nested too deeply".into());
        }
        let all = v
            .get("geometries")
            .ok_or("a collection without `geometries`")?;
        return Ok(Geometry::Collection(each(all, |g| {
            json_geometry(g, depth + 1)
        })?));
    }
    let c = v
        .get("coordinates")
        .ok_or("a geometry without `coordinates`")?;
    let l = |v: &serde_json::Value| each(v, json_position);
    let ls = |v: &serde_json::Value| each(v, l);
    Ok(match ty {
        "Point" => Geometry::Point(json_position(c)?),
        "LineString" => Geometry::LineString(l(c)?),
        "Polygon" => Geometry::Polygon(ls(c)?),
        "MultiPoint" => Geometry::MultiPoint(l(c)?),
        "MultiLineString" => Geometry::MultiLineString(ls(c)?),
        "MultiPolygon" => Geometry::MultiPolygon(each(c, ls)?),
        other => return Err(format!("an unknown geometry type `{other}`")),
    })
}

pub(super) fn json_cell(v: serde_json::Value) -> Cell {
    use serde_json::Value as J;
    match v {
        J::Null => Cell::Null,
        J::Bool(b) => Cell::Bool(b),
        J::Number(n) => n
            .as_i64()
            .map_or_else(|| Cell::Text(n.to_string()), Cell::Int),
        J::String(s) => Cell::Text(s),
        other => Cell::Text(other.to_string()),
    }
}

/// The properties of a feature by name, and its shape.
type Feature = (Vec<(String, Cell)>, Option<String>);

/// The columns and cells of one feature.
fn feature(mut v: serde_json::Value) -> Result<Feature, String> {
    if v.get("type").and_then(|t| t.as_str()) != Some("Feature") {
        return Err("not a Feature".into());
    }
    let geometry = match v.get("geometry") {
        None | Some(serde_json::Value::Null) => None,
        Some(g) => Some(wkt(&json_geometry(g, 0)?, false)),
    };
    let mut record = Vec::new();
    match v.get_mut("properties").map(serde_json::Value::take) {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::Object(o)) => {
            record.extend(o.into_iter().map(|(k, v)| (k, json_cell(v))));
        }
        Some(_) => return Err("`properties` is not an object".into()),
    }
    if let Some(id) = v.get("id")
        && !record.iter().any(|(k, _)| k == "id")
    {
        record.insert(0, ("id".into(), json_cell(id.clone())));
    }
    Ok((record, geometry))
}

/// Hands each feature of the file to `f`, without holding the file in memory.
struct Features<'a, F>(&'a mut F);

impl<'de, F: FnMut(serde_json::Value) -> Result<(), String>> Visitor<'de> for Features<'_, F> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a FeatureCollection or a Feature")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut rest = serde_json::Map::new();
        let mut listed = false;
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "features" => {
                    map.next_value_seed(List(self.0))?;
                    listed = true;
                }
                "type" | "geometry" | "properties" | "id" => {
                    rest.insert(key, map.next_value()?);
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        let ty = rest.get("type").and_then(|t| t.as_str());
        match (ty, listed) {
            (Some("FeatureCollection"), true) => Ok(()),
            (Some("Feature"), false) => {
                (self.0)(serde_json::Value::Object(rest)).map_err(serde::de::Error::custom)
            }
            _ => Err(serde::de::Error::custom(
                "not GeoJSON with features (a FeatureCollection or a Feature)",
            )),
        }
    }
}

struct List<'a, F>(&'a mut F);

impl<'de, F: FnMut(serde_json::Value) -> Result<(), String>> DeserializeSeed<'de> for List<'_, F> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_seq(self)
    }
}

impl<'de, F: FnMut(serde_json::Value) -> Result<(), String>> Visitor<'de> for List<'_, F> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a list of features")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while let Some(v) = seq.next_element::<serde_json::Value>()? {
            (self.0)(v).map_err(serde::de::Error::custom)?;
        }
        Ok(())
    }
}

type Stored = (Vec<(usize, Cell)>, Option<String>);

pub struct GeoJsonSource {
    name: String,
    /// The features read in the first pass, one per line.
    spool: BufReader<File>,
    schema: Schema,
    from: Vec<usize>,
    width: usize,
    n: u64,
}

impl GeoJsonSource {
    pub fn open(path: &Path, opts: &GeoJsonOptions) -> Result<GeoJsonSource, String> {
        let mut reader = BufReader::new(File::open(path).map_err(|e| e.to_string())?);
        if reader
            .fill_buf()
            .map_err(|e| e.to_string())?
            .starts_with(b"\xEF\xBB\xBF")
        {
            reader.consume(3);
        }
        let spool = tempfile::tempfile().map_err(|e| e.to_string())?;
        let mut out = BufWriter::new(spool);
        let mut columns = Columns::default();
        let mut n = 0u64;
        let mut take = |v| {
            n += 1;
            let at = |e: String| format!("feature {n}: {e}");
            let (record, geometry) = feature(v).map_err(at)?;
            let stored: Stored = (columns.add(record).map_err(at)?, geometry);
            serde_json::to_writer(&mut out, &stored).map_err(|e| e.to_string())?;
            out.write_all(b"\n").map_err(|e| e.to_string())
        };
        let mut json = serde_json::Deserializer::from_reader(reader);
        serde::Deserializer::deserialize_map(&mut json, Features(&mut take))
            .and_then(|()| json.end())
            .map_err(|e| format!("not readable GeoJSON: {e}"))?;
        let (schema, from) = columns.select(&opts.columns)?;
        let mut fields = schema.fields.clone();
        fields.push(Field::new(geometry_name(&fields)?, DataType::String));
        let mut spool = out.into_inner().map_err(|e| e.to_string())?;
        spool.rewind().map_err(|e| e.to_string())?;
        Ok(GeoJsonSource {
            name: super::file_name(path),
            spool: BufReader::new(spool),
            schema: Schema::new(fields),
            from,
            width: columns.len(),
            n: 0,
        })
    }
}

fn geometry_name(fields: &[Field]) -> Result<&'static str, String> {
    ["geometry", "geometry_wkt"]
        .into_iter()
        .find(|n| !fields.iter().any(|f| f.name.eq_ignore_ascii_case(n)))
        .ok_or_else(|| "there are already the columns `geometry` and `geometry_wkt`".into())
}

impl RecordSource for GeoJsonSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let row = self.n + 1;
        let name = &self.name;
        let at = |e: String| DataError::new(Location::file(name).with_row(row), e);
        let mut text = String::new();
        if self
            .spool
            .read_line(&mut text)
            .map_err(|e| at(e.to_string()))?
            == 0
        {
            return Ok(None);
        }
        let (cells, geometry): Stored =
            serde_json::from_str(&text).map_err(|e| at(e.to_string()))?;
        let mut values = records::values(cells, self.width, &self.from, &self.schema);
        values.push(geometry.map_or(Value::Null, Value::Text));
        self.n = row;
        Ok(Some(Item::Row(Row { row, values })))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

// GeoPackage

struct Wkb<'a> {
    rest: &'a [u8],
    little: bool,
}

impl Wkb<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let (head, rest) = self
            .rest
            .split_first_chunk::<N>()
            .ok_or("a shape shorter than its points")?;
        self.rest = rest;
        Ok(*head)
    }

    fn int(&mut self) -> Result<u32, String> {
        let b = self.take()?;
        Ok(if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }

    /// A count of things of at least `size` bytes each.
    fn count(&mut self, size: usize) -> Result<usize, String> {
        let n = self.int()? as usize;
        if n > self.rest.len() / size {
            return Err("a shape shorter than its points".into());
        }
        Ok(n)
    }

    fn position(&mut self, dims: usize) -> Result<Vec<f64>, String> {
        (0..dims)
            .map(|_| {
                let b = self.take()?;
                Ok(if self.little {
                    f64::from_le_bytes(b)
                } else {
                    f64::from_be_bytes(b)
                })
            })
            .collect()
    }

    fn line(&mut self, dims: usize) -> Result<Line, String> {
        let n = self.count(dims * 8)?;
        (0..n).map(|_| Ok(text(&self.position(dims)?))).collect()
    }

    fn lines(&mut self, dims: usize) -> Result<Vec<Line>, String> {
        let n = self.count(4)?;
        (0..n).map(|_| self.line(dims)).collect()
    }

    /// One geometry and whether its third number is a measure.
    fn geometry(&mut self, depth: u32) -> Result<(Geometry, bool), String> {
        if depth >= DEPTH {
            return Err("collections nested too deeply".into());
        }
        self.little = self.take::<1>()?[0] == 1;
        let ty = self.int()?;
        let (kind, dims, m_only) = match (ty / 1000, ty % 1000) {
            (0, k) => (k, 2, false),
            (1, k) => (k, 3, false),
            (2, k) => (k, 3, true),
            (3, k) => (k, 4, false),
            _ => return Err(format!("an unknown shape type {ty}")),
        };
        let parts = |b: &mut Self| -> Result<Vec<Geometry>, String> {
            let n = b.count(5)?;
            (0..n).map(|_| Ok(b.geometry(depth + 1)?.0)).collect()
        };
        let wrong = || "a shape with a part of the wrong type".to_string();
        let g = match kind {
            1 => {
                let p = self.position(dims)?;
                // An empty point is stored as not-a-number.
                Geometry::Point(if p.iter().all(|v| v.is_nan()) {
                    Vec::new()
                } else {
                    text(&p)
                })
            }
            2 => Geometry::LineString(self.line(dims)?),
            3 => Geometry::Polygon(self.lines(dims)?),
            4 => Geometry::MultiPoint(
                parts(self)?
                    .into_iter()
                    .map(|g| match g {
                        Geometry::Point(p) => Ok(p),
                        _ => Err(wrong()),
                    })
                    .collect::<Result<_, _>>()?,
            ),
            5 => Geometry::MultiLineString(
                parts(self)?
                    .into_iter()
                    .map(|g| match g {
                        Geometry::LineString(l) => Ok(l),
                        _ => Err(wrong()),
                    })
                    .collect::<Result<_, _>>()?,
            ),
            6 => Geometry::MultiPolygon(
                parts(self)?
                    .into_iter()
                    .map(|g| match g {
                        Geometry::Polygon(l) => Ok(l),
                        _ => Err(wrong()),
                    })
                    .collect::<Result<_, _>>()?,
            ),
            7 => Geometry::Collection(parts(self)?),
            _ => {
                return Err(format!(
                    "curves and surfaces (shape type {ty}) are not supported"
                ));
            }
        };
        Ok((g, m_only))
    }
}

fn text(p: &[f64]) -> Vec<String> {
    p.iter().map(f64::to_string).collect()
}

/// The WKT of a GeoPackage geometry value.
fn geopackage_wkt(blob: &[u8]) -> Result<String, String> {
    if blob.len() < 8 || &blob[..2] != b"GP" {
        return Err("not a GeoPackage geometry".into());
    }
    let envelope = match (blob[3] >> 1) & 7 {
        0 => 0,
        1 => 32,
        2 | 3 => 48,
        4 => 64,
        _ => return Err("a geometry with a wrong header".into()),
    };
    let mut wkb = Wkb {
        rest: blob.get(8 + envelope..).ok_or("a geometry cut off")?,
        little: true,
    };
    let (g, m_only) = wkb.geometry(0)?;
    Ok(wkt(&g, m_only))
}

/// Rows handed over at a time.
const BATCH: usize = 1000;

/// Rows, then `Ok(None)` after the last one: a reader that stops without it
/// has not read the whole table.
type Batch = Result<Option<Vec<Vec<Value>>>, String>;

pub struct GeoPackageSource {
    name: String,
    /// The rows, from the thread that reads the file.
    batches: std::sync::mpsc::Receiver<Batch>,
    batch: std::vec::IntoIter<Vec<Value>>,
    done: bool,
    schema: Schema,
    n: u64,
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl GeoPackageSource {
    pub fn open(path: &Path, opts: &GeoPackageOptions) -> Result<GeoPackageSource, String> {
        let sql = |e: rusqlite::Error| format!("not a readable GeoPackage: {e}");
        let mut head = [0; 16];
        File::open(path)
            .map_err(|e| e.to_string())?
            .read_exact(&mut head)
            .map_err(|_| "not a readable GeoPackage: the file is too short")?;
        if &head != b"SQLite format 3\0" {
            return Err("not a readable GeoPackage: not an SQLite file".into());
        }
        let db =
            rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(sql)?;
        // The file may come from anyone: no functions from its views.
        db.execute_batch("PRAGMA trusted_schema = OFF")
            .map_err(sql)?;
        let tables: Vec<String> = db
            .prepare(
                "SELECT table_name FROM gpkg_contents \
                 WHERE data_type IN ('features', 'attributes') ORDER BY table_name",
            )
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(sql)?;
        let table = match &opts.table {
            Some(t) => tables
                .iter()
                .find(|n| n.eq_ignore_ascii_case(t))
                .ok_or_else(|| format!("no table `{t}`; it has: {}", tables.join(", ")))?,
            None => match tables.as_slice() {
                [one] => one,
                [] => return Err("the GeoPackage has no tables of features".into()),
                _ => {
                    return Err(format!(
                        "several tables ({}); choose one with `table`",
                        tables.join(", ")
                    ));
                }
            },
        };
        let geometry: Option<String> = db
            .query_row(
                "SELECT column_name FROM gpkg_geometry_columns WHERE table_name = ?1",
                [table],
                |r| r.get(0),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
            .map_err(sql)?;
        let columns: Vec<(String, String)> = db
            .prepare("SELECT name, type FROM pragma_table_info(?1) ORDER BY cid")
            .and_then(|mut s| {
                s.query_map([table], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect()
            })
            .map_err(sql)?;
        let chosen: Vec<&(String, String)> = if opts.columns.is_empty() {
            columns.iter().collect()
        } else {
            let mut chosen: Vec<&(String, String)> = opts
                .columns
                .iter()
                .map(|w| {
                    columns
                        .iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case(w))
                        .ok_or_else(|| {
                            let names: Vec<&str> =
                                columns.iter().map(|(n, _)| n.as_str()).collect();
                            format!("no column `{w}`; there are: {}", names.join(", "))
                        })
                })
                .collect::<Result<_, _>>()?;
            // The shapes are always read.
            if let Some(g) = &geometry
                && !chosen.iter().any(|(n, _)| n.eq_ignore_ascii_case(g))
                && let Some(c) = columns.iter().find(|(n, _)| n.eq_ignore_ascii_case(g))
            {
                chosen.push(c);
            }
            chosen
        };
        let mut fields = Vec::new();
        let mut list = Vec::new();
        let mut shape = None;
        for (name, declared) in chosen {
            if geometry
                .as_deref()
                .is_some_and(|g| g.eq_ignore_ascii_case(name))
            {
                shape = Some(name);
                continue;
            }
            let declared = declared.to_ascii_uppercase();
            let ty = if declared.contains("INT") {
                DataType::Integer
            } else if declared == "BOOLEAN" {
                DataType::Boolean
            } else {
                DataType::String
            };
            fields.push(Field::new(name.clone(), ty));
            list.push(quoted(name));
        }
        let shape_at = shape.map(|_| fields.len());
        if let Some(shape) = shape {
            fields.push(Field::new(geometry_name(&fields)?, DataType::String));
            list.push(quoted(shape));
        }
        let from = quoted(table);
        // One query reads the whole table, so no value of a key decides
        // which rows are read; the order only keeps the output stable.
        let order = row_id(&db, &from, &columns)
            .map(|id| format!(" ORDER BY {id}"))
            .unwrap_or_default();
        let query = format!("SELECT {} FROM {from}{order}", list.join(", "));
        db.prepare(&query).map_err(sql)?;
        let schema = Schema::new(fields);
        let (send, batches) = std::sync::mpsc::sync_channel(2);
        let reader = Reader {
            db,
            query,
            count: format!("SELECT COUNT(*) FROM {from}"),
            fields: schema.fields.clone(),
            shape: shape_at,
        };
        std::thread::Builder::new()
            .name("geopackage".into())
            .spawn(move || {
                if let Err(e) = reader.run(&send) {
                    // Nobody listens when the run stopped early.
                    let _ = send.send(Err(e));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(GeoPackageSource {
            name: super::file_name(path),
            batches,
            batch: Vec::new().into_iter(),
            done: false,
            schema,
            n: 0,
        })
    }
}

/// A name for the row id of a table that none of its columns takes: SQLite
/// reads a column called `rowid` instead of the row id. `None` for views and
/// tables without one.
fn row_id(
    db: &rusqlite::Connection,
    from: &str,
    columns: &[(String, String)],
) -> Option<&'static str> {
    ["rowid", "_rowid_", "oid"].into_iter().find(|id| {
        !columns.iter().any(|(n, _)| n.eq_ignore_ascii_case(id))
            && db.prepare(&format!("SELECT {id} FROM {from}")).is_ok()
    })
}

/// Reads the rows of one table on its own thread.
struct Reader {
    db: rusqlite::Connection,
    query: String,
    count: String,
    fields: Vec<Field>,
    /// Which column holds the shapes.
    shape: Option<usize>,
}

impl Reader {
    fn run(&self, send: &std::sync::mpsc::SyncSender<Batch>) -> Result<(), String> {
        let sql = |e: rusqlite::Error| e.to_string();
        // The rows and their count come from the same state of the file.
        self.db.execute_batch("BEGIN").map_err(sql)?;
        let mut statement = self.db.prepare(&self.query).map_err(sql)?;
        let mut rows = statement.query([]).map_err(sql)?;
        let mut read = 0i64;
        let mut batch = Vec::with_capacity(BATCH);
        loop {
            let next = match rows.next() {
                Ok(Some(row)) => self.values(row),
                Ok(None) => break,
                Err(e) => Err(sql(e)),
            };
            match next {
                Ok(values) => batch.push(values),
                Err(e) => {
                    // The good rows first, so that the error names its row.
                    let _ = send.send(Ok(Some(batch)));
                    return Err(e);
                }
            }
            read += 1;
            if batch.len() == BATCH
                && send
                    .send(Ok(Some(std::mem::replace(
                        &mut batch,
                        Vec::with_capacity(BATCH),
                    ))))
                    .is_err()
            {
                return Ok(());
            }
        }
        if send.send(Ok(Some(batch))).is_err() {
            return Ok(());
        }
        let stored: i64 = self
            .db
            .query_row(&self.count, [], |r| r.get(0))
            .map_err(sql)?;
        check_count(read, stored)?;
        let _ = send.send(Ok(None));
        Ok(())
    }

    fn values(&self, row: &rusqlite::Row) -> Result<Vec<Value>, String> {
        let shape = self.shape;
        let mut values = Vec::with_capacity(self.fields.len());
        for (i, field) in self.fields.iter().enumerate() {
            let raw = row.get_ref(i).map_err(|e| e.to_string())?;
            let wrong = || format!("column `{}`: the value is not of its type", field.name);
            values.push(match (raw, field.ty) {
                (ValueRef::Null, _) => Value::Null,
                (ValueRef::Blob(b), _) if shape == Some(i) => Value::Text(geopackage_wkt(b)?),
                (_, _) if shape == Some(i) => return Err(wrong()),
                (ValueRef::Integer(v), DataType::Integer) => Value::Int(v),
                (ValueRef::Integer(v @ (0 | 1)), DataType::Boolean) => Value::Bool(v == 1),
                (_, DataType::Integer | DataType::Boolean) => return Err(wrong()),
                (ValueRef::Integer(v), _) => Value::Text(v.to_string()),
                (ValueRef::Real(v), _) => Value::Text(v.to_string()),
                (ValueRef::Text(t), _) => Value::Text(
                    std::str::from_utf8(t)
                        .map_err(|_| format!("column `{}`: not UTF-8", field.name))?
                        .to_string(),
                ),
                (ValueRef::Blob(b), _) => {
                    let mut hex = String::with_capacity(b.len() * 2);
                    for byte in b {
                        let _ = write!(hex, "{byte:02x}");
                    }
                    Value::Text(hex)
                }
            });
        }
        Ok(values)
    }
}

/// Every row of the table was read.
fn check_count(read: i64, stored: i64) -> Result<(), String> {
    if read == stored {
        return Ok(());
    }
    Err(format!(
        "read {read} rows, but the table holds {stored}; the file may be damaged (check it with `PRAGMA integrity_check`)"
    ))
}

impl RecordSource for GeoPackageSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let row = self.n + 1;
        loop {
            if let Some(values) = self.batch.next() {
                self.n = row;
                return Ok(Some(Item::Row(Row { row, values })));
            }
            if self.done {
                return Ok(None);
            }
            let error = match self.batches.recv() {
                Ok(Ok(Some(batch))) => {
                    self.batch = batch.into_iter();
                    continue;
                }
                Ok(Ok(None)) => {
                    self.done = true;
                    continue;
                }
                Ok(Err(e)) => e,
                Err(_) => "the reader stopped before the end of the table".into(),
            };
            return Err(DataError::new(
                Location::file(&self.name).with_row(row),
                error,
            ));
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/geo_tests.rs"]
mod tests;
