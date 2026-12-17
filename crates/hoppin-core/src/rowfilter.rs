//! Leaving out rows before a load: total and subtotal lines in Excel
//! reports (`合計`, `小計`, `소계`, `Total`), rows without a key, or rows
//! with a given value.
//!
//! Rules look at every column of the file, not only the columns loaded, so
//! a total line can be recognized by a label column that is not loaded.
//! Skipped rows are counted and the first few are kept as examples, so a
//! run can always say what it left out.

use std::fmt;

/// One rule. A row matching any rule is skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    /// `COL=A|B`: the value (trimmed) is one of `values`; `COL=` matches an
    /// empty value or NULL.
    Equals { column: String, values: Vec<String> },
    /// `COL~TEXT`: the value contains `text`.
    Contains { column: String, text: String },
    /// Total and subtotal lines: some text cell is a total label
    /// ([`is_total_label`]).
    Totals,
}

impl Rule {
    /// Parse `COL=VALUE`, `COL=A|B`, `COL=` or `COL~TEXT`.
    pub fn parse(spec: &str) -> Result<Rule, String> {
        let eq = spec.find('=');
        let tilde = spec.find('~');
        let (pos, contains) = match (eq, tilde) {
            (Some(e), Some(t)) => (e.min(t), t < e),
            (Some(e), None) => (e, false),
            (None, Some(t)) => (t, true),
            (None, None) => {
                return Err(format!(
                    "--skip-rows {spec:?}: write COLUMN=VALUE (skip rows whose value is VALUE), \
                     COLUMN=A|B (one of several values), COLUMN= (empty value) or \
                     COLUMN~TEXT (value contains TEXT); for example --skip-rows 店舗=合計 \
                     or --skip-rows 売上番号="
                ));
            }
        };
        let column = spec[..pos].trim().to_string();
        let value = &spec[pos + 1..];
        if column.is_empty() {
            return Err(format!(
                "--skip-rows {spec:?}: the column name before {:?} is missing, \
                 for example --skip-rows 店舗=合計",
                if contains { '~' } else { '=' }
            ));
        }
        if contains {
            if value.trim().is_empty() {
                return Err(format!(
                    "--skip-rows {spec:?}: give the text to look for after ~, for example \
                     {column}~小計 (to skip rows with an empty {column}, write {column}=)"
                ));
            }
            Ok(Rule::Contains {
                column,
                text: value.trim().to_string(),
            })
        } else {
            Ok(Rule::Equals {
                column,
                values: value.split('|').map(|v| v.trim().to_string()).collect(),
            })
        }
    }

    fn column(&self) -> Option<&str> {
        match self {
            Rule::Equals { column, .. } | Rule::Contains { column, .. } => Some(column),
            Rule::Totals => None,
        }
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Rule::Equals { column, values } if values.iter().all(String::is_empty) => {
                write!(f, "{column} is empty")
            }
            Rule::Equals { column, values } => write!(f, "{column}={}", values.join("|")),
            Rule::Contains { column, text } => write!(f, "{column} contains {text}"),
            Rule::Totals => f.write_str("total row"),
        }
    }
}

/// Words that mark a total line, in Japanese, Chinese, Korean and English.
const TOTAL_WORDS: &[&str] = &[
    "合計",
    "小計",
    "総計",
    "総合計",
    "累計",
    "中計", // ja
    "合计",
    "小计",
    "总计",
    "總計",
    "總合計", // zh
    "합계",
    "소계",
    "총계",
    "누계", // ko
    "total",
    "subtotal",
    "sub total",
    "grand total",
    "sum", // en
];

/// Whether `text` is a total label: after removing spaces and brackets
/// (`【小計】`, `(合計)`, `＜計＞`), it is a total word, or ends with one
/// (`東京都 小計`, `11月合計`, `Total Tokyo` is not). A lone `計` counts too.
pub fn is_total_label(text: &str) -> bool {
    let cleaned: String = text
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '【' | '】'
                        | '['
                        | ']'
                        | '('
                        | ')'
                        | '（'
                        | '）'
                        | '<'
                        | '>'
                        | '＜'
                        | '＞'
                        | '《'
                        | '》'
                        | '〈'
                        | '〉'
                        | '「'
                        | '」'
                        | '*'
                        | '＊'
                        | '■'
                        | '◆'
                        | '●'
                        | ':'
                        | '：'
                )
        })
        .collect::<String>()
        .to_lowercase();
    if cleaned.is_empty() {
        return false;
    }
    if cleaned == "計" || cleaned == "计" {
        return true;
    }
    TOTAL_WORDS.iter().any(|w| {
        let w: String = w.chars().filter(|c| !c.is_whitespace()).collect();
        if w.is_ascii() {
            // English only as the whole label (or "… total"), so that
            // "Totally Fresh Foods" stays.
            cleaned == w || cleaned.ends_with(&w) && !cleaned[..cleaned.len() - w.len()].is_ascii()
        } else {
            cleaned.ends_with(&w)
        }
    })
}

/// A skipped row, kept as an example for the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// File name.
    pub file: String,
    /// CSV line or sheet row.
    pub row: u64,
    /// The rule that matched, with the value (`店舗=合計`).
    pub reason: String,
}

/// Rows to skip, set up once and bound to each file's columns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowFilter {
    rules: Vec<Rule>,
    /// Rows skipped so far.
    pub skipped: u64,
    /// The first [`RowFilter::EXAMPLES`] skipped rows.
    pub examples: Vec<Skipped>,
}

impl RowFilter {
    /// Examples kept for the report.
    pub const EXAMPLES: usize = 5;

    pub fn new(rules: Vec<Rule>) -> RowFilter {
        RowFilter {
            rules,
            ..RowFilter::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Positions of each rule's column in `header`. An unknown column is an
    /// error that names the file and lists the columns it has.
    pub fn bind(&self, file: &str, header: &[String]) -> Result<Vec<Option<usize>>, String> {
        self.rules
            .iter()
            .map(|r| match r.column() {
                None => Ok(None),
                Some(c) => header
                    .iter()
                    .position(|h| h.trim() == c)
                    .map(Some)
                    .ok_or_else(|| {
                        let similar: Vec<&String> = header
                            .iter()
                            .filter(|h| h.contains(c) || c.contains(h.trim()))
                            .filter(|h| !h.trim().is_empty())
                            .collect();
                        let hint = match similar.first() {
                            Some(h) => format!(" Did you mean {h:?}?"),
                            None => String::new(),
                        };
                        format!(
                            "{file}: --skip-rows refers to column {c:?}, which this file does not \
                             have.{hint} Its columns are: {}",
                            header.join(", ")
                        )
                    }),
            })
            .collect()
    }

    /// Whether to skip a row, given its values (`None` = NULL) and the
    /// positions from [`RowFilter::bind`]. Counts the row and keeps it as an
    /// example when it is skipped.
    pub fn check(
        &mut self,
        positions: &[Option<usize>],
        values: &[Option<&str>],
        file: &str,
        row: u64,
    ) -> bool {
        let Some(reason) = self.reason(positions, values) else {
            return false;
        };
        self.skipped += 1;
        if self.examples.len() < Self::EXAMPLES {
            self.examples.push(Skipped {
                file: file.to_string(),
                row,
                reason,
            });
        }
        true
    }

    fn reason(&self, positions: &[Option<usize>], values: &[Option<&str>]) -> Option<String> {
        for (rule, pos) in self.rules.iter().zip(positions) {
            let value = |p: &Option<usize>| p.and_then(|i| values.get(i).copied().flatten());
            match rule {
                Rule::Equals { column, values: vs } => {
                    let v = value(pos).unwrap_or("").trim();
                    if vs.iter().any(|x| x == v) {
                        return Some(if v.is_empty() {
                            format!("{column} is empty")
                        } else {
                            format!("{column}={v}")
                        });
                    }
                }
                Rule::Contains { column, text } => {
                    if let Some(v) = value(pos)
                        && v.contains(text.as_str())
                    {
                        return Some(format!("{column}={}", v.trim()));
                    }
                }
                Rule::Totals => {
                    if let Some(v) = values.iter().flatten().find(|v| is_total_label(v)) {
                        return Some(format!("total row ({})", v.trim()));
                    }
                }
            }
        }
        None
    }

    /// `skipped 3 rows (--skip-rows / --skip-total-rows): 売上_202611.csv line 14 (店舗=合計), …`
    pub fn summary(&self) -> Option<String> {
        if self.skipped == 0 {
            return None;
        }
        let examples: Vec<String> = self
            .examples
            .iter()
            .map(|s| format!("{} row {} ({})", s.file, s.row, s.reason))
            .collect();
        let more = if self.skipped > self.examples.len() as u64 {
            ", ..."
        } else {
            ""
        };
        Some(format!(
            "skipped {} row{}: {}{more}",
            self.skipped,
            if self.skipped == 1 { "" } else { "s" },
            examples.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_rules() {
        assert_eq!(
            Rule::parse("店舗=合計|小計").unwrap(),
            Rule::Equals {
                column: "店舗".into(),
                values: vec!["合計".into(), "小計".into()]
            }
        );
        assert_eq!(
            Rule::parse("売上番号=").unwrap(),
            Rule::Equals {
                column: "売上番号".into(),
                values: vec!["".into()]
            }
        );
        assert_eq!(
            Rule::parse("区分~計").unwrap(),
            Rule::Contains {
                column: "区分".into(),
                text: "計".into()
            }
        );
        // `=` inside a contains value and `~` inside an equals value.
        assert_eq!(
            Rule::parse("備考~a=b").unwrap(),
            Rule::Contains {
                column: "備考".into(),
                text: "a=b".into()
            }
        );
        let e = Rule::parse("合計").unwrap_err();
        assert!(e.contains("--skip-rows 店舗=合計"), "{e}");
        let e = Rule::parse("=合計").unwrap_err();
        assert!(e.contains("column name"), "{e}");
        let e = Rule::parse("店舗~").unwrap_err();
        assert!(e.contains("店舗="), "{e}");
    }

    #[test]
    fn total_labels_in_four_languages() {
        for t in [
            "合計",
            "【小計】",
            "東京都 小計",
            "11月合計",
            "総計：",
            "計",
            "合计",
            "總計",
            "소계",
            "서울 합계",
            "Total",
            "Grand Total",
            "SUBTOTAL",
            "(合計)",
        ] {
            assert!(is_total_label(t), "{t}");
        }
        for t in [
            "",
            "合計金額",
            "Totally Fresh Foods",
            "計画部",
            "本店",
            "1,234",
            "total amount",
            "Tokyo Total Store",
        ] {
            assert!(!is_total_label(t), "{t}");
        }
    }

    #[test]
    fn skips_and_reports() {
        let mut f = RowFilter::new(vec![
            Rule::parse("売上番号=").unwrap(),
            Rule::parse("区分=返品|テスト").unwrap(),
            Rule::Totals,
        ]);
        let h = header(&["売上番号", "区分", "店舗", "金額"]);
        let pos = f.bind("a.csv", &h).unwrap();
        let rows: [[Option<&str>; 4]; 5] = [
            [Some("1"), Some("通常"), Some("本店"), Some("100")],
            [None, Some("通常"), Some("合計"), Some("100")],
            [Some("2"), Some(" 返品 "), Some("本店"), Some("-5")],
            [Some("3"), Some("通常"), Some("【小計】"), Some("95")],
            [Some("4"), Some("通常"), Some("新宿店"), Some("7")],
        ];
        let kept: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(i, r)| !f.check(&pos, &r[..], "a.csv", *i as u64 + 2))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(kept, [0, 4]);
        assert_eq!(f.skipped, 3);
        assert_eq!(
            f.summary().unwrap(),
            "skipped 3 rows: a.csv row 3 (売上番号 is empty), a.csv row 4 (区分=返品), \
             a.csv row 5 (total row (【小計】))"
        );
    }

    #[test]
    fn unknown_column_lists_the_columns() {
        let f = RowFilter::new(vec![Rule::parse("店=合計").unwrap()]);
        let e = f
            .bind("売上_202611.xlsx", &header(&["売上番号", "店舗名"]))
            .unwrap_err();
        assert!(e.contains("売上_202611.xlsx"), "{e}");
        assert!(e.contains("Did you mean \"店舗名\"?"), "{e}");
        assert!(e.contains("売上番号, 店舗名"), "{e}");
    }
}
