//! `csv-input` with `structure`: a report-style file in a pipeline.

use hoppin_engine::{
    definition,
    runner::{RunOptions, run},
};

const REPORT: &str =
    "株式会社サンプル\n2026年12月\n商品,数量\nA,1\n商品,数量\nB,2\nC\n合計,3\n※注\n";

fn convert(name: &str, settings: &str) -> Result<String, String> {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("in.csv"), REPORT).unwrap();
    std::fs::write(
        dir.path().join("rules.json"),
        r#"{"delimiter":",","quote":"\"","header":[["商品","数量"]],"columns":2}"#,
    )
    .unwrap();
    let source = format!(
        "[[steps]]\nname = \"{name}\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n{settings}\n\
         [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n\
         [[hops]]\nfrom = \"{name}\"\nto = \"out\"\n"
    );
    let definition = definition::parse(&source).map_err(|e| e.to_string())?;
    let definition = definition::parse(&definition.to_toml()).map_err(|e| e.to_string())?;
    run(
        &definition,
        &RunOptions {
            base_dir: dir.path().to_path_buf(),
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(std::fs::read_to_string(dir.path().join("out.csv")).unwrap())
}

#[test]
fn titles_and_notes_are_left_out_and_totals_kept() {
    for structure in ["auto", "rules.json"] {
        let out = convert("a", &format!("structure = \"{structure}\"")).unwrap();
        assert_eq!(out, "商品,数量\nA,1\nB,2\n合計,3\n", "{structure}");
    }
}

#[test]
fn totals_are_dropped_only_when_asked() {
    let out = convert("b", "structure = \"auto\"\nskip-total-rows = true").unwrap();
    assert_eq!(out, "商品,数量\nA,1\nB,2\n");
}

#[test]
fn settings_that_do_not_fit_are_refused() {
    let error = convert("c", "structure = \"auto\"\nskip-leading = 1").unwrap_err();
    assert!(error.contains("cannot be used with `structure`"), "{error}");
    let error = convert("d", "skip-total-rows = true").unwrap_err();
    assert!(error.contains("need `structure`"), "{error}");
}
