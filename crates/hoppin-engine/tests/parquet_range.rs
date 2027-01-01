//! `range` of `parquet-input`.

use std::sync::Arc;

use arrow_array::{ArrayRef, Date32Array, Int64Array, RecordBatch};
use hoppin_core::data::{Item, RecordSource};
use hoppin_engine::parquet::{ParquetRange, ParquetSource};
use parquet::arrow::ArrowWriter;
use parquet::file::properties::WriterProperties;

fn range(column: &str, from: &str, to: &str) -> ParquetRange {
    ParquetRange {
        column: column.into(),
        from: Some(from.into()),
        to: Some(to.into()),
    }
}

fn rows(source: &mut ParquetSource) -> Vec<u64> {
    let mut out = Vec::new();
    while let Some(Item::Row(r)) = source.next_item().unwrap() {
        out.push(r.row);
    }
    out
}

#[test]
fn a_range_keeps_the_same_rows_as_a_filter_with_their_file_numbers() {
    let file = tempfile::NamedTempFile::new().unwrap();
    // 20455 is 2026-01-02. Row groups of 3; the NULL is never in a range.
    let dates: ArrayRef = Arc::new(Date32Array::from(vec![
        Some(20455),
        Some(20456),
        Some(20457),
        Some(20485),
        None,
        Some(20487),
        Some(20600),
        Some(20601),
        Some(20486),
    ]));
    let ids: ArrayRef = Arc::new(Int64Array::from_iter_values(1..=9));
    let batch = RecordBatch::try_from_iter([("day", dates), ("id", ids)]).unwrap();
    let props = WriterProperties::builder()
        .set_max_row_group_row_count(Some(3))
        .build();
    let mut writer =
        ArrowWriter::try_new(file.reopen().unwrap(), batch.schema(), Some(props)).unwrap();
    writer.write(&batch).unwrap();
    writer.close().unwrap();

    let open = |r: &ParquetRange, columns: &[String]| {
        ParquetSource::open_range(file.path(), columns, Some(r))
    };
    // 2026-02-01 to 2026-03-01 is 20485..20513.
    let r = range("day", "2026-02-01", "2026-03-01");
    assert_eq!(rows(&mut open(&r, &[]).unwrap()), [4, 6, 9]);
    assert_eq!(
        rows(&mut open(&r, &["id".into(), "day".into()]).unwrap()),
        [4, 6, 9]
    );
    assert_eq!(
        rows(&mut open(&range("id", "8", "99"), &[]).unwrap()),
        [8, 9]
    );
    assert!(rows(&mut open(&range("id", "100", "200"), &[]).unwrap()).is_empty());
    assert!(open(&r, &["id".into()]).is_err());
    assert!(open(&range("day", "February", "x"), &[]).is_err());
}
