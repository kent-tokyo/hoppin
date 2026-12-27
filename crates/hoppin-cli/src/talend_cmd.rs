//! `hoppin talend`: inventory and conversion of Talend Studio jobs.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use hoppin_hop::talend;

const USAGE: &str = "Usage: hoppin talend analyze [--json] <file.item | directory>\n       hoppin talend import [--draft] <file.item>";

fn files(path: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    if path.is_file() {
        found.push(path.to_path_buf());
        return Ok(());
    }
    let entries =
        std::fs::read_dir(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        let path = entry.path();
        if ty.is_dir() {
            files(&path, found)?;
        } else if ty.is_file()
            && path
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| x.eq_ignore_ascii_case("item"))
        {
            found.push(path);
        }
    }
    Ok(())
}

fn stem(path: &Path) -> String {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    talend::stem(&name).to_string()
}

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.is_empty() || args.iter().any(|a| a == "--help") {
        println!("{USAGE}");
        return Ok(0);
    }
    match args[0].as_str() {
        "analyze" => analyze(&args[1..]),
        "import" => import(&args[1..]),
        _ => Err("commands: hoppin talend analyze or hoppin talend import (see --help)".into()),
    }
}

type Assessment = (
    Vec<serde_json::Value>,
    BTreeMap<String, usize>,
    BTreeMap<&'static str, usize>,
);

/// Trial converts every job below `input`: one record each, the component
/// counts and the status counts.
pub fn assess(input: &Path) -> Result<Assessment, String> {
    let mut paths = Vec::new();
    files(input, &mut paths)?;
    paths.sort();
    let mut types = BTreeMap::<String, usize>::new();
    let mut statuses = BTreeMap::<&'static str, usize>::new();
    let mut records = Vec::new();
    for path in paths {
        let label = if input.is_file() {
            path.file_name().unwrap_or_default().to_string_lossy()
        } else {
            path.strip_prefix(input).unwrap_or(&path).to_string_lossy()
        };
        let record = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| Ok(talend::inventory(&bytes)?.map(|c| (bytes, c))));
        match record {
            // Metadata, context and routine items are not jobs.
            Ok(None) => {}
            Ok(Some((bytes, components))) => {
                for c in &components {
                    *types.entry(c.clone()).or_default() += 1;
                }
                let (status, reason, notes) = match talend::convert(&bytes, &stem(&path)) {
                    Ok(job) if job.notes.is_empty() => ("importable", None, Vec::new()),
                    Ok(job) => ("importable_with_notes", None, job.notes),
                    Err(e) => ("not_importable", Some(e), Vec::new()),
                };
                *statuses.entry(status).or_default() += 1;
                records.push(serde_json::json!({"path": label, "components": components, "status": status, "reason": reason, "notes": notes}));
            }
            Err(error) => {
                *statuses.entry("unreadable").or_default() += 1;
                records.push(
                    serde_json::json!({"path": label, "status": "unreadable", "reason": error}),
                );
            }
        }
    }
    Ok((records, types, statuses))
}

fn analyze(args: &[String]) -> Result<u8, String> {
    let mut json = false;
    let mut input = None;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            a if a.starts_with('-') => return Err(format!("unknown option {a}")),
            a if input.is_none() => input = Some(PathBuf::from(a)),
            _ => return Err("give one file or directory".into()),
        }
    }
    let input = input.ok_or("give a .item file or a directory")?;
    let (records, types, statuses) = assess(&input)?;
    if records.is_empty() {
        return Err(format!("no Talend jobs (*.item) in {}", input.display()));
    }
    if json {
        let report = serde_json::json!({"assessment": "trial_conversion", "files": records, "types": types, "summary": statuses});
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
        return Ok(0);
    }
    println!("Talend inventory: {}", input.display());
    for file in &records {
        println!(
            "  {}: {}",
            file["path"].as_str().unwrap_or(""),
            file["status"].as_str().unwrap_or("")
        );
        if let Some(reason) = file["reason"].as_str() {
            for line in reason.lines() {
                println!("    {}", line.trim());
            }
        }
    }
    let counts = statuses
        .iter()
        .map(|(status, count)| format!("{status}: {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    println!("Summary: {counts}");
    println!("Trial conversion only; compare the output with Talend's before use.");
    Ok(0)
}

fn import(args: &[String]) -> Result<u8, String> {
    let draft = args.iter().any(|a| a == "--draft");
    let rest: Vec<&String> = args.iter().filter(|a| *a != "--draft").collect();
    let input = match rest.as_slice() {
        [one] if !one.starts_with('-') => PathBuf::from(one),
        _ => return Err("give one .item file".into()),
    };
    let bytes =
        std::fs::read(&input).map_err(|e| format!("cannot read {}: {e}", input.display()))?;
    let mut job = if draft {
        talend::convert_draft(&bytes, &stem(&input))?
    } else {
        talend::convert(&bytes, &stem(&input))?
    };
    if draft {
        for (name, text) in &mut job.files {
            *name = crate::draft_text(name);
            *text = crate::draft_text(text);
        }
        if let Some((_, main)) = job.files.first_mut() {
            hoppin_hop::draft::guard(main);
        }
    }
    let folder = input.parent().unwrap_or(Path::new(""));
    let notes: String = job
        .notes
        .iter()
        .flat_map(|n| n.lines())
        .chain(["converted from Talend; compare the output with Talend's before relying on it"])
        .map(|line| format!("# {line}\n"))
        .collect();
    // Create every file exclusively, and remove them all if one fails.
    let mut created: Vec<PathBuf> = Vec::new();
    for (i, (name, text)) in job.files.iter().enumerate() {
        let path = folder.join(name);
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| {
                created.push(path.clone());
                if i == 0 {
                    file.write_all(notes.as_bytes())?;
                }
                file.write_all(text.as_bytes())
            });
        if let Err(e) = written {
            for p in &created {
                let _ = std::fs::remove_file(p);
            }
            return Err(format!("{}: {e}", path.display()));
        }
    }
    for path in &created {
        println!("created {}", path.display());
    }
    Ok(0)
}
