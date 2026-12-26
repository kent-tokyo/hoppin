use hoppin_core::data::{Field, Value};

use super::*;

const ROWS: u64 = 3 * (QUEUE * BATCH_ROWS) as u64 + 7;

fn start(path: &std::path::Path) -> ThreadedOut {
    let file = OutputFile::create(path).unwrap();
    let name = path.display().to_string();
    let schema = Schema {
        fields: vec![Field {
            name: "n".into(),
            ty: hoppin_core::data::DataType::Integer,
            nullable: true,
        }],
    };
    ThreadedOut::start(
        Box::new(move || {
            let options = ConvertOptions::default();
            Box::new(CsvOut(Some(CsvSink::new(
                CsvTarget::new(file),
                &options,
                name,
            ))))
        }),
        &schema,
    )
    .unwrap()
}

fn write_rows(out: &mut ThreadedOut) {
    for n in 0..ROWS {
        let row = Row {
            row: n + 1,
            values: vec![Value::Int(n as i64)],
        };
        assert_eq!(out.write_owned(row).unwrap(), None);
    }
}

#[test]
fn writes_every_row_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.csv");
    let mut out = start(&path);
    write_rows(&mut out);
    out.finish().unwrap();
    let Some(Pending::File(file)) = out.pending() else {
        panic!("no finished file");
    };
    file.commit().unwrap();
    let expected: String = std::iter::once("n\n".to_string())
        .chain((0..ROWS).map(|n| format!("{n}\n")))
        .collect();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
}

struct FailsAt(u64);

impl FileOut for FailsAt {
    fn begin(&mut self, _: &Schema) -> Result<(), DataError> {
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        if row.row == self.0 {
            return Err(DataError::new(Location::default(), "disk full".to_string()));
        }
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
    fn pending(&mut self) -> Option<Pending> {
        None
    }
}

#[test]
fn a_write_error_is_reported_when_the_run_fails_later() {
    let schema = Schema { fields: Vec::new() };
    let mut out = ThreadedOut::start(Box::new(|| Box::new(FailsAt(1))), &schema).unwrap();
    let row = Row {
        row: 1,
        values: Vec::new(),
    };
    out.write_owned(row).unwrap();
    assert!(out.settle().unwrap_err().to_string().contains("disk full"));
    assert_eq!(out.settle(), Ok(()));
}

#[test]
fn an_unfinished_output_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut out = start(&dir.path().join("out.csv"));
    write_rows(&mut out);
    drop(out);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
