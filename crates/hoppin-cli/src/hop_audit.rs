//! `hop audit` and `hop reimport`: which definitions converted from Hop
//! files differ from what an import writes now, why, and converting them
//! again without losing what was changed by hand.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hoppin_engine::{definition, workflow};

use crate::hop_stamp::{self, Stamp};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    /// An import writes the same now.
    Current,
    /// Differs, and nobody changed it since it was converted.
    Outdated,
    /// Differs, and it has no mark to tell edits from (converted by 0.8.21
    /// or earlier, or saved again by the web editor).
    Unverified,
    /// Differs, and it was changed after it was converted.
    Edited,
    /// Converted with a policy file or options that must be given again.
    Options,
    NoSource,
    Failed,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Current => "current",
            Status::Outdated => "outdated",
            Status::Unverified => "unverified",
            Status::Edited => "edited",
            Status::Options => "needs_options",
            Status::NoSource => "no_source",
            Status::Failed => "cannot_import",
        }
    }
}

struct Entry {
    file: PathBuf,
    source: PathBuf,
    status: Status,
    reasons: Vec<String>,
    /// What to write, when a new import differs.
    fresh: Option<Fresh>,
}

struct Fresh {
    text: String,
    notes: Vec<String>,
    stamp: Stamp,
}

#[derive(Default)]
struct Args {
    path: Option<PathBuf>,
    env: Vec<PathBuf>,
    json: bool,
    dry_run: bool,
    backup: bool,
    force: bool,
}

fn parse(args: &[String], reimport: bool) -> Result<Option<Args>, String> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{}", crate::hop_cmd::HELP);
                return Ok(None);
            }
            "--json" => a.json = true,
            "--env" => a.env.push(PathBuf::from(
                it.next()
                    .ok_or("--env needs a file (a Hop environment JSON file)")?,
            )),
            "--dry-run" if reimport => a.dry_run = true,
            "--backup" if reimport => a.backup = true,
            "--force" if reimport => a.force = true,
            s if s.starts_with('-') => {
                return Err(format!("unknown option {s} (see `hoppin hop --help`)"));
            }
            s => {
                if a.path.is_some() {
                    return Err("give one folder or definition".into());
                }
                a.path = Some(PathBuf::from(s));
            }
        }
    }
    if a.path.is_none() {
        return Err("give a folder, for example: hoppin hop audit ./pipelines".into());
    }
    Ok(Some(a))
}

/// The Hop file a definition was converted from, if `text` says it was one.
fn source_of(file: &Path, text: &str) -> Option<PathBuf> {
    let folder = file.parent().unwrap_or(Path::new("."));
    if let Some(stamp) = Stamp::read(text) {
        return Some(folder.join(stamp.source));
    }
    let header = text.lines().find_map(|l| {
        let name = l.strip_prefix("# Imported from ")?;
        Some(name.split_once(". Not carried over:")?.0.to_string())
    });
    if let Some(name) = header {
        return Some(folder.join(name));
    }
    let stem = file.file_name()?.to_str()?.strip_suffix(".hoppin.toml")?;
    let hwf = folder.join(format!("{stem}.hwf"));
    Some(if hwf.exists() {
        hwf
    } else {
        folder.join(format!("{stem}.hpl"))
    })
}

fn converted(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries =
            std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        for e in entries.flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(path);
            } else if name.ends_with(".toml")
                && !name.ends_with(".test.toml")
                && std::fs::read_to_string(&path).is_ok_and(|t| source_of(&path, &t).is_some())
            {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// The steps or actions of a definition by name, each as text.
fn parts(text: &str) -> Vec<(String, String)> {
    if workflow::is_workflow(text) {
        let Ok(def) = workflow::parse(text) else {
            return Vec::new();
        };
        return def
            .actions
            .iter()
            .map(|a| {
                let mut one = def.clone();
                one.actions = vec![a.clone()];
                one.actions[0].note = None;
                one.layout.clear();
                one.source_comments.clear();
                one.canvas_notes.clear();
                one.setting_notes.clear();
                (a.name.clone(), one.to_toml())
            })
            .collect();
    }
    let Ok(def) = definition::parse(text) else {
        return Vec::new();
    };
    def.steps
        .iter()
        .map(|s| {
            let mut one = def.clone();
            one.steps = vec![s.clone()];
            one.steps[0].note = None;
            one.layout.clear();
            one.source_comments.clear();
            one.canvas_notes.clear();
            one.setting_notes.clear();
            (s.name.clone(), one.to_toml())
        })
        .collect()
}

/// Why `existing` and `fresh` differ, in words.
fn reasons(source: &Path, existing: &str, fresh: &str) -> Vec<String> {
    let mut out = Vec::new();
    if crate::hop_diff::changes(existing, fresh).is_ok_and(|c| !c.lost_brackets.is_empty()) {
        out.push(
            "brackets of JavaScript arithmetic were dropped (0.8.16 or earlier): results can be \
             wrong"
                .into(),
        );
    }
    let scripts: BTreeSet<String> = hoppin_hop::model::HopFile::read(source)
        .map(|f| {
            f.steps
                .into_iter()
                .filter(|s| s.type_id == "ScriptValueMod")
                .map(|s| s.name)
                .collect()
        })
        .unwrap_or_default();
    let (old, new) = (parts(existing), parts(fresh));
    let mut names = BTreeSet::new();
    for (name, text) in &new {
        if !old.iter().any(|(n, t)| n == name && t == text) {
            names.insert(name.clone());
        }
    }
    for (name, _) in &old {
        if !new.iter().any(|(n, _)| n == name) {
            names.insert(name.clone());
        }
    }
    for name in &names {
        // A step an import adds after another is named `name (types)`.
        let of_script = scripts
            .iter()
            .any(|s| name == s || name.starts_with(&format!("{s} (")));
        out.push(if of_script {
            format!("`{name}` differs (converted from JavaScript)")
        } else {
            format!("`{name}` differs")
        });
    }
    if out.is_empty() {
        out.push("parameters, connections between steps or other settings differ".into());
    }
    out
}

fn look(file: &Path, env: &[PathBuf]) -> Entry {
    let mut entry = Entry {
        file: file.to_path_buf(),
        source: PathBuf::new(),
        status: Status::Failed,
        reasons: Vec::new(),
        fresh: None,
    };
    let existing = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) => {
            entry.reasons.push(e.to_string());
            return entry;
        }
    };
    let Some(source) = source_of(file, &existing) else {
        entry.status = Status::NoSource;
        return entry;
    };
    entry.source.clone_from(&source);
    if !source.is_file() {
        entry.status = Status::NoSource;
        entry
            .reasons
            .push("its Hop file is not beside it; check it by hand".into());
        return entry;
    }
    let stamp = Stamp::read(&existing);
    let options = stamp.clone().unwrap_or_default();
    if options.policy || (options.env && env.is_empty()) {
        entry.status = Status::Options;
        entry.reasons.push(if options.policy {
            "converted with a policy file: convert it again with `hop import` and that file".into()
        } else {
            "converted with --env: give the environment file again".into()
        });
        return entry;
    }
    let imported =
        crate::hop_cmd::import_plain(&source, env, options.generator_value, options.guard_csv);
    let (fresh, notes) = match imported {
        Ok(found) => found,
        Err(e) => {
            entry.reasons.push(e);
            return entry;
        }
    };
    let new_canonical = match crate::hop_diff::canonical(&fresh) {
        Ok(c) => c,
        Err(e) => {
            entry.reasons.push(format!(
                "a new import writes a definition this version cannot read: {e}"
            ));
            return entry;
        }
    };
    match crate::hop_diff::canonical(&existing) {
        Ok(old) if old == new_canonical => {
            entry.status = Status::Current;
            return entry;
        }
        Ok(_) => {
            entry.reasons = reasons(&source, &existing, &fresh);
            entry.status = differing(&existing, &fresh, stamp.as_ref(), &mut entry.reasons);
        }
        // An older import wrote something this version refuses.
        Err(e) => {
            entry
                .reasons
                .push(format!("this version cannot read it: {e}"));
            entry.status = Status::Unverified;
        }
    }
    entry.fresh = Some(Fresh {
        text: keep_additions(&existing, fresh),
        notes,
        stamp: options,
    });
    entry
}

fn place(layout: &mut definition::Layout, name: String, at: (i64, i64)) {
    match layout.iter_mut().find(|(n, _)| *n == name) {
        Some(found) => found.1 = at,
        None => layout.push((name, at)),
    }
}

/// Whether a definition that differs from a new import was changed by hand.
fn differing(
    existing: &str,
    fresh: &str,
    stamp: Option<&Stamp>,
    reasons: &mut Vec<String>,
) -> Status {
    let fails = |text: &str| text.lines().any(|l| l == "fail-on-rejected = true");
    match stamp {
        Some(s) if hop_stamp::mark(existing).is_ok_and(|m| m == s.content) => Status::Outdated,
        Some(_) => Status::Edited,
        // Without a mark, `--guard-csv` can only be told from what it added.
        None if fails(existing) && !fails(fresh) => {
            reasons.push(
                "it fails on rejected rows and a plain import does not (converted with \
                 --guard-csv?)"
                    .into(),
            );
            Status::Edited
        }
        None => Status::Unverified,
    }
}

/// What people add to a definition and an import does not write: the
/// description, tags, accepted findings and where the steps are drawn.
fn keep_additions(existing: &str, fresh: String) -> String {
    if workflow::is_workflow(&fresh) {
        let (Ok(old), Ok(mut new)) = (workflow::parse(existing), workflow::parse(&fresh)) else {
            return fresh;
        };
        new.description = old.description.or(new.description);
        new.tags = old.tags;
        new.accept_findings = old.accept_findings;
        for (name, at) in old.layout {
            if new.actions.iter().any(|a| a.name == name) {
                place(&mut new.layout, name, at);
            }
        }
        return new.to_toml();
    }
    let (Ok(old), Ok(mut new)) = (definition::parse(existing), definition::parse(&fresh)) else {
        return fresh;
    };
    new.description = old.description.or(new.description);
    new.tags = old.tags;
    new.accept_findings = old.accept_findings;
    for (name, at) in old.layout {
        if new.steps.iter().any(|s| s.name == name) {
            place(&mut new.layout, name, at);
        }
    }
    new.to_toml()
}

/// A name that no file has yet: a backup is never replaced.
fn backup_name(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".bak");
    let mut path = PathBuf::from(&name);
    let mut n = 1;
    while path.exists() {
        n += 1;
        let mut next = name.clone();
        next.push(n.to_string());
        path = PathBuf::from(next);
    }
    path
}

fn entries(args: &Args) -> Result<Vec<Entry>, String> {
    let path = args.path.as_deref().expect("checked");
    let files = if path.is_dir() {
        converted(path)?
    } else if path.is_file() {
        vec![path.to_path_buf()]
    } else {
        return Err(format!("{}: not found", path.display()));
    };
    if files.is_empty() {
        return Err(format!(
            "{}: no definitions converted from Hop files found",
            path.display()
        ));
    }
    Ok(files.iter().map(|f| look(f, &args.env)).collect())
}

fn show(e: &Entry) {
    println!("{}: {}", e.file.display(), e.status.name());
    for r in &e.reasons {
        println!("  {r}");
    }
}

fn item(e: &Entry) -> serde_json::Value {
    serde_json::json!({
        "file": e.file, "source": e.source, "status": e.status.name(), "reasons": e.reasons,
    })
}

pub(crate) fn audit(args: &[String]) -> Result<u8, String> {
    let Some(args) = parse(args, false)? else {
        return Ok(0);
    };
    let found = entries(&args)?;
    let left = found.iter().filter(|e| e.status != Status::Current).count();
    if args.json {
        let files: Vec<_> = found.iter().map(item).collect();
        println!(
            "{}",
            serde_json::json!({ "ok": true, "files": files, "to_look_at": left })
        );
    } else {
        for e in &found {
            show(e);
        }
        println!(
            "{} definitions, {left} to look at{}",
            found.len(),
            if left > 0 {
                ". `hoppin hop import --diff` shows the lines; `hoppin hop reimport` converts \
                 them again"
            } else {
                ""
            }
        );
    }
    Ok(if left > 0 { 2 } else { 0 })
}

pub(crate) fn reimport(args: &[String]) -> Result<u8, String> {
    let Some(args) = parse(args, true)? else {
        return Ok(0);
    };
    let found = entries(&args)?;
    let (mut written, mut left, mut failed) = (0, 0, false);
    let mut report = Vec::new();
    for e in &found {
        let allowed = match e.status {
            Status::Outdated => true,
            Status::Unverified => args.backup || args.force,
            Status::Edited => args.force,
            _ => false,
        };
        let mut backup = None;
        let mut action = match e.status {
            Status::Current => "unchanged",
            _ => "skipped",
        };
        if allowed && let Some(fresh) = &e.fresh {
            action = "rewritten";
            // Anything that may hold work done by hand is kept beside it.
            if args.backup || e.status != Status::Outdated {
                backup = Some(backup_name(&e.file));
            }
            if args.dry_run {
                action = "would_rewrite";
            } else {
                let done = match &backup {
                    Some(to) => std::fs::copy(&e.file, to).map(|_| ()),
                    None => Ok(()),
                }
                .map_err(|err| format!("cannot back up {}: {err}", e.file.display()))
                .and_then(|()| {
                    crate::hop_cmd::write_imported(
                        &e.source,
                        &e.file,
                        fresh.text.clone(),
                        &fresh.notes,
                        "",
                        &fresh.stamp,
                        false,
                    )
                });
                if let Err(err) = done {
                    eprintln!("error: {err}");
                    failed = true;
                    action = "failed";
                }
            }
            written += usize::from(action == "rewritten");
        }
        left += usize::from(matches!(action, "skipped" | "would_rewrite"));
        if args.json {
            let mut v = item(e);
            v["action"] = action.into();
            if let Some(b) = &backup {
                v["backup"] = serde_json::json!(b);
            }
            report.push(v);
            continue;
        }
        if e.status == Status::Current {
            continue;
        }
        show(e);
        match (action, &backup) {
            ("rewritten", Some(b)) => println!("  rewritten; the old file is {}", b.display()),
            ("would_rewrite", Some(b)) => {
                println!(
                    "  would rewrite it, keeping the old file as {}",
                    b.display()
                )
            }
            ("rewritten", None) => println!("  rewritten"),
            ("would_rewrite", None) => println!("  would rewrite it"),
            ("skipped", _) if e.status == Status::Unverified => println!(
                "  skipped: edits by hand cannot be ruled out. --backup rewrites it and keeps \
                 the old file"
            ),
            ("skipped", _) if e.status == Status::Edited => println!(
                "  skipped: it was changed by hand. --force rewrites it and keeps the old file, \
                 to copy your changes from"
            ),
            _ => println!("  skipped"),
        }
    }
    if args.json {
        println!(
            "{}",
            serde_json::json!({ "ok": !failed, "dry_run": args.dry_run, "files": report })
        );
    } else {
        println!(
            "{} definitions: {written} rewritten, {left} left{}",
            found.len(),
            if args.dry_run {
                " (dry run, nothing written)"
            } else {
                ""
            }
        );
    }
    Ok(if failed {
        1
    } else if left > 0 {
        2
    } else {
        0
    })
}
