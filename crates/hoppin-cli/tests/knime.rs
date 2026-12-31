//! `hoppin knime` on a workflow written for these tests.

use std::path::{Path, PathBuf};
use std::process::Command;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-knime-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn hoppin(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text)
}

fn entry(key: &str, value: &str) -> String {
    let value = value.replace('"', "&quot;");
    format!(r#"<entry key="{key}" type="xstring" value="{value}"/>"#)
}

fn config(key: &str, inner: &[String]) -> String {
    format!(r#"<config key="{key}">{}</config>"#, inner.concat())
}

fn array(key: &str, values: &[&str]) -> String {
    let mut inner = vec![entry("array-size", &values.len().to_string())];
    inner.extend(
        values
            .iter()
            .enumerate()
            .map(|(i, v)| entry(&i.to_string(), v)),
    );
    config(key, &inner)
}

fn chooser(file: &str) -> String {
    config(
        "path",
        &[
            entry("path", file),
            entry("file_system_type", "RELATIVE"),
            entry("file_system_specifier", "knime.workflow"),
        ],
    )
}

fn column(i: usize, name: &str, class: &str) -> String {
    config(
        &i.to_string(),
        &[
            entry("columnName", name),
            entry("columnRename", name),
            entry("includeInOutput", "true"),
            config("productionPath", &[entry("_producer_dst", class)]),
        ],
    )
}

fn workflow(dir: &Path, grouping: &str) {
    let reader = vec![config(
        "settings",
        &[
            config("file_selection", &[chooser("sales.csv")]),
            entry("column_delimiter", ","),
            entry("has_column_header", "true"),
        ],
    )];
    let mut reader = reader;
    reader.push(config(
        "transformationParameters",
        &[config(
            "columnTransformation",
            &[
                column(0, "region", "java.lang.String"),
                column(1, "qty", "java.lang.Integer"),
            ],
        )],
    ));
    let filter = vec![
        entry("matchCriteria", "AND"),
        config(
            "predicates",
            &[config(
                "0",
                &[
                    config("columnV2", &[entry("regularChoice", "qty")]),
                    entry("operator", "GT"),
                    config("filterValueParameters", &[entry("value", "1")]),
                ],
            )],
        ),
        entry("outputMode", "MATCHING"),
    ];
    let group = vec![
        config("grouByColumns", &[array("InclList", &["region"])]),
        config(
            "aggregationColumn",
            &[
                array("columnNames", &["qty"]),
                array("aggregationMethod", &[grouping]),
                array("inclMissingVals", &["false"]),
            ],
        ),
        entry("columnNamePolicy", "Aggregation method (column name)"),
    ];
    let writer = vec![config(
        "settings",
        &[
            config("file_chooser_settings", &[chooser("total.csv")]),
            entry("column_delimiter", ","),
            entry("write_column_header", "true"),
        ],
    )];
    let nodes = [
        ("CSV Reader (#1)", "CSVTableReaderNodeFactory", reader),
        ("Row Filter (#2)", "RowFilterNodeFactory", filter),
        ("GroupBy (#3)", "GroupByNodeFactory", group),
        ("CSV Writer (#4)", "CSVWriter2NodeFactory", writer),
    ];
    write_workflow(dir, &nodes);
    std::fs::write(
        dir.join("sales.csv"),
        "region,qty\neast,1\neast,3\nwest,5\n",
    )
    .unwrap();
}

/// Writes the nodes as one chain.
fn write_workflow(dir: &Path, nodes: &[(&str, &str, Vec<String>)]) {
    let mut list = Vec::new();
    for (i, (name, factory, model)) in nodes.iter().enumerate() {
        std::fs::create_dir_all(dir.join(name)).unwrap();
        let settings = [
            entry("factory", &format!("org.knime.{factory}")),
            config("model", model),
        ];
        std::fs::write(
            dir.join(name).join("settings.xml"),
            config("settings.xml", &settings),
        )
        .unwrap();
        list.push(config(
            &format!("node_{}", i + 1),
            &[
                entry("id", &(i + 1).to_string()),
                entry("node_settings_file", &format!("{name}/settings.xml")),
            ],
        ));
    }
    let connections: Vec<String> = (1..nodes.len())
        .map(|i| {
            config(
                &format!("connection_{i}"),
                &[
                    entry("sourceID", &i.to_string()),
                    entry("destID", &(i + 1).to_string()),
                    entry("sourcePort", "1"),
                    entry("destPort", "1"),
                ],
            )
        })
        .collect();
    std::fs::write(
        dir.join("workflow.knime"),
        config(
            "workflow.knime",
            &[config("nodes", &list), config("connections", &connections)],
        ),
    )
    .unwrap();
}

#[test]
fn imports_a_workflow_that_runs() {
    let dir = folder("run");
    workflow(&dir, "Sum");
    let (ok, text) = hoppin(&dir, &["knime", "analyze", "."]);
    assert!(ok, "{text}");
    assert!(text.contains("importable"), "{text}");
    let (ok, text) = hoppin(&dir, &["knime", "import", "."]);
    assert!(ok, "{text}");
    let (ok, text) = hoppin(&dir, &["run", "workflow.hoppin.toml"]);
    assert!(ok, "{text}");
    let out = std::fs::read_to_string(dir.join("total.csv")).unwrap();
    assert_eq!(out.replace('\r', ""), "region,Sum(qty)\neast,3\nwest,5\n");
    let (ok, text) = hoppin(&dir, &["knime", "import", "."]);
    assert!(!ok, "{text}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn names_what_it_cannot_convert() {
    let dir = folder("refuse");
    workflow(&dir, "Median");
    let (ok, text) = hoppin(&dir, &["knime", "import", "."]);
    assert!(!ok, "{text}");
    assert!(text.contains("Median is not converted"), "{text}");
    assert!(!dir.join("workflow.hoppin.toml").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Cases where the output differed from KNIME's before they were fixed.
#[test]
fn matches_knime_on_replaced_columns_comparisons_and_labels() {
    let dir = folder("parity");
    workflow(&dir, "Sum");
    let reader = vec![config(
        "settings",
        &[
            config("file_selection", &[chooser("sales.csv")]),
            entry("column_delimiter", ","),
            entry("has_column_header", "true"),
        ],
    )];
    let mut reader = reader;
    reader.push(config(
        "transformationParameters",
        &[config(
            "columnTransformation",
            &[
                column(0, "region", "java.lang.String"),
                column(1, "qty", "java.lang.Integer"),
            ],
        )],
    ));
    let constant = vec![
        entry("replaced-column", "region"),
        entry("column-value", "2.50"),
        entry("new-column-name", "unused"),
        entry("column-type", "DOUBLE"),
    ];
    let formula = vec![
        entry("expression", "$qty$ > 2"),
        entry("replaced_column", "big"),
    ];
    let sorter = vec![config(
        "sortingCriteria",
        &[config(
            "0",
            &[
                config("columnV2", &[entry("regularChoice", "qty")]),
                entry("sortingOrder", "DESCENDING"),
            ],
        )],
    )];
    let group = vec![
        config("grouByColumns", &[array("InclList", &["big"])]),
        config(
            "aggregationColumn",
            &[
                array("columnNames", &["qty"]),
                array("aggregationMethod", &["Maximum"]),
                array("inclMissingVals", &["false"]),
            ],
        ),
        entry("columnNamePolicy", "Column name (aggregation method)"),
    ];
    let writer = vec![config(
        "settings",
        &[
            config("file_chooser_settings", &[chooser("parity.csv")]),
            entry("column_delimiter", ","),
            entry("write_column_header", "true"),
        ],
    )];
    write_workflow(
        &dir,
        &[
            ("CSV Reader (#1)", "CSVTableReaderNodeFactory", reader),
            ("Constant (#2)", "ConstantValueColumnNodeFactory", constant),
            ("Math (#3)", "JEPNodeFactory", formula),
            ("Sorter (#4)", "SorterNodeFactory", sorter),
            ("GroupBy (#5)", "GroupByNodeFactory", group),
            ("CSV Writer (#6)", "CSVWriter2NodeFactory", writer),
        ],
    );
    let (ok, text) = hoppin(&dir, &["knime", "import", "."]);
    assert!(ok, "{text}");
    let (ok, text) = hoppin(&dir, &["run", "workflow.hoppin.toml"]);
    assert!(ok, "{text}");
    let out = std::fs::read_to_string(dir.join("parity.csv")).unwrap();
    assert_eq!(out.replace('\r', ""), "big,qty (Max*)\n0,1\n1,5\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reads_exports_and_directories_of_workflows() {
    use std::io::Write as _;
    let dir = folder("export");
    let source = dir.join("src");
    std::fs::create_dir_all(&source).unwrap();
    workflow(&source, "Sum");
    let all = dir.join("all");
    std::fs::create_dir_all(all.join("deeper")).unwrap();
    let export = all.join("deeper/sales.knwf");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&export).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    let mut pending = vec![source.clone()];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let name = path.strip_prefix(&source).unwrap().to_string_lossy();
            zip.start_file(format!("Sales/{}", name.replace('\\', "/")), options)
                .unwrap();
            zip.write_all(&std::fs::read(&path).unwrap()).unwrap();
        }
    }
    zip.finish().unwrap();
    std::fs::write(all.join("broken.knwf"), "not a zip").unwrap();

    let (ok, text) = hoppin(&dir, &["knime", "analyze", "--json", "all"]);
    assert!(ok, "{text}");
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["summary"]["unreadable"], 1, "{text}");
    assert_eq!(report["files"].as_array().unwrap().len(), 2, "{text}");

    let (ok, text) = hoppin(&dir, &["knime", "analyze", "all"]);
    assert!(
        ok && text.contains("not a zip") || text.contains("unreadable"),
        "{text}"
    );
    // It reads files kept inside the export, which have to be unzipped first.
    let (ok, text) = hoppin(&dir, &["knime", "import", "all/deeper/sales.knwf"]);
    assert!(!ok && text.contains("unzip it"), "{text}");

    for (args, why) in [
        (vec!["knime", "analyze"], "give a workflow folder"),
        (vec!["knime", "analyze", "--nope", "all"], "unknown option"),
        (vec!["knime", "analyze", "a", "b"], "one file or directory"),
        (
            vec!["knime", "analyze", "src/CSV Reader"],
            "no KNIME workflows",
        ),
        (vec!["knime", "import"], "give a workflow folder"),
        (vec!["knime", "import", "--nope"], "unknown option"),
        (vec!["knime", "import", "-o"], "-o needs a file"),
        (vec!["knime", "import", "a", "b"], "give one workflow"),
        (vec!["knime", "import", "all"], "no workflow.knime"),
        (
            vec!["knime", "import", "--draft", "-o", "x", "src"],
            "leave out -o",
        ),
        (vec!["knime", "nope"], "commands"),
    ] {
        let (ok, text) = hoppin(&dir, &args);
        assert!(!ok || why == "no KNIME workflows", "{args:?}: {text}");
        if why != "no KNIME workflows" {
            assert!(text.contains(why), "{args:?}: {text}");
        }
    }
    let (ok, text) = hoppin(&dir, &["knime"]);
    assert!(ok && text.contains("Usage"), "{text}");
    std::fs::remove_dir_all(dir).unwrap();
}
