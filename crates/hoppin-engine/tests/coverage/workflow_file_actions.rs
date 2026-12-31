//! Workflows that work on files: what each action does, and how it fails.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use hoppin_engine::runner::RunOptions;
use hoppin_engine::workflow::{WorkflowResult, parse, run};

fn folder() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "hoppin-wf-files-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn one(d: &Path, ty: &str, body: &str) -> WorkflowResult {
    let src = format!("[[actions]]\nname = \"a\"\ntype = \"{ty}\"\n{body}\n");
    let def = parse(&src).unwrap_or_else(|e| panic!("{src}: {e}"));
    let opts = RunOptions {
        base_dir: d.to_path_buf(),
        ..RunOptions::default()
    };
    run(&def, &opts).unwrap_or_else(|e| panic!("{src}: {e}"))
}

#[track_caller]
fn ok(d: &Path, ty: &str, body: &str, want: &str) {
    let r = one(d, ty, body);
    let m = &r.actions[0].message;
    assert!(r.ok && m.contains(want), "{ty} {body}: {m}");
}

#[track_caller]
fn fails(d: &Path, ty: &str, body: &str, want: &str) {
    let r = one(d, ty, body);
    let m = &r.actions[0].message;
    assert!(!r.ok && m.contains(want), "{ty} {body}: {m}");
}

fn write(d: &Path, name: &str, text: &str) {
    let p = d.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

#[test]
fn copy_move_and_delete() {
    let d = folder();
    write(&d, "in/a.csv", "1");
    write(&d, "in/b.csv", "2");
    write(&d, "in/sub/c.csv", "3");
    ok(
        &d,
        "copy-files",
        "files = \"in/*.csv\"\nto = \"out\"",
        "2 files copied",
    );
    fails(
        &d,
        "copy-files",
        "files = \"in/*.csv\"\nto = \"out\"",
        "already exists",
    );
    ok(
        &d,
        "copy-files",
        "files = \"in/*.csv\"\nto = \"out\"\nif-exists = \"skip\"",
        "2 skipped",
    );
    ok(
        &d,
        "copy-files",
        "files = \"in/*.csv\"\nto = \"out\"\nif-exists = \"rename\"",
        "2 files copied",
    );
    assert!(d.join("out/a_1.csv").exists());
    ok(
        &d,
        "copy-files",
        "files = \"in/*.csv\"\nto = \"deep\"\nsubfolders = true",
        "3 files copied",
    );
    assert!(d.join("deep/sub/c.csv").exists());
    fails(
        &d,
        "copy-files",
        "files = \"in/*.csv\"\nto = \"one.csv\"\nto-file = true",
        "one target file",
    );
    fails(
        &d,
        "copy-files",
        "files = \"in/a.csv\"\nto = \"in\"\nif-exists = \"overwrite\"",
        "onto itself",
    );
    std::fs::create_dir_all(d.join("blocked/a.csv")).unwrap();
    fails(
        &d,
        "copy-files",
        "files = \"in/a.csv\"\nto = \"blocked\"\nif-exists = \"overwrite\"",
        "is a folder",
    );
    ok(
        &d,
        "move-files",
        "files = \"in/a.csv\"\nto = \"moved\"",
        "1 files moved",
    );
    assert!(!d.join("in/a.csv").exists());
    ok(&d, "delete-files", "files = \"out/*.csv\"", "files deleted");
}

#[test]
fn folders_and_files() {
    let d = folder();
    ok(&d, "create-folder", "folder = \"x/y\"", "");
    assert!(d.join("x/y").is_dir());
    ok(&d, "delete-folder", "folder = \"x\"", "");
    write(&d, "a", "same");
    write(&d, "b", "same");
    write(&d, "c", "other");
    ok(
        &d,
        "compare-files",
        "file = \"a\"\nother = \"b\"",
        "are the same",
    );
    fails(&d, "compare-files", "file = \"a\"\nother = \"c\"", "differ");
    fails(
        &d,
        "compare-files",
        "file = \"a\"\nother = \"zz\"",
        "cannot read",
    );
    ok(&d, "create-file", "file = \"n\"", "");
    fails(&d, "create-file", "file = \"n\"\nfail-if-exists = true", "");
    ok(&d, "write-file", "file = \"w\"\ntext = \"a\"", "");
    ok(
        &d,
        "write-file",
        "file = \"w\"\ntext = \"b\"\nappend = true",
        "",
    );
    assert_eq!(std::fs::read_to_string(d.join("w")).unwrap(), "ab");
}

#[test]
fn file_checks() {
    let d = folder();
    write(&d, "full", "x");
    write(&d, "empty", "");
    ok(&d, "file-exists", "file = \"full\"", "exists");
    fails(&d, "file-exists", "file = \"none\"", "does not exist");
    fails(&d, "file-exists", "file = \"empty\"\nnonempty = true", "");
    let r = one(&d, "file-exists", "file = \"none\"\nallow-missing = true");
    assert!(r.actions[0].missing);
    ok(&d, "file-fresh", "file = \"full\"\nmax-age = \"1h\"", "ago");
    fails(
        &d,
        "file-fresh",
        "file = \"none\"\nmax-age = \"1h\"",
        "does not exist",
    );
    let r = one(
        &d,
        "file-fresh",
        "file = \"none\"\nmax-age = \"1h\"\nallow-missing = true",
    );
    assert!(r.ok && r.actions[0].missing);
    fails(
        &d,
        "file-fresh",
        "file = \"s3://b/k\"\nmax-age = \"1h\"",
        "local files only",
    );
    std::fs::create_dir_all(d.join("void")).unwrap();
    ok(&d, "folder-empty", "folder = \"void\"", "");
    fails(&d, "folder-empty", "folder = \".\"", "");
    ok(
        &d,
        "file-metrics",
        "source = \".\"\nmetric = \"count\"\nis = \"greater\"\nvalue = \"0\"",
        "",
    );
    ok(
        &d,
        "file-metrics",
        "source = \"full\"\nmetric = \"size\"\nscale = \"kbytes\"\nis = \"less\"\nvalue = \"1\"",
        "",
    );
}

#[test]
fn messages_and_values() {
    let d = folder();
    ok(&d, "log", "text = \"hello\"", "hello");
    ok(&d, "success", "", "");
    ok(&d, "join", "", "");
    fails(&d, "fail", "", "ended as failed");
    fails(&d, "fail", "message = \"boom\"", "boom");
    ok(
        &d,
        "set-variables",
        "values = { A = \"1\", B = \"2\" }",
        "set A, B",
    );
    ok(&d, "wait", "seconds = 0", "");
    ok(&d, "check", "value = \"a\"\nis = \"equal\"\nto = \"a\"", "");
    fails(&d, "check", "value = \"a\"\nis = \"equal\"\nto = \"b\"", "");
    ok(&d, "check-system", "max-cpu = \"100\"", "");
    fails(
        &d,
        "sftp-get",
        "host = \"h\"\nuser = \"u\"\nremote = \"r\"\nlocal = \"l\"\nport = \"x\"",
        "port",
    );
    fails(
        &d,
        "sftp-get",
        "host = \"h\"\nuser = \"u\"\nremote = \"r\"\nlocal = \"l\"\nport = \"0\"",
        "port",
    );
}

#[cfg(unix)]
#[test]
fn shell() {
    let d = folder();
    ok(&d, "shell", "command = \"echo hi\"", "hi");
    fails(&d, "shell", "command = \"exit 3\"", "");
    ok(&d, "shell", "program = \"echo\"\narguments = [\"x\"]", "x");
    fails(&d, "shell", "command = \"sleep 5\"\ntimeout = \"1\"", "");
    fails(&d, "shell", "program = \"/nonexistent-program\"", "");
}

#[test]
fn children() {
    let d = folder();
    write(&d, "in.csv", "a\n1\n");
    write(
        &d,
        "p.toml",
        "[[steps]]\nname = \"r\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
         [[steps]]\nname = \"t\"\ntype = \"to-result\"\n\
         [[hops]]\nfrom = \"r\"\nto = \"t\"\n",
    );
    write(
        &d,
        "w.toml",
        "[[actions]]\nname = \"l\"\ntype = \"log\"\ntext = \"x\"\n",
    );
    write(
        &d,
        "bad.toml",
        "[[actions]]\nname = \"f\"\ntype = \"fail\"\n",
    );
    write(
        &d,
        "self.toml",
        "[[actions]]\nname = \"s\"\ntype = \"workflow\"\nfile = \"self.toml\"\n",
    );
    ok(&d, "pipeline", "file = \"p.toml\"", "1 rows read");
    ok(
        &d,
        "pipeline",
        "file = \"p.toml\"\nwait = false",
        "without waiting",
    );
    ok(
        &d,
        "pipeline",
        "file = \"p.toml\"\ntimeout-ms = \"60000\"",
        "rows read",
    );
    ok(&d, "workflow", "file = \"w.toml\"", "1 actions");
    ok(
        &d,
        "workflow",
        "file = \"w.toml\"\nwait = false",
        "without waiting",
    );
    let r = one(&d, "workflow", "file = \"bad.toml\"");
    assert!(!r.ok);
    let r = one(&d, "workflow", "file = \"self.toml\"");
    assert!(!r.ok);
    fails(&d, "pipeline", "file = \"none.toml\"", "none.toml");
}

#[test]
fn metrics_and_folder_checks_refuse_bad_values() {
    let d = folder();
    write(&d, "in/a.csv", "1");
    write(&d, "out/a.csv", "old");
    fails(
        &d,
        "copy-files",
        "files = \"in/*.csv\"\nto = \"out\"",
        "already exists",
    );
    let metrics = |source: &str, extra: &str, value: &str| {
        format!(
            "source = \"{source}\"\nmetric = \"size\"\nis = \"greater\"\nvalue = \"{value}\"\n{extra}"
        )
    };
    for (body, why) in [
        (metrics("sftp://u@h/x", "", "0"), "local files only"),
        (metrics("in", "", "1_000"), "underscores"),
        (metrics("in", "", "abc"), "value"),
        (metrics("in", "", "1e400"), "value"),
        (metrics("in", "", "100000"), "is not"),
    ] {
        fails(&d, "file-metrics", &body, why);
    }
    ok(
        &d,
        "file-metrics",
        &metrics("in", "", "1e-1"),
        "file metric",
    );
}
