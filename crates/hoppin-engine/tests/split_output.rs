use hoppin_engine::{
    definition,
    runner::{RunOptions, run},
};

fn split(input: &str) -> (std::path::PathBuf, Result<(), String>) {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-split-{}-{}",
        std::process::id(),
        input.len()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("in.csv"), input).unwrap();
    let source = r#"
[[steps]]
name = "input"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "output"
type = "csv-output"
file = "out/{value}.txt"
file-column = "store"
[[hops]]
from = "input"
to = "output"
"#;
    let definition = definition::parse(source).unwrap();
    let definition = definition::parse(&definition.to_toml()).unwrap();
    let result = run(
        &definition,
        &RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        },
    );
    (dir, result.map(|_| ()).map_err(|e| e.to_string()))
}

#[test]
fn writes_one_file_per_value() {
    let (dir, result) = split("store,amount\na,1\nsub/b,2\na,3\n");
    result.unwrap();
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    assert_eq!(read("out/a.txt"), "amount\n1\n3\n");
    assert_eq!(read("out/sub/b.txt"), "amount\n2\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_value_that_climbs_out_stops_the_run_and_leaves_no_file() {
    let (dir, result) = split("store,amount\nfirst,1\n../escape,2\n");
    let error = result.unwrap_err();
    assert!(error.contains("not accepted as a file name"), "{error}");
    assert!(!dir.join("out/first.txt").exists());
    assert!(!dir.join("escape.txt").exists());
    std::fs::remove_dir_all(dir).unwrap();
}
