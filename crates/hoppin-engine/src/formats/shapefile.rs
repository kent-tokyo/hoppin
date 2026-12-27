//! ESRI shapefiles: the attributes of the `.dbf` beside the `.shp`, and
//! each shape as WKT text in a `geometry` column. Coordinates are written as
//! stored (the `.prj` projection is not applied). Read only.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};

use super::dbf;

/// Measures below this mean "no measure".
const NO_MEASURE: f64 = -1e38;
/// Larger than any real record; a bigger length is damage.
const LIMIT: u64 = 1 << 28;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOptions {
    /// Attribute columns to read (empty: all).
    pub columns: Vec<String>,
    pub encoding: Option<String>,
}

pub struct Source {
    name: String,
    shapes: BufReader<File>,
    /// Bytes of records left, from the length in the header.
    left: u64,
    table: dbf::Source,
    schema: Schema,
    n: u64,
}

fn bad(what: impl std::fmt::Display) -> String {
    format!("not a readable shapefile: {what}")
}

impl Source {
    pub fn open(path: &Path, opts: &ReadOptions) -> Result<Source, String> {
        let mut shapes = BufReader::new(File::open(path).map_err(|e| e.to_string())?);
        let mut head = [0; 100];
        shapes.read_exact(&mut head).map_err(bad)?;
        if head[..4] != 9994_i32.to_be_bytes() {
            return Err(bad("it does not start as a .shp file"));
        }
        let words = u32::from_be_bytes(head[24..28].try_into().expect("4 bytes"));
        let left = (u64::from(words) * 2)
            .checked_sub(100)
            .ok_or_else(|| bad("a wrong length"))?;
        let dbf = ["dbf", "DBF"]
            .iter()
            .map(|e| path.with_extension(e))
            .find(|p| p.is_file())
            .ok_or_else(|| {
                "the .dbf file with the same name is missing; keep the files of a shapefile together (a zip holding them can be read directly)"
                    .to_string()
            })?;
        let table = dbf::Source::open(
            &dbf,
            &dbf::ReadOptions {
                encoding: opts.encoding.clone(),
                columns: opts.columns.clone(),
                // Deleted rows are needed to stay in step with the shapes.
                include_deleted: true,
            },
        )?;
        let mut fields: Vec<Field> = table.schema().fields.clone();
        let taken = |n: &str| fields.iter().any(|f| f.name.eq_ignore_ascii_case(n));
        let geometry = ["geometry", "geometry_wkt"]
            .into_iter()
            .find(|n| !taken(n))
            .ok_or("the table already has the columns `geometry` and `geometry_wkt`")?;
        fields.push(Field::new(geometry.to_string(), DataType::String));
        Ok(Source {
            name: super::file_name(path),
            shapes,
            left,
            table,
            schema: Schema::new(fields),
            n: 0,
        })
    }

    /// The next record's content; `None` at the end of the file.
    fn record(&mut self) -> Result<Option<Vec<u8>>, String> {
        if self.left == 0 {
            return Ok(None);
        }
        let cut = "the .shp file is cut off";
        let mut head = [0; 8];
        self.shapes.read_exact(&mut head).map_err(|_| cut)?;
        let len = u64::from(u32::from_be_bytes(head[4..8].try_into().expect("4 bytes"))) * 2;
        if len > LIMIT || len + 8 > self.left {
            return Err("a record with a wrong length".into());
        }
        self.left -= len + 8;
        let mut content = vec![0; len as usize];
        self.shapes.read_exact(&mut content).map_err(|_| cut)?;
        Ok(Some(content))
    }
}

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let (head, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or("a shape shorter than its points")?;
        self.0 = rest;
        Ok(*head)
    }

    fn int(&mut self) -> Result<usize, String> {
        Ok(u32::from_le_bytes(self.take()?) as usize)
    }

    fn numbers(&mut self, n: usize) -> Result<Vec<f64>, String> {
        if n > self.0.len() / 8 {
            return Err("a shape shorter than its points".into());
        }
        (0..n)
            .map(|_| Ok(f64::from_le_bytes(self.take()?)))
            .collect()
    }
}

/// x, y and then z and/or m.
type Point = Vec<f64>;

fn text(point: &Point) -> String {
    point
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

fn list(points: &[Point]) -> String {
    format!(
        "({})",
        points.iter().map(text).collect::<Vec<_>>().join(", ")
    )
}

/// Twice the signed area; negative for the clockwise outer rings of ESRI.
fn area(ring: &[Point]) -> f64 {
    ring.windows(2)
        .map(|w| w[0][0] * w[1][1] - w[1][0] * w[0][1])
        .sum()
}

fn inside(point: &Point, ring: &[Point]) -> bool {
    let (x, y) = (point[0], point[1]);
    let mut inside = false;
    for w in ring.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
    }
    inside
}

/// Each outer ring followed by its holes.
fn polygons(rings: Vec<Vec<Point>>) -> Vec<Vec<Vec<Point>>> {
    let (outer, holes): (Vec<_>, Vec<_>) = rings.into_iter().partition(|r| area(r) < 0.0);
    let mut polygons: Vec<Vec<Vec<Point>>> = outer.into_iter().map(|r| vec![r]).collect();
    let outers = polygons.len();
    for hole in holes {
        let owner = hole.first().and_then(|p| {
            // The smallest outer ring around it.
            polygons[..outers]
                .iter()
                .enumerate()
                .filter(|(_, rings)| inside(p, &rings[0]))
                .min_by(|a, b| area(&a.1[0]).abs().total_cmp(&area(&b.1[0]).abs()))
                .map(|(i, _)| i)
        });
        match owner {
            Some(i) => polygons[i].push(hole),
            // A ring around nothing is a shape of its own.
            None => polygons.push(vec![hole]),
        }
    }
    polygons
}

/// The WKT of one record; `None` for a null shape.
fn wkt(content: &[u8]) -> Result<Option<String>, String> {
    let mut b = Bytes(content);
    let ty = b.int()?;
    let (family, has_z, has_m) = match ty {
        0 => return Ok(None),
        1 | 3 | 5 | 8 => (ty, false, false),
        11 | 13 | 15 | 18 => (ty - 10, true, true),
        21 | 23 | 25 | 28 => (ty - 20, false, true),
        31 => return Err("multipatch shapes are not supported".into()),
        _ => return Err(format!("an unknown shape type {ty}")),
    };
    let (parts, count) = match family {
        1 => (Vec::new(), 1),
        8 => {
            b.numbers(4)?;
            (Vec::new(), b.int()?)
        }
        _ => {
            b.numbers(4)?;
            let parts = b.int()?;
            let count = b.int()?;
            if parts > b.0.len() / 4 {
                return Err("a shape shorter than its parts".into());
            }
            let parts = (0..parts).map(|_| b.int()).collect::<Result<Vec<_>, _>>()?;
            (parts, count)
        }
    };
    let xy = b.numbers(count.saturating_mul(2))?;
    let mut points: Vec<Point> = xy.chunks(2).map(<[f64]>::to_vec).collect();
    // A point has no range before its value.
    let extra = |b: &mut Bytes<'_>| -> Result<Vec<f64>, String> {
        if family != 1 {
            b.numbers(2)?;
        }
        b.numbers(count)
    };
    if has_z {
        for (p, z) in points.iter_mut().zip(extra(&mut b)?) {
            p.push(z);
        }
    }
    let mut measured = false;
    // Measures may be left out of a Z shape.
    if has_m && (!has_z || !b.0.is_empty()) {
        let m = extra(&mut b)?;
        if m.iter().all(|m| *m > NO_MEASURE) {
            measured = true;
            for (p, m) in points.iter_mut().zip(m) {
                p.push(m);
            }
        }
    }
    let tag = match (has_z, measured) {
        (false, false) => "",
        (true, false) => " Z",
        (false, true) => " M",
        (true, true) => " ZM",
    };
    if family == 1 {
        return Ok(Some(format!("POINT{tag} {}", list(&points))));
    }
    if points.is_empty() {
        return Ok(None);
    }
    if family == 8 {
        let each: Vec<String> = points.iter().map(|p| format!("({})", text(p))).collect();
        return Ok(Some(format!("MULTIPOINT{tag} ({})", each.join(", "))));
    }
    let mut rings = Vec::with_capacity(parts.len());
    for (i, &from) in parts.iter().enumerate() {
        let to = parts.get(i + 1).copied().unwrap_or(points.len());
        let ring = points
            .get(from..to)
            .filter(|r| !r.is_empty())
            .ok_or("a shape with wrong part positions")?;
        rings.push(ring.to_vec());
    }
    let group = |rings: &[Vec<Point>]| {
        format!(
            "({})",
            rings.iter().map(|r| list(r)).collect::<Vec<_>>().join(", ")
        )
    };
    Ok(Some(if family == 3 {
        match rings.as_slice() {
            [one] => format!("LINESTRING{tag} {}", list(one)),
            many => format!("MULTILINESTRING{tag} {}", group(many)),
        }
    } else {
        match polygons(rings).as_slice() {
            [one] => format!("POLYGON{tag} {}", group(one)),
            many => format!(
                "MULTIPOLYGON{tag} ({})",
                many.iter().map(|p| group(p)).collect::<Vec<_>>().join(", ")
            ),
        }
    }))
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            let row = self.n + 1;
            let item = self.table.next_item()?;
            let deleted = self.table.was_deleted();
            let shape = self.record();
            let at_name = &self.name;
            let at = |e: String| DataError::new(Location::file(at_name).with_row(row), e);
            let shape = shape.map_err(&at)?;
            let (mut values, content) = match (item, shape) {
                (None, None) => return Ok(None),
                (Some(Item::Row(r)), Some(content)) => (r.values, content),
                _ => {
                    return Err(at(
                        "the .shp and the .dbf do not have the same number of records".into(),
                    ));
                }
            };
            self.n = row;
            if deleted {
                continue;
            }
            values.push(wkt(&content).map_err(&at)?.map_or(Value::Null, Value::Text));
            return Ok(Some(Item::Row(Row { row, values })));
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_shape_is_refused() {
        let mut point = 1_i32.to_le_bytes().to_vec();
        point.extend(1.5_f64.to_le_bytes());
        assert!(wkt(&point).is_err());
        point.extend((-2.0_f64).to_le_bytes());
        assert_eq!(wkt(&point).unwrap().unwrap(), "POINT (1.5 -2)");
    }
}
