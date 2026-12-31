//! Runs on a volume that really is full: the run fails, what was there before
//! stays, no temporary file is left, and the same run works once there is
//! room.
//!
//! Needs `HOPPIN_TEST_SMALL_VOLUME`, a folder on a volume of its own of a few
//! MiB, as CI mounts it:
//! `sudo mount -t tmpfs -o size=16m,mode=1777 tmpfs /mnt/small`

use std::path::{Path, PathBuf};
use std::process::Command;

mod common;

const ROWS: usize = 100_000;

fn run(dir: &Path, temp: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .current_dir(dir)
        .env("TMPDIR", temp)
        .output()
        .unwrap();
    let text = [out.stdout, out.stderr].concat();
    (
        out.status.code(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

/// Takes all the room left on the volume, but for `spare` bytes.
fn fill(volume: &Path, spare: usize) -> PathBuf {
    use std::io::Write;
    let reserve = volume.join("reserve");
    std::fs::write(&reserve, vec![0; spare]).unwrap();
    let filler = volume.join("filler");
    let mut file = std::fs::File::create(&filler).unwrap();
    let block = [0; 4096];
    let mut written = 0;
    while file.write_all(&block).is_ok() {
        written += block.len();
        assert!(written < 64 << 20, "the volume is not small");
    }
    std::fs::remove_file(reserve).unwrap();
    filler
}

/// The one test of this file: two tests would fill the volume for each other.
#[test]
fn a_full_volume_leaves_what_was_there() {
    let Some(volume) = std::env::var_os("HOPPIN_TEST_SMALL_VOLUME") else {
        return;
    };
    let volume = PathBuf::from(volume).join(format!("hoppin-{}", std::process::id()));
    std::fs::create_dir(&volume).unwrap();
    // The input and the pipeline are elsewhere, with room to spare.
    let home = tempfile::tempdir().unwrap();
    let rows: String = (0..ROWS)
        .map(|i| format!("{i},名前{},{}\n", i % 977, i % 1000))
        .collect();
    std::fs::write(
        home.path().join("in.csv"),
        format!("id,name,amount\n{rows}"),
    )
    .unwrap();
    let pipeline = |steps: &str| {
        let text = format!(
            "format = 1\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n{steps}"
        );
        std::fs::write(home.path().join("p.toml"), text).unwrap();
    };
    let check = |temp: &Path, args: &[&str], what: &str| {
        let filler = fill(&volume, 64 << 10);
        let before = names(&volume);
        let (code, text) = run(home.path(), temp, args);
        assert_eq!(code, Some(1), "{what}: {text}");
        std::fs::remove_file(filler).unwrap();
        (before, text)
    };

    // Each kind of file output keeps the old file.
    for (kind, file) in [
        ("csv-output", "out.csv"),
        ("json-output", "out.json"),
        ("excel-output", "out.xlsx"),
        ("parquet-output", "out.parquet"),
    ] {
        let target = volume.join(file);
        pipeline(&format!(
            "[[steps]]\nname = \"out\"\ntype = \"{kind}\"\nfile = '{}'\n",
            target.display()
        ));
        std::fs::write(&target, "old").unwrap();
        let (mut before, text) = check(home.path(), &["run", "p.toml"], kind);
        before.retain(|n| n != "filler");
        assert_eq!(names(&volume), before, "{kind}: {text}");
        assert_eq!(std::fs::read(&target).unwrap(), b"old", "{kind}");
        let (code, text) = run(home.path(), home.path(), &["run", "p.toml"]);
        assert_eq!(code, Some(0), "{kind}: {text}");
        std::fs::remove_file(target).unwrap();
    }

    // Sorting with its temporary files on the full volume.
    pipeline(
        "[[steps]]\nname = \"order\"\ntype = \"sort\"\ncolumns = [\"name\"]\nmemory = \"1MB\"\n\
         [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"sorted.csv\"\n",
    );
    let (_, text) = check(&volume, &["run", "p.toml"], "sort");
    assert_eq!(names(&volume), Vec::<String>::new(), "{text}");
    assert!(!home.path().join("sorted.csv").exists(), "{text}");

    // The saved rows of a recoverable run.
    let saved = volume.join("saved");
    let url = format!("sqlite://{}?mode=rwc", home.path().join("out.db").display());
    pipeline(&format!(
        "[[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"t\"\n\
         create = true\n"
    ));
    let start = ["run", "--recoverable", saved.to_str().unwrap(), "p.toml"];
    let (_, text) = check(home.path(), &start, "recoverable");
    let connection = format!("out={url}");
    let resume = [
        "run",
        "--resume",
        saved.to_str().unwrap(),
        "--connection",
        &connection,
    ];
    let (code, resumed) = run(home.path(), home.path(), &resume);
    assert_eq!(code, Some(1), "{text}{resumed}");
    assert!(resumed.contains("nothing was written"), "{resumed}");

    std::fs::remove_dir_all(volume).unwrap();
}
