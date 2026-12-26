use super::*;

fn tags(t: &[&str]) -> Vec<String> {
    t.iter().map(|s| s.to_string()).collect()
}

const DEF: &str = "# 月次の売上\nformat = 1\nname = \"売上\" # 表示名\n\n[[steps]]\nname = \"読込\"\ntype = \"csv-input\"\nfile = \"/data/売上.csv\"\n\n[[steps]]\nname = \"出力\"\ntype = \"csv-output\"\nfile = \"/data/out.csv\"\n";

#[test]
fn a_new_file_is_written_only_where_none_is() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let pipeline = pipeline::parse_text(DEF).pipeline.unwrap();
    let new = |path: &str| {
        create_file(
            base,
            &New {
                path: path.into(),
                pipeline: pipeline.clone(),
            },
            &Default::default(),
        )
    };
    let made = new("月次/売上").unwrap();
    assert_eq!(made.path, "月次/売上.hoppin.toml");
    let text = std::fs::read_to_string(base.join(&made.path)).unwrap();
    assert_eq!(made.version, files::fingerprint(&text));
    assert!(matches!(new("月次/売上"), Err(NotCreated::Exists(_))));
    assert_eq!(
        std::fs::read_to_string(base.join(&made.path)).unwrap(),
        text
    );
    for bad in ["", "../x", "a/../x", "/x", ".hidden", ".hoppin/x", "a:b"] {
        let got = new(bad);
        // A leading `/` is read as the folder's own top.
        assert!(
            matches!(got, Err(NotCreated::Bad(_))) || bad == "/x",
            "{bad}"
        );
    }
    assert!(!base.parent().unwrap().join("x.hoppin.toml").exists());
}

#[test]
fn tags_change_nothing_else_in_the_file() {
    let one = with_tags(DEF, &tags(&["月次", "経理"])).unwrap();
    assert_eq!(
        one,
        DEF.replace("# 表示名\n", "# 表示名\ntags = [\"月次\", \"経理\"]\n")
    );
    // Changed in place, also when written over several lines.
    let long = one.replace(
        "[\"月次\", \"経理\"]",
        "[\n  \"月次\",\n  \"経理\",\n] # 分類",
    );
    let two = with_tags(&long, &tags(&["日次"])).unwrap();
    assert_eq!(
        two,
        DEF.replace("# 表示名\n", "# 表示名\ntags = [\"日次\"] # 分類\n")
    );
    assert_eq!(with_tags(&one, &[]).unwrap(), DEF);
    // Without a name they go first; Windows line ends stay.
    let bare = "[[steps]]\r\nname = \"a\"\r\ntype = \"csv-input\"\r\n";
    assert_eq!(
        with_tags(bare, &tags(&["x"])).unwrap(),
        format!("tags = [\"x\"]\r\n{bare}")
    );
    let end = "actions = []\nname = \"x\"";
    assert_eq!(
        with_tags(end, &tags(&["x"])).unwrap(),
        format!("{end}\ntags = [\"x\"]\n")
    );
}

#[test]
fn tags_are_saved_and_checked() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::write(base.join("a.hoppin.toml"), DEF).unwrap();
    std::fs::write(base.join("settings.toml"), "tags = [\"x\"]\n").unwrap();
    std::fs::write(base.join("b.hpl"), "<pipeline/>").unwrap();
    let got = set_tags(
        base,
        "a.hoppin.toml",
        &tags(&[" 月次 ", "月次"]),
        &Default::default(),
    )
    .unwrap()
    .0;
    assert_eq!(got, ["月次"]);
    let f = files::find(base, "").files;
    let a = f.iter().find(|f| f.path == "a.hoppin.toml").unwrap();
    assert_eq!(a.tags, ["月次"]);
    assert_eq!(a.problem, None);
    assert_eq!(files::find(base, "月次").files.len(), 1);
    assert!(set_tags(base, "a.hoppin.toml", &tags(&["a\nb"]), &Default::default()).is_err());
    assert!(set_tags(base, "a.hoppin.toml", &tags(&[""]), &Default::default()).is_err());
    assert!(set_tags(base, "settings.toml", &tags(&["y"]), &Default::default()).is_err());
    assert!(set_tags(base, "../a.toml", &tags(&["y"]), &Default::default()).is_err());
    let hop = set_tags(base, "b.hpl", &tags(&["y"]), &Default::default()).unwrap_err();
    assert!(hop.contains("Apache Hop"), "{hop}");
}

fn mv(base: &Path, path: &str, folder: &str, confirm: bool) -> Result<Moved, String> {
    let r = Move {
        path: path.into(),
        folder: folder.into(),
        confirm,
    };
    move_file(base, &r, &Default::default())
}

#[test]
fn files_move_with_their_state_and_never_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::write(base.join("a.hoppin.toml"), DEF).unwrap();
    std::fs::write(base.join("a.hoppin.state.json"), "{}").unwrap();
    let m = mv(base, "a.hoppin.toml", "経理/月次", false).unwrap();
    assert_eq!(m.path.as_deref(), Some("経理/月次/a.hoppin.toml"));
    assert!(!base.join("a.hoppin.toml").exists());
    assert!(!base.join("a.hoppin.state.json").exists());
    assert!(base.join("経理/月次/a.hoppin.state.json").exists());

    std::fs::write(base.join("a.hoppin.toml"), DEF).unwrap();
    assert!(mv(base, "a.hoppin.toml", "経理/月次", true).is_err());
    assert!(mv(base, "a.hoppin.toml", "", true).is_err());
    for bad in ["..", "a/../..", ".hidden", "a//b", "target", "a:b", "x."] {
        assert!(mv(base, "a.hoppin.toml", bad, true).is_err(), "{bad}");
    }
    // Back to the top.
    std::fs::remove_file(base.join("a.hoppin.toml")).unwrap();
    let m = mv(base, "経理/月次/a.hoppin.toml", "/", false).unwrap();
    assert_eq!(m.path.as_deref(), Some("a.hoppin.toml"));

    // A state file left by another definition is not taken over.
    std::fs::write(base.join("b.hoppin.toml"), DEF).unwrap();
    std::fs::write(base.join("経理/b.hoppin.state.json"), "{}").unwrap();
    let e = mv(base, "b.hoppin.toml", "経理", true).err().unwrap();
    assert!(e.contains("b.hoppin.state.json"), "{e}");
    assert!(base.join("b.hoppin.toml").exists());
    assert!(!base.join("経理/b.hoppin.toml").exists());
}

#[test]
fn a_move_that_may_break_something_waits() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let def = DEF.replace("/data/売上.csv", "in/売上.csv");
    std::fs::write(base.join("a.toml"), def).unwrap();
    std::fs::write(
        base.join("job.toml"),
        "[[actions]]\nname = \"x\"\ntype = \"pipeline\"\nfile = \"a.toml\"\n",
    )
    .unwrap();
    std::fs::write(
        base.join("other.toml"),
        "[[actions]]\nname = \"x\"\ntype = \"pipeline\"\nfile = \"data.toml\"\n",
    )
    .unwrap();
    let m = mv(base, "a.toml", "sub", false).unwrap();
    assert_eq!(m.path, None);
    assert_eq!(m.used_by, ["job.toml"]);
    assert_eq!(m.relative, ["in/売上.csv"]);
    assert!(base.join("a.toml").exists());
    assert!(!base.join("sub").exists());
    let m = mv(base, "a.toml", "sub", true).unwrap();
    assert_eq!(m.path.as_deref(), Some("sub/a.toml"));
}

#[cfg(unix)]
#[test]
fn links_out_of_the_folder_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::write(out.path().join("a.toml"), DEF).unwrap();
    std::os::unix::fs::symlink(out.path(), base.join("link")).unwrap();
    std::fs::write(base.join("b.toml"), DEF).unwrap();
    assert!(set_tags(base, "link/a.toml", &tags(&["x"]), &Default::default()).is_err());
    assert!(mv(base, "link/a.toml", "", true).is_err());
    assert!(mv(base, "b.toml", "link", true).is_err());
    assert!(mv(base, "b.toml", "link/new", true).is_err());
    assert!(!out.path().join("new").exists());
}

fn entry(id: u64, name: &str, version: &str, ok: bool) -> RunEntry {
    RunEntry {
        id,
        name: name.into(),
        kind: "pipeline".into(),
        started_at: id,
        again_of: None,
        done: true,
        ok,
        millis: 0,
        read: 0,
        written: 0,
        rejected: 0,
        problem: None,
        steps: 1,
        version: version.into(),
        trigger: None,
        state: None,
        output_states: Vec::new(),
        recovered_by: None,
        started_by: None,
        file: None,
    }
}

#[test]
fn last_runs_go_to_the_right_file() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::write(base.join("a.toml"), DEF).unwrap();
    let runs = [
        entry(2, "売上", "other", false),
        entry(1, "売上", "old", true),
    ];
    let found = files::find(base, "").files;
    let last = last_runs(base, &found, &runs);
    assert_eq!(last[0].as_ref().unwrap().result, "failed");

    // A run of the file itself, or of one since moved; not of another.
    let mut of_file = entry(3, "売上", "x", true);
    of_file.file = Some("a.toml".into());
    let runs = [of_file, entry(2, "売上", "other", false)];
    assert_eq!(last_runs(base, &found, &runs)[0].as_ref().unwrap().id, 3);

    // Two files of that name: only the same definition counts.
    std::fs::write(base.join("b.toml"), DEF.replace("out.csv", "b.csv")).unwrap();
    let b = files::open(base, "b.toml").unwrap().pipeline.unwrap();
    let mut tagged = b.clone();
    tagged.tags = tags(&["x"]);
    assert_eq!(history::version(&b), history::version(&tagged));
    let runs = [entry(9, "売上", &history::version(&b), true)];
    let found = files::find(base, "").files;
    let last = last_runs(base, &found, &runs);
    for (f, l) in found.iter().zip(last) {
        assert_eq!(l.is_some(), f.path == "b.toml", "{}", f.path);
    }
}
