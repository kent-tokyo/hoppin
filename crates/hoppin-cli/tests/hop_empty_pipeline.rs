//! Hop runs a pipeline with no transforms and does nothing.

mod common;

#[test]
fn a_pipeline_without_transforms_runs() {
    let dir = tempfile::tempdir().unwrap();
    let hpl = dir.path().join("empty.hpl");
    std::fs::write(
        &hpl,
        "<pipeline><info><name>empty</name></info><order/></pipeline>",
    )
    .unwrap();
    let (ok, _, err) = common::hoppin_ok(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    let toml = dir.path().join("empty.hoppin.toml");
    let (ok, _, err) = common::hoppin_ok(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{err}");
}
