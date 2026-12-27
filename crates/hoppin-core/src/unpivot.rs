//! Unpivot ("縦持ち変換"): turn a report with one column per month
//! (`店舗, 2026年4月, 2026年5月, …`) into one row per month
//! (`店舗, 対象月, 金額`).
//!
//! The month columns are given by name or as a range in file order
//! (`2026年4月..2027年3月`). Their labels become the values of a new name
//! column; when that column is the period column of a replace load, labels
//! such as `2026年4月`, `令和8年4月`, `2026/04` or `2026년 4월`
//! are written as `YYYYMM` (or as the first day of the month for a date
//! column), so the load can select and replace months.

use crate::Period;
use crate::date::parse_date;

/// Which columns to unpivot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Columns {
    /// These columns, by name.
    List(Vec<String>),
    /// From the first to the last name, inclusive, in the file's order.
    Range(String, String),
}

/// How to write the labels of the unpivoted columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LabelFormat {
    /// As written in the header.
    #[default]
    AsIs,
    /// As a month, `YYYYMM` (for a `--month-column`).
    YearMonth,
    /// As the first day of the month, `YYYY-MM-01` (for a `--date-column`).
    FirstDay,
}

/// The unpivot settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpivot {
    pub columns: Columns,
    /// New column holding each unpivoted column's label.
    pub name_column: String,
    /// New column holding the value.
    pub value_column: String,
    pub labels: LabelFormat,
    /// Keep rows whose value is empty (default: leave them out, counted).
    pub keep_empty: bool,
    /// Only columns whose (converted) label is in this list; the others
    /// are left out (a report that also shows earlier months, when only
    /// some months are replaced).
    pub only: Option<Vec<String>>,
}

/// An [`Unpivot`] matched to one file's header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bound {
    /// The header after unpivoting: the other columns, then the name and
    /// value columns.
    pub header: Vec<String>,
    /// Positions of the other columns in the file.
    keep: Vec<usize>,
    /// Position and label of each unpivoted column.
    pivot: Vec<(usize, String)>,
    /// Columns left out because their label is not in [`Unpivot::only`].
    pub left_out: Vec<String>,
}

impl Unpivot {
    /// Parse `--unpivot A,B,C` or `--unpivot FIRST..LAST` and
    /// `--unpivot-to NAME,VALUE`.
    pub fn parse(columns: &str, to: Option<&str>) -> Result<Unpivot, String> {
        let columns = if let Some((a, b)) = columns.split_once("..") {
            let (a, b) = (a.trim(), b.trim());
            if a.is_empty() || b.is_empty() {
                return Err(format!(
                    "--unpivot {columns:?}: a range needs a first and a last column, \
                     for example --unpivot 2026年4月..2027年3月"
                ));
            }
            Columns::Range(a.to_string(), b.to_string())
        } else {
            let list: Vec<String> = columns
                .split(',')
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .collect();
            if list.is_empty() {
                return Err(
                    "--unpivot needs the columns to turn into rows, for example \
                     --unpivot 2026年4月..2027年3月 or --unpivot 4月,5月,6月"
                        .into(),
                );
            }
            Columns::List(list)
        };
        let Some(to) = to else {
            return Err(
                "--unpivot needs --unpivot-to NAME,VALUE: the new column for the \
                 column names and the one for the values, for example --unpivot-to 対象月,金額"
                    .into(),
            );
        };
        let parts: Vec<&str> = to.split(',').map(str::trim).collect();
        let [name, value] = parts[..] else {
            return Err(format!(
                "--unpivot-to {to:?}: give two column names separated by a comma, \
                 for example --unpivot-to 対象月,金額"
            ));
        };
        if name.is_empty() || value.is_empty() || name == value {
            return Err(format!(
                "--unpivot-to {to:?}: give two different column names, \
                 for example --unpivot-to 対象月,金額"
            ));
        }
        Ok(Unpivot {
            columns,
            name_column: name.to_string(),
            value_column: value.to_string(),
            labels: LabelFormat::AsIs,
            keep_empty: false,
            only: None,
        })
    }

    /// Match the settings to a file's header. Errors name the file and say
    /// which column is missing or which label is not a month.
    pub fn bind(&self, file: &str, header: &[String]) -> Result<Bound, String> {
        let find = |name: &str| header.iter().position(|h| h.trim() == name);
        let missing = |name: &str| {
            format!(
                "{file}: --unpivot refers to column {name:?}, which this file does not have. \
                 Its columns are: {}",
                header.join(", ")
            )
        };
        let positions: Vec<usize> = match &self.columns {
            Columns::List(names) => names
                .iter()
                .map(|n| find(n).ok_or_else(|| missing(n)))
                .collect::<Result<_, _>>()?,
            Columns::Range(a, b) => {
                let i = find(a).ok_or_else(|| missing(a))?;
                let j = find(b).ok_or_else(|| missing(b))?;
                if i > j {
                    return Err(format!(
                        "{file}: --unpivot {a}..{b}: {a:?} comes after {b:?} in this file; \
                         write the range in the file's order ({b}..{a})"
                    ));
                }
                (i..=j).collect()
            }
        };
        let mut pivot = Vec::with_capacity(positions.len());
        let mut left_out = Vec::new();
        for &p in &positions {
            let raw = header[p].trim();
            let label = match self.labels {
                LabelFormat::AsIs => raw.to_string(),
                LabelFormat::YearMonth | LabelFormat::FirstDay => {
                    let Some(Period::Month { year, month }) = month_of_label(raw) else {
                        return Err(format!(
                            "{file}: column {raw:?} is turned into a month of {:?}, but it is not \
                             a month with a year. Month columns need names such as 2026年4月, \
                             令和8年4月, 2026/04, 202604 or 2026년 4월 (a name like 4月 has no \
                             year; rename the columns, or load them into a text column that is \
                             not the period column)",
                            self.name_column
                        ));
                    };
                    if self.labels == LabelFormat::YearMonth {
                        format!("{year:04}{month:02}")
                    } else {
                        format!("{year:04}-{month:02}-01")
                    }
                }
            };
            match &self.only {
                Some(only) if !only.contains(&label) => left_out.push(raw.to_string()),
                _ => pivot.push((p, label)),
            }
        }
        if pivot.is_empty() {
            return Err(format!(
                "{file}: none of the --unpivot columns ({}) is a period being loaded ({}); \
                 check the file's month or the --period",
                left_out.join(", "),
                self.only.as_deref().unwrap_or_default().join(", ")
            ));
        }
        let keep: Vec<usize> = (0..header.len())
            .filter(|i| !positions.contains(i))
            .collect();
        let mut out: Vec<String> = keep.iter().map(|&i| header[i].clone()).collect();
        for new in [&self.name_column, &self.value_column] {
            if out.iter().any(|h| h.trim() == new) {
                return Err(format!(
                    "{file}: --unpivot-to {new:?} is already a column of this file; \
                     choose another name for the new column"
                ));
            }
            out.push(new.clone());
        }
        Ok(Bound {
            header: out,
            keep,
            pivot,
            left_out,
        })
    }

    /// One output row per unpivoted column (values as `Option<&str>`, NULL
    /// as `None`). Returns the rows and how many empty values were left out.
    pub fn expand<'a>(
        &self,
        bound: &'a Bound,
        values: &'a [Option<String>],
    ) -> (Vec<Vec<Option<String>>>, u64) {
        let mut rows = Vec::with_capacity(bound.pivot.len());
        let mut empty = 0;
        for (p, label) in &bound.pivot {
            let v = values.get(*p).cloned().flatten();
            if !self.keep_empty && v.as_deref().is_none_or(|s| s.trim().is_empty()) {
                empty += 1;
                continue;
            }
            let mut row: Vec<Option<String>> = bound
                .keep
                .iter()
                .map(|&i| values.get(i).cloned().flatten())
                .collect();
            row.push(Some(label.clone()));
            row.push(v);
            rows.push(row);
        }
        (rows, empty)
    }
}

/// The month a column label names: `2026年4月`, `令和8年4月`, `2026/04`,
/// `2026-4`, `2026.04`, `202604`, `2026년 4월`, `2026/04/01`.
pub fn month_of_label(label: &str) -> Option<Period> {
    let s: String = label
        .trim()
        .replace('년', "年")
        .replace('월', "月")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()) {
        let (y, m) = s.split_at(4);
        return Period::month(y.parse().ok()?, m.parse().ok()?);
    }
    let date = if s.ends_with('月') {
        parse_date(&format!("{s}1日"))
    } else {
        parse_date(&s)
            .or_else(|| parse_date(&format!("{s}-01")))
            .or_else(|| parse_date(&format!("{s}/01")))
            .or_else(|| parse_date(&format!("{s}.01")))
    }?;
    Period::month(date.year, date.month)
}

#[cfg(test)]
#[path = "../tests/unit/unpivot_tests.rs"]
mod tests;
