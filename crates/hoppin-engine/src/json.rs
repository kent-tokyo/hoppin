//! JSON and JSON Lines files: `json-input` and `json-output` steps.
//!
//! Input: an array of objects (optionally found under a dotted `path`, such
//! as `data.items`) or one object per line. Nested objects become columns
//! named with dots (`customer.name`); arrays stay JSON text. Column types
//! come from the first rows: integers, exact decimals, booleans, text.
//!
//! `explode` turns an array inside each record (order lines inside an
//! order) into one row per element: the record's other columns repeat and
//! the element's keys become columns named after the array (`lines.sku`).
//!
//! Output: one object per line (JSON Lines) or one array.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Rejected, Row, Schema, Value,
};
use hoppin_core::output::OutputFile;
use serde_json::{Map, Value as J};

mod columns;
mod source;
mod write;
mod yaml;
pub use source::JsonSource;
use source::last_text;
pub use write::JsonWriter;
use yaml::{hop_yaml_items, hop_yaml_path, yaml_items};

pub use columns::{JsonExplode, YamlFields};
#[cfg(test)]
use write::json_value;

/// `format` of a JSON step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonFormat {
    /// One object per line.
    Lines,
    /// Internal test capture: preserve non-finite floats as strings.
    TestLines,
    /// One array of objects.
    Array,
    /// YAML (input only): a list, one mapping, or several documents
    /// (`---`), each document one row.
    Yaml,
    /// Hop YAML input: selected lists are aligned by position.
    HopYaml,
}

impl JsonFormat {
    /// `lines`, `jsonl`, `ndjson`, `array`, `json`; `None`/`auto`: `None`.
    pub fn parse(s: Option<&str>) -> Result<Option<JsonFormat>, String> {
        Ok(match s.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            None | Some("" | "auto") => None,
            Some("lines" | "jsonl" | "ndjson" | "json-lines") => Some(JsonFormat::Lines),
            Some("__test_lines") => Some(JsonFormat::TestLines),
            Some("array" | "json") => Some(JsonFormat::Array),
            Some("yaml" | "yml") => Some(JsonFormat::Yaml),
            Some("hop-yaml") => Some(JsonFormat::HopYaml),
            Some(other) => {
                return Err(format!(
                    "format `{other}` is not known; write format = \"lines\" (one object per line), format = \"array\" or format = \"yaml\""
                ));
            }
        })
    }
}

/// `explode` of a JSON step: arrays inside each record made into rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Explode {
    /// Column names of the arrays (as the record flattens: `order.lines`),
    /// one level after another (`lines`, then `lines.serials`).
    pub paths: Vec<String>,
    /// Column for each level's element position (1, 2, ...), in the order
    /// of `paths`.
    pub index: Vec<String>,
    /// Keep a record whose array is empty or missing, as one row with empty
    /// element columns (default), instead of dropping it.
    pub keep_empty: bool,
}

impl Explode {
    /// Nothing to explode.
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// Checks the settings; `what` names the step in messages.
    pub fn check(&self) -> Result<(), String> {
        if self.index.len() > self.paths.len() {
            return Err(format!(
                "`explode-index` names {} columns for {} arrays in `explode`; give one name per array",
                self.index.len(),
                self.paths.len()
            ));
        }
        for p in &self.paths {
            if p.trim().is_empty() || p.contains(['[', ']', '*']) {
                return Err(format!(
                    "explode `{p}`: name the array by its key, with dots for nested keys, for example explode = \"lines\" or \"order.lines\""
                ));
            }
        }
        Ok(())
    }
}

/// The array of rows at dotted path `at` inside `doc` (the document itself
/// when `at` is `None`).
pub(crate) fn items_at(doc: J, at: Option<&str>) -> Result<Vec<J>, String> {
    // `$`: the whole document is one row.
    if at == Some("$") {
        return Ok(vec![doc]);
    }
    let mut node = doc;
    if let Some(p) = at {
        for part in p.split('.').filter(|s| !s.is_empty()) {
            node = match node {
                J::Object(mut m) => match m.remove(part) {
                    Some(v) => v,
                    None => {
                        let keys: Vec<&str> = m.keys().map(String::as_str).collect();
                        let hint = crate::suggest::closest(part, keys.iter().copied())
                            .map(|c| format!("did you mean `{c}`? "))
                            .unwrap_or_default();
                        return Err(format!(
                            "path `{p}`: no key `{part}` ({hint}keys: {})",
                            keys.join(", ")
                        ));
                    }
                },
                _ => {
                    return Err(format!("path `{p}`: `{part}` is not inside an object"));
                }
            };
        }
    }
    match node {
        J::Array(a) => Ok(a),
        J::Object(_) => Err(match first_array(&node, "") {
            None => "the document is an object, not an array of rows".to_string(),
            Some(p) => format!(
                "the document is an object; name the array of rows with path, for example path = \"{p}\""
            ),
        }),
        _ => Err("the document is not an array of rows".into()),
    }
}

/// The value at dotted path `at` inside `doc`, if there is one.
pub(crate) fn value_at<'a>(doc: &'a J, at: &str) -> Option<&'a J> {
    let mut node = doc;
    for part in at.split('.').filter(|s| !s.is_empty()) {
        node = node.as_object()?.get(part)?;
    }
    Some(node)
}

/// Dotted path of the first array of objects inside `v`, depth first.
fn first_array(v: &J, prefix: &str) -> Option<String> {
    let J::Object(m) = v else { return None };
    for (k, child) in m {
        let here = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match child {
            J::Array(_) => return Some(here),
            J::Object(_) => {
                if let Some(p) = first_array(child, &here) {
                    return Some(p);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonfinite_test_capture_preserves_value_without_changing_json_output() {
        let mut standard = String::new();
        json_value(&Value::Float(f64::NAN), &mut standard, false);
        assert_eq!(standard, "null");
        let mut captured = String::new();
        json_value(&Value::Float(f64::NAN), &mut captured, true);
        assert_eq!(captured, "\"NaN\"");
        let mut empty = String::new();
        json_value(&Value::Null, &mut empty, true);
        assert_eq!(empty, "null");
    }

    fn read(text: &str, format: Option<JsonFormat>, at: Option<&str>) -> (Schema, Vec<Item>) {
        let dir = std::env::temp_dir().join(format!("hoppin-json-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{}.json", text.len()));
        std::fs::write(&p, text).unwrap();
        let mut s = JsonSource::open(&p, format, at, &[], &Explode::default()).unwrap();
        let mut items = Vec::new();
        while let Some(i) = s.next_item().unwrap() {
            items.push(i);
        }
        (s.schema().clone(), items)
    }

    #[test]
    fn lines_and_arrays() {
        let (schema, items) = read(
            "{\"id\":1,\"amount\":12.50,\"customer\":{\"name\":\"山田\"},\"tags\":[1,2]}\n\n{\"id\":2,\"amount\":3,\"ok\":true}\n[1]\n",
            None,
            None,
        );
        let names: Vec<&str> = schema.names().collect();
        assert_eq!(names, ["id", "amount", "customer.name", "tags", "ok"]);
        assert_eq!(schema.fields[0].ty, DataType::Integer);
        assert!(matches!(
            schema.fields[1].ty,
            DataType::Decimal { scale: 2, .. }
        ));
        let Item::Row(r) = &items[0] else { panic!() };
        assert_eq!(r.values[2], Value::Text("山田".into()));
        assert_eq!(r.values[3], Value::Text("[1,2]".into()));
        let Item::Row(r) = &items[1] else { panic!() };
        assert_eq!(r.values[1], Value::Decimal("3".into()));
        assert!(matches!(&items[2], Item::Rejected(x) if x.location.row == Some(4)));

        let (schema, items) = read(
            "{\"data\":{\"items\":[{\"a\":\"x\"},{\"a\":\"y\"}]}}",
            None,
            Some("data.items"),
        );
        assert_eq!(schema.names().collect::<Vec<_>>(), ["a"]);
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn lines_after_the_sample_read_like_those_in_it() {
        let lines = [
            r#"{"a": 1, "b": "x"}"#,
            r#"{"b": "y", "a": 2, "other": [1]}"#,
            r#"{"a": 3, "a": 4}"#,
            "",
            r#"{"a": 5, "b": null, "other": {}}"#,
            r#"{"a": "no", "b": 1}"#,
            r#"{"a": 1, "other": {"x": 1e}}"#,
            r#"{"a": 1} x"#,
            "[1]",
            r#"{"a": 6, "b": {"c": 1}}"#,
            r#"{"a": 7, "b": "z"}"#,
        ];
        let sample = "{\"a\": 0, \"b\": \"s\"}\n".repeat(1000);
        let p = std::env::temp_dir().join(format!("hoppin-json-d-{}.jsonl", std::process::id()));
        // Enough rows that they are parsed in blocks on several threads, with
        // the odd ones spread over a later block.
        let many = "{\"a\": 1, \"b\": \"t\"}\n{\"a\": \"x\"}\n\n".repeat(3000);
        std::fs::write(&p, sample + &many + &lines.join("\n")).unwrap();
        let all = |direct: bool| {
            let mut s = JsonSource::open(&p, None, None, &[], &Explode::default()).unwrap();
            assert!(s.direct);
            s.direct = direct;
            std::iter::from_fn(move || s.next_item().unwrap())
                .map(|i| format!("{i:?}"))
                .collect::<Vec<_>>()
        };
        let (fast, general) = (all(true), all(false));
        assert_eq!(fast.len(), 7010);
        assert_eq!(fast, general);
    }

    #[test]
    fn a_bad_line_is_reported_after_the_rows_before_it() {
        let p = std::env::temp_dir().join(format!("hoppin-json-u-{}.jsonl", std::process::id()));
        let mut bytes = "{\"a\": 1}\n".repeat(6000).into_bytes();
        bytes.extend(b"{\"a\": \"\xff\"}\n{\"a\": 2}\n");
        std::fs::write(&p, bytes).unwrap();
        let mut s = JsonSource::open(&p, None, None, &[], &Explode::default()).unwrap();
        for i in 0..6000 {
            assert!(s.next_item().unwrap().is_some(), "row {i}");
        }
        let e = s.next_item().unwrap_err().to_string();
        assert!(e.contains("line 6001") && e.contains("UTF-8"), "{e}");
    }

    fn explode_read(text: &str, explode: Explode) -> Result<(Schema, Vec<Row>), String> {
        let dir = std::env::temp_dir().join(format!("hoppin-json-x-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{}-{}.json", text.len(), explode.paths.join("_")));
        std::fs::write(&p, text).unwrap();
        let mut s = JsonSource::open(&p, None, None, &[], &explode)?;
        let mut rows = Vec::new();
        while let Some(i) = s.next_item().unwrap() {
            let Item::Row(r) = i else { panic!("{i:?}") };
            rows.push(r);
        }
        Ok((s.schema().clone(), rows))
    }

    #[test]
    fn explode_arrays() {
        let orders = r#"[
            {"id": 1, "customer": {"name": "山田"}, "lines": [{"sku": "A", "qty": 2, "tags": ["x", "y"]}, {"sku": "B", "qty": 1, "tags": []}]},
            {"id": 2, "customer": {"name": "李"}, "lines": []},
            {"id": 3, "customer": {"name": "Kim"}, "lines": {"sku": "C", "qty": 5}}
        ]"#;
        let (schema, rows) = explode_read(
            orders,
            Explode {
                paths: vec!["lines".into()],
                index: vec!["line_no".into()],
                keep_empty: true,
            },
        )
        .unwrap();
        let names: Vec<&str> = schema.names().collect();
        assert_eq!(
            names,
            [
                "id",
                "customer.name",
                "line_no",
                "lines.sku",
                "lines.qty",
                "lines.tags"
            ]
        );
        let v = |r: &Row| {
            r.values
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("|")
        };
        assert_eq!(
            rows.iter().map(v).collect::<Vec<_>>(),
            [
                "1|山田|1|A|2|[\"x\",\"y\"]",
                "1|山田|2|B|1|[]",
                "2|李||||",
                "3|Kim|1|C|5|",
            ]
        );
        assert_eq!(rows[1].row, 1, "the record's position");

        // Two levels; empty arrays dropped.
        let (schema, rows) = explode_read(
            orders,
            Explode {
                paths: vec!["lines".into(), "lines.tags".into()],
                index: vec![],
                keep_empty: false,
            },
        )
        .unwrap();
        assert_eq!(
            schema.names().collect::<Vec<_>>(),
            [
                "id",
                "customer.name",
                "lines.sku",
                "lines.qty",
                "lines.tags"
            ]
        );
        assert_eq!(
            rows.iter().map(v).collect::<Vec<_>>(),
            ["1|山田|A|2|x", "1|山田|A|2|y"]
        );

        let e = explode_read(
            orders,
            Explode {
                paths: vec!["line".into()],
                ..Explode::default()
            },
        )
        .unwrap_err();
        assert!(e.contains("did you mean `lines`"), "{e}");
        let e = Explode {
            paths: vec!["$.lines[*]".into()],
            ..Explode::default()
        }
        .check()
        .unwrap_err();
        assert!(e.contains("explode = \"lines\""), "{e}");
    }

    #[test]
    fn json_explode_step() {
        use crate::transform::{Outcome, Transform};
        let input = Schema::new(vec![
            Field::new("id", DataType::Integer),
            Field::new("doc", DataType::String),
            Field::new("note", DataType::String),
        ]);
        let row = |doc: Value| Row {
            row: 1,
            values: vec![Value::Int(7), doc, Value::Text("n".into())],
        };
        let mut x = JsonExplode::new(
            "doc".into(),
            Some("$.data.items[*]"),
            &[
                ("sku".into(), "sku".into()),
                ("品名".into(), "$[*].product.name".into()),
            ],
            Some("line_no".into()),
            true,
            false,
        )
        .unwrap();
        let out = x.output_schema(&input).unwrap();
        assert_eq!(
            out.names().collect::<Vec<_>>(),
            ["id", "line_no", "sku", "品名", "note"]
        );
        let doc = r#"{"data":{"items":[{"sku":"A","product":{"name":"りんご"}},{"sku":2}]}}"#;
        let Outcome::Many(rows) = x.apply(row(Value::Text(doc.into()))).unwrap() else {
            panic!()
        };
        let texts: Vec<String> = rows
            .iter()
            .map(|r| {
                r.values
                    .iter()
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
                    .join("|")
            })
            .collect();
        assert_eq!(texts, ["7|1|A|りんご|n", "7|2|2||n"]);
        let Outcome::Keep(r) = x.apply(row(Value::Text("{\"data\":{}}".into()))).unwrap() else {
            panic!()
        };
        assert_eq!(r.values[1], Value::Null);
        assert!(matches!(
            x.apply(row(Value::Text("{oops".into()))).unwrap(),
            Outcome::Reject { .. }
        ));

        // No fields: the element replaces the column; empty arrays dropped.
        let mut x = JsonExplode::new("doc".into(), None, &[], None, false, false).unwrap();
        x.output_schema(&input).unwrap();
        let Outcome::Many(rows) = x
            .apply(row(Value::Text(r#"["a", {"b": 1}]"#.into())))
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(rows[0].values[1], Value::Text("a".into()));
        assert_eq!(rows[1].values[1], Value::Text("{\"b\":1}".into()));
        assert!(matches!(
            x.apply(row(Value::Text("[]".into()))).unwrap(),
            Outcome::Skip
        ));

        let mut x = JsonExplode::new("dco".into(), None, &[], None, true, false).unwrap();
        let e = x.output_schema(&input).err().unwrap();
        assert!(e.message.contains("doc"), "{}", e.message);

        let mut x = JsonExplode::new(
            "doc".into(),
            None,
            &[("v".into(), "$[*].v".into())],
            None,
            true,
            true,
        )
        .unwrap();
        assert_eq!(
            x.output_schema(&input).unwrap().names().collect::<Vec<_>>(),
            ["id", "doc", "v", "note"]
        );
        assert!(JsonExplode::new("doc".into(), None, &[], None, true, true).is_err());
    }

    #[test]
    fn helpful_errors() {
        let dir = std::env::temp_dir().join(format!("hoppin-json-e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("doc.json");
        std::fs::write(&p, "{\"data\":{\"items\":[]}}").unwrap();
        let e = JsonSource::open(&p, None, Some("data.itms"), &[], &Explode::default())
            .err()
            .unwrap();
        assert!(e.contains("did you mean `items`"), "{e}");
        let e = JsonSource::open(&p, Some(JsonFormat::Array), None, &[], &Explode::default())
            .err()
            .unwrap();
        assert!(e.contains("path = \"data.items\""), "{e}");
    }

    #[test]
    fn hop_yaml_wildcards_and_multiple_list_documents() {
        let input = "title: fixed\ntables:\n  - {name: alpha, id: 1}\n  - {name: beta, id: 2}\n";
        let paths = ["title", "$.tables[*].name", "$.tables[*].id"].map(str::to_string);
        let rows = hop_yaml_items(input, None, &paths).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["title"], "fixed");
        assert_eq!(rows[1]["$.tables[*].name"], "beta");
        assert_eq!(rows[1]["$.tables[*].id"], 2);
        let missing = "tables: [{id: 1}, {id: 2, name: beta}]";
        let rows = hop_yaml_items(missing, None, &paths[1..]).unwrap();
        assert!(rows[0]["$.tables[*].name"].is_null());
        assert_eq!(rows[1]["$.tables[*].name"], "beta");
        let input = "- {name: Anna}\n- {name: Ben}\n---\n- {name: Chris}\n- {name: Dana}\n";
        let rows = hop_yaml_items(input, None, &["$[*].name".into()]).unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| r["$[*].name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["Anna", "Ben", "Chris", "Dana"]
        );
        assert!(hop_yaml_path("$.tables[?(@.name)].name").is_err());
        assert!(hop_yaml_path("$.tables..name").is_err());
        assert!(hop_yaml_path("$.tables.").is_err());
    }

    #[test]
    fn yaml_fields_preserves_input_and_aligns_lists() {
        use crate::transform::{Outcome, Transform};
        let mut parser = YamlFields::new(
            "yaml".into(),
            vec![
                ("name".into(), "$.name".into()),
                ("tag".into(), "tag".into()),
            ],
        )
        .unwrap();
        let input = Schema::new(vec![
            Field::new("id", DataType::Integer),
            Field::new("yaml", DataType::String),
            Field::new("tail", DataType::String),
        ]);
        let output = parser.output_schema(&input).unwrap();
        assert_eq!(
            output.names().collect::<Vec<_>>(),
            ["id", "yaml", "tail", "name", "tag"]
        );
        let original = Row {
            row: 9,
            values: vec![
                Value::Int(1),
                Value::Text("name: Tokyo\ntag: [one, two]".into()),
                Value::Text("kept".into()),
            ],
        };
        let Outcome::Many(rows) = parser.apply(original.clone()).unwrap() else {
            panic!("expected rows")
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(&rows[0].values[..3], &original.values);
        assert_eq!(
            rows[0].values[3..],
            [Value::Text("Tokyo".into()), Value::Text("one".into())]
        );
        assert_eq!(
            rows[1].values[3..],
            [Value::Text("Tokyo".into()), Value::Text("two".into())]
        );
        let bad = Row {
            row: 10,
            values: vec![Value::Int(2), Value::Text("x: [".into()), Value::Null],
        };
        assert!(matches!(parser.apply(bad).unwrap(), Outcome::Reject { .. }));
        assert!(
            YamlFields::new(
                "yaml".into(),
                vec![("x".into(), "$.items[?(@.x)].x".into())]
            )
            .is_err()
        );
        let mut wildcard =
            YamlFields::new("yaml".into(), vec![("n".into(), "$.items[*].name".into())]).unwrap();
        wildcard.output_schema(&input).unwrap();
        let row = Row {
            row: 12,
            values: vec![
                Value::Int(3),
                Value::Text("items: [{name: A}, {name: B}]".into()),
                Value::Text("keep".into()),
            ],
        };
        let Outcome::Many(rows) = wildcard.apply(row).unwrap() else {
            panic!("expected rows")
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].values[3], Value::Text("B".into()));
        let mut duplicate =
            YamlFields::new("yaml".into(), vec![("id".into(), "id".into())]).unwrap();
        assert!(duplicate.output_schema(&input).is_err());
    }

    #[test]
    fn hop_yaml_aligns_lists_and_renders_maps_without_changing_yaml_mode() {
        let text = "name: A\na: [one, two, three]\nb: [xx, yy]\nempty: []\ninfo: {first: 1, nested: {second: 2}}\n";
        let columns = ["name", "a", "b", "empty", "info"].map(str::to_string);
        let rows = hop_yaml_items(text, None, &columns).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["a"], "one");
        assert_eq!(rows[1]["b"], "yy");
        assert!(rows[2]["b"].is_null());
        assert!(rows[0]["empty"].is_null());
        assert_eq!(rows[2]["name"], "A");
        assert_eq!(rows[0]["info"], "{first:  1,nested:  {second:  2}}");
        let standard = yaml_items(text, None, &columns).unwrap();
        assert_eq!(standard.len(), 1);
        assert!(standard[0]["a"].is_array());
        assert!(hop_yaml_items(text, None, &[]).is_err());
        assert!(
            hop_yaml_items("info: {nested: [x, y]}", None, &["info".into()])
                .unwrap_err()
                .contains("nested list")
        );
    }

    #[test]
    fn hop_yaml_handles_nested_path_and_multiple_documents() {
        let columns = ["name".to_string(), "values".to_string()];
        let rows = hop_yaml_items(
            "---\nname: a\nvalues: [1, 2]\n---\nname: b\nvalues: [3]\n",
            None,
            &columns,
        )
        .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1]["values"], 2);
        assert_eq!(rows[2]["name"], "b");
        let rows = hop_yaml_items(
            "items:\n  - name: first\n    values: [1, 2]\n  - name: second\n    values: [3]\n",
            Some("items"),
            &columns,
        )
        .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2]["name"], "second");
    }

    #[test]
    fn yaml_block_at_the_end_without_a_line_break() {
        let rows = yaml_items("a: 1\nq: |\n  SELECT 1", None, &[]).unwrap();
        assert_eq!(rows[0]["q"], "SELECT 1");
        let rows = yaml_items("a: 1\nq: |\n  SELECT 1\n", None, &[]).unwrap();
        assert_eq!(rows[0]["q"], "SELECT 1\n");
        let rows = yaml_items("q: |\n  x\n  y\nb: z", None, &[]).unwrap();
        assert_eq!(rows[0]["q"], "x\ny\n");
    }
}
