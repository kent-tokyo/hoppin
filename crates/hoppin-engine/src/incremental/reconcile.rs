//! Comparing a window of the source with the destination.

use super::*;

pub(super) struct ReconcileContext<'a> {
    pub(super) request: &'a ReconcileRequest,
    pub(super) input_url: &'a str,
    pub(super) input_table: &'a str,
    pub(super) output_url: &'a str,
    pub(super) output_table: &'a str,
    pub(super) source_name: &'a str,
    pub(super) column: &'a str,
    pub(super) pk: &'a [String],
    pub(super) text_keys: &'a [String],
    pub(super) output_dialect: Option<Dialect>,
    pub(super) timestamp_precisions: &'a [(String, u32)],
    pub(super) timezone_columns: &'a [String],
    pub(super) text_lengths: &'a [(String, u32)],
    pub(super) write: Write,
    pub(super) sequence: u64,
    pub(super) prefix: &'a str,
    pub(super) previous: &'a CommittedBatch,
    pub(super) transforms: &'a mut [Box<dyn crate::Transform + Send>],
}

pub(super) struct ReconcileSource<'a> {
    pub(super) source: Box<dyn RecordSource>,
    pub(super) schema: Schema,
    pub(super) transforms: &'a mut [Box<dyn crate::Transform + Send>],
    pub(super) key_positions: Vec<(usize, usize)>,
    pub(super) expected_text: Vec<bool>,
    pub(super) stamp_index: usize,
    pub(super) sqlite_input: bool,
    pub(super) from: Option<hoppin_core::date::Timestamp>,
    pub(super) until: Option<hoppin_core::date::Timestamp>,
    pub(super) lengths: Vec<(usize, &'a String, u32)>,
    pub(super) precisions: Vec<(usize, &'a String, u32)>,
    pub(super) keys: &'a mut crate::reconcile_snapshot::KeyIndex,
}

pub(super) fn timestamp_value(
    value: &Value,
    sqlite: bool,
) -> Result<hoppin_core::date::Timestamp, String> {
    match value {
        Value::Timestamp(value) => Ok(*value),
        Value::Text(value) if !sqlite || sqlite_timestamp(value) => {
            hoppin_core::date::parse_timestamp(value)
                .ok_or_else(|| "invalid reconciliation timestamp".into())
        }
        _ => Err("reconciliation requires non-NULL canonical timestamps".into()),
    }
}

pub(super) fn in_range(
    value: hoppin_core::date::Timestamp,
    from: Option<hoppin_core::date::Timestamp>,
    until: Option<hoppin_core::date::Timestamp>,
) -> bool {
    from.is_none_or(|from| value >= from) && until.is_none_or(|until| value < until)
}

impl RecordSource for ReconcileSource<'_> {
    fn schema(&self) -> &Schema {
        &self.schema
    }
    fn name(&self) -> String {
        self.source.name()
    }
    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            let Some(item) = self.source.next_item()? else {
                return Ok(None);
            };
            let Item::Row(row) = item else {
                return Ok(Some(item));
            };
            let checked = || -> Result<(Row, bool, Vec<Value>), String> {
                let stamp = row
                    .values
                    .get(self.stamp_index)
                    .ok_or("missing reconciliation timestamp")?;
                let stamp = timestamp_value(stamp, self.sqlite_input)?;
                let mut keys = Vec::with_capacity(self.key_positions.len());
                for ((input, _), text) in self.key_positions.iter().zip(&self.expected_text) {
                    let value = row.values.get(*input).ok_or("missing reconciliation key")?;
                    if !matches!(
                        (text, value),
                        (true, Value::Text(_)) | (false, Value::Int(_))
                    ) {
                        return Err("reconciliation key has incompatible storage type".into());
                    }
                    keys.push(value.clone());
                }
                let row = transform_checked_row(
                    row,
                    self.transforms,
                    &self.key_positions,
                    &self.lengths,
                    &self.precisions,
                )?;
                Ok((row, in_range(stamp, self.from, self.until), keys))
            };
            let (row, selected, keys) =
                checked().map_err(|e| DataError::new(Location::default(), e))?;
            self.keys
                .source_key(&keys)
                .map_err(|e| DataError::new(Location::default(), e))?;
            if selected {
                return Ok(Some(Item::Row(row)));
            }
        }
    }
}

pub(super) fn reconcile_rows(context: ReconcileContext<'_>) -> Result<Report, String> {
    let parse_bound =
        |value: &Option<String>| -> Result<Option<hoppin_core::date::Timestamp>, String> {
            value
                .as_ref()
                .map(|v| {
                    if !sqlite_timestamp(v) {
                        return Err("reconciliation bounds must be canonical timestamps".into());
                    }
                    hoppin_core::date::parse_timestamp(v)
                        .ok_or_else(|| "invalid reconciliation bound".into())
                })
                .transpose()
        };
    let from = parse_bound(&context.request.from)?;
    let until = parse_bound(&context.request.until)?;
    if matches!((from, until), (Some(a), Some(b)) if a >= b) {
        return Err("reconciliation requires from < until".into());
    }
    let path = &context.request.missing_keys;
    match std::fs::symlink_metadata(path) {
        Ok(_) => return Err("missing-key report already exists".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("cannot inspect missing-key report: {error}")),
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut report_file = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| format!("cannot create missing-key report: {e}"))?;
    let mut keys = crate::reconcile_snapshot::KeyIndex::create(&std::env::temp_dir())?;
    let source = db_step::open_source(context.input_url, None, Some(context.input_table), None)?;
    let input_schema = source.schema().clone();
    let mut schema = input_schema.clone();
    for transform in context.transforms.iter_mut() {
        schema = transform
            .output_schema(&schema)
            .map_err(|e| e.to_string())?;
    }
    let output_index = |name: &str| {
        schema.fields.iter().position(|field| {
            field.name == name
                || (context.output_dialect.is_none() && field.name.eq_ignore_ascii_case(name))
        })
    };
    let mut key_positions = context
        .pk
        .iter()
        .map(|key| {
            Ok((
                input_schema
                    .index_of(key)
                    .ok_or_else(|| format!("source key `{key}` is missing"))?,
                output_index(key).ok_or_else(|| format!("output key `{key}` is missing"))?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let stamp_index = input_schema
        .index_of(context.column)
        .ok_or("source timestamp is missing")?;
    let output_stamp = output_index(context.column)
        .ok_or("reconciliation requires the output timestamp column")?;
    if !key_positions.contains(&(stamp_index, output_stamp)) {
        key_positions.push((stamp_index, output_stamp));
    }
    if let Some(name) = context
        .timezone_columns
        .iter()
        .find(|name| output_index(name).is_some())
    {
        return Err(format!(
            "reconciliation requires timezone-independent output timestamp `{name}`"
        ));
    }
    let lengths = context
        .text_lengths
        .iter()
        .filter_map(|(name, length)| output_index(name).map(|i| (i, name, *length)))
        .collect();
    let precisions = context
        .timestamp_precisions
        .iter()
        .filter_map(|(name, precision)| output_index(name).map(|i| (i, name, *precision)))
        .collect();
    let expected_text = context
        .pk
        .iter()
        .map(|key| context.text_keys.iter().any(|text| text == key))
        .collect();
    let mut source = ReconcileSource {
        source,
        schema: schema.clone(),
        transforms: context.transforms,
        key_positions,
        expected_text,
        stamp_index,
        sqlite_input: context.input_url.starts_with("sqlite:"),
        from,
        until,
        lengths,
        precisions,
        keys: &mut keys,
    };
    let snapshot =
        crate::reconcile_snapshot::Snapshot::capture(&mut source, &std::env::temp_dir())?;
    drop(source);
    keys.begin_target()?;
    let mut target =
        db_step::open_source(context.output_url, None, Some(context.output_table), None)?;
    let target_schema = target.schema().clone();
    let target_index = |name: &str| {
        target_schema.fields.iter().position(|field| {
            field.name == name
                || (context.output_dialect.is_none() && field.name.eq_ignore_ascii_case(name))
        })
    };
    let target_keys = context
        .pk
        .iter()
        .map(|name| target_index(name).ok_or_else(|| format!("target key `{name}` is missing")))
        .collect::<Result<Vec<_>, _>>()?;
    let target_stamp = target_index(context.column).ok_or("target timestamp column missing")?;
    let mut missing = 0u64;
    {
        let mut csv = csv::Writer::from_writer(report_file.as_file_mut());
        csv.write_record(context.pk).map_err(|e| e.to_string())?;
        while let Some(item) = target.next_item().map_err(|e| e.to_string())? {
            let Item::Row(row) = item else {
                return Err("target rejected a row during reconciliation".into());
            };
            let stamp = row
                .values
                .get(target_stamp)
                .ok_or("missing target timestamp")?;
            let stamp = timestamp_value(stamp, context.output_url.starts_with("sqlite:"))?;
            if !in_range(stamp, from, until) {
                continue;
            }
            let key = target_keys
                .iter()
                .map(|&i| {
                    row.values
                        .get(i)
                        .cloned()
                        .ok_or("missing target key".to_string())
                })
                .collect::<Result<Vec<_>, _>>()?;
            for (value, name) in key.iter().zip(context.pk) {
                let text = context.text_keys.iter().any(|text| text == name);
                if !matches!(
                    (text, value),
                    (true, Value::Text(_)) | (false, Value::Int(_))
                ) {
                    return Err("target reconciliation key has incompatible storage type".into());
                }
            }
            if keys.target_missing(&key)? {
                missing = missing.checked_add(1).ok_or("too many missing keys")?;
                csv.write_record(key.iter().map(ToString::to_string))
                    .map_err(|e| e.to_string())?;
            }
        }
        csv.flush().map_err(|e| e.to_string())?;
    }
    drop(target);
    report_file
        .as_file()
        .sync_all()
        .map_err(|e| e.to_string())?;
    let sequence = context
        .sequence
        .checked_add(1)
        .ok_or("incremental batch number exhausted")?;
    let identity = serde_json::to_string(context.previous).map_err(|e| e.to_string())?;
    let marker = format!("{}{sequence:020}", context.prefix);
    #[cfg(feature = "fault-injection")]
    pause("HOPPIN_TEST_INCREMENTAL_BEFORE_WRITE", sequence)?;
    let mut writer = DbWriter::start_with_identity(
        context.output_url,
        context.output_table,
        context.write,
        context.source_name,
        Some((marker, identity)),
    );
    if writer.begin(&schema).is_err() {
        return Err(writer.failure());
    }
    if let Err(error) = snapshot.visit(|row| writer.write(row).map_err(std::io::Error::other)) {
        writer.abort();
        return Err(format!(
            "reconciliation snapshot could not be applied: {error}"
        ));
    }
    #[cfg(feature = "fault-injection")]
    if writer.prepare().is_err() {
        return Err(writer.failure());
    }
    #[cfg(feature = "fault-injection")]
    pause("HOPPIN_TEST_INCREMENTAL_PREPARED", sequence)?;
    let rows = writer.commit()?;
    #[cfg(feature = "fault-injection")]
    pause("HOPPIN_TEST_INCREMENTAL_COMMITTED", sequence)?;
    report_file.persist_noclobber(path).map_err(|e| {
        format!(
            "reconciliation committed, but missing-key report could not be published: {}",
            e.error
        )
    })?;
    Ok(Report {
        batches: 1,
        rows,
        missing,
    })
}
