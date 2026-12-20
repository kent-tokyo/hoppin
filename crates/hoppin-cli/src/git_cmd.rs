//! Read-only Git status for pipeline and workflow definition candidates.

use std::path::{Path, PathBuf};
use std::process::Command;

const HELP: &str = "\
hoppin git status: show Git changes to pipeline and workflow definition candidates

Usage:
  hoppin git status [--folder DIR] [--json]

Lists changed and untracked .toml, .hpl, .hwf, .ktr and .kjb files below DIR
(default: current folder); Cargo.toml is excluded. TOML files are candidates,
not guaranteed Hoppin definitions. Paths are relative to the Git worktree root.
Index and worktree status use Git porcelain v1 codes; ?? means untracked.
This command does not stage, commit, or change definitions.";

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    path: String,
    previous_path: Option<String>,
    index: char,
    worktree: char,
}

fn candidate(path: &[u8]) -> bool {
    let name = path.rsplit(|&b| b == b'/').next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    lower != b"cargo.toml"
        && [b".toml".as_slice(), b".hpl", b".hwf", b".ktr", b".kjb"]
            .iter()
            .any(|suffix| lower.ends_with(suffix))
}

fn path_text(path: &[u8]) -> Result<String, String> {
    std::str::from_utf8(path)
        .map(str::to_owned)
        .map_err(|_| "a matching path is not valid UTF-8; use git status directly".into())
}

/// Git porcelain v1 `-z`: each rename/copy has a second NUL-terminated
/// original path, and paths can themselves contain spaces and newlines.
fn parse_status(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    if !bytes.is_empty() && !bytes.ends_with(&[0]) {
        return Err("git status returned a truncated record".into());
    }
    let mut records = bytes.split(|&b| b == 0).peekable();
    let mut entries = Vec::new();
    while let Some(record) = records.next() {
        if record.is_empty() {
            if records.peek().is_none() {
                break;
            }
            return Err("git status returned an empty record".into());
        }
        if record.len() < 4 || record[2] != b' ' || !record[0].is_ascii() || !record[1].is_ascii() {
            return Err("git status returned an invalid record".into());
        }
        let path = &record[3..];
        let rename = matches!(record[0], b'R' | b'C') || matches!(record[1], b'R' | b'C');
        let previous = if rename {
            Some(
                records
                    .next()
                    .filter(|p| !p.is_empty())
                    .ok_or("git status omitted a rename source")?,
            )
        } else {
            None
        };
        if candidate(path) || previous.is_some_and(candidate) {
            entries.push(Entry {
                path: path_text(path)?,
                previous_path: previous.map(path_text).transpose()?,
                index: char::from(record[0]),
                worktree: char::from(record[1]),
            });
        }
    }
    Ok(entries)
}

fn git(folder: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("git")
        .current_dir(folder)
        .env("GIT_OPTIONAL_LOCKS", "0")
        // The selected folder, not the caller's Git plumbing environment,
        // determines both the repository and the index being inspected.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_PREFIX")
        .args(["-c", "core.fsmonitor=false", "--no-pager"])
        .args(args)
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "git failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

fn status(folder: &Path, json: bool) -> Result<String, String> {
    let root = git(folder, &["rev-parse", "--show-toplevel"])?;
    let root = std::str::from_utf8(&root)
        .map_err(|_| "Git worktree path is not valid UTF-8")?
        .strip_suffix('\n')
        .ok_or("git returned an invalid worktree path")?;
    let entries = parse_status(&git(
        folder,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--renames",
            "--",
            ".",
        ],
    )?)?;
    if json {
        let rows: Vec<_> = entries
            .iter()
            .map(|e| {
                serde_json::json!({
                    "path": e.path, "previous_path": e.previous_path,
                    "index": e.index.to_string(), "worktree": e.worktree.to_string(),
                })
            })
            .collect();
        return serde_json::to_string_pretty(&serde_json::json!({"worktree": root, "files": rows}))
            .map(|s| format!("{s}\n"))
            .map_err(|e| e.to_string());
    }
    let root_display = serde_json::to_string(root).map_err(|e| e.to_string())?;
    let mut text =
        format!("Git worktree: {root_display}\nDefinition candidates (index/worktree):\n");
    if entries.is_empty() {
        text.push_str("  No changes.\n");
    }
    for e in &entries {
        // Quote paths so embedded newlines cannot be mistaken for another row.
        let path = serde_json::to_string(&e.path).map_err(|e| e.to_string())?;
        let source = e
            .previous_path
            .as_ref()
            .map(|p| serde_json::to_string(p).unwrap_or_default());
        if let Some(source) = source {
            text.push_str(&format!("  {}{} {source} -> {path}\n", e.index, e.worktree));
        } else {
            text.push_str(&format!("  {}{} {path}\n", e.index, e.worktree));
        }
    }
    Ok(text)
}

pub fn run(args: &[String]) -> Result<(), String> {
    if args.is_empty() || matches!(args[0].as_str(), "--help" | "-h") {
        println!("{HELP}");
        return Ok(());
    }
    if args[0] != "status" {
        return Err(format!(
            "unknown git command `{}`; use hoppin git --help",
            args[0]
        ));
    }
    let mut folder = PathBuf::from(".");
    let mut json = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            "--folder" => {
                i += 1;
                folder = PathBuf::from(args.get(i).ok_or("--folder needs a directory")?);
            }
            "--json" => json = true,
            option => {
                return Err(format!(
                    "unknown option `{option}`; use hoppin git status --help"
                ));
            }
        }
        i += 1;
    }
    print!("{}", status(&folder, json)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nul_paths_renames_and_filters_candidates() {
        let out = parse_status(b" M folder/\xe6\x9d\xb1\xe4\xba\xac.toml\0R  new.hwf\0old.hwf\0?? other.txt\0?? Cargo.toml\0?? odd\nname.ktr\0").unwrap();
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].path, "folder/東京.toml");
        assert_eq!((out[0].index, out[0].worktree), (' ', 'M'));
        assert_eq!(out[1].previous_path.as_deref(), Some("old.hwf"));
        assert_eq!(out[2].path, "odd\nname.ktr");
        assert!(parse_status(b"R  new.toml\0").is_err());
        assert!(parse_status(b" M unfinished.toml").is_err());
        assert!(parse_status(b"?? \xff.toml\0").is_err());
        assert!(parse_status(b"?? \xff.txt\0").unwrap().is_empty());
        let renamed = parse_status(b"R  output.txt\0old.hoppin.toml\0").unwrap();
        assert_eq!(renamed[0].previous_path.as_deref(), Some("old.hoppin.toml"));
    }

    #[test]
    fn real_git_scope_and_rename_are_read_only() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("hoppin-git-test-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        let call = |args: &[&str]| {
            let output = Command::new("git")
                .current_dir(&dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        assert!(status(&dir, false).is_err());
        assert!(run(&["status".into(), "--folder".into()]).is_err());
        assert!(run(&["status".into(), "--bogus".into()]).is_err());
        call(&["init", "-q", "--template="]);
        std::fs::write(dir.join("nested/old.toml"), "[[steps]]\n").unwrap();
        std::fs::write(dir.join("outside.toml"), "[[steps]]\n").unwrap();
        std::fs::write(dir.join("nested/changed.toml"), "before").unwrap();
        std::fs::write(dir.join("nested/staged.toml"), "before").unwrap();
        call(&["add", "."]);
        let hooks = format!("core.hooksPath={}", dir.join("no-hooks").display());
        call(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            &hooks,
            "commit",
            "-qm",
            "initial",
        ]);
        call(&["mv", "nested/old.toml", "nested/new.toml"]);
        let untracked = if cfg!(windows) {
            "nested/new-file.hwf"
        } else {
            "nested/newline\nfile.hwf"
        };
        std::fs::write(dir.join(untracked), "data").unwrap();
        std::fs::write(dir.join("outside.toml"), "changed").unwrap();
        std::fs::write(dir.join("nested/changed.toml"), "after").unwrap();
        std::fs::write(dir.join("nested/staged.toml"), "after").unwrap();
        call(&["add", "nested/staged.toml"]);
        let before = git(
            &dir,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        )
        .unwrap();
        let response: serde_json::Value =
            serde_json::from_str(&status(&dir.join("nested"), true).unwrap()).unwrap();
        let rows = response["files"].as_array().unwrap();
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().any(|r| r["path"] == "nested/changed.toml"
            && r["index"] == " "
            && r["worktree"] == "M"));
        assert!(rows.iter().any(|r| r["path"] == "nested/staged.toml"
            && r["index"] == "M"
            && r["worktree"] == " "));
        assert!(
            rows.iter()
                .any(|r| r["path"] == "nested/new.toml" && r["previous_path"] == "nested/old.toml")
        );
        assert!(
            rows.iter()
                .any(|r| r["path"] == untracked && r["index"] == "?")
        );
        if !cfg!(windows) {
            let text = status(&dir.join("nested"), false).unwrap();
            assert!(text.contains(r#""nested/newline\nfile.hwf""#));
        }
        let after = git(
            &dir,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        )
        .unwrap();
        assert_eq!(before, after);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
