use super::*;

#[test]
fn slashes() {
    let p: PathBuf = ["pipelines", "a.hpl"].iter().collect();
    assert_eq!(slashed(&p).to_string_lossy(), "pipelines/a.hpl");
}

#[test]
fn canonical_paths_join_with_slashes() {
    let d = canonicalize(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    assert!(!d.to_string_lossy().starts_with(r"\\?\"));
    assert!(d.join("src/paths.rs").exists());
}
