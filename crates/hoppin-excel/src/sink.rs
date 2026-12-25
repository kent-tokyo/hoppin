//! `.xlsx` output: a [`RecordSink`] that writes one worksheet with
//! [elixcee](https://crates.io/crates/elixcee)'s streaming writer, so memory
//! stays flat however many rows are written. The file is written beside its
//! target and renamed into place only when [`RecordSink::finish`] succeeds.
//!
//! The first row holds the column names. Integers, floats and booleans are
//! numbers and booleans; exact decimals are numbers when a double holds them
//! exactly as written (up to 15 significant digits), otherwise text, so no
//! digit is lost. Dates and timestamps are date cells (`yyyy-mm-dd`,
//! `yyyy-mm-dd hh:mm:ss`); dates before 1900-03-01, which Excel can't show,
//! are ISO text.
//!
//! The header row is bold, frozen and has an autofilter. Columns are sized
//! from their names and types (CJK characters count double), and the
//! workbook font follows the language ([`XlsxOptions::lang`], else guessed
//! from kana or Hangul in the column names): Yu Gothic, DengXian,
//! Microsoft JhengHei or Malgun Gothic.

use std::path::{Path, PathBuf};

use elixcee::stream_writer::{
    Column, Font, HeaderStyle, StreamOptions, XlsxStreamWriter, display_width,
};
use elixcee::types::Variant;
use hoppin_core::data::{DataError, DataType, Location, RecordSink, Row, Schema, Value};
use hoppin_core::date::{Date, Timestamp};
use hoppin_encoding::LangHint;

/// Excel's limits.
const MAX_ROWS: u64 = 1_048_576;
const MAX_COLUMNS: usize = 16_384;
const MAX_TEXT: usize = 32_767;

const DATE_FORMAT: &str = "yyyy-mm-dd";
const TIMESTAMP_FORMAT: &str = "yyyy-mm-dd hh:mm:ss";
const MIN_WIDTH: usize = 8;
const MAX_WIDTH: usize = 60;

/// Settings of an [`XlsxSink`].
#[derive(Debug, Clone, Default)]
pub struct XlsxOptions {
    /// Worksheet name (default `Sheet1`). Characters Excel doesn't allow are
    /// replaced by `_` and the name is cut to 31 characters.
    pub sheet_name: Option<String>,
    /// Language of the data, for the workbook font. `None`: guessed from the
    /// column names.
    pub lang: Option<LangHint>,
}

/// Writes rows to an `.xlsx` file.
pub struct XlsxSink {
    path: PathBuf,
    target: String,
    options: XlsxOptions,
    writer: Option<XlsxStreamWriter>,
    finished: bool,
    rows: u64,
    cells: Vec<Variant>,
}

impl XlsxSink {
    pub fn create(path: impl AsRef<Path>) -> Result<XlsxSink, DataError> {
        Self::create_with(path, XlsxOptions::default())
    }

    /// The file is created when the columns are known ([`RecordSink::begin`]).
    pub fn create_with(
        path: impl AsRef<Path>,
        options: XlsxOptions,
    ) -> Result<XlsxSink, DataError> {
        let path = path.as_ref().to_path_buf();
        let target = path
            .to_str()
            .ok_or_else(|| err(&path, "path is not UTF-8"))?
            .to_string();
        Ok(XlsxSink {
            path,
            target,
            options,
            writer: None,
            finished: false,
            rows: 0,
            cells: Vec::new(),
        })
    }

    fn writer(&mut self) -> Result<&mut XlsxStreamWriter, DataError> {
        let path = self.path.clone();
        self.writer
            .as_mut()
            .ok_or_else(|| err(&path, "the output is not started or already finished"))
    }
}

fn err(path: &Path, e: impl std::fmt::Display) -> DataError {
    DataError::new(Location::file(path.display().to_string()), e.to_string())
}

/// A decimal as a double, when the double shows the same digits.
fn exact_number(s: &str) -> Option<f64> {
    let digits = s.bytes().filter(u8::is_ascii_digit).count();
    let significant = s
        .trim_start_matches('-')
        .trim_start_matches(['0', '.'])
        .bytes()
        .filter(u8::is_ascii_digit)
        .count();
    if digits == 0 || significant > 15 {
        return None;
    }
    s.parse::<f64>().ok().filter(|f| f.is_finite())
}

/// Excel's serial of 9999-12-31.
const LAST_DAY: f64 = 2_958_465.0;

/// The cell for a value, or why it can't be written.
fn variant(v: &Value) -> Result<Variant, String> {
    Ok(match v {
        Value::Null => Variant::Empty,
        Value::Bool(b) => Variant::Boolean(*b),
        // Excel keeps 15 digits: a longer number is written as text.
        Value::Int(i) if i.unsigned_abs() < 1_000_000_000_000_000 => Variant::Integer(*i),
        Value::Int(i) => match exact_number(&i.to_string()) {
            Some(_) => Variant::Integer(*i),
            None => Variant::Str(i.to_string().into()),
        },
        Value::Float(f) if f.is_finite() => Variant::Float(*f),
        Value::Float(f) => return Err(format!("{f} can't be stored in Excel")),
        Value::Decimal(s) => match exact_number(s) {
            Some(f) => Variant::Float(f),
            None => Variant::Str(s.as_str().into()),
        },
        // No text has more characters than bytes: count only the long ones.
        Value::Text(s) if s.len() > MAX_TEXT && s.chars().count() > MAX_TEXT => {
            return Err(format!("text longer than Excel's {MAX_TEXT} characters"));
        }
        Value::Text(s) => Variant::Str(s.as_str().into()),
        Value::Date(d) => match serial(d) {
            Some(n) => Variant::Date(n),
            None => Variant::Str(d.to_string().into()),
        },
        Value::Timestamp(t) => match serial(&t.date) {
            // The last instant of year 9999 must not round up to a day
            // Excel does not have.
            Some(n) => Variant::Float(
                (n as f64 + time_fraction(t)).min(LAST_DAY + 86_399_999.0 / 86_400_000.0),
            ),
            None => Variant::Str(t.to_string().into()),
        },
    })
}

/// Days since 1970-01-01.
fn days_from_civil(d: &Date) -> i64 {
    let (m, day) = (i64::from(d.month), i64::from(d.day));
    let y = i64::from(d.year) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Excel serial number (1900 date system) of a date from 1900-03-01 on,
/// where Excel's serials and the real calendar agree.
fn serial(d: &Date) -> Option<i64> {
    // 1899-12-30 is day 0; 1900-03-01 is day 61.
    let n = days_from_civil(d) + 25_569;
    (n >= 61 && d.year <= 9999).then_some(n)
}

fn time_fraction(t: &Timestamp) -> f64 {
    let secs = f64::from(t.hour) * 3600.0 + f64::from(t.minute) * 60.0 + f64::from(t.second);
    (secs + f64::from(t.nanos) / 1e9) / 86_400.0
}

/// A name Excel accepts for a sheet.
fn sheet_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if "[]:*?/\\".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .take(31)
        .collect();
    let cleaned = cleaned.trim_matches('\'');
    if cleaned.is_empty() {
        "Sheet1".to_string()
    } else {
        cleaned.to_string()
    }
}

fn language_tag(lang: LangHint) -> &'static str {
    match lang {
        LangHint::Ja => "ja",
        LangHint::ZhHans => "zh-Hans",
        LangHint::ZhHant => "zh-Hant",
        LangHint::Ko => "ko",
        // European text needs no special font: Excel's default (Aptos /
        // Calibri) has every Latin, Cyrillic and Greek letter.
        _ => "",
    }
}

/// Japanese when a column name has kana, Korean when it has Hangul.
fn guess_language<'a>(names: impl Iterator<Item = &'a str>) -> Option<LangHint> {
    let mut korean = false;
    for c in names.flat_map(str::chars) {
        match c {
            '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}' => {
                return Some(LangHint::Ja);
            }
            '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7AF}' => {
                korean = true;
            }
            _ => {}
        }
    }
    korean.then_some(LangHint::Ko)
}

/// Width and number format of a column, from its name and type.
fn column(name: &str, ty: &DataType) -> Column {
    let (format, value_width) = match ty {
        DataType::Date => (Some(DATE_FORMAT), 10),
        DataType::Timestamp => (Some(TIMESTAMP_FORMAT), 19),
        _ => (None, 0),
    };
    let width = (display_width(name).max(value_width) + 2).clamp(MIN_WIDTH, MAX_WIDTH);
    let mut c = Column::new().width(width as f64);
    if let Some(f) = format {
        c = c.number_format(f);
    }
    c
}

impl RecordSink for XlsxSink {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        if schema.len() > MAX_COLUMNS {
            return Err(err(
                &self.path,
                format!(
                    "{} columns; an Excel sheet holds at most {MAX_COLUMNS}",
                    schema.len()
                ),
            ));
        }
        if self.writer.is_some() || self.finished {
            return Err(err(&self.path, "the output is already started"));
        }
        let lang = self.options.lang.or_else(|| guess_language(schema.names()));
        let options = StreamOptions {
            sheet_name: sheet_name(self.options.sheet_name.as_deref().unwrap_or("Sheet1")),
            font: lang.and_then(|l| Font::for_language(language_tag(l))),
            columns: schema
                .fields
                .iter()
                .map(|f| column(&f.name, &f.ty))
                .collect(),
            header: HeaderStyle {
                bold: true,
                freeze: true,
                autofilter: true,
            },
        };
        let mut writer =
            XlsxStreamWriter::create_with(&self.target, options).map_err(|e| err(&self.path, e))?;
        let header: Vec<Variant> = schema
            .names()
            .map(|n| Variant::Str(n.to_string().into()))
            .collect();
        writer.append_row(&header).map_err(|e| err(&self.path, e))?;
        self.writer = Some(writer);
        self.rows = 1;
        Ok(())
    }

    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        if self.rows >= MAX_ROWS {
            return Err(err(
                &self.path,
                format!("an Excel sheet holds at most {MAX_ROWS} rows (header included)"),
            ));
        }
        let mut cells = std::mem::take(&mut self.cells);
        cells.clear();
        for v in &row.values {
            match variant(v) {
                Ok(c) => cells.push(c),
                Err(reason) => {
                    self.cells = cells;
                    return Ok(Some(reason));
                }
            }
        }
        // Borrow the writer first: the path is only needed for an error.
        let result = {
            let w = self.writer()?;
            w.append_row(&cells).map_err(|e| e.to_string())
        };
        let result = result.map_err(|e| err(&self.path, e));
        self.cells = cells;
        result?;
        self.rows += 1;
        Ok(None)
    }

    fn finish(&mut self) -> Result<(), DataError> {
        self.finished = true;
        match self.writer.take() {
            Some(w) => w.finish().map_err(|e| err(&self.path, e)),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_stay_exact() {
        assert_eq!(exact_number("1650.5"), Some(1650.5));
        assert_eq!(exact_number("-0.000123"), Some(-0.000123));
        assert_eq!(exact_number("1234567890.12345"), Some(1234567890.12345));
        assert_eq!(exact_number("12345678901234567"), None);
        assert_eq!(
            variant(&Value::Int(9_007_199_254_740_993)),
            Ok(Variant::Str("9007199254740993".into()))
        );
        assert_eq!(
            variant(&Value::Int(123_456_789)),
            Ok(Variant::Integer(123_456_789))
        );
        assert_eq!(
            variant(&Value::Decimal("0.1234567890123456789".into())),
            Ok(Variant::Str("0.1234567890123456789".into()))
        );
    }

    #[test]
    fn date_serials() {
        let d = |y, m, day| Date::new(y, m, day).unwrap();
        assert_eq!(serial(&d(1900, 3, 1)), Some(61));
        assert_eq!(serial(&d(1970, 1, 1)), Some(25_569));
        assert_eq!(serial(&d(2026, 11, 1)), Some(46_327));
        assert_eq!(serial(&d(1900, 2, 28)), None);
        let last = Timestamp {
            date: d(9999, 12, 31),
            hour: 23,
            minute: 59,
            second: 59,
            nanos: 999_999_999,
        };
        let Ok(Variant::Float(serial_number)) = variant(&Value::Timestamp(last)) else {
            panic!("a number cell");
        };
        assert!(crate::cell::serial_to_timestamp(serial_number, false).is_some());
        assert_eq!(
            variant(&Value::Date(d(1899, 12, 31))),
            Ok(Variant::Str("1899-12-31".into()))
        );
        let t = Timestamp {
            date: d(2026, 11, 1),
            hour: 12,
            minute: 0,
            second: 0,
            nanos: 0,
        };
        assert_eq!(variant(&Value::Timestamp(t)), Ok(Variant::Float(46_327.5)));
    }

    #[test]
    fn names_and_widths() {
        assert_eq!(sheet_name("2026/11 [売上]"), "2026_11 _売上_");
        assert_eq!(sheet_name("'x'"), "x");
        assert_eq!(sheet_name(""), "Sheet1");
        assert_eq!(sheet_name(&"あ".repeat(40)).chars().count(), 31);
        assert_eq!(guess_language(["得意先", "数量"].into_iter()), None);
        assert_eq!(
            guess_language(["商品コード"].into_iter()),
            Some(LangHint::Ja)
        );
        assert_eq!(guess_language(["매출"].into_iter()), Some(LangHint::Ko));
        assert_eq!(column("得意先名", &DataType::String).width, Some(10.0));
        assert_eq!(column("d", &DataType::Timestamp).width, Some(21.0));
    }
}
