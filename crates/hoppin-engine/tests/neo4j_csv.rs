//! `neo4j-csv` writes the files `neo4j-admin import` reads.
use hoppin_engine::definition;
use hoppin_engine::runner::{self, RunOptions};

#[test]
fn nodes_and_relationships() {
    let dir = std::env::temp_dir().join(format!("hoppin-neo4j-csv-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let toml = r#"format = 1

[[steps]]
name = "rows"
type = "data-grid"
columns = ["a", "b"]
rows = [["1", "x\"y"], ["2", ""], ["1", "z"]]

[[steps]]
name = "graph"
type = "neo4j-csv"
folder = "out"
source = "p-t"
unique = "last"
from = { labels = [{ value = "A" }], properties = [{ name = "id", column = "a", primary = true }, { name = "n", column = "b" }] }
to = { labels = [{ value = "B" }], properties = [{ name = "n", column = "b", primary = true }] }
relationship = { value = "R" }
"#;
    // An empty primary property stops the run before anything is written.
    let definition = definition::parse(toml).unwrap();
    assert_eq!(
        definition::parse(&definition.to_toml()).unwrap().to_toml(),
        definition.to_toml()
    );
    let options = RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    assert!(runner::run(&definition, &options).is_err());
    assert!(!dir.join("out").exists());

    let definition = definition::parse(&toml.replace(r#"["2", ""]"#, r#"["2", "w"]"#)).unwrap();
    runner::run(&definition, &options).unwrap();
    let read = |f: &str| std::fs::read_to_string(dir.join("out/import").join(f)).unwrap();
    assert_eq!(
        read("nodes-p-t-from-0.csv"),
        "id:ID,n:string,:LABEL\n\"1\",\"z\",A\n\"2\",\"w\",A\n"
    );
    assert_eq!(
        read("rels-p-t-relationship-0.csv"),
        ":START_ID,:END_ID,:TYPE\n\"1\",\"x\"\"y\",R\n\"2\",\"w\",R\n\"1\",\"z\",R\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
