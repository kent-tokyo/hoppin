//! Steps with two inputs: `join` (inner, left, right and full joins on
//! key columns), `lookup` (add columns from a lookup table) and `append`
//! (one input after the other).
//!
//! Both take the rows of their two inputs in whatever order they arrive and
//! never wait for one input while the other is blocked, so a pipeline where
//! both inputs come from the same step cannot deadlock. What they hold back
//! is kept within a memory budget and spills to temporary files beyond it.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};

use crate::blocking::{Sort, SortKey, key_text};
use crate::spill::{DEFAULT_MEMORY, Run, cmp_values, row_size};
use crate::transform::{Outcome, Rows, Transform, cast};

mod append;
mod diff;
mod lookup;
mod merge;
pub use append::Append;
use append::replay;
pub use diff::Diff;
pub use lookup::Lookup;
use merge::{Groups, cmp_keys};
pub use merge::{Join, JoinType};

fn missing(name: &str, schema: &Schema, side: &str) -> DataError {
    let msg = crate::suggest::unknown_column(name, schema);
    DataError::new(Location::default(), format!("{side}: {msg}"))
}

fn index(names: &[String], schema: &Schema, side: &str) -> Result<Vec<usize>, DataError> {
    names
        .iter()
        .map(|n| schema.index_of(n).ok_or_else(|| missing(n, schema, side)))
        .collect()
}

/// Key columns of both sides must have the same type, or no row would match.
fn same_types(
    a: &Schema,
    ai: &[usize],
    b: &Schema,
    bi: &[usize],
    names: (&str, &str),
) -> Result<(), DataError> {
    for (&i, &j) in ai.iter().zip(bi) {
        let (fa, fb) = (&a.fields[i], &b.fields[j]);
        let num = |t: DataType| {
            matches!(
                t,
                DataType::Integer | DataType::Decimal { .. } | DataType::Float
            )
        };
        if fa.ty != fb.ty && !(num(fa.ty) && num(fb.ty)) {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "key `{}` ({}) is {} but `{}` ({}) is {}, so no row would match; add a cast step so that both are the same type, for example columns = {{ \"{}\" = \"{}\" }}",
                    fa.name, names.0, fa.ty, fb.name, names.1, fb.ty, fb.name, fa.ty
                ),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema(names: &[&str]) -> Schema {
        Schema::new(
            names
                .iter()
                .map(|n| Field::new(*n, DataType::String))
                .collect(),
        )
    }

    fn row(n: u64, v: &[&str]) -> Row {
        Row {
            row: n,
            values: v
                .iter()
                .map(|s| {
                    if s.is_empty() {
                        Value::Null
                    } else {
                        Value::Text(s.to_string())
                    }
                })
                .collect(),
        }
    }

    fn texts(rows: Vec<Row>) -> Vec<String> {
        rows.into_iter()
            .map(|r| {
                r.values
                    .iter()
                    .map(|v| {
                        if v.is_null() {
                            "-".into()
                        } else {
                            v.to_string()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .collect()
    }

    fn join(how: JoinType, memory: Option<usize>) -> Vec<String> {
        let mut j = Join::new(how, vec!["k".into()], vec!["k".into()], memory);
        j.second_input(&schema(&["k", "b"])).unwrap();
        let s = j.output_schema(&schema(&["k", "a"])).unwrap();
        assert_eq!(
            s.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["k", "a", "k_1", "b"]
        );
        for (i, (k, a)) in [("2", "x"), ("1", "y"), ("2", "z"), ("4", "w")]
            .iter()
            .enumerate()
        {
            assert!(matches!(
                j.apply(row(i as u64, &[k, a])).unwrap(),
                Outcome::Hold
            ));
        }
        for (k, b) in [("3", "p"), ("2", "q"), ("1", "r"), ("2", "s")] {
            j.apply_second(row(0, &[k, b])).unwrap();
        }
        let rows: Vec<Row> = j.finish().unwrap().map(Result::unwrap).collect();
        texts(rows)
    }

    #[test]
    fn join_types() {
        let inner = ["1,y,1,r", "2,x,2,q", "2,x,2,s", "2,z,2,q", "2,z,2,s"];
        assert_eq!(join(JoinType::Inner, None), inner);
        assert_eq!(join(JoinType::Inner, Some(64)), inner);
        let mut left = inner.to_vec();
        left.push("4,w,-,-");
        assert_eq!(join(JoinType::Left, None), left);
        let mut right = inner.to_vec();
        right.insert(5, "-,-,3,p");
        assert_eq!(join(JoinType::Right, None), right);
        let full = [
            "1,y,1,r", "2,x,2,q", "2,x,2,s", "2,z,2,q", "2,z,2,s", "-,-,3,p", "4,w,-,-",
        ];
        assert_eq!(join(JoinType::Full, Some(64)), full);
    }

    #[test]
    fn join_key_errors() {
        let mut j = Join::new(JoinType::Inner, vec!["k".into()], vec!["kk".into()], None);
        j.second_input(&schema(&["key", "b"])).unwrap();
        let e = j.output_schema(&schema(&["k"])).unwrap_err().message;
        assert!(e.contains("right input") && e.contains("kk"), "{e}");
        let mut j = Join::new(JoinType::Inner, vec!["k".into()], vec!["k".into()], None);
        let mut s = schema(&["k"]);
        s.fields[0].ty = DataType::Integer;
        j.second_input(&s).unwrap();
        let e = j.output_schema(&schema(&["k"])).unwrap_err().message;
        assert!(e.contains("cast"), "{e}");
    }

    #[test]
    fn lookup_waits_for_the_table() {
        for memory in [None, Some(64)] {
            let mut l = Lookup::new(
                vec![("code".into(), "コード".into())],
                vec![("名前".into(), "商品名".into())],
                vec![("商品名".into(), "不明".into())],
                memory,
            );
            l.second_input(&schema(&["コード", "名前"])).unwrap();
            let s = l.output_schema(&schema(&["code", "qty"])).unwrap();
            assert_eq!(s.fields[2].name, "商品名");
            let mut out = Vec::new();
            for (i, c) in ["A", "B", "Z"].iter().enumerate() {
                assert!(matches!(
                    l.apply(row(i as u64, &[c, "1"])).unwrap(),
                    Outcome::Hold
                ));
            }
            l.apply_second(row(0, &["A", "りんご"])).unwrap();
            l.apply_second(row(0, &["B", "みかん"])).unwrap();
            l.apply_second(row(0, &["B", "ぶどう"])).unwrap();
            out.extend(l.second_done().unwrap().map(Result::unwrap));
            match l.apply(row(9, &["A", "2"])).unwrap() {
                Outcome::Keep(r) => out.push(r),
                _ => panic!("kept"),
            }
            assert!(l.finish().unwrap().next().is_none());
            assert_eq!(
                texts(out),
                ["A,1,りんご", "B,1,ぶどう", "Z,1,不明", "A,2,りんご"]
            );
        }
    }

    #[test]
    fn lookup_keep_first() {
        let mut l = Lookup::new(
            vec![("k".into(), "k".into())],
            vec![("v".into(), "v".into())],
            Vec::new(),
            None,
        );
        l.keep_first(true);
        l.second_input(&schema(&["k", "v"])).unwrap();
        l.output_schema(&schema(&["k"])).unwrap();
        l.apply_second(row(0, &["A", "1"])).unwrap();
        l.apply_second(row(0, &["A", "2"])).unwrap();
        assert!(l.second_done().unwrap().next().is_none());
        match l.apply(row(1, &["A"])).unwrap() {
            Outcome::Keep(r) => assert_eq!(texts(vec![r]), ["A,1"]),
            _ => panic!("kept"),
        }
    }

    #[test]
    fn diff_flags_rows() {
        let mut d = Diff::new(vec!["k".into()], Vec::new(), "flag".into(), Some(1));
        // The new version has its columns in another order.
        d.second_input(&schema(&["a", "k", "memo"])).unwrap();
        let s = d.output_schema(&schema(&["k", "a"])).unwrap();
        assert_eq!(s.fields.last().unwrap().name, "flag");
        for (i, v) in [["1", "x"], ["2", "y"], ["3", "z"]].iter().enumerate() {
            d.apply(row(i as u64 + 1, v)).unwrap();
        }
        for (i, v) in [["X", "1", "m"], ["z", "3", ""], ["w", "4", ""]]
            .iter()
            .enumerate()
        {
            d.apply_second(row(i as u64 + 1, v)).unwrap();
        }
        let out: Vec<Row> = d.finish().unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(
            texts(out),
            ["1,X,changed", "2,y,deleted", "3,z,identical", "4,w,new"]
        );
        let mut d = Diff::new(vec!["k".into()], Vec::new(), "flag".into(), None);
        d.second_input(&schema(&["k"])).unwrap();
        let e = d.output_schema(&schema(&["k", "a"])).unwrap_err();
        assert!(e.to_string().contains("every column"), "{e}");
    }

    /// Hop's merge rows with a difference field and pass-through columns.
    #[test]
    fn diff_changes_and_kept_columns() {
        let mut d = Diff::new(vec!["k".into()], Vec::new(), "flag".into(), None)
            .with_changes(Some("changes".into()))
            .with_keep(vec![
                ("old_a".into(), "reference.a".into()),
                ("new_a".into(), "compare.a".into()),
            ]);
        d.second_input(&schema(&["k", "a"])).unwrap();
        let s = d.output_schema(&schema(&["k", "a"])).unwrap();
        let names: Vec<&str> = s.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["k", "a", "changes", "flag", "old_a", "new_a"]);
        for (i, v) in [["1", "x"], ["2", "y"]].iter().enumerate() {
            d.apply(row(i as u64 + 1, v)).unwrap();
        }
        for (i, v) in [["1", "X"], ["3", "z"]].iter().enumerate() {
            d.apply_second(row(i as u64 + 1, v)).unwrap();
        }
        let out: Vec<Row> = d.finish().unwrap().map(|r| r.unwrap()).collect();
        let text = |r: &Row| -> Vec<String> { r.values.iter().map(|v| v.to_string()).collect() };
        assert_eq!(
            text(&out[0])[2..],
            [
                r#"{"changes":[{"a":{"from":"x","to":"X"}}]}"#,
                "changed",
                "x",
                "X"
            ]
        );
        assert_eq!(text(&out[1])[2..4], [r#"{"changes":[]}"#, "deleted"]);
        assert!(out[1].values[5].is_null(), "no compared row");
        assert!(out[2].values[4].is_null(), "no reference row");
        // A kept column that already exists is refused.
        let mut d = Diff::new(vec!["k".into()], Vec::new(), "flag".into(), None)
            .with_keep(vec![("a".into(), "reference.a".into())]);
        d.second_input(&schema(&["k", "a"])).unwrap();
        let e = d.output_schema(&schema(&["k", "a"])).unwrap_err();
        assert!(e.to_string().contains("twice"), "{e}");
    }

    /// Hop's merge rows with "align input layouts": columns either side
    /// lacks are NULL.
    #[test]
    fn diff_aligns_different_columns() {
        let mut d =
            Diff::new(vec!["k".into()], vec!["s".into()], "flag".into(), None).aligned(true);
        d.second_input(&schema(&["k", "s", "r"])).unwrap();
        let s = d.output_schema(&schema(&["k", "n", "s"])).unwrap();
        let names: Vec<&str> = s.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["k", "n", "s", "r", "flag"]);
        for (i, v) in [["1", "a", "x"], ["2", "b", "y"]].iter().enumerate() {
            d.apply(row(i as u64 + 1, v)).unwrap();
        }
        for (i, v) in [["1", "x", "US"], ["3", "z", "EU"]].iter().enumerate() {
            d.apply_second(row(i as u64 + 1, v)).unwrap();
        }
        let out: Vec<Row> = d.finish().unwrap().map(|r| r.unwrap()).collect();
        let text = |r: &Row| -> Vec<String> {
            r.values
                .iter()
                .map(|v| {
                    if v.is_null() {
                        "-".into()
                    } else {
                        v.to_string()
                    }
                })
                .collect()
        };
        assert_eq!(text(&out[0]), ["1", "-", "x", "US", "identical"]);
        assert_eq!(text(&out[1]), ["2", "b", "y", "-", "deleted"]);
        assert_eq!(text(&out[2]), ["3", "-", "z", "EU", "new"]);
    }

    /// A cross join (every row is one key group) of 300 x 200 rows with a
    /// 4 KB budget: the right rows go to temporary files, the pairs come
    /// out one batch at a time, in order.
    #[test]
    fn cross_join_streams_large_groups() {
        let mut j = Join::new(JoinType::Cross, Vec::new(), Vec::new(), Some(8 * 1024));
        j.second_input(&schema(&["b"])).unwrap();
        j.output_schema(&schema(&["a"])).unwrap();
        for i in 0..300 {
            j.apply(row(i, &[&format!("a{i}")])).unwrap();
        }
        for i in 0..200 {
            j.apply_second(row(i, &[&format!("b{i}")])).unwrap();
        }
        assert!(j.budget < 200 * 40, "the right side must not fit in memory");
        let mut n = 0usize;
        for r in j.finish().unwrap() {
            let r = r.unwrap();
            let (a, b) = (n / 200, n % 200);
            assert_eq!(r.values[0].to_string(), format!("a{a}"));
            assert_eq!(r.values[1].to_string(), format!("b{b}"));
            n += 1;
        }
        assert_eq!(n, 300 * 200);
    }

    /// An inner join whose key repeats on both sides: the right group is
    /// spilled, the left rows stream.
    #[test]
    fn join_with_a_large_key_group() {
        let mut j = Join::new(
            JoinType::Inner,
            vec!["k".into()],
            vec!["k".into()],
            Some(8 * 1024),
        );
        j.second_input(&schema(&["k", "b"])).unwrap();
        j.output_schema(&schema(&["k", "a"])).unwrap();
        for i in 0..100 {
            j.apply(row(i, &["x", &format!("a{i}")])).unwrap();
        }
        j.apply(row(100, &["y", "alone"])).unwrap();
        for i in 0..500 {
            j.apply_second(row(i, &["x", &format!("b{i}")])).unwrap();
        }
        let rows: Vec<Row> = j.finish().unwrap().map(Result::unwrap).collect();
        assert_eq!(rows.len(), 100 * 500);
        assert_eq!(texts(vec![rows[501].clone()]), ["x,a1,x,b1"]);
    }
}
