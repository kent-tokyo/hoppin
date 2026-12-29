//! Metadata Injection whose rows the parent reads.
use crate::{HopFile, Project, import};

fn step(name: &str, kind: &str, body: &str) -> String {
    format!("<transform><name>{name}</name><type>{kind}</type>{body}</transform>")
}

fn pipeline(hops: &[(&str, &str)], steps: &[String]) -> String {
    let hops: String = hops
        .iter()
        .map(|(a, b)| format!("<hop><from>{a}</from><to>{b}</to><enabled>Y</enabled></hop>"))
        .collect();
    format!(
        "<pipeline><info><name>p</name></info><order>{hops}</order>{}</pipeline>",
        steps.concat()
    )
}

#[test]
fn the_parent_reads_what_the_template_hands_back() {
    let dir = std::env::temp_dir().join(format!("hoppin-inject-join-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The template: a grid with a field whose value is injected.
    let grid = "<fields><field><name>s</name><type>String</type></field><field><name>t</name><type>String</type></field></fields><data><line><item>a</item><item>b</item></line></data>";
    let template = pipeline(
        &[("in", "out")],
        &[step("in", "DataGrid", grid), step("out", "Dummy", "")],
    );
    std::fs::write(dir.join("t.hpl"), template).unwrap();
    let keys = "<fields><field><name>limit</name><type>String</type></field></fields><data><line><item>1</item></line></data>";
    let inject = format!(
        "<filename>{}</filename><source_transform>out</source_transform><mappings/>",
        dir.join("t.hpl").display()
    );
    let parent = pipeline(
        &[("keys", "inject"), ("inject", "after")],
        &[
            step("keys", "DataGrid", keys),
            step("inject", "MetaInject", &inject),
            step("after", "Dummy", ""),
        ],
    );
    let imported = import::convert(
        &HopFile::parse(parent.as_bytes()).unwrap(),
        &Project::find(&dir),
        &dir,
        &[],
    )
    .unwrap();
    let toml = imported.definition.to_toml();
    assert!(toml.contains(r#"name = "after""#), "{toml}");
    assert!(!toml.contains(r#"name = "keys""#), "{toml}");
    std::fs::remove_dir_all(dir).unwrap();
}
