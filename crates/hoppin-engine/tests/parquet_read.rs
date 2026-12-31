use hoppin_engine::{
    definition,
    runner::{RunOptions, run},
};

#[test]
fn each_row_reads_the_parquet_file_it_names() {
    let dir = std::env::temp_dir().join(format!("hoppin-parquet-read-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let go = |source: &str| {
        let definition = definition::parse(source).unwrap();
        let definition = definition::parse(&definition.to_toml()).unwrap();
        run(
            &definition,
            &RunOptions {
                base_dir: dir.clone(),
                ..Default::default()
            },
        )
        .unwrap();
    };
    go(r#"
[[steps]]
name = "rows"
type = "data-grid"
columns = ["k"]
rows = [["a"], ["b"]]
[[steps]]
name = "write"
type = "parquet-output"
file = "in.parquet"
[[hops]]
from = "rows"
to = "write"
"#);
    go(r#"
[[steps]]
name = "files"
type = "data-grid"
columns = ["file"]
rows = [["in.parquet"], [""], ["in.parquet"]]
[[steps]]
name = "read"
type = "parquet-read"
file-column = "file"
columns = { k = "string" }
[[steps]]
name = "write"
type = "csv-output"
file = "out.csv"
[[hops]]
from = "files"
to = "read"
[[hops]]
from = "read"
to = "write"
"#);
    // A row without a file name gives nothing, as in Hop.
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "file,k\nin.parquet,a\nin.parquet,b\nin.parquet,a\nin.parquet,b\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
