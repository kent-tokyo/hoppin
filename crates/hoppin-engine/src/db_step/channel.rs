//! Rows handed between the pipeline and the database thread.

use super::*;

pub(super) enum Msg {
    Begin(Schema),
    Rows(Vec<Row>),
    End,
    Error(String),
}

/// Sends what a pipeline (or a query) produces to the other thread.
pub(super) struct SendSink {
    pub(super) tx: SyncSender<Msg>,
    pub(super) rows: Vec<Row>,
}

impl SendSink {
    pub(super) fn new(tx: SyncSender<Msg>) -> SendSink {
        SendSink {
            tx,
            rows: Vec::with_capacity(BATCH),
        }
    }
}

pub(super) fn gone() -> DataError {
    DataError::new(Location::default(), "the database side stopped".to_string())
}

impl RecordSink for SendSink {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.tx.send(Msg::Begin(schema.clone())).map_err(|_| gone())
    }

    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.rows.push(row.clone());
        if self.rows.len() == BATCH {
            let rows = std::mem::replace(&mut self.rows, Vec::with_capacity(BATCH));
            self.tx.send(Msg::Rows(rows)).map_err(|_| gone())?;
        }
        Ok(None)
    }

    fn finish(&mut self) -> Result<(), DataError> {
        if !self.rows.is_empty() {
            let rows = std::mem::take(&mut self.rows);
            self.tx.send(Msg::Rows(rows)).map_err(|_| gone())?;
        }
        self.tx.send(Msg::End).map_err(|_| gone())
    }
}

/// Reads what the other thread sends. A sender that goes away without
/// `End` is an error, so a failed pipeline never commits a partial load.
pub(super) struct RecvSource {
    pub(super) rx: Receiver<Msg>,
    /// The rest of the batch being read.
    pub(super) rows: std::vec::IntoIter<Row>,
    pub(super) schema: Schema,
    pub(super) name: String,
    /// `db-output`: convert text to the target's column types.
    pub(super) types: Vec<ColumnType>,
    /// Check already-typed values when a recoverable upsert requires exact values.
    pub(super) strict_values: bool,
    pub(super) sqlite_lossless: bool,
    /// The target is PostgreSQL, which takes `infinity`, `NaN` and dates
    /// that Hoppin itself cannot hold.
    pub(super) postgres: bool,
    pub(super) float32_columns: Vec<bool>,
    pub(super) integer_bounds: Vec<Option<(i128, i128)>>,
    pub(super) fixed_char_lengths: Vec<Option<u32>>,
    pub(super) done: bool,
}

impl RecvSource {
    pub(super) fn open(rx: Receiver<Msg>, name: String) -> Result<RecvSource, String> {
        match rx.recv() {
            Ok(Msg::Begin(schema)) => Ok(RecvSource {
                rx,
                rows: Vec::new().into_iter(),
                schema,
                name,
                types: Vec::new(),
                strict_values: false,
                sqlite_lossless: false,
                postgres: false,
                float32_columns: Vec::new(),
                integer_bounds: Vec::new(),
                fixed_char_lengths: Vec::new(),
                done: false,
            }),
            Ok(Msg::Error(e)) => Err(e),
            _ => Err("the pipeline stopped before sending rows".into()),
        }
    }
}

impl RecordSource for RecvSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        if self.done {
            return Ok(None);
        }
        let err = |m: String| DataError::new(Location::file(&self.name), m);
        let mut next = self.rows.next();
        while next.is_none() {
            match self.rx.recv() {
                Ok(Msg::Rows(rows)) => {
                    self.rows = rows.into_iter();
                    next = self.rows.next();
                }
                Ok(Msg::End) => {
                    self.done = true;
                    return Ok(None);
                }
                Ok(Msg::Error(e)) => return Err(err(e)),
                Ok(Msg::Begin(_)) => return Err(err("unexpected second header".into())),
                Err(_) => return Err(err("the pipeline stopped; nothing was loaded".into())),
            }
        }
        match next {
            Some(mut row) => {
                for (i, ty) in self.types.iter().enumerate() {
                    if let (Some(Some(length)), Some(value)) =
                        (self.fixed_char_lengths.get(i), row.values.get(i))
                        && !fixed_char_compatible(value, *length)
                    {
                        let mut location = Location::file(&self.name).with_row(row.row);
                        location.column = Some(self.schema.fields[i].name.clone());
                        return Ok(Some(Item::Rejected(Rejected {
                            location,
                            reason: format!(
                                "value would be padded, trimmed, or truncated by fixed-length CHAR({length})"
                            ),
                            raw: row.values.iter().map(ToString::to_string).collect(),
                        })));
                    }
                    if self.strict_values
                        && let Some(value) = row.values.get(i)
                        && !strict_input_compatible(*ty, value)
                    {
                        let mut location = Location::file(&self.name).with_row(row.row);
                        location.column = Some(self.schema.fields[i].name.clone());
                        return Ok(Some(Item::Rejected(Rejected {
                            location,
                            reason: format!(
                                "incompatible typed value for {ty}; cast explicitly before loading"
                            ),
                            raw: row.values.iter().map(ToString::to_string).collect(),
                        })));
                    }
                    let raw = match row.values.get(i) {
                        Some(Value::Text(text)) => Some(text.clone()),
                        Some(value @ (Value::Int(_) | Value::Decimal(_) | Value::Float(_)))
                            if self.strict_values
                                && matches!(
                                    ty,
                                    ColumnType::Integer
                                        | ColumnType::Decimal { .. }
                                        | ColumnType::Float
                                ) =>
                        {
                            Some(value.to_string())
                        }
                        Some(value @ (Value::Date(_) | Value::Timestamp(_)))
                            if self.strict_values
                                && matches!(
                                    ty,
                                    ColumnType::Date | ColumnType::Timestamp { .. }
                                ) =>
                        {
                            Some(value.to_string())
                        }
                        _ => None,
                    };
                    if let Some(raw) = raw
                        && !(self.postgres && postgres_special(*ty, &raw))
                    {
                        let converted = coerce(*ty, &raw).and_then(|value| {
                            if self.strict_values
                                && (matches!(ty, ColumnType::Float)
                                    || (self.sqlite_lossless && matches!(ty, ColumnType::Decimal { .. })))
                                && let Value::Decimal(number) = &value
                            {
                                hoppin_core::sql::check_binary_float(number)?;
                            }
                            if let Some(Some((min, max))) = self.integer_bounds.get(i) {
                                let number = value.to_string().parse::<i128>()
                                    .map_err(|_| "integer value is out of range".to_string())?;
                                if number < *min || number > *max {
                                    return Err("integer value is out of range for the destination column".into());
                                }
                            }
                            if self.float32_columns.get(i).copied().unwrap_or(false) {
                                let number = value.to_string().parse::<f64>()
                                    .ok().filter(|v| v.is_finite())
                                    .ok_or_else(|| "invalid floating-point value".to_string())?;
                                if (number as f32) as f64 != number {
                                    return Err("floating-point value would lose precision in a 32-bit column".into());
                                }
                            }
                            Ok(value)
                        });
                        match converted {
                            Ok(value) => row.values[i] = value,
                            Err(reason) => {
                                let mut location = Location::file(&self.name).with_row(row.row);
                                location.column = Some(self.schema.fields[i].name.clone());
                                return Ok(Some(Item::Rejected(Rejected {
                                    location,
                                    reason,
                                    raw: row.values.iter().map(ToString::to_string).collect(),
                                })));
                            }
                        }
                    }
                }
                Ok(Some(Item::Row(row)))
            }
            None => unreachable!("the loop above stops at a row"),
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// Values PostgreSQL writes that only it reads back.
fn postgres_special(ty: ColumnType, raw: &str) -> bool {
    match ty {
        ColumnType::Date | ColumnType::Timestamp { .. } => {
            matches!(raw, "infinity" | "-infinity")
                || raw.ends_with(" BC")
                // A year of five digits or more.
                || raw.find('-').is_some_and(|i| i > 4 && raw[..i].bytes().all(|b| b.is_ascii_digit()))
        }
        ColumnType::Decimal { .. } | ColumnType::Float => {
            matches!(raw, "NaN" | "Infinity" | "-Infinity")
        }
        _ => false,
    }
}
