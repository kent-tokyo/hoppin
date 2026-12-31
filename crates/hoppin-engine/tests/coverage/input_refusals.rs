//! What a file input refuses, with the reason.

use hoppin_engine::definition;
use hoppin_engine::runner::{RunOptions, read_output, run, with_output_file};

#[test]
fn file_inputs_say_why_they_stop() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("in.csv"), "a\n1\n").unwrap();
    let opts = RunOptions {
        base_dir: dir.path().to_path_buf(),
        ..RunOptions::default()
    };
    for (input, why) in [
        ("file = \"*.csv\"\nexclude-regex = \"(\"", "exclude-regex"),
        ("file = \"*.csv\"\nexpected-files = []", "expected-files"),
        ("file = \"in.csv\"\nmin-rows-per-file = 5", "5"),
    ] {
        let toml = format!(
            "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\n{input}\n\
             [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n"
        );
        let result = definition::parse(&toml).and_then(|def| run(&def, &opts).map(|_| ()));
        let e = result.expect_err(input);
        assert!(e.contains(why), "{input}: {e}");
    }
}

/// The output of a comparison is redirected to a file and read back.
#[test]
fn outputs_are_read_back_by_their_own_format() {
    let dir = tempfile::tempdir().unwrap();
    let opts = RunOptions {
        base_dir: dir.path().to_path_buf(),
        ..RunOptions::default()
    };
    let grid =
        "[[steps]]\nname = \"g\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]\n";
    let pipeline = |outputs: &[(&str, &str)]| {
        let mut toml = grid.to_string();
        for (i, (ty, rest)) in outputs.iter().enumerate() {
            toml += &format!("[[steps]]\nname = \"o{i}\"\ntype = \"{ty}\"\n{rest}\n");
        }
        definition::parse(&toml).unwrap_or_else(|e| panic!("{e}\n{toml}"))
    };
    for (ty, name) in [
        ("csv-output", "a.csv"),
        ("excel-output", "a.xlsx"),
        ("json-output", "a.json"),
        ("parquet-output", "a.parquet"),
    ] {
        let def = pipeline(&[(ty, &format!("file = \"{name}\""))]);
        let moved = dir.path().join(format!("moved-{name}"));
        run(&with_output_file(&def, &moved).unwrap(), &opts).unwrap();
        let step = def.steps.last().unwrap();
        read_output(step, &moved).unwrap_or_else(|e| panic!("{ty}: {e}"));
    }
    let table = pipeline(&[("db-output", "url = \"sqlite:x.db\"\ntable = \"t\"")]);
    let file = dir.path().join("t.csv");
    let e = with_output_file(&table, &file).unwrap_err();
    assert!(e.contains("only file outputs"), "{e}");
    let e = read_output(table.steps.last().unwrap(), &file)
        .err()
        .expect("a table cannot be read back");
    assert!(e.contains("not supported"), "{e}");
    let two = pipeline(&[
        ("csv-output", "file = \"a.csv\""),
        ("csv-output", "file = \"b.csv\""),
    ]);
    let e = with_output_file(&two, &file).unwrap_err();
    assert!(e.contains("exactly one"), "{e}");
}
