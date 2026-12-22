//! `json-input` / `json-output` steps and Hop JSON input import.

use std::path::PathBuf;
use std::process::Command;

fn hoppin(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn csv_records(text: &str) -> Vec<csv::StringRecord> {
    csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(text.as_bytes())
        .records()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-json-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn lines_to_array_keeps_decimals() {
    let dir = temp("round");
    std::fs::write(
        dir.join("in.jsonl"),
        "{\"id\":1,\"金額\":0.10,\"店\":{\"名\":\"東京\"}}\n{\"id\":2,\"金額\":12345678901234.567,\"店\":{\"名\":\"上海\"}}\n",
    )
    .unwrap();
    let def = dir.join("p.hoppin.toml");
    std::fs::write(
        &def,
        r#"
[[steps]]
name = "in"
type = "json-input"
file = "in.jsonl"
[[steps]]
name = "out"
type = "json-output"
file = "out.json"
format = "array"
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    let text = std::fs::read_to_string(dir.join("out.json")).unwrap();
    assert_eq!(
        text,
        "[\n  {\"id\":1,\"金額\":0.10,\"店.名\":\"東京\"},\n  {\"id\":2,\"金額\":12345678901234.567,\"店.名\":\"上海\"}\n]\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_hop_json_input() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/json");
    let dir = temp("hop");
    for f in ["注文.json", "注文JSON.hpl"] {
        std::fs::copy(src.join(f), dir.join(f)).unwrap();
    }
    let (code, out, err) = hoppin(&["hop", "import", dir.join("注文JSON.hpl").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    let text = std::fs::read_to_string(dir.join("注文JSON.hoppin.toml")).unwrap();
    assert!(text.contains("type = \"json-input\""), "{text}");
    assert!(text.contains("path = \"data.orders\""), "{text}");
    let (code, out, err) = hoppin(&["run", dir.join("注文JSON.hoppin.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out/注文.csv"))
            .unwrap()
            .replace("\r\n", "\n"),
        "注文番号,顧客,金額\n1,山田,1234.50\n2,𠮷田,0.10\n3,王,99999999999999.99\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Order lines inside each order: one row per line.
#[test]
fn explode_order_lines() {
    let dir = temp("explode");
    std::fs::write(
        dir.join("orders.jsonl"),
        concat!(
            "{\"id\":1,\"customer\":{\"name\":\"山田\"},\"lines\":[{\"sku\":\"A\",\"qty\":2},{\"sku\":\"B\",\"qty\":1}]}\n",
            "{\"id\":2,\"customer\":{\"name\":\"李\"},\"lines\":[]}\n",
        ),
    )
    .unwrap();
    let def = dir.join("p.hoppin.toml");
    let write = |extra: &str| {
        std::fs::write(
            &def,
            format!(
                r#"
[[steps]]
name = "in"
type = "json-input"
file = "orders.jsonl"
explode = "lines"
explode-index = "line_no"
{extra}
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#
            ),
        )
        .unwrap();
    };
    write("");
    let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "id,customer.name,line_no,lines.sku,lines.qty\n1,山田,1,A,2\n1,山田,2,B,1\n2,李,,,\n"
    );
    write("explode-empty = \"drop\"");
    let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "id,customer.name,line_no,lines.sku,lines.qty\n1,山田,1,A,2\n1,山田,2,B,1\n"
    );
    // A misspelt array name.
    std::fs::write(
        &def,
        std::fs::read_to_string(&def)
            .unwrap()
            .replace("explode = \"lines\"", "explode = \"line\""),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(err.contains("did you mean `lines`"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// JSON text in a CSV column: one row per array element.
#[test]
fn json_explode_column() {
    let dir = temp("explode-col");
    std::fs::write(
        dir.join("in.csv"),
        "注文,明細\n1,\"{\"\"items\"\":[{\"\"sku\"\":\"\"A\"\",\"\"p\"\":{\"\"name\"\":\"\"りんご\"\"}},{\"\"sku\"\":\"\"B\"\"}]}\"\n2,\n",
    )
    .unwrap();
    let def = dir.join("p.hoppin.toml");
    std::fs::write(
        &def,
        r#"
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "明細"
type = "json-explode"
column = "明細"
path = "items"
fields = { "商品" = "sku", "品名" = "p.name" }
number = "行"
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "注文,行,商品,品名\n1,1,A,りんご\n1,2,B,\n2,,,\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Hop JSON input with `$.orders[*].lines[*].sku` paths, from a file and
/// from a field.
#[test]
fn import_hop_nested_arrays() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/json");
    let dir = temp("hop-nested");
    for f in [
        "注文明細.json",
        "注文明細JSON.hpl",
        "明細列.csv",
        "明細列JSON.hpl",
    ] {
        std::fs::copy(src.join(f), dir.join(f)).unwrap();
    }
    let (code, out, err) = hoppin(&[
        "hop",
        "import",
        dir.join("注文明細JSON.hpl").to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    let text = std::fs::read_to_string(dir.join("注文明細JSON.hoppin.toml")).unwrap();
    assert!(text.contains("explode = \"lines\""), "{text}");
    let (code, out, err) = hoppin(&[
        "run",
        dir.join("注文明細JSON.hoppin.toml").to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out/注文明細.csv"))
            .unwrap()
            .replace("\r\n", "\n"),
        "注文番号,顧客,商品,数量\n1,山田,A-01,2\n1,山田,B-02,1\n2,李,,\n3,김,C-03,5\n"
    );

    let (code, out, err) = hoppin(&[
        "hop",
        "import",
        dir.join("明細列JSON.hpl").to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    let text = std::fs::read_to_string(dir.join("明細列JSON.hoppin.toml")).unwrap();
    assert!(text.contains("type = \"json-explode\""), "{text}");
    let (code, out, err) = hoppin(&["run", dir.join("明細列JSON.hoppin.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out/明細列.csv"))
            .unwrap()
            .replace("\r\n", "\n"),
        "注文番号,商品,数量\n1,A-01,2\n1,B-02,1\n2,,\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `path = "$"`: a document that is one object is one row (Hop JSON input
/// with paths like `$.headers.Test`), here with the file named by a Get
/// variables field.
#[test]
fn import_hop_single_object_from_variable_file() {
    let dir = temp("single");
    std::fs::write(
        dir.join("answer.json"),
        "{\"headers\":{\"Test\":\"a\"},\"reached\":\"yes\"}",
    )
    .unwrap();
    let field = |n: &str, path: &str| {
        format!("<field><name>{n}</name><path>{path}</path><type>String</type></field>")
    };
    let hpl = format!(
        r#"<pipeline><info><name>p</name></info>
<order>
<hop><from>gen</from><to>vars</to><enabled>Y</enabled></hop>
<hop><from>vars</from><to>json</to><enabled>Y</enabled></hop>
<hop><from>json</from><to>out</to><enabled>Y</enabled></hop>
</order>
<transform><name>gen</name><type>RowGenerator</type><limit>1</limit><fields/></transform>
<transform><name>vars</name><type>GetVariable</type><fields><field><name>filename</name><variable>${{Internal.Entry.Current.Folder}}/answer.json</variable></field></fields></transform>
<transform><name>json</name><type>JsonInput</type><IsInFields>Y</IsInFields><IsAFile>Y</IsAFile><valueField>filename</valueField><readurl>N</readurl><file><name/></file>
<fields>{}{}</fields></transform>
<transform><name>out</name><type>TextFileOutput</type><format>Unix</format><separator>,</separator><enclosure>"</enclosure><header>Y</header><file><name>${{Internal.Entry.Current.Folder}}/out</name><extention>csv</extention></file>
<fields><field><name>test</name></field><field><name>reached</name></field></fields></transform>
</pipeline>"#,
        field("test", "$.headers.Test"),
        field("reached", "$.reached")
    );
    std::fs::write(dir.join("p.hpl"), hpl).unwrap();
    let (code, out, err) = hoppin(&["hop", "import", dir.join("p.hpl").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    let toml = std::fs::read_to_string(dir.join("p.hoppin.toml")).unwrap();
    assert!(
        toml.contains("path = \"$\"") && !toml.contains("GetVariable"),
        "{toml}"
    );
    let (code, out, err) = hoppin(&["run", dir.join("p.hoppin.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "test,reached\na,yes\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn yaml_documents_lists_and_hop_import() {
    let dir = temp("yaml");
    std::fs::write(
        dir.join("docs.yaml"),
        "# a comment\n---\nname: Spark\nsize: 10.50\n---\nname: 東京\nsize: 3\n",
    )
    .unwrap();
    std::fs::write(dir.join("list.yml"), "- Spark\n- Flink\n").unwrap();
    std::fs::write(
        dir.join("nested.yaml"),
        "tables:\n  - name: t_user\n    sql: |\n      SELECT 1\n  - name: t_order\n    sql: SELECT 2\n",
    )
    .unwrap();
    let field = |n: &str, path: &str| format!("<field><name>{n}</name><path>{path}</path></field>");
    let hpl = |file: &str, fields: &str| {
        format!(
            r#"<pipeline><info><name>p</name></info>
<order><hop><from>yaml</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>yaml</name><type>YamlInput</type><IsInFields>N</IsInFields>
<file><name>${{Internal.Entry.Current.Folder}}/{file}</name></file><fields>{fields}</fields></transform>
<transform><name>out</name><type>TextFileOutput</type><separator>,</separator><enclosure>"</enclosure><enclosure_forced>Y</enclosure_forced><header>Y</header><format>Unix</format><file><name>${{Internal.Entry.Current.Folder}}/{file}.out</name><extention>csv</extention></file>
<fields/></transform>
</pipeline>"#
        )
    };
    for (file, fields, want) in [
        (
            "docs.yaml",
            field("名前", "name") + &field("size", "size"),
            "名前,size\nSpark,10.5\n東京,3\n",
        ),
        (
            "list.yml",
            field("engine", "engine"),
            "engine\nSpark\nFlink\n",
        ),
        (
            "nested.yaml",
            field("table", "$.tables[*].name") + &field("sql", "$.tables[*].sql"),
            "table,sql\nt_user,\"SELECT 1\n\"\nt_order,SELECT 2\n",
        ),
    ] {
        let p = dir.join(format!("{file}.hpl"));
        std::fs::write(&p, hpl(file, &fields)).unwrap();
        let (code, out, err) = hoppin(&["hop", "import", p.to_str().unwrap()]);
        assert_eq!(code, Some(0), "{out}{err}");
        let def = dir.join(format!("{file}.hoppin.toml"));
        let toml = std::fs::read_to_string(&def).unwrap();
        assert!(toml.contains("format = \"hop-yaml\""), "{toml}");
        let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(
            csv_records(&std::fs::read_to_string(dir.join(format!("{file}.out.csv"))).unwrap()),
            csv_records(want),
            "{file}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_hop_json_normalize() {
    let dir = temp("normalize");
    std::fs::write(
        dir.join("in.json"),
        r#"{"events":[{"id":1,"meta":{"ip":"10.0.0.1"},"tags":["a","b"]},{"id":2,"meta":{"ip":"10.0.0.2","amount":9.99}}]}"#,
    )
    .unwrap();
    let field = |n: &str, path: &str| format!("<field><name>{n}</name><path>{path}</path></field>");
    let hpl = format!(
        r#"<pipeline><info><name>p</name></info>
<order><hop><from>json</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>json</name><type>JsonNormalizeInput</type><IsInFields>N</IsInFields>
<recordPath>$.events[*]</recordPath><fieldSeparator>.</fieldSeparator><maxFlattenDepth>-1</maxFlattenDepth><arrayHandling>STRINGIFY</arrayHandling>
<files><file><name>${{Internal.Entry.Current.Folder}}/in.json</name></file></files><fields>{}{}{}</fields></transform>
<transform><name>out</name><type>TextFileOutput</type><separator>,</separator><enclosure>"</enclosure><enclosure_forced>Y</enclosure_forced><header>Y</header><format>Unix</format><file><name>${{Internal.Entry.Current.Folder}}/out</name><extention>csv</extention></file>
<fields/></transform>
</pipeline>"#,
        field("id", "id"),
        field("meta_ip", "meta.ip"),
        field("tags", "tags")
    );
    std::fs::write(dir.join("p.hpl"), hpl).unwrap();
    let (code, out, err) = hoppin(&["hop", "import", dir.join("p.hpl").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    let (code, out, err) = hoppin(&["run", dir.join("p.hoppin.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        csv_records(&std::fs::read_to_string(dir.join("out.csv")).unwrap()),
        csv_records("id,meta_ip,tags\n1,10.0.0.1,\"[\"\"a\"\",\"\"b\"\"]\"\n2,10.0.0.2,\n")
    );
    let _ = std::fs::remove_dir_all(&dir);
}
