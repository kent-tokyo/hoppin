//! Pipeline unit tests: run a pipeline and compare the rows of chosen steps
//! with expected rows in CSV files (Apache Hop's pipeline unit tests with
//! golden data sets). Input steps can be fed from CSV files instead.
//!
//! ```toml
//! format = 1
//! name = "sales by month"
//! pipeline = "sales.hoppin.toml"
//!
//! [parameters]
//! YM = "202611"
//!
//! [[expect]]
//! step = "by month"
//! file = "expected/by-month.csv"
//! # step column = file column, when they differ
//! columns = { amount = "total" }
//! # compare in this order (both sides are sorted); omit to keep row order
//! order = ["month"]
//! # how values are compared: "typed" (default), "strict" or "compatible"
//! compare = "typed"
//!
//! [[input]]
//! step = "orders"
//! file = "data/orders.csv"
//! ```
//!
//! Paths are relative to the test file. The pipeline runs as usual (its
//! outputs are written) with the rows of each `expect` step captured on
//! the side.

use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::definition::{self, HopDef, PipelineDef, Route, StepDef, StepKind};
use crate::runner::RunOptions;

mod execute;
mod file;
mod values;
pub use file::{Compare, DataSet, TestDef, is_test, parse, read, to_toml};

pub use execute::{TestReport, run, run_file};
#[cfg(test)]
use values::decimals;
use values::{json_text, matches, shown};

#[cfg(test)]
use execute::{compare, read_csv};

#[cfg(test)]
mod tests {
    #[test]
    fn number_formats_round_to_their_decimals() {
        let n = |x: f64| serde_json::json!(x);
        let f = Some("####0.0#########;-####0.0#########");
        assert!(super::matches(
            Compare::Typed,
            f,
            &n(0.11560043689432174),
            Some("0.1156004369")
        ));
        assert!(!super::matches(
            Compare::Typed,
            None,
            &n(0.11560043689432174),
            Some("0.1156004369")
        ));
        assert!(super::matches(
            Compare::Typed,
            Some("#.000"),
            &n(1.2345),
            Some("1.234")
        ));
        // Hop reads the expected value through the format, keeping its
        // digits: 0.085 with `#.#` is 0.085.
        assert!(super::matches(
            Compare::Typed,
            Some("#.#"),
            &n(0.085),
            Some("0.085")
        ));
        assert!(!super::matches(
            Compare::Typed,
            Some("#.#"),
            &n(0.085),
            Some("0.08")
        ));
        assert_eq!(super::decimals("#,##0"), None);
        assert_eq!(super::decimals("0.00"), Some(2));
    }

    use super::*;

    fn m(how: Compare, actual: serde_json::Value, expected: Option<&str>) -> bool {
        matches(how, None, &actual, expected)
    }

    #[test]
    fn values_that_match() {
        use Compare::{Compatible as C, Strict as S, Typed as T};
        use serde_json::json;
        // Numbers and truth values by value when typed.
        assert!(m(T, json!(48), Some("48.0")));
        assert!(!m(S, json!(48), Some("48.0")));
        assert!(m(T, json!(true), Some("Y")) && m(T, json!(false), Some("N")));
        assert!(!m(T, json!(444444), Some("444,444")));
        assert!(m(C, json!(444444), Some("444,444")));
        assert!(m(C, json!(-1234.5), Some("-1,234.50")));
        assert!(!m(C, json!(12345), Some("12,34,5")));
        // Text is text: codes keep their zeros.
        assert!(!m(T, json!("001"), Some("1")));
        assert!(!m(T, json!("48.00"), Some("48")));
        assert!(!m(T, json!("Y"), Some("true")));
        assert!(m(C, json!("48.00"), Some("48")));
        assert!(!m(T, json!("a"), Some("b")));
        // NULL and empty text.
        assert!(m(T, json!(null), None) && m(S, json!(null), None));
        assert!(!m(T, json!(null), Some("")) && !m(T, json!(""), None));
        assert!(!m(S, json!(null), Some("")));
        assert!(m(C, json!(null), Some("")) && m(C, json!(""), None));
        // Dates and times by value.
        assert!(m(T, json!("2026-11-01"), Some("2026/11/01")));
        assert!(m(
            T,
            json!("2026-11-01T00:00:00"),
            Some("2026/11/01 00:00:00.000")
        ));
        assert!(m(T, json!("2021-05-13"), Some("13/05/2021")));
        assert!(m(
            T,
            json!("2021-05-10T17:38:07"),
            Some("2021/05/10 17:38:07.000")
        ));
        assert!(m(
            T,
            json!("2021-05-10T17:38:07.5"),
            Some("2021/05/10 17:38:07.500")
        ));
        assert!(!m(
            T,
            json!("2021-05-10T17:38:07"),
            Some("2021/05/10 17:38:08")
        ));
        assert!(!m(T, json!("2026-11-01"), Some("2026/11/02")));
        // Zero-padded parts are numbers, not digits run together.
        assert!(!m(
            T,
            json!("2026-01-02T10:00:00"),
            Some("2026-01-02 1:00:00")
        ));
        assert!(!m(
            T,
            json!("2026-01-02T01:00:00"),
            Some("2026-01-02 0:10:00")
        ));
        assert!(!m(
            C,
            json!("2026-01-02T10:00:00"),
            Some("2026-01-02 1:00:00")
        ));
        assert!(m(
            T,
            json!("2026-01-02T01:00:00"),
            Some("2026-01-02 1:00:00")
        ));
        // Day and month either way round only when compatible.
        assert!(!m(T, json!("2026-01-02"), Some("02/01/2026")));
        assert!(m(C, json!("2026-01-02"), Some("02/01/2026")));
        assert!(m(T, json!("2026-05-05"), Some("05/05/2026")));
        assert!(!m(C, json!("2026-01-02"), Some("2026-02-01")));
        // A column format settles separators and the order of day and month.
        assert!(matches(
            T,
            Some("###,###,##0"),
            &json!(444444),
            Some("444,444")
        ));
        assert!(matches(
            T,
            Some("dd/MM/yyyy"),
            &json!("2026-01-02"),
            Some("02/01/2026")
        ));
        assert!(!matches(
            T,
            Some("MM/dd/yyyy"),
            &json!("2026-01-02"),
            Some("02/01/2026")
        ));
        assert!(matches(
            T,
            Some("MM/dd/yyyy"),
            &json!("2026-02-01"),
            Some("02/01/2026")
        ));
    }

    #[test]
    fn parse_and_write() {
        let src = r#"
name = "t"
pipeline = "p.hoppin.toml"
[parameters]
YM = "202611"
[[expect]]
step = "out"
file = "e.csv"
columns = { amount = "total" }
order = ["month"]
compare = "compatible"
formats = { amount = "0,000", day = "dd/MM/yyyy" }
types = { id = "number" }
[[input]]
step = "in"
file = "i.csv"
"#;
        let t = parse(src).unwrap();
        assert_eq!(t.expect[0].columns, vec![("amount".into(), "total".into())]);
        assert_eq!(t.expect[0].compare, Compare::Compatible);
        assert_eq!(t.expect[0].types, vec![("id".into(), "number".into())]);
        assert_eq!(parse(&to_toml(&t)).unwrap(), t);
        assert!(
            parse("pipeline = \"p\"\n[[expect]]\nstep = \"a\"\nfile = \"b\"\ntypes = { id = \"date\" }\n")
                .unwrap_err()
                .contains("not a type here")
        );
        assert!(
            parse("pipeline = \"p\"\n")
                .unwrap_err()
                .contains("expects nothing")
        );
        assert!(
            parse("pipeline = \"p\"\n[[expect]]\nstep = \"a\"\nfile = \"b\"\nsort = 1\n")
                .unwrap_err()
                .contains("unknown setting `sort`")
        );
    }

    #[test]
    fn csv_with_quotes() {
        let dir = std::env::temp_dir().join(format!("hoppin-ut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.csv");
        std::fs::write(&f, "\u{feff}a,b\r\n\"x,1\",\"say \"\"hi\"\"\"\n2,\n").unwrap();
        let (h, r) = read_csv(&f).unwrap();
        assert_eq!(h, ["a", "b"]);
        assert_eq!(
            r,
            vec![
                vec![Some("x,1".to_string()), Some("say \"hi\"".into())],
                vec![Some("2".into()), None]
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A captured row without a column is reported, not read as NULL; no
    /// captured file is a failure, not zero rows.
    #[test]
    fn missing_keys_and_missing_capture() {
        let dir = std::env::temp_dir().join(format!("hoppin-ut-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("e.csv"), "a,b\n1,\n2,\n").unwrap();
        let set = DataSet {
            step: "s".into(),
            file: "e.csv".into(),
            columns: Vec::new(),
            order: Vec::new(),
            compare: Compare::Typed,
            formats: Vec::new(),
            types: Vec::new(),
        };
        let cap = dir.join("cap.json");
        std::fs::write(&cap, "{\"a\":1,\"b\":null}\n{\"a\":2}\n").unwrap();
        let mut f = Vec::new();
        compare(&set, &dir, &cap, &mut f).unwrap();
        assert!(f.iter().any(|x| x.contains("no column b")), "{f:?}");
        let mut f = Vec::new();
        compare(&set, &dir, &dir.join("none.json"), &mut f).unwrap();
        assert!(f.iter().any(|x| x.contains("not captured")), "{f:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
