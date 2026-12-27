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

/// A node with its parameters, tables and flow columns (`name:Type`).
fn node(component: &str, name: &str, body: &str, columns: &[(&str, &str)]) -> String {
    let columns: String = columns
        .iter()
        .map(|(c, ty)| format!(r#"<column name="{c}" type="id_{ty}"/>"#))
        .collect();
    format!(
        r#"<node componentName="{component}" posX="0" posY="0">{}{body}<metadata connector="FLOW" name="{name}">{columns}</metadata></node>"#,
        param("UNIQUE_NAME", name)
    )
}

fn flow(label: &str, source: &str, target: &str, extra: &str) -> String {
    format!(
        r#"<connection connectorName="FLOW" label="{label}" source="{source}" target="{target}" {extra}/>"#
    )
}

fn import_and_run(dir: &Path, body: &str) {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<talendfile:ProcessType xmlns:talendfile="platform:/resource/org.talend.model/model/TalendFile.xsd" defaultContext="Default">{body}</talendfile:ProcessType>"#
    );
    std::fs::write(dir.join("Job_0.1.item"), xml).unwrap();
    let (ok, text) = hoppin(dir, &["talend", "import", "Job_0.1.item"]);
    assert!(ok, "{text}");
    let (ok, text) = hoppin(dir, &["run", "Job.hoppin.toml"]);
    assert!(ok, "{text}");
}

fn input(name: &str, file: &str, columns: &[(&str, &str)]) -> String {
    let body = [
        param("FILENAME", &format!("\"{file}\"")),
        param("FIELDSEPARATOR", "\";\""),
        param("HEADER", "1"),
    ]
    .concat();
    node("tFileInputDelimited", name, &body, columns)
}

fn output(name: &str, file: &str, columns: &[(&str, &str)]) -> String {
    let body = [
        param("FILENAME", &format!("\"{file}\"")),
        param("FIELDSEPARATOR", "\";\""),
        param("INCLUDEHEADER", "true"),
    ]
    .concat();
    node("tFileOutputDelimited", name, &body, columns)
}

fn read(dir: &Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file))
        .unwrap()
        .replace('\r', "")
}

#[test]
fn splits_joins_and_keeps_rows() {
    let dir = folder("split");
    std::fs::write(dir.join("in.csv"), "id;tags\n1;a,b\n2;c\n").unwrap();
    let columns = [("id", "Integer"), ("tags", "String")];
    let normalize = node(
        "tNormalize",
        "split",
        &[
            param("NORMALIZE_COLUMN", "tags"),
            param("ITEMSEPARATOR", "\",\""),
        ]
        .concat(),
        &columns,
    );
    // The rows go to memory, come back and are joined together again.
    let save = node("tHashOutput", "keep", "", &columns);
    let load = node("tHashInput", "again", &param("LIST", "keep"), &columns);
    let denormalize = node(
        "tDenormalize",
        "join",
        r#"<elementParameter field="TABLE" name="DENORMALIZE_COLUMNS"><elementValue elementRef="INPUT_COLUMN" value="tags"/><elementValue elementRef="DELIMITER" value="&quot;|&quot;"/></elementParameter>"#,
        &columns,
    );
    let body = [
        input("in", "in.csv", &columns),
        normalize,
        save,
        load,
        denormalize,
        output("out", "out.csv", &columns),
        flow("row1", "in", "split", ""),
        flow("row2", "split", "keep", ""),
        r#"<connection connectorName="SUBJOB_OK" source="in" target="again"/>"#.to_string(),
        flow("row3", "again", "join", ""),
        flow("row4", "join", "out", ""),
    ]
    .concat();
    import_and_run(&dir, &body);
    assert_eq!(read(&dir, "out.csv"), "id;tags\n1;a|b\n2;c\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn takes_fields_out_of_a_line() {
    let dir = folder("extract");
    std::fs::write(dir.join("in.txt"), "7,Ann\n8,Bo\n").unwrap();
    let line = [("line", "String")];
    let fields = [("id", "Integer"), ("who", "String")];
    let body = [
        node(
            "tFileInputFullRow",
            "in",
            &param("FILENAME", "\"in.txt\""),
            &line,
        ),
        node(
            "tExtractDelimitedFields",
            "cut",
            &[param("FIELD", "line"), param("FIELDSEPARATOR", "\",\"")].concat(),
            &fields,
        ),
        output("out", "out.csv", &fields),
        flow("row1", "in", "cut", ""),
        flow("row2", "cut", "out", ""),
    ]
    .concat();
    import_and_run(&dir, &body);
    assert_eq!(read(&dir, "out.csv"), "id;who\n7;Ann\n8;Bo\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn maps_variables_and_rejected_rows() {
    let dir = folder("tmap");
    std::fs::write(dir.join("in.csv"), "who;land\nann;uk\nbo;fr\ncy;xx\n").unwrap();
    std::fs::write(dir.join("lands.csv"), "code;title\nUK;Britain\nFR;France\n").unwrap();
    let person = [("who", "String"), ("land", "String")];
    let land = [("code", "String"), ("title", "String")];
    let named = [("who", "String"), ("title", "String")];
    let entry = |name: &str, expression: &str| {
        format!(
            r#"<mapperTableEntries name="{name}" expression="{}" type="id_String"/>"#,
            expression.replace('"', "&quot;")
        )
    };
    let table = |kind: &str, name: &str, extra: &str, entries: &[String]| {
        format!(
            r#"<{kind} name="{name}" {extra}>{}</{kind}>"#,
            entries.concat()
        )
    };
    let data = [
        table(
            "varTables",
            "Var",
            "",
            &[entry("big", "StringHandling.UPCASE(row1.who)")],
        ),
        table(
            "outputTables",
            "found",
            "",
            &[entry("who", "Var.big"), entry("title", "row2.title")],
        ),
        table(
            "outputTables",
            "lost",
            r#"rejectInnerJoin="true""#,
            &[entry("who", "row1.who")],
        ),
        table(
            "outputTables",
            "french",
            r#"activateExpressionFilter="true" expressionFilter="row1.land.startsWith(&quot;f&quot;)""#,
            &[entry("who", "row1.who")],
        ),
        table("inputTables", "row1", "", &[]),
        table(
            "inputTables",
            "row2",
            r#"innerJoin="true" matchingMode="UNIQUE_MATCH""#,
            &[entry("code", "StringHandling.UPCASE(row1.land)")],
        ),
    ]
    .concat();
    let data = format!("<nodeData>{data}</nodeData>");
    let who = [("who", "String")];
    let map = format!(
        r#"<node componentName="tMap" posX="0" posY="0">{}{data}<metadata connector="FLOW" name="found"><column name="who" type="id_String"/><column name="title" type="id_String"/></metadata><metadata connector="FLOW" name="lost"><column name="who" type="id_String"/></metadata><metadata connector="FLOW" name="french"><column name="who" type="id_String"/></metadata></node>"#,
        param("UNIQUE_NAME", "map")
    );
    let body = [
        input("in", "in.csv", &person),
        input("lands", "lands.csv", &land),
        map,
        output("a", "found.csv", &named),
        output("b", "lost.csv", &who),
        output("c", "french.csv", &who),
        flow("row1", "in", "map", ""),
        flow("row2", "lands", "map", r#"lineStyle="8""#),
        flow("found", "map", "a", ""),
        flow("lost", "map", "b", ""),
        flow("french", "map", "c", ""),
    ]
    .concat();
    import_and_run(&dir, &body);
    assert_eq!(
        read(&dir, "found.csv"),
        "who;title\nANN;Britain\nBO;France\n"
    );
    assert_eq!(read(&dir, "lost.csv"), "who\ncy\n");
    assert_eq!(read(&dir, "french.csv"), "who\nbo\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn migrate_converts_a_folder_into_a_new_one() {
    let dir = folder("batch");
    let project = dir.join("project");
    std::fs::create_dir_all(project.join("jobs")).unwrap();
    std::fs::write(project.join("jobs/Big_0.1.item"), job("")).unwrap();
    std::fs::write(project.join("jobs/items.csv"), "name;qty\nb;5\n").unwrap();
    std::fs::write(
        project.join("t.ktr"),
        r#"<transformation><info><name>t</name></info><order/><step><name>x</name><type>NoSuchStep</type></step></transformation>"#,
    )
    .unwrap();
    let (ok, text) = hoppin(&dir, &["migrate", "--out", "project/new", "project"]);
    assert!(!ok, "{text}");
    let (ok, text) = hoppin(&dir, &["migrate", "--out", "new", "project"]);
    assert!(ok, "{text}");
    assert!(text.contains("Converted 1 files"), "{text}");
    let report = read(&dir, "new/migration-report.txt");
    assert!(report.contains("Pentaho: t.ktr"), "{report}");
    assert!(!project.join("jobs/Big.hoppin.toml").exists());
    let (ok, text) = hoppin(&dir.join("new/jobs"), &["run", "Big.hoppin.toml"]);
    assert!(ok, "{text}");
    assert_eq!(read(&dir, "new/jobs/big.csv"), "name,qty\nb,5\n");
    // An existing folder is not written into.
    let (ok, text) = hoppin(&dir, &["migrate", "--out", "new", "project"]);
    assert!(!ok, "{text}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_draft_keeps_what_converts_and_does_not_run() {
    let dir = folder("draft");
    let columns = [("name", "String")];
    let body = [
        input("in", "in.csv", &columns),
        node("tJavaRow", "code", "", &columns),
        output("out", "out.csv", &columns),
        flow("row1", "in", "code", ""),
        flow("row2", "code", "out", ""),
    ]
    .concat();
    std::fs::write(dir.join("in.csv"), "name\na\n").unwrap();
    std::fs::write(
        dir.join("Job_0.1.item"),
        format!(r#"<?xml version="1.0" encoding="UTF-8"?><talendfile:ProcessType xmlns:talendfile="x">{body}</talendfile:ProcessType>"#),
    )
    .unwrap();
    let (ok, text) = hoppin(&dir, &["talend", "import", "Job_0.1.item"]);
    assert!(!ok, "{text}");
    let (ok, text) = hoppin(&dir, &["talend", "import", "--draft", "Job_0.1.item"]);
    assert!(ok, "{text}");
    let draft = read(&dir, "Job.draft.toml");
    assert!(draft.contains("type = \"csv-input\""), "{draft}");
    assert!(draft.contains("type = \"todo\""), "{draft}");
    assert!(draft.contains("type = \"csv-output\""), "{draft}");
    let (ok, text) = hoppin(&dir, &["run", "Job.draft.toml"]);
    assert!(!ok && text.contains("this is a draft"), "{text}");
    assert!(!dir.join("out.csv").exists());
    std::fs::remove_dir_all(dir).unwrap();
}
