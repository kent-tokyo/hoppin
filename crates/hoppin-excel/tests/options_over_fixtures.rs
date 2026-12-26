//! Every reading option over every fixture workbook, and what is refused.

use std::path::PathBuf;

use hoppin_excel::{
    ExcelError, ExcelOptions, ExcelReader, HeaderRow, MergedCells, Password, Row, SheetRef, inspect,
};

fn fixtures() -> Vec<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/excel");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            matches!(
                p.extension().and_then(|e| e.to_str()),
                Some("xls" | "xlsx" | "xlsb" | "ods")
            )
        })
        .collect();
    files.sort();
    files
}

fn read(path: &PathBuf, options: ExcelOptions) -> Result<Vec<Row>, ExcelError> {
    ExcelReader::open(path, options)?.collect()
}

fn is_encrypted(path: &PathBuf) -> bool {
    matches!(
        ExcelReader::open(path, ExcelOptions::default()),
        Err(ExcelError::Encrypted)
    )
}

#[test]
fn options_never_add_rows() {
    for path in fixtures() {
        // `high_ratio` expands to a very large sheet; reading it once per
        // option would take most of a minute.
        if path.ends_with("high_ratio.xlsx") || is_encrypted(&path) {
            continue;
        }
        let Ok(all) = read(&path, ExcelOptions::default()) else {
            continue;
        };
        let variants = [
            ExcelOptions {
                skip_hidden: true,
                ..Default::default()
            },
            ExcelOptions {
                data_start: Some(5),
                ..Default::default()
            },
            ExcelOptions {
                range: Some("A1:C10".parse().unwrap()),
                ..Default::default()
            },
        ];
        for options in variants {
            let text = format!("{options:?}");
            if let Ok(rows) = read(&path, options) {
                assert!(rows.len() <= all.len().max(10), "{path:?} {text}");
            }
        }
        for options in [
            ExcelOptions {
                merged: MergedCells::Fill,
                header_rows: 2,
                ..Default::default()
            },
            ExcelOptions {
                header: HeaderRow::None,
                xlsx_calamine: true,
                ..Default::default()
            },
            ExcelOptions {
                header: HeaderRow::Row(2),
                xls_codepage: Some(932),
                ..Default::default()
            },
        ] {
            // Any answer but a crash is acceptable for these fixtures.
            let _ = read(&path, options);
        }
        let _ = inspect(&path, ExcelOptions::default());
    }
}

#[test]
fn refusals() {
    for path in fixtures() {
        let missing = ExcelOptions {
            sheet: Some(SheetRef::Name("no such sheet".into())),
            password: Some(Password("wrong".into())),
            ..Default::default()
        };
        assert!(read(&path, missing).is_err(), "{path:?}");
        if is_encrypted(&path) {
            let wrong = ExcelOptions {
                password: Some(Password("wrong".into())),
                ..Default::default()
            };
            assert!(read(&path, wrong).is_err(), "{path:?}");
        }
    }
}

#[test]
fn settings_text() {
    assert!("".parse::<SheetRef>().is_err());
    assert!("0".parse::<SheetRef>().is_err());
    assert_eq!("2".parse::<SheetRef>(), Ok(SheetRef::Index(2)));
    assert!("0".parse::<HeaderRow>().is_err());
    assert_eq!("no".parse::<HeaderRow>(), Ok(HeaderRow::None));
    assert_eq!("3".parse::<HeaderRow>(), Ok(HeaderRow::Row(3)));
    let p = Password("secret".into());
    assert_eq!(format!("{p:?}"), "Password(***)");
}
