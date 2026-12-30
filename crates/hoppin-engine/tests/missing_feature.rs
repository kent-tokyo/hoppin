//! A step this build cannot run stops the run instead of being skipped.
#![cfg(not(feature = "javascript"))]

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{self, RunOptions};

#[test]
fn a_javascript_step_is_not_skipped_without_the_feature() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("in.csv"), "a\n1\n").unwrap();
    let def = parse(
        "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
         [[steps]]\nname = \"js\"\ntype = \"javascript\"\nscript = \"var b = a + 1;\"\n\
         outputs = [{ variable = \"b\", type = \"integer\" }]\n\
         [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n",
    )
    .unwrap();
    let options = RunOptions {
        base_dir: dir.path().to_path_buf(),
        ..Default::default()
    };
    let error = runner::run(&def, &options).err().unwrap().to_string();
    assert!(error.contains("javascript feature"), "{error}");
    assert!(!dir.path().join("out.csv").exists());
}
