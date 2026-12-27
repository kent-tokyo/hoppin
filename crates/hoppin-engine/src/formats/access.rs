//! Microsoft Access (`.mdb`, `.accdb`) tables, read only, with `jetdb`.

use std::collections::{HashMap, VecDeque};
use std::path::Path;

use base64::Engine;
use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use hoppin_core::date::{Date, Timestamp};
use jetdb::{ColumnType, PageReader, RowPosition, TableDef, TableRows};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReadOptions {
    pub table: String,
    /// Columns to read, in this order (empty: all).
    pub columns: Vec<String>,
    /// For a password-protected database.
    pub password: Option<String>,
}

/// Rows read per pass over the table.
const BATCH: usize = 512;

pub struct Source {
    name: String,
    reader: PageReader,
    table: TableDef,
    calculated: HashMap<String, ColumnType>,
    /// Positions in the table's columns, in output order.
    from: Vec<usize>,
    schema: Schema,
    next: RowPosition,
    rows: VecDeque<Vec<jetdb::Value>>,
    done: bool,
    n: u64,
}

fn column_type(t: ColumnType, precision: u8, scale: u8) -> DataType {
    match t {
        ColumnType::Boolean => DataType::Boolean,
        ColumnType::Byte | ColumnType::Int | ColumnType::Long | ColumnType::BigInt => {
            DataType::Integer
        }
        ColumnType::Money => DataType::Decimal {
            precision: 19,
            scale: 4,
        },
        ColumnType::Numeric => DataType::Decimal {
            precision: precision.clamp(1, 38),
            scale: scale.min(37),
        },
        ColumnType::Float | ColumnType::Double => DataType::Float,
        ColumnType::Timestamp => DataType::Timestamp,
        _ => DataType::String,
    }
}

impl Source {
    pub fn open(path: &Path, opts: &ReadOptions) -> Result<Source, String> {
        let mut reader = PageReader::open_with_password(path, opts.password.as_deref())
            .map_err(|e| format!("not an Access database: {e}"))?;
        let catalog = jetdb::read_catalog(&mut reader).map_err(|e| e.to_string())?;
        let entry = match jetdb::find_table(&catalog, &opts.table) {
            Ok(e) => e,
            Err(_) => {
                let names = jetdb::table_names(&mut reader).map_err(|e| e.to_string())?;
                return Err(format!(
                    "the database has no table `{}`{}; its tables are: {}",
                    opts.table,
                    crate::suggest::closest(&opts.table, names.iter().map(String::as_str))
                        .map(|s| format!(" (did you mean `{s}`?)"))
                        .unwrap_or_default(),
                    names.join(", ")
                ));
            }
        };
        let table = jetdb::read_table_def(&mut reader, &entry.name, entry.table_page)
            .map_err(|e| e.to_string())?;
        let calculated = jetdb::calculated_column_types_in(&catalog, &table);
        // The order Access shows.
        let mut shown: Vec<usize> = (0..table.columns.len()).collect();
        shown.sort_by_key(|&i| table.columns[i].display_index);
        let names: Vec<String> = shown
            .iter()
            .map(|&i| table.columns[i].name.clone())
            .collect();
        let from: Vec<usize> = super::pick(&names, &opts.columns)?
            .into_iter()
            .map(|i| shown[i])
            .collect();
        let schema = Schema::new(
            from.iter()
                .map(|&i| {
                    let c = &table.columns[i];
                    let t = calculated
                        .get(&c.name.to_lowercase())
                        .copied()
                        .unwrap_or(c.col_type);
                    Field::new(c.name.clone(), column_type(t, c.precision, c.scale))
                })
                .collect(),
        );
        Ok(Source {
            name: super::file_name(path),
            reader,
            table,
            calculated,
            from,
            schema,
            next: RowPosition::default(),
            rows: VecDeque::new(),
            done: false,
            n: 0,
        })
    }

    fn fill(&mut self) -> Result<(), String> {
        let mut rows = TableRows::new(&self.table, &self.calculated)
            .with_columns(&self.from)
            .starting_at(self.next);
        while self.rows.len() < BATCH {
            match rows.next_row(&mut self.reader).map_err(|e| e.to_string())? {
                Some(r) => self.rows.push_back(r.values),
                None => {
                    self.done = true;
                    break;
                }
            }
        }
        // A row that cannot be read stops the run: never a silent gap.
        if rows.skipped_rows() > 0 {
            return Err(format!(
                "{} row(s) of table `{}` cannot be read; the database may be damaged (compact and repair it in Access)",
                rows.skipped_rows(),
                self.table.name
            ));
        }
        self.next = rows.position();
        Ok(())
    }
}

fn value(v: &jetdb::Value) -> Result<Value, String> {
    use jetdb::Value as J;
    Ok(match v {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Byte(i) => Value::Int((*i).into()),
        J::Int(i) => Value::Int((*i).into()),
        J::Long(i) => Value::Int((*i).into()),
        J::BigInt(i) => Value::Int(*i),
        J::Float(x) => Value::Float(x.to_string().parse().unwrap_or(f64::from(*x))),
        J::Double(x) => Value::Float(*x),
        J::Text(s) | J::Guid(s) | J::DateTimeExtended(s) => Value::Text(s.clone()),
        J::Binary(b) => Value::Text(base64::engine::general_purpose::STANDARD.encode(b)),
        J::Money(s) | J::Numeric(s) => {
            Value::decimal(s).ok_or_else(|| format!("`{s}` is not a number"))?
        }
        J::Timestamp(t) => {
            let (y, month, day, hour, minute, second) = jetdb::timestamp::timestamp_to_parts(*t);
            let date = u16::try_from(y)
                .ok()
                .and_then(|y| Date::new(y, month as u8, day as u8))
                .ok_or("date out of range")?;
            Value::Timestamp(Timestamp {
                date,
                hour: hour as u8,
                minute: minute as u8,
                second: second as u8,
                nanos: 0,
            })
        }
        other => return Err(format!("a value of an unknown kind ({other:?})")),
    })
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        if self.rows.is_empty() && !self.done {
            self.fill()
                .map_err(|e| DataError::new(Location::file(&self.name), e))?;
        }
        let Some(row) = self.rows.pop_front() else {
            return Ok(None);
        };
        self.n += 1;
        let values = self
            .from
            .iter()
            .zip(&self.schema.fields)
            .map(|(&i, f)| {
                value(&row[i]).map_err(|e| {
                    DataError::new(
                        Location::file(&self.name)
                            .with_row(self.n)
                            .with_column(&f.name),
                        e,
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(Item::Row(Row {
            row: self.n,
            values,
        })))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
