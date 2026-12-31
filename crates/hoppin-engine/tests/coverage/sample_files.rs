//! SAS and Access files read through a pipeline. The samples in
//! `tests/data` were written by ReadStat (`small.sas7bdat`) and Jackcess
//! (`small.accdb`).

use std::path::{Path, PathBuf};

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};

fn folder(tag: &str, sample: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-sample-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(sample);
    std::fs::copy(from, d.join(sample)).unwrap();
    d
}

/// The rows of one input step as CSV, or why they could not be read.
fn csv(d: &Path, input: &str) -> Result<String, String> {
    let def = parse(&format!(
        "[[steps]]\nname = \"in\"\n{input}\n[[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n"
    ))?;
    let options = RunOptions {
        base_dir: d.to_path_buf(),
        ..RunOptions::default()
    };
    run(&def, &options).map_err(|e| e.to_string())?;
    Ok(std::fs::read_to_string(d.join("out.csv")).unwrap())
}

#[test]
fn sas_dates_times_and_missing_values() {
    let d = folder("sas", "small.sas7bdat");
    let input = "type = \"sas-input\"\nfile = \"small.sas7bdat\"";
    let text = csv(&d, input).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "id,name,born,seen,at", "{text}");
    assert!(lines[1].contains("東京,1960-01-01,1960-01-02"), "{text}");
    assert!(lines[1].ends_with("01:01:01"), "{text}");
    assert_eq!(lines[2], ",,,,", "{text}");
    assert!(lines[3].starts_with("2.5,b,1959-12-31,"), "{text}");

    let picked = csv(&d, &format!("{input}\ncolumns = [\"name\"]")).unwrap();
    assert_eq!(picked, "name\n東京\n\"\"\nb\n");
    let error = csv(&d, &format!("{input}\nencoding = \"nope\"")).unwrap_err();
    assert!(error.contains("encoding"), "{error}");
    let error = csv(&d, &format!("{input}\ncolumns = [\"nope\"]")).unwrap_err();
    assert!(error.contains("nope"), "{error}");

    let whole = std::fs::read(d.join("small.sas7bdat")).unwrap();
    std::fs::write(d.join("small.sas7bdat"), &whole[..whole.len() / 2]).unwrap();
    assert!(csv(&d, input).is_err());
    std::fs::write(d.join("small.sas7bdat"), "not SAS").unwrap();
    let error = csv(&d, input).unwrap_err();
    assert!(error.contains("not a readable SAS data set"), "{error}");
}

#[test]
fn access_columns_of_every_type() {
    let d = folder("access", "small.accdb");
    let input = "type = \"access-input\"\nfile = \"small.accdb\"\ntable = \"people\"";
    let text = csv(&d, input).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0], "id,name,ok,tiny,small,price,amount,f,d,seen,raw,guid",
        "{text}"
    );
    assert!(
        lines[1].starts_with("1,東京,true,2,3,1.5000,12.30,0.1,2.25,2026-01-02"),
        "{text}"
    );
    assert!(lines[1].contains("AQIDBA=="), "{text}");
    assert!(lines[2].starts_with("2,,false,,"), "{text}");

    let picked = csv(&d, &format!("{input}\ncolumns = [\"name\", \"id\"]")).unwrap();
    assert_eq!(picked, "name,id\n東京,1\n,2\n");
    let error = csv(
        &d,
        "type = \"access-input\"\nfile = \"small.accdb\"\ntable = \"peopel\"",
    )
    .unwrap_err();
    assert!(error.contains("did you mean `people`"), "{error}");
    std::fs::write(d.join("small.accdb"), "not Access").unwrap();
    let error = csv(&d, input).unwrap_err();
    assert!(error.contains("not an Access database"), "{error}");
}
