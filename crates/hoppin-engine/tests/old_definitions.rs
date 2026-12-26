//! Definition files as earlier releases documented them (`fixtures/compat/`,
//! named `<release>-<kind>-<n>.toml`) must still be read. A change that makes
//! one of them unreadable breaks the promise in `docs/compatibility.md`.

use std::path::Path;

#[test]
fn files_written_for_earlier_releases_are_still_read() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/compat");
    let mut read = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "toml") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        let problem = if name.contains("-workflow-") {
            hoppin_engine::workflow::parse(&text).err()
        } else {
            hoppin_engine::definition::parse(&text).err()
        };
        assert_eq!(problem, None, "{name}");
        read += 1;
    }
    assert!(read > 0, "no fixtures found");
}

#[test]
fn a_file_from_a_newer_release_says_so() {
    let pipeline = "format = 2\nsomething-new = true\n";
    let e = hoppin_engine::definition::parse(pipeline).unwrap_err();
    assert!(e.contains("needs a newer Hoppin"), "{e}");
    let e = hoppin_engine::workflow::parse(pipeline).unwrap_err();
    assert!(e.contains("needs a newer Hoppin"), "{e}");
}
