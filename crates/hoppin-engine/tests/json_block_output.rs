//! `json-block-output` writes one file for each block.
use hoppin_engine::definition;
use hoppin_engine::runner::{self, RunOptions};

#[test]
fn one_file_for_each_block() {
    let dir = std::env::temp_dir().join(format!("hoppin-json-blocks-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let toml = r#"format = 1

[[steps]]
name = "rows"
type = "data-grid"
columns = ["a"]
rows = [["1"], ["2"], ["3"]]

[[steps]]
name = "out"
type = "json-block-output"
file = "o.json"
fields = [{ element = "a", column = "a" }]
size = 2
"#;
    let definition = definition::parse(toml).unwrap();
    assert_eq!(
        definition::parse(&definition.to_toml()).unwrap().to_toml(),
        definition.to_toml()
    );
    runner::run(
        &definition,
        &RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
    assert_eq!(read("o_0.json"), r#"{"data":[{"a":"1"},{"a":"2"}]}"#);
    assert_eq!(read("o_1.json"), r#"{"data":[{"a":"3"}]}"#);
    std::fs::remove_dir_all(dir).unwrap();
}
