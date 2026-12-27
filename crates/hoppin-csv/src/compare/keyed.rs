//! Comparing two files by key.

use super::*;

pub(super) fn key_indices(
    headers: &csv::StringRecord,
    keys: &[String],
) -> Result<Vec<usize>, String> {
    if keys.is_empty() {
        return Err("at least one key column is required".into());
    }
    let mut indices = Vec::new();
    for key in keys {
        let matches: Vec<_> = headers
            .iter()
            .enumerate()
            .filter(|(_, name)| *name == key)
            .map(|(i, _)| i)
            .collect();
        if matches.len() != 1 {
            return Err(format!(
                "key column `{key}` must occur exactly once in the header"
            ));
        }
        if indices.contains(&matches[0]) {
            return Err(format!("key column `{key}` was specified more than once"));
        }
        indices.push(matches[0]);
    }
    Ok(indices)
}

/// Both inputs of a keyed comparison, opened and checked against each other.
pub(super) struct KeyedInputs {
    pub(super) a: CsvReader,
    pub(super) b: CsvReader,
    pub(super) headers: csv::StringRecord,
    pub(super) indices: Vec<usize>,
    pub(super) rules: Rules,
}

/// Open both files and resolve the key columns. `None` means the headers
/// differ, so there is nothing to match rows by.
pub(super) fn open_keyed(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
    policy: &ComparePolicy,
) -> Result<Option<KeyedInputs>, String> {
    let mut a = reader(before, delimiter, policy.before_encoding)?;
    let mut b = reader(after, delimiter, policy.after_encoding)?;
    let headers = a
        .headers()
        .map_err(|e| format!("{}: {e}", before.display()))?
        .clone();
    let other = b
        .headers()
        .map_err(|e| format!("{}: {e}", after.display()))?
        .clone();
    if headers.is_empty() || other.is_empty() {
        return Err("both CSV files need a header row".into());
    }
    if headers != other {
        return Ok(None);
    }
    let indices = key_indices(&headers, keys)?;
    let rules = Rules::new(&headers, options, policy)?;
    if indices.iter().any(|&i| rules.ignored[i]) {
        return Err("a key column cannot also be ignored".into());
    }
    Ok(Some(KeyedInputs {
        a,
        b,
        headers,
        indices,
        rules,
    }))
}

/// Index parsed records on disk so memory does not grow with input row count.
pub fn compare_keyed(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
) -> Result<Report, String> {
    compare_keyed_with_options(before, after, delimiter, keys, &Options::default())
}

pub fn compare_keyed_with_options(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
) -> Result<Report, String> {
    compare_keyed_with_options_validated(before, after, delimiter, keys, options, false)
}

pub fn compare_keyed_with_options_validated(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
    strict_numeric: bool,
) -> Result<Report, String> {
    compare_keyed_with_options_policy(
        before,
        after,
        delimiter,
        keys,
        options,
        &ComparePolicy {
            strict_numeric,
            ..Default::default()
        },
    )
}

pub fn compare_keyed_with_options_policy(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
    policy: &ComparePolicy,
) -> Result<Report, String> {
    let Some(KeyedInputs {
        mut a,
        mut b,
        headers,
        indices,
        mut rules,
    }) = open_keyed(before, after, delimiter, keys, options, policy)?
    else {
        return compare_with_options_policy(before, after, delimiter, options, policy);
    };
    let temp = tempfile::Builder::new()
        .prefix("hoppin-compare-csv-")
        .tempdir()
        .map_err(|e| format!("cannot create comparison directory: {e}"))?;
    let mut db =
        rusqlite::Connection::open(temp.path().join("rows.sqlite")).map_err(|e| e.to_string())?;
    db.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA temp_store=FILE; PRAGMA cache_size=-8192; CREATE TABLE before_rows (key TEXT PRIMARY KEY, row TEXT NOT NULL, duplicate INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID; CREATE TABLE after_rows (key TEXT PRIMARY KEY, row TEXT NOT NULL, duplicate INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;").map_err(|e| format!("cannot create comparison index: {e}"))?;
    let mut report = Report::new();
    report.ignored_columns.clone_from(&policy.ignored_columns);
    for (side, (source, file, table)) in [
        (&mut a, before, "before_rows"),
        (&mut b, after, "after_rows"),
    ]
    .into_iter()
    .enumerate()
    {
        let tx = db.transaction().map_err(|e| e.to_string())?;
        {
            let sql = format!(
                "INSERT INTO {table} (key, row) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET duplicate = 1 RETURNING duplicate"
            );
            let mut insert = tx.prepare(&sql).map_err(|e| e.to_string())?;
            let mut record = csv::StringRecord::new();
            let mut number = 0u64;
            while source
                .read_record(&mut record)
                .map_err(|e| format!("{}: {e}", file.display()))?
            {
                number += 1;
                rules.validate(file, number, side, &record)?;
                if side == 0 {
                    report.before_rows += 1;
                } else {
                    report.after_rows += 1;
                }
                rules.count(side, &record);
                let key: Vec<_> = indices
                    .iter()
                    .map(|&i| record.get(i).unwrap_or(""))
                    .collect();
                if key
                    .iter()
                    .zip(&indices)
                    .any(|(part, &index)| part.is_empty() || rules.is_null(side, index, part))
                {
                    return Err(format!(
                        "{}: empty key on data row {number}",
                        file.display()
                    ));
                }
                let encoded = serde_json::to_string(&key).map_err(|e| e.to_string())?;
                let values = serde_json::to_string(&record.iter().collect::<Vec<_>>())
                    .map_err(|e| e.to_string())?;
                let duplicate: bool = insert
                    .query_row(rusqlite::params![encoded, values], |row| row.get(0))
                    .map_err(|e| {
                        format!("{}: cannot index data row {number}: {e}", file.display())
                    })?;
                if duplicate {
                    if !options.report_duplicates {
                        return Err(format!(
                            "{}: duplicate key on data row {number}",
                            file.display()
                        ));
                    }
                    let kind = if side == 0 {
                        report.duplicate_before += 1;
                        "duplicate_before"
                    } else {
                        report.duplicate_after += 1;
                        "duplicate_after"
                    };
                    report.difference(|| serde_json::json!({
                        "kind": kind, "row": number,
                        "key": key.iter().map(|value| shown(value).0).collect::<Vec<_>>(),
                        "key_truncated": key.iter().map(|value| shown(value).1).collect::<Vec<_>>(),
                    }));
                }
            }
        }
        tx.commit()
            .map_err(|e| format!("cannot finish comparison index: {e}"))?;
    }
    let mut stmt = db.prepare("SELECT a.row, b.row, a.duplicate OR COALESCE(b.duplicate, 0) FROM before_rows a LEFT JOIN after_rows b ON a.key = b.key ORDER BY a.key").map_err(|e| e.to_string())?;
    let mut cursor = stmt.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = cursor.next().map_err(|e| e.to_string())? {
        let left: String = row.get(0).map_err(|e| e.to_string())?;
        let right: Option<String> = row.get(1).map_err(|e| e.to_string())?;
        let left: Vec<String> = serde_json::from_str(&left).map_err(|e| e.to_string())?;
        let Some(right) = right else {
            report.missing_after += 1;
            report.difference(|| serde_json::json!({"kind":"missing_after", "key":indices.iter().map(|&i| shown(&left[i]).0).collect::<Vec<_>>(), "key_truncated":indices.iter().map(|&i| shown(&left[i]).1).collect::<Vec<_>>()}));
            continue;
        };
        if row.get::<_, bool>(2).map_err(|e| e.to_string())? {
            continue;
        }
        let right: Vec<String> = serde_json::from_str(&right).map_err(|e| e.to_string())?;
        report.compared_rows += 1;
        for (i, (x, y)) in left.iter().zip(right.iter()).enumerate() {
            if !rules.equal(i, x, y) {
                report.difference(|| {
                let (column, ct) = shown(headers.get(i).unwrap_or(""));
                let (before, bt) = shown(x); let (after, at) = shown(y);
                serde_json::json!({"kind":"value", "key":indices.iter().map(|&j| shown(&left[j]).0).collect::<Vec<_>>(), "key_truncated":indices.iter().map(|&j| shown(&left[j]).1).collect::<Vec<_>>(), "column":i+1,"column_name":column,"column_name_truncated":ct,"before":before,"after":after,"before_truncated":bt,"after_truncated":at})
            });
            }
        }
    }
    drop(cursor);
    drop(stmt);
    let mut stmt = db.prepare("SELECT b.row FROM after_rows b LEFT JOIN before_rows a ON a.key = b.key WHERE a.key IS NULL ORDER BY b.key").map_err(|e| e.to_string())?;
    let mut cursor = stmt.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = cursor.next().map_err(|e| e.to_string())? {
        let right: String = row.get(0).map_err(|e| e.to_string())?;
        let right: Vec<String> = serde_json::from_str(&right).map_err(|e| e.to_string())?;
        report.missing_before += 1;
        report.difference(|| serde_json::json!({"kind":"missing_before", "key":indices.iter().map(|&i| shown(&right[i]).0).collect::<Vec<_>>(), "key_truncated":indices.iter().map(|&i| shown(&right[i]).1).collect::<Vec<_>>() }));
    }
    rules.finish(&mut report, &headers);
    Ok(report)
}
