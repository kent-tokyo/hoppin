//! `hoppin talend` on a job written for these tests.

use std::path::{Path, PathBuf};
use std::process::Command;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-talend-{name}-{}", std::process::id()));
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

fn param(name: &str, value: &str) -> String {
    let value = value.replace('"', "&quot;");
    format!(r#"<elementParameter field="TEXT" name="{name}" value="{value}"/>"#)
}

fn job(extra_output: &str) -> String {
    let columns = r#"<column name="name" type="id_String"/><column name="qty" type="id_Integer"/>"#;
    let node = |component: &str, x: u32, parameters: String| {
        format!(
            r#"<node componentName="{component}" posX="{x}" posY="0">{parameters}<metadata connector="FLOW" name="m">{columns}</metadata></node>"#
        )
    };
    let input = node(
        "tFileInputDelimited",
        0,
        [
            param("UNIQUE_NAME", "in"),
            param("FILENAME", "\"items.csv\""),
            param("FIELDSEPARATOR", "\";\""),
            param("HEADER", "1"),
        ]
        .concat(),
    );
    let filter = node(
        "tFilterRow",
        100,
        param("UNIQUE_NAME", "big")
            + r#"<elementParameter field="TABLE" name="CONDITIONS"><elementValue elementRef="INPUT_COLUMN" value="qty"/><elementValue elementRef="FUNCTION" value=""/><elementValue elementRef="OPERATOR" value="&gt;"/><elementValue elementRef="RVALUE" value="1"/></elementParameter>"#,
    );
    let output = node(
        "tFileOutputDelimited",
        200,
        [
            param("UNIQUE_NAME", "out"),
            param("FILENAME", "\"big.csv\""),
            param("FIELDSEPARATOR", "\",\""),
            param("INCLUDEHEADER", "true"),
            extra_output.to_string(),
        ]
        .concat(),
    );
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<talendfile:ProcessType xmlns:talendfile="platform:/resource/org.talend.model/model/TalendFile.xsd" defaultContext="Default">
{input}{filter}{output}
<connection connectorName="FLOW" label="row1" source="in" target="big"/>
<connection connectorName="FILTER" label="row2" source="big" target="out"/>
</talendfile:ProcessType>"#
    )
}

#[test]
fn imports_a_job_that_runs() {
    let dir = folder("run");
    std::fs::write(dir.join("Big_0.1.item"), job("")).unwrap();
    std::fs::write(dir.join("items.csv"), "name;qty\na;1\nb;5\n").unwrap();
    let (ok, text) = hoppin(&dir, &["talend", "analyze", "."]);
    assert!(ok, "{text}");
    assert!(text.contains("importable"), "{text}");
    let (ok, text) = hoppin(&dir, &["talend", "import", "Big_0.1.item"]);
    assert!(ok, "{text}");
    let (ok, text) = hoppin(&dir, &["run", "Big.hoppin.toml"]);
    assert!(ok, "{text}");
    let out = std::fs::read_to_string(dir.join("big.csv")).unwrap();
    assert_eq!(out.replace('\r', ""), "name,qty\nb,5\n");
    // An existing file is not replaced.
    let (ok, text) = hoppin(&dir, &["talend", "import", "Big_0.1.item"]);
    assert!(!ok, "{text}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn names_what_it_cannot_convert() {
    let dir = folder("refuse");
    std::fs::write(dir.join("a.item"), job(&param("APPEND", "true"))).unwrap();
    // Routine items hold code and are not jobs.
    std::fs::write(dir.join("routine.item"), "package routines;").unwrap();
    let (ok, text) = hoppin(&dir, &["talend", "analyze", "."]);
    assert!(ok, "{text}");
    assert!(text.contains("APPEND is not supported"), "{text}");
    assert!(!text.contains("routine.item"), "{text}");
    let (ok, text) = hoppin(&dir, &["talend", "import", "a.item"]);
    assert!(!ok, "{text}");
    assert!(!dir.join("a.hoppin.toml").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn migrate_reports_every_tool() {
    let dir = folder("migrate");
    std::fs::write(dir.join("Big_0.1.item"), job("")).unwrap();
    std::fs::write(
        dir.join("t.ktr"),
        r#"<transformation><info><name>t</name></info><order/><step><name>x</name><type>NoSuchStep</type></step></transformation>"#,
    )
    .unwrap();
    let (ok, text) = hoppin(&dir, &["migrate", "."]);
    assert!(ok, "{text}");
    assert!(text.contains("Talend: 1 of 1 convert"), "{text}");
    assert!(text.contains("Pentaho: 0 of 1 convert"), "{text}");
    let (ok, text) = hoppin(&dir, &["migrate", "--json", "."]);
    assert!(ok, "{text}");
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["files"].as_array().unwrap().len(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}
