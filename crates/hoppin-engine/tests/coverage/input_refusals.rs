//! What a file input refuses, with the reason.

use hoppin_engine::definition;
use hoppin_engine::runner::{RunOptions, run};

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
