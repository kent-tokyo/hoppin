//! Steps that see all rows before they yield any (sort, group by) and
//! duplicate removal. Sorts and aggregates that outgrow their memory write
//! sorted runs to temporary files and merge them at the end.

mod aggregate;
mod group_by;
mod sort;
mod unique;
use aggregate::State;
#[cfg(test)]
use aggregate::Variance;
pub use aggregate::{AggFn, Aggregate};
pub use group_by::GroupBy;
use sort::key_text_into;
pub use sort::{Sort, SortKey, key_text, sort_key};
pub use unique::{Unique, UniqueConsecutive};

#[cfg(test)]
#[path = "group_ignore_tests.rs"]
mod group_ignore_tests;

mod group_by_all;
pub use group_by_all::GroupByAll;

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use rust_decimal::Decimal;

use crate::expr::{DIV_SCALE, Expr, Num, dec_value, divide, exact_add, num, numeric};
use crate::spill::{
    DEFAULT_MEMORY, Key, Merge, Run, cmp_rows, cmp_values, compact, row_size, sort_rows, value_size,
};
use crate::transform::{Outcome, Rows, Transform};

fn missing(name: &str, schema: &Schema) -> DataError {
    DataError::new(
        Location::default(),
        crate::suggest::unknown_column(name, schema),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }

    fn schema() -> Schema {
        Schema::new(vec![
            Field::new("区分", DataType::String),
            Field::new("金額", DataType::Integer),
            Field::new("備考", DataType::String),
        ])
    }

    fn rows() -> Vec<Row> {
        [
            ("B", 300, "x"),
            ("A", 100, ""),
            ("B", -50, "y"),
            ("A", 20, "z"),
            ("C", 7, "w"),
        ]
        .iter()
        .enumerate()
        .map(|(i, (k, n, b))| Row {
            row: i as u64 + 1,
            values: vec![
                t(k),
                Value::Int(*n),
                if b.is_empty() { Value::Null } else { t(b) },
            ],
        })
        .collect()
    }

    fn run(tr: &mut dyn Transform) -> Vec<Vec<String>> {
        tr.output_schema(&schema()).unwrap();
        for r in rows() {
            assert_eq!(tr.apply(r).unwrap(), Outcome::Hold);
        }
        tr.finish()
            .unwrap()
            .map(|r| r.unwrap().values.iter().map(ToString::to_string).collect())
            .collect()
    }

    #[test]
    fn sorts_in_memory_and_on_disk() {
        for memory in [None, Some(1)] {
            let mut s = Sort::new(vec![sort_key("区分"), sort_key("金額 desc")], memory);
            let got = run(&mut s);
            assert_eq!(
                got.iter()
                    .map(|r| format!("{}{}", r[0], r[1]))
                    .collect::<Vec<_>>(),
                ["A100", "A20", "B300", "B-50", "C7"],
                "memory {memory:?}"
            );
            if memory.is_some() {
                assert_eq!(s.runs.len(), 5);
            }
        }
    }

    #[test]
    fn sorts_text_without_letter_case() {
        assert_eq!(
            sort_key("名前 desc ignore-case"),
            SortKey {
                name: "名前".into(),
                desc: true,
                ignore_case: true
            }
        );
        assert_eq!(sort_key("売上 日 asc"), SortKey::plain("売上 日"));
        let schema = Schema::new(vec![Field::new("name", DataType::String)]);
        for (key, want) in [
            ("name", ["Hop", "Spark", "flink"]),
            ("name ignore-case", ["flink", "Hop", "Spark"]),
            ("name desc ignore-case", ["Spark", "Hop", "flink"]),
        ] {
            for memory in [None, Some(1)] {
                let mut s = Sort::new(vec![sort_key(key)], memory);
                s.output_schema(&schema).unwrap();
                for t in ["Spark", "flink", "Hop"] {
                    s.apply(Row {
                        row: 1,
                        values: vec![Value::Text(t.into())],
                    })
                    .unwrap();
                }
                let got: Vec<String> = s
                    .finish()
                    .unwrap()
                    .map(|r| r.unwrap().values[0].to_string())
                    .collect();
                assert_eq!(got, want, "{key} {memory:?}");
            }
        }
    }

    #[test]
    fn groups_in_memory_and_on_disk() {
        let aggs = || {
            [
                "sum(金額)",
                "count()",
                "count(備考)",
                "avg(金額)",
                "min(金額)",
                "max(金額)",
                "first(備考)",
                "last(備考)",
                "concat(備考, '/')",
            ]
            .iter()
            .enumerate()
            .map(|(i, a)| (format!("a{i}"), Aggregate::parse(a).unwrap()))
            .collect::<Vec<_>>()
        };
        for memory in [None, Some(1)] {
            let mut g = GroupBy::new(vec!["区分".into()], aggs(), memory);
            let got = run(&mut g);
            assert_eq!(
                got,
                [
                    ["A", "120", "2", "1", "60", "20", "100", "z", "z", "z"],
                    ["B", "250", "2", "2", "125", "-50", "300", "x", "y", "x/y"],
                    ["C", "7", "1", "1", "7", "7", "7", "w", "w", "w"],
                ],
                "memory {memory:?}"
            );
        }
        let mut total = GroupBy::new(vec![], aggs(), None);
        total.output_schema(&schema()).unwrap();
        let got: Vec<Row> = total.finish().unwrap().map(Result::unwrap).collect();
        assert_eq!(got.len(), 1, "one row without input");
        assert_eq!(got[0].values[1], Value::Int(0));
        assert_eq!(got[0].values[0], Value::Null);
    }

    #[test]
    fn statistics_per_group() {
        let aggs = [
            "median(金額)",
            "percentile(金額, 90)",
            "percentile_nearest(金額, 50)",
            "stddev(金額)",
            "stddev_sample(金額)",
            "first_value(備考)",
            "last_value(備考)",
        ]
        .iter()
        .enumerate()
        .map(|(i, a)| (format!("a{i}"), Aggregate::parse(a).unwrap()))
        .collect::<Vec<_>>();
        for memory in [None, Some(1)] {
            let mut g = GroupBy::new(vec!["区分".into()], aggs.clone(), memory);
            let got = run(&mut g);
            assert_eq!(
                got,
                [
                    ["A", "60", "100", "20", "40", "56.568542494923804", "", "z"],
                    [
                        "B",
                        "125",
                        "300",
                        "-50",
                        "175",
                        "247.48737341529164",
                        "x",
                        "y"
                    ],
                    ["C", "7", "7", "7", "0", "", "w", "w"],
                ],
                "memory {memory:?}"
            );
        }
        assert!(Aggregate::parse("percentile(金額)").is_err());
        assert!(Aggregate::parse("percentile(金額, 101)").is_err());
    }

    #[test]
    fn standard_deviation_keeps_fixed_size_state() {
        let mut whole = State::new(AggFn::StdDev);
        let mut right = State::new(AggFn::StdDev);
        let mut left = State::new(AggFn::StdDev);
        let count = 4_096_i64;
        let offset = 1_000_000_000_000_i64;
        for i in 0..count {
            let n = Num::Int(offset + i);
            let value = n.value();
            whole.update(AggFn::StdDev, &value, Some(n), i).unwrap();
            let part = if i < count / 4 { &mut left } else { &mut right };
            part.update(AggFn::StdDev, &value, Some(n), i).unwrap();
        }
        let mut encoded = Vec::new();
        right.encode(&mut encoded);
        assert_eq!(encoded.len(), 3);
        let restored = State::decode(AggFn::StdDev, &mut encoded.into_iter());
        left.merge(restored).unwrap();

        // Population variance of the consecutive integers 0..count.
        let population = ((count * count - 1) as f64 / 12.0).sqrt();
        let sample = population * (count as f64 / (count - 1) as f64).sqrt();
        for (state, f, expected) in [
            (whole, AggFn::StdDev, population),
            (left, AggFn::StdDevSample, sample),
        ] {
            let Value::Float(actual) = state.result(f, "").unwrap() else {
                panic!("expected a float");
            };
            assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
        }

        let mut empty = State::new(AggFn::StdDev);
        empty.update(AggFn::StdDev, &Value::Null, None, 0).unwrap();
        assert_eq!(empty.result(AggFn::StdDev, "").unwrap(), Value::Null);

        let mut extremes = Variance::default();
        extremes.add(f64::MAX);
        extremes.add(-f64::MAX);
        assert_eq!(extremes.result(false), Value::Float(f64::INFINITY));
    }

    #[test]
    fn hop_sample_standard_deviation_keeps_singleton_nan_distinct_from_null() {
        let empty = State::new(AggFn::StdDevSampleHop);
        assert_eq!(
            empty.result(AggFn::StdDevSampleHop, "").unwrap(),
            Value::Null
        );
        let mut single = State::new(AggFn::StdDevSampleHop);
        single
            .update(AggFn::StdDevSampleHop, &Value::Int(7), Some(Num::Int(7)), 0)
            .unwrap();
        let mut encoded = Vec::new();
        single.encode(&mut encoded);
        let restored = State::decode(AggFn::StdDevSampleHop, &mut encoded.into_iter());
        assert!(
            matches!(restored.result(AggFn::StdDevSampleHop, "").unwrap(), Value::Float(v) if v.is_nan())
        );
        assert_eq!(single.result(AggFn::StdDevSample, "").unwrap(), Value::Null);
    }

    #[test]
    fn group_by_rejects_text_it_cannot_add() {
        let mut g = GroupBy::new(
            vec![],
            vec![("合計".into(), Aggregate::parse("sum(備考)").unwrap())],
            None,
        );
        g.output_schema(&schema()).unwrap();
        let o = g.apply(rows().remove(0)).unwrap();
        let Outcome::Reject { reason, column, .. } = o else {
            panic!("{o:?}")
        };
        assert_eq!(column.as_deref(), Some("備考"));
        assert!(
            reason.contains("合計: column `備考` is `x`, not a number"),
            "{reason}"
        );
    }

    #[test]
    fn unique_and_keys() {
        let mut u = Unique::new(vec!["区分".into()]);
        u.output_schema(&schema()).unwrap();
        let kept: Vec<String> = rows()
            .into_iter()
            .filter_map(|r| match u.apply(r).unwrap() {
                Outcome::Keep(r) => Some(r.values[1].to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(kept, ["300", "100", "7"]);
        assert_eq!(
            key_text(&[&Value::Int(1)]),
            key_text(&[&Value::Decimal("1.00".into())])
        );
        assert_ne!(key_text(&[&t("1")]), key_text(&[&Value::Int(1)]));
    }

    #[test]
    fn unique_consecutive_keeps_separate_runs_and_counts() {
        let schema = Schema::new(vec![
            Field::new("key", DataType::String),
            Field::new("value", DataType::String),
        ]);
        let mut step = UniqueConsecutive::new(vec!["key".into()], Some("n".into()));
        let output = step.output_schema(&schema).unwrap();
        assert_eq!(output.fields[2].ty, DataType::Integer);
        let mut results = Vec::new();
        for (i, (key, value)) in [
            ("a", "first"),
            ("a", "second"),
            ("b", "third"),
            ("a", "last"),
        ]
        .iter()
        .enumerate()
        {
            let row = Row {
                row: i as u64,
                values: vec![t(key), t(value)],
            };
            if let Outcome::Keep(row) = step.apply(row).unwrap() {
                results.push(row);
            }
        }
        results.extend(step.finish().unwrap().map(Result::unwrap));
        assert_eq!(
            results.iter().map(|r| &r.values).collect::<Vec<_>>(),
            vec![
                &vec![t("a"), t("first"), Value::Int(2)],
                &vec![t("b"), t("third"), Value::Int(1)],
                &vec![t("a"), t("last"), Value::Int(1)],
            ]
        );
        assert!(step.finish().unwrap().next().is_none());
        assert!(
            UniqueConsecutive::new(vec!["missing".into()], None)
                .output_schema(&schema)
                .is_err()
        );
        assert!(
            UniqueConsecutive::new(vec![], Some("key".into()))
                .output_schema(&schema)
                .is_err()
        );
    }

    #[test]
    fn unique_consecutive_ignore_case_checks_text_and_field_selection() {
        let schema = Schema::new(vec![
            Field::new("key", DataType::String),
            Field::new("other", DataType::String),
        ]);
        let mut step =
            UniqueConsecutive::new(vec!["key".into()], None).with_ignore_case(vec!["key".into()]);
        step.output_schema(&schema).unwrap();
        let row = |key: Value| Row {
            row: 1,
            values: vec![key, t("unchanged")],
        };
        assert!(matches!(step.apply(row(t("ABC"))).unwrap(), Outcome::Hold));
        assert!(matches!(step.apply(row(t("abc"))).unwrap(), Outcome::Hold));
        assert!(
            step.apply(row(t("東京")))
                .unwrap_err()
                .to_string()
                .contains("ASCII")
        );
        assert!(
            UniqueConsecutive::new(vec!["key".into()], None)
                .with_ignore_case(vec!["other".into()])
                .output_schema(&schema)
                .is_err()
        );
        let mut nulls = UniqueConsecutive::new(vec!["key".into()], Some("n".into()))
            .with_ignore_case(vec!["key".into()]);
        nulls.output_schema(&schema).unwrap();
        assert!(matches!(
            nulls.apply(row(Value::Null)).unwrap(),
            Outcome::Hold
        ));
        assert!(matches!(
            nulls.apply(row(Value::Null)).unwrap(),
            Outcome::Hold
        ));
        assert_eq!(
            nulls.finish().unwrap().next().unwrap().unwrap().values[2],
            Value::Int(2)
        );
    }

    #[test]
    fn unique_consecutive_compares_all_columns_by_default() {
        let schema = Schema::new(vec![
            Field::new("a", DataType::String),
            Field::new("b", DataType::String),
        ]);
        let mut step = UniqueConsecutive::new(vec![], None);
        assert_eq!(step.output_schema(&schema).unwrap(), schema);
        let rows = [
            vec![Value::Null, t("x")],
            vec![Value::Null, t("x")],
            vec![Value::Null, t("y")],
            vec![Value::Null, t("x")],
        ];
        let mut output = Vec::new();
        for values in rows {
            if let Outcome::Keep(row) = step.apply(Row { row: 1, values }).unwrap() {
                output.push(row.values);
            }
        }
        output.extend(step.finish().unwrap().map(|row| row.unwrap().values));
        assert_eq!(
            output,
            vec![
                vec![Value::Null, t("x")],
                vec![Value::Null, t("y")],
                vec![Value::Null, t("x")]
            ]
        );
    }

    #[test]
    fn aggregate_errors() {
        assert!(
            Aggregate::parse("summ(金額)")
                .unwrap_err()
                .contains("did you mean `sum`")
        );
        assert!(
            Aggregate::parse("金額")
                .unwrap_err()
                .contains("not an aggregate")
        );
        assert!(
            Aggregate::parse("sum()")
                .unwrap_err()
                .contains("needs a column")
        );
        assert!(
            Aggregate::parse("concat(a, /)")
                .unwrap_err()
                .contains("in quotes")
        );
        assert_eq!(
            Aggregate::parse("concat(`a, b`, ', ')").unwrap(),
            Aggregate {
                func: AggFn::Concat,
                column: Some("a, b".into()),
                separator: Some(", ".into()),
            }
        );
        assert_eq!(Aggregate::parse("count(*)").unwrap().func, AggFn::CountRows);
        let star = Aggregate::parse("count(`*`)").unwrap();
        assert_eq!(star.func, AggFn::Count);
        assert_eq!(star.column.as_deref(), Some("*"));
        assert_eq!(
            Aggregate::parse("sum(```sales```) ")
                .unwrap()
                .column
                .as_deref(),
            Some("`sales`")
        );
        assert_eq!(
            Aggregate::parse("percentile(`a``b, c`, 50)")
                .unwrap()
                .column
                .as_deref(),
            Some("a`b, c")
        );
        assert!(Aggregate::parse("sum(`unclosed)").is_err());
    }
}
