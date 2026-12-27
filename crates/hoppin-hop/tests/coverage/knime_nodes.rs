//! KNIME nodes converted one at a time: a table created in the workflow, the
//! node under test, and a table view.

use std::collections::HashMap;

use hoppin_hop::knime;

fn entry(key: &str, value: &str) -> String {
    let value = value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(r#"<entry key="{key}" type="xstring" value="{value}"/>"#)
}

fn config(key: &str, inner: &[String]) -> String {
    format!(r#"<config key="{key}">{}</config>"#, inner.concat())
}

fn array(key: &str, values: &[&str]) -> String {
    let mut inner = vec![entry("array-size", &values.len().to_string())];
    for (i, v) in values.iter().enumerate() {
        inner.push(entry(&i.to_string(), v));
    }
    config(key, &inner)
}

fn settings(factory: &str, model: &[String]) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><config xmlns="http://www.knime.org/2008/09/XMLConfig" key="settings.xml">{}{}</config>"#,
        entry("factory", &format!("org.knime.{factory}")),
        config("model", model)
    )
}

/// Columns `region` (text), `qty` (integer) and `price` (double).
fn creator() -> String {
    let column = |i: usize, name: &str, class: &str| {
        config(
            &i.to_string(),
            &[
                entry("ColumnName", name),
                config("ColumnClass", &[entry("cell_class", class)]),
            ],
        )
    };
    settings(
        "TableCreator2NodeFactory",
        &[
            config(
                "columnProperties",
                &[
                    column(0, "region", "StringCell"),
                    column(1, "qty", "IntCell"),
                    column(2, "price", "DoubleCell"),
                ],
            ),
            array("rowIndices", &["0", "0", "0", "1"]),
            array("columnIndices", &["0", "1", "2", "0"]),
            array("values", &["east", "2", "1.5", "west"]),
        ],
    )
}

fn node(id: usize, folder: &str) -> String {
    config(
        &format!("node_{id}"),
        &[
            entry("id", &id.to_string()),
            entry("node_settings_file", &format!("{folder}/settings.xml")),
        ],
    )
}

fn link(i: usize, from: usize, to: usize, to_port: usize) -> String {
    config(
        &format!("connection_{i}"),
        &[
            entry("sourceID", &from.to_string()),
            entry("destID", &to.to_string()),
            entry("sourcePort", "1"),
            entry("destPort", &to_port.to_string()),
        ],
    )
}

fn workflow(files: &[(&str, String)], links: &[(usize, usize, usize)]) -> HashMap<String, String> {
    let nodes: Vec<String> = files
        .iter()
        .enumerate()
        .map(|(i, (folder, _))| node(i + 1, folder))
        .collect();
    let connections: Vec<String> = links
        .iter()
        .enumerate()
        .map(|(i, (a, b, p))| link(i, *a, *b, *p))
        .collect();
    let mut all = HashMap::new();
    all.insert(
        "workflow.knime".to_string(),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><config xmlns="http://www.knime.org/2008/09/XMLConfig" key="workflow.knime">{}{}</config>"#,
            config("nodes", &nodes),
            config("connections", &connections)
        ),
    );
    for (folder, content) in files {
        all.insert(format!("{folder}/settings.xml"), content.clone());
    }
    all
}

fn convert(files: &HashMap<String, String>) -> Result<(String, Vec<String>), String> {
    let read = |p: &str| {
        files
            .get(p)
            .map(|s| s.as_bytes().to_vec())
            .ok_or_else(|| format!("no file {p}"))
    };
    knime::convert(&read, "test").map(|w| (w.pipeline, w.notes))
}

/// `creator -> factory`.
fn one(factory: &str, model: &[String]) -> Result<(String, Vec<String>), String> {
    let files = [
        ("Creator (#1)", creator()),
        ("Node (#2)", settings(factory, model)),
    ];
    convert(&workflow(&files, &[(1, 2, 1)]))
}

fn ok(factory: &str, model: &[String]) -> String {
    match one(factory, model) {
        Ok((pipeline, _)) => pipeline,
        Err(e) => panic!("{factory}: {e}"),
    }
}

fn refused(factory: &str, model: &[String], part: &str) {
    let error = one(factory, model).expect_err(factory);
    assert!(error.contains(part), "{factory}: {error}");
}

#[test]
fn a_table_view_logs_the_rows() {
    let p = ok("TableViewNodeFactory", &[]);
    assert!(p.contains("data-grid") && p.contains("\"log\""), "{p}");
}

fn column_filter(option: &str, included: &[&str], excluded: &[&str]) -> Vec<String> {
    vec![config(
        "column-filter",
        &[
            entry("filter-type", "STANDARD"),
            entry("enforce_option", option),
            array("included_names", included),
            array("excluded_names", excluded),
        ],
    )]
}

#[test]
fn column_filters_select_or_remove() {
    let f = "DataColumnSpecFilterNodeFactory";
    let p = ok(f, &column_filter("EnforceInclusion", &["qty"], &[]));
    assert!(p.contains("\"select\""), "{p}");
    let p = ok(f, &column_filter("EnforceExclusion", &[], &["qty"]));
    assert!(p.contains("\"remove\""), "{p}");
    ok(f, &column_filter("EnforceInclusion", &[], &[]));
    refused(f, &[], "no filter");
    refused(
        f,
        &[config("column-filter", &[entry("filter-type", "Pattern")])],
        "pattern",
    );
}

fn predicate(column: &str, operator: &str, value: &str) -> String {
    config(
        "0",
        &[
            config("columnV2", &[entry("regularChoice", column)]),
            entry("operator", operator),
            config("filterValueParameters", &[entry("value", value)]),
        ],
    )
}

fn row_filter(criteria: &str, output: &str, predicate_xml: String) -> Vec<String> {
    vec![
        entry("matchCriteria", criteria),
        config("predicates", &[predicate_xml]),
        entry("outputMode", output),
    ]
}

#[test]
fn row_filters_of_the_current_form() {
    let f = "RowFilterNodeFactory";
    for operator in [
        "EQ",
        "NEQ",
        "NEQ_MISS",
        "GT",
        "GTE",
        "LT",
        "LTE",
        "IS_MISSING",
        "IS_NOT_MISSING",
    ] {
        ok(
            f,
            &row_filter("AND", "MATCHING", predicate("qty", operator, "1")),
        );
    }
    ok(
        f,
        &row_filter("OR", "NON_MATCHING", predicate("region", "EQ", "it's")),
    );
    refused(
        f,
        &row_filter("XOR", "MATCHING", predicate("qty", "EQ", "1")),
        "XOR",
    );
    refused(
        f,
        &row_filter("AND", "MATCHING", predicate("qty", "LIKE", "1")),
        "LIKE",
    );
    refused(
        f,
        &row_filter("AND", "MATCHING", predicate("qty", "EQ", "one")),
        "not a number",
    );
    refused(
        f,
        &row_filter("AND", "MATCHING", predicate("none", "EQ", "1")),
        "not known",
    );
    refused(f, &[], "no conditions");
    refused(f, &[config("predicates", &[])], "no conditions");
    refused(f, &[config("predicates", &[config("0", &[])])], "row");
    refused(
        f,
        &[config(
            "predicates",
            &[config(
                "0",
                &[
                    config("column", &[entry("selected", "qty")]),
                    entry("operator", "EQ"),
                ],
            )],
        )],
        "no value",
    );
}

fn old_filter(kind: &str, column: &str, extra: &[String]) -> Vec<String> {
    let mut inner = vec![
        entry("RowFilter_TypeID", kind),
        entry("ColumnName", column),
        entry("include", "true"),
    ];
    inner.extend_from_slice(extra);
    vec![config("rowFilter", &inner)]
}

#[test]
fn row_filters_of_the_old_form() {
    let f = "RowFilterNodeFactory";
    ok(f, &old_filter("MissingVal_RowFilter", "qty", &[]));
    let text = [entry("CaseSensitive", "true"), entry("Pattern", "east")];
    ok(f, &old_filter("StringComp_RowFilter", "region", &text));
    refused(
        f,
        &old_filter(
            "StringComp_RowFilter",
            "region",
            &[entry("hasWildCards", "true")],
        ),
        "wildcard",
    );
    refused(
        f,
        &old_filter("StringComp_RowFilter", "region", &[]),
        "letter case",
    );
    let bound = |key: &str, v: &str| config(key, &[config("cell", &[entry("value", v)])]);
    let both = [bound("lowerBound", "1"), bound("upperBound", "5")];
    ok(f, &old_filter("RangeVal_RowFilter", "qty", &both));
    refused(
        f,
        &old_filter("RangeVal_RowFilter", "qty", &[]),
        "no bounds",
    );
    refused(
        f,
        &old_filter("RowID_RowFilter", "qty", &[]),
        "RowID_RowFilter",
    );
}

fn group(method: &str, missing: &str, policy: &str) -> Vec<String> {
    vec![
        config("grouByColumns", &[array("InclList", &["region"])]),
        config(
            "aggregationColumn",
            &[
                array("columnNames", &["qty"]),
                array("aggregationMethod", &[method]),
                array("inclMissingVals", &[missing]),
            ],
        ),
        entry("columnNamePolicy", policy),
        entry("valueDelimiter", ";"),
    ]
}

#[test]
fn group_by_has_the_methods_knime_has() {
    let f = "GroupByNodeFactory";
    for method in [
        "Sum",
        "Mean",
        "Minimum",
        "Maximum",
        "Count",
        "Unique count",
        "Standard deviation",
        "First",
        "Last",
        "Concatenate",
    ] {
        for missing in ["true", "false"] {
            ok(f, &group(method, missing, "Keep original name(s)"));
        }
    }
    let p = ok(
        f,
        &group("Min", "false", "Column name (aggregation method)"),
    );
    assert!(p.contains("qty (Min*)"), "{p}");
    refused(f, &group("Median", "false", ""), "Median");
    // No aggregation: the distinct groups.
    let p = ok(
        f,
        &[config("grouByColumns", &[array("InclList", &["region"])])],
    );
    assert!(p.contains("\"unique\""), "{p}");
    refused(
        f,
        &[config(
            "aggregationColumn",
            &[array("columnNames", &["qty"])],
        )],
        "pattern",
    );
    refused(
        f,
        &[config(
            "patternAggregators",
            &[entry("a", "1"), entry("b", "2")],
        )],
        "pattern",
    );
}

#[test]
fn sorting_both_ways() {
    let f = "SorterNodeFactory";
    let current = |order: &str| {
        vec![config(
            "sortingCriteria",
            &[config(
                "0",
                &[
                    config("column", &[entry("selected", "qty")]),
                    entry("sortingOrder", order),
                ],
            )],
        )]
    };
    assert!(ok(f, &current("DESCENDING")).contains("qty desc"));
    ok(f, &current("ASCENDING"));
    let old = vec![
        array("incllist", &["qty", "region"]),
        config("sortOrder", &[entry("0", "false"), entry("1", "true")]),
    ];
    assert!(ok(f, &old).contains("qty desc"));
    refused(f, &[], "no sort columns");
    refused(f, &[config("sortingCriteria", &[])], "nothing");
    refused(
        f,
        &[config("sortingCriteria", &[config("0", &[])])],
        "row ID",
    );
}

#[test]
fn renaming_columns() {
    let f = "RenameNodeFactory";
    let renamings = |old: &str, new: &str| {
        vec![config(
            "renamings",
            &[config("0", &[entry("oldName", old), entry("newName", new)])],
        )]
    };
    assert!(ok(f, &renamings("qty", "amount")).contains("\"rename\""));
    ok(f, &renamings("qty", "qty"));
    let old_form = |new: &str, ty: &str| {
        vec![config(
            "all_columns",
            &[config(
                "0",
                &[
                    entry("old_column_name", "qty"),
                    entry("new_column_name", new),
                    entry("new_column_type", ty),
                ],
            )],
        )]
    };
    ok(f, &old_form("amount", "0"));
    refused(f, &old_form("amount", "1"), "type");
    refused(f, &[config("all_columns", &[config("0", &[])])], "no name");
}

#[test]
fn removing_duplicates() {
    let f = "DuplicateRowFilterNodeFactory";
    let model = |remove: &str, columns: &[&str]| {
        vec![
            entry("remove_duplicates", remove),
            entry("row_selection", "FIRST"),
            config("group_cols", &[array("included_names", columns)]),
        ]
    };
    assert!(ok(f, &model("true", &["region"])).contains("\"unique\""));
    refused(f, &model("false", &["region"]), "first duplicate");
    refused(f, &model("true", &[]), "no column");
}

fn new_column(name: &str, class: &str, value: &str, mode: &str) -> Vec<String> {
    vec![config(
        "newColumnSettings",
        &[config(
            "0",
            &[
                entry("replaceOrAppend", mode),
                entry("customOrMissingValue", "CUSTOM"),
                entry("columnNameToAppend", name),
                config("customValueParameters", &[entry("value", value)]),
                config("type", &[entry("cell_class", class)]),
            ],
        )],
    )]
}

#[test]
fn constant_columns() {
    let f = "ConstantValueColumnNodeFactory";
    for (class, value) in [
        ("StringCell", "x"),
        ("IntCell", "3"),
        ("DoubleCell", "2.50"),
    ] {
        ok(f, &new_column("c", class, value, "APPEND"));
    }
    refused(
        f,
        &new_column("c", "DoubleCell", "x", "APPEND"),
        "not a number",
    );
    refused(f, &new_column("c", "BooleanCell", "true", "APPEND"), "type");
    refused(f, &new_column("c", "IntCell", "1", "REPLACE"), "replacing");
    let old = [
        entry("new-column-name", "c"),
        entry("column-value", "7"),
        entry("column-type", "IntCell"),
    ];
    ok(f, &old);
    refused(f, &[entry("append-or-replace", "REPLACE")], "replacing");
    refused(f, &[], "no name");
}

#[test]
fn math_formulas() {
    let f = "JEPNodeFactory";
    let model = |e: &str| vec![entry("expression", e), entry("replaced_column", "r")];
    for e in [
        "$qty$ + $price$ * 2",
        "abs($qty$) + floor($price$) + ceil($price$)",
        "mod($qty$, 2) + pow($qty$, 2)",
        "$qty$ > 1",
        "if($qty$ >= 1 && $price$ <= 2 || $qty$ != 3, 1, 0)",
        "$qty$ == 2",
    ] {
        ok(f, &model(e));
    }
    refused(f, &model("sin($qty$)"), "functions");
    refused(f, &model("$qty$ + $"), "read");
    refused(f, &model("round($price$, 1)"), "rounding");
    refused(f, &model("abs $qty$"), "functions");
    refused(f, &[entry("expression", "1")], "no name");
    refused(f, &[], "no expression");
    let mut to_int = model("$qty$");
    to_int.push(entry("convert_to_int", "true"));
    refused(f, &to_int, "integer");
}

#[test]
fn text_formulas() {
    let f = "StringManipulationNodeFactory";
    let model = |e: &str| vec![entry("expression", e), entry("replaced_column", "region")];
    for e in [
        "upperCase($region$)",
        "lowerCase(strip($region$))",
        "replace($region$, \"a\", \"b\")",
        "substr($region$, 1)",
        "substr($region$, 1, 2)",
        "join($region$, \"-\", $region$)",
        "join(\"a\", \"b\")",
        "$region$",
        "\"it's\"",
    ] {
        ok(f, &model(e));
    }
    refused(f, &model("reverse($region$)"), "reverse");
    refused(f, &model("upperCase($region$) x"), "not converted");
    refused(f, &model("substr($region$, \"a\")"), "not converted");
    refused(f, &model("\"a\\n\""), "not converted");
    refused(f, &model("upperCase($region$"), "not converted");
}

#[test]
fn rule_engines_and_rule_filters() {
    let engine = "RuleEngineNodeFactory";
    let model = |rules: &[&str]| vec![array("rules", rules), entry("new-column-name", "r")];
    ok(
        engine,
        &model(&["// c", "$qty$ > 1 => \"big\"", "TRUE => \"small\""]),
    );
    ok(
        engine,
        &model(&["NOT MISSING $qty$ AND ($qty$ < 3 OR $price$ >= 1) => 1"]),
    );
    ok(engine, &model(&["$region$ = \"a\" => 1.5"]));
    ok(engine, &model(&["TRUE => FALSE"]));
    ok(engine, &model(&["TRUE => $qty$"]));
    refused(engine, &model(&[]), "no rules");
    refused(
        engine,
        &model(&["TRUE => 1", "TRUE => \"a\""]),
        "different types",
    );
    refused(
        engine,
        &model(&["$qty$ = \"a\" => 1"]),
        "different or unknown",
    );
    refused(engine, &model(&["$qty$ > 1"]), "not converted");
    refused(engine, &[array("rules", &["TRUE => 1"])], "no name");
    let mut replace = vec![
        array("rules", &["TRUE => \"x\""]),
        entry("append-column", "false"),
        entry("replace-column-name", "region"),
    ];
    ok(engine, &replace);
    replace.pop();
    refused(engine, &replace, "no name");

    let filter = "RuleEngineFilterNodeFactory";
    ok(filter, &[array("rules", &["$qty$ > 1 => TRUE"])]);
    ok(
        filter,
        &[
            array("rules", &["$qty$ > 1 => TRUE"]),
            entry("include", "false"),
        ],
    );
    refused(filter, &[array("rules", &["TRUE => 1"])], "TRUE or FALSE");
}

#[test]
fn reordering_and_converting_types() {
    let p = ok(
        "ColumnResorterNodeFactory",
        &[array(
            "ColumnOrder",
            &["price", "<any unknown new column>", "region"],
        )],
    );
    assert!(p.contains("\"select\""), "{p}");
    ok(
        "ColumnResorterNodeFactory",
        &[array("ColumnOrder", &["price"])],
    );
    let include = |names: &[&str]| {
        config(
            "include",
            &[
                entry("filter-type", "STANDARD"),
                entry("enforce_option", "EnforceInclusion"),
                array("included_names", names),
            ],
        )
    };
    let n2s = "NumberToString2NodeFactory";
    ok(n2s, &[include(&["qty", "price"])]);
    ok(n2s, &[include(&[])]);
    refused(n2s, &[], "column choice");
    refused(
        n2s,
        &[config("include", &[entry("filter-type", "Pattern")])],
        "pattern",
    );
    let s2n = "StringToNumber2NodeFactory";
    let target = |class: &str| config("parse_type", &[entry("cell_class", class)]);
    for class in ["IntCell", "DoubleCell"] {
        ok(s2n, &[include(&["region"]), target(class)]);
        ok(
            s2n,
            &[
                include(&["region"]),
                target(class),
                entry("fail_on_error", "true"),
            ],
        );
    }
    refused(s2n, &[include(&["region"])], "target type");
    refused(
        s2n,
        &[include(&["region"]), target("StringCell")],
        "target type",
    );
    refused(s2n, &[entry("decimal_separator", ",")], "number symbols");
}

#[test]
fn what_is_not_converted_and_drafts() {
    refused("SomethingElseNodeFactory", &[], "not converted");
    let files = [
        ("Creator (#1)", creator()),
        ("Other (#2)", settings("SomethingElseNodeFactory", &[])),
        ("Log (#3)", settings("TableViewNodeFactory", &[])),
    ];
    let files = workflow(&files, &[(1, 2, 1), (2, 3, 1)]);
    assert!(convert(&files).is_err());
    let read = |p: &str| {
        files
            .get(p)
            .map(|s| s.as_bytes().to_vec())
            .ok_or_else(|| format!("no file {p}"))
    };
    let draft = knime::convert_draft(&read, "draft").unwrap();
    assert!(draft.pipeline.contains("todo"), "{}", draft.pipeline);
    let types = knime::inventory(&read).unwrap();
    assert_eq!(types.len(), 3);
    assert!(convert(&workflow(&[], &[])).is_err());
}

fn chooser(key: &str, file: &str, system: &str, specifier: &str) -> String {
    config(
        key,
        &[config(
            "path",
            &[
                entry("path", file),
                entry("file_system_type", system),
                entry("file_system_specifier", specifier),
            ],
        )],
    )
}

fn source(model: &[String], factory: &str) -> Result<(String, Vec<String>), String> {
    let files = [
        ("Reader (#1)", settings(factory, model)),
        ("Log (#2)", settings("TableViewNodeFactory", &[])),
    ];
    convert(&workflow(&files, &[(1, 2, 1)]))
}

fn spec_column(i: usize, name: &str, class: &str) -> String {
    config(
        &i.to_string(),
        &[
            entry("columnName", name),
            entry("columnRename", &format!("{name}2")),
            entry("includeInOutput", "true"),
            config("productionPath", &[entry("_producer_dst", class)]),
        ],
    )
}

fn spec_xml() -> String {
    config(
        "transformationParameters",
        &[config(
            "columnTransformation",
            &[
                spec_column(0, "a", "java.lang.Integer"),
                spec_column(1, "b", "java.lang.Double"),
                spec_column(2, "c", "java.lang.Boolean"),
                spec_column(3, "d", "java.lang.String"),
            ],
        )],
    )
}

fn csv(extra: &[(&str, &str)], system: &str) -> Vec<String> {
    let mut settings = vec![chooser(
        "file_selection",
        "in.csv",
        system,
        "knime.workflow",
    )];
    for (k, v) in extra {
        settings.push(entry(k, v));
    }
    vec![config("settings", &settings), spec_xml()]
}

#[test]
fn csv_readers() {
    let f = "CSVTableReaderNodeFactory";
    let base = [
        ("column_delimiter", "\\t"),
        ("has_column_header", "false"),
        ("skip_lines", "2"),
        ("charset", "UTF_8"),
    ];
    let (p, _) = source(&csv(&base, "RELATIVE"), f).unwrap();
    assert!(
        p.contains("skip-leading = 2") && p.contains("column_1"),
        "{p}"
    );
    let (_, notes) = source(&csv(&[("column_delimiter", ",")], "LOCAL"), f).unwrap();
    assert!(
        notes.iter().any(|n| n.contains("KNIME machine")),
        "{notes:?}"
    );
    for (extra, part) in [
        (vec![("column_delimiter", ";;")], "one character"),
        (vec![("column_delimiter", ",,")], "one character"),
        (vec![], "not set"),
        (
            vec![("column_delimiter", ","), ("has_row_id", "true")],
            "row IDs",
        ),
        (
            vec![("column_delimiter", ","), ("skip_data_rows", "1")],
            "skipping",
        ),
    ] {
        let error = source(&csv(&extra, "RELATIVE"), f).unwrap_err();
        assert!(error.contains(part), "{error}");
    }
    assert!(source(&[], f).unwrap_err().contains("no file"));
    assert!(
        source(&csv(&[], "CUSTOM_URL"), f)
            .unwrap_err()
            .contains("not converted")
    );
}

#[test]
fn excel_readers() {
    let f = "ExcelTableReaderNodeFactory";
    let model = |extra: &[(&str, &str)]| {
        let mut settings = vec![chooser(
            "file_selection",
            "in.xlsx",
            "RELATIVE",
            "knime.workflow.data",
        )];
        for (k, v) in extra {
            settings.push(entry(k, v));
        }
        vec![config("settings", &settings), spec_xml()]
    };
    let header = ("table_contains_column_names", "true");
    source(&model(&[header]), f).unwrap();
    let (p, _) = source(
        &model(&[header, ("sheet_selection", "NAME"), ("sheet_name", "S")]),
        f,
    )
    .unwrap();
    assert!(p.contains("data/in.xlsx"), "{p}");
    for (extra, part) in [
        (vec![], "header row"),
        (vec![header, ("sheet_area", "PARTIAL")], "part of a sheet"),
        (vec![header, ("sheet_selection", "INDEX")], "INDEX"),
    ] {
        let error = source(&model(&extra), f).unwrap_err();
        assert!(error.contains(part), "{error}");
    }
    assert!(source(&[], f).unwrap_err().contains("no settings"));
}

#[test]
fn csv_and_excel_writers() {
    let new = |extra: &[(&str, &str)]| {
        let mut settings = vec![chooser(
            "file_chooser_settings",
            "o.csv",
            "RELATIVE",
            "knime.workflow",
        )];
        for (k, v) in extra {
            settings.push(entry(k, v));
        }
        vec![config("settings", &settings)]
    };
    let f = "CSVWriter2NodeFactory";
    ok(f, &new(&[("column_delimiter", ";")]));
    ok(f, &new(&[("write_column_header", "true")]));
    refused(f, &new(&[("write_row_header", "true")]), "row IDs");
    refused(f, &new(&[("if_path_exists", "append")]), "appending");
    refused(f, &new(&[("column_delimiter", ";;")]), "one character");
    let old = "CSVWriterNodeFactory";
    ok(
        old,
        &[entry("filename", "knime://knime.workflow/out%20file.csv")],
    );
    ok(
        old,
        &[
            entry("filename", "file:/tmp/out.csv"),
            entry("writeColHeader", "true"),
        ],
    );
    refused(old, &[entry("filename", "http://x/out.csv")], "location");
    refused(old, &[], "no file");

    let excel = "ExcelTableWriterNodeFactory";
    let book = |file: &str, extra: &[String]| {
        let mut all = vec![
            chooser("file_selection", file, "RELATIVE", "knime.workflow"),
            entry("write_column_header", "true"),
        ];
        all.extend_from_slice(extra);
        all
    };
    ok(excel, &book("o.xlsx", &[]));
    refused(excel, &book("o.xls", &[]), ".xlsx");
    refused(
        excel,
        &book("o.xlsx", &[array("sheet_names", &["a", "b"])]),
        "several",
    );
    refused(
        excel,
        &book("o.xlsx", &[entry("write_row_key", "true")]),
        "row IDs",
    );
}

fn two(factory: &str, model: &[String]) -> Result<(String, Vec<String>), String> {
    let files = [
        ("Left (#1)", creator()),
        ("Right (#2)", creator()),
        ("Node (#3)", settings(factory, model)),
    ];
    convert(&workflow(&files, &[(1, 3, 1), (2, 3, 2)]))
}

#[test]
fn old_joiner() {
    let model = |mode: &str, extra: &[String]| {
        let mut all = vec![
            entry("joinMode", mode),
            array("leftTableJoinPredicate", &["region"]),
            array("rightTableJoinPredicate", &["region"]),
            entry("leftIncludeAll", "true"),
            entry("rightIncludeAll", "true"),
        ];
        all.extend_from_slice(extra);
        all
    };
    let f = "Joiner2NodeFactory";
    for mode in [
        "InnerJoin",
        "LeftOuterJoin",
        "RightOuterJoin",
        "FullOuterJoin",
    ] {
        two(f, &model(mode, &[])).unwrap();
    }
    two(
        f,
        &model(
            "InnerJoin",
            &[
                entry("duplicateHandling", "AppendSuffix"),
                entry("suffix", "_r"),
                entry("rmRightJoinCols", "true"),
            ],
        ),
    )
    .unwrap();
    two(
        f,
        &[
            entry("joinMode", "InnerJoin"),
            array("leftTableJoinPredicate", &["qty"]),
            array("rightTableJoinPredicate", &["qty"]),
            array("leftIncludeCols", &["qty"]),
            array("rightIncludeCols", &["price"]),
        ],
    )
    .unwrap();
    for (mode, extra, part) in [
        ("Other", vec![], "join mode"),
        (
            "InnerJoin",
            vec![entry("compositionMode", "MatchAny")],
            "any key",
        ),
        (
            "InnerJoin",
            vec![entry("rmLeftJoinCols", "true")],
            "left key",
        ),
    ] {
        let error = two(f, &model(mode, &extra)).unwrap_err();
        assert!(error.contains(part), "{error}");
    }
    assert!(
        two(f, &[entry("joinMode", "InnerJoin")])
            .unwrap_err()
            .contains("no join keys")
    );
    assert!(
        one(f, &model("InnerJoin", &[]))
            .unwrap_err()
            .contains("two inputs")
    );
}

#[test]
fn current_joiner() {
    let criteria = config(
        "matchingCriteria",
        &[config(
            "0",
            &[
                config("leftTableColumnV2", &[entry("regularChoice", "region")]),
                entry("rightTableColumn", "region"),
            ],
        )],
    );
    let model = |m: bool, l: bool, r: bool, extra: &[String]| {
        let flag = |b: bool| if b { "true" } else { "false" };
        let mut all = vec![
            criteria.clone(),
            entry("includeMatchesInOutput", flag(m)),
            entry("includeLeftUnmatchedInOutput", flag(l)),
            entry("includeRightUnmatchedInOutput", flag(r)),
        ];
        all.extend_from_slice(extra);
        all
    };
    let f = "Joiner3NodeFactory";
    for (m, l, r) in [
        (true, false, false),
        (true, true, false),
        (true, false, true),
        (true, true, true),
    ] {
        two(f, &model(m, l, r, &[])).unwrap();
    }
    let filter = config(
        "leftColumnSelectionConfigV2",
        &[config(
            "manualFilter",
            &[
                array("manuallySelected", &["region"]),
                array("manuallyDeselected", &["qty"]),
                entry("includeUnknownColumns", "true"),
            ],
        )],
    );
    two(
        f,
        &model(
            true,
            false,
            false,
            &[
                filter,
                entry("mergeJoinColumns", "true"),
                entry("duplicateHandling", "APPEND_SUFFIX"),
                entry("suffix", "_r"),
            ],
        ),
    )
    .unwrap();
    for (args, extra, part) in [
        ((false, true, false), vec![], "without matching"),
        (
            (true, false, false),
            vec![entry("compositionMode", "MATCH_ANY")],
            "any key",
        ),
        (
            (true, false, false),
            vec![entry("outputUnmatchedRowsToSeparatePorts", "true")],
            "separate",
        ),
        (
            (true, false, true),
            vec![entry("mergeJoinColumns", "true")],
            "merged key",
        ),
    ] {
        let error = two(f, &model(args.0, args.1, args.2, &extra)).unwrap_err();
        assert!(error.contains(part), "{error}");
    }
    let row_id = config("matchingCriteria", &[config("0", &[])]);
    assert!(two(f, &[row_id]).unwrap_err().contains("row IDs"));
}

#[test]
fn appending_rows() {
    let f = "AppendedRowsNodeFactory";
    two(f, &[entry("intersection_of_columns", "true")]).unwrap();
    two(f, &[entry("intersection_of_columns", "false")]).unwrap();
    assert!(one(f, &[]).unwrap_err().contains("two inputs"));
}
