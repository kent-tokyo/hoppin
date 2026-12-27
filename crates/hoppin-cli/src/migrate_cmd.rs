//! `hoppin migrate`: one report over the Apache Hop, Pentaho, Talend and
//! KNIME files of a folder. The JSON has the shape of `hoppin hop analyze
//! --json`, so the web UI's migration screen reads it.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

const USAGE: &str =
    "Usage: hoppin migrate [--json] <folder>\n       hoppin migrate --out <new folder> <folder>";

#[derive(Default)]
struct Found {
    hop: bool,
    pentaho: bool,
    talend: bool,
    knime: bool,
}

fn detect(path: &Path, found: &mut Found) -> Result<(), String> {
    let entries =
        std::fs::read_dir(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        let path = entry.path();
        if ty.is_dir() {
            detect(&path, found)?;
            continue;
        }
        if entry.file_name() == "workflow.knime" {
            found.knime = true;
        }
        match path
            .extension()
            .and_then(|x| x.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("hpl" | "hwf") => found.hop = true,
            Some("ktr" | "kjb") => found.pentaho = true,
            Some("item") => found.talend = true,
            Some("knwf" | "knar") => found.knime = true,
            _ => {}
        }
    }
    Ok(())
}

/// Adds the records of one tool to the report.
fn add(tool: &str, records: &[Value], files: &mut Vec<Value>, unreadable: &mut Vec<Value>) {
    for r in records {
        let path = format!("{tool}: {}", r["path"].as_str().unwrap_or(""));
        let reason = r["reason"].as_str().or_else(|| r["error"].as_str());
        let lines: Vec<&str> = reason
            .into_iter()
            .flat_map(str::lines)
            .map(str::trim)
            .filter(|l| !l.is_empty() && *l != "cannot import:")
            .collect();
        let status = match r["status"].as_str() {
            Some("importable") => "ready",
            Some("importable_with_notes") => "ready_with_warnings",
            Some("unreadable") => {
                unreadable.push(json!({"path": path, "error": lines.join("; ")}));
                continue;
            }
            _ => "unsupported",
        };
        let mut warnings: Vec<Value> = r["notes"].as_array().cloned().unwrap_or_default();
        if let Some(n) = r["note_lines"].as_u64().filter(|n| *n > 0) {
            warnings.push(json!(format!(
                "{n} conversion notes; import the file to read them"
            )));
        }
        files.push(
            json!({"path": path, "status": status, "status_notes": lines, "warnings": warnings}),
        );
    }
}

fn report(folder: &Path) -> Result<Value, String> {
    let mut found = Found::default();
    detect(folder, &mut found)?;
    let mut files = Vec::new();
    let mut unreadable = Vec::new();
    if found.hop {
        let hop = hoppin_hop::analyze(folder, &[])?;
        let hop = serde_json::to_value(&hop).map_err(|e| e.to_string())?;
        for (key, list) in [("files", &mut files), ("unreadable", &mut unreadable)] {
            for r in hop[key].as_array().into_iter().flatten() {
                let mut r = r.clone();
                r["path"] = json!(format!("Hop: {}", r["path"].as_str().unwrap_or("")));
                list.push(r);
            }
        }
    }
    if found.pentaho {
        let (records, _, _) = crate::kettle_cmd::assess(folder, None)?;
        add("Pentaho", &records, &mut files, &mut unreadable);
    }
    if found.talend {
        let (records, _, _) = crate::talend_cmd::assess(folder)?;
        add("Talend", &records, &mut files, &mut unreadable);
    }
    if found.knime {
        let (records, _, _) = crate::knime_cmd::assess(folder)?;
        add("KNIME", &records, &mut files, &mut unreadable);
    }
    if files.is_empty() && unreadable.is_empty() {
        return Err(format!(
            "no Apache Hop (.hpl, .hwf), Pentaho (.ktr, .kjb), Talend (.item) or KNIME (workflow.knime, .knwf) files in {}",
            folder.display()
        ));
    }
    Ok(json!({"files": files, "unreadable": unreadable}))
}

/// Copies the folder, so that files converted in the copy keep their
/// relative paths and the originals are not touched.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let error = |e: std::io::Error| format!("cannot copy {}: {e}", from.display());
    std::fs::create_dir(to).map_err(|e| format!("cannot create {}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(error)? {
        let entry = entry.map_err(error)?;
        let ty = entry.file_type().map_err(error)?;
        let target = to.join(entry.file_name());
        if ty.is_dir() {
            copy(&entry.path(), &target)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), &target).map_err(error)?;
        }
        // Links are left out: they can lead outside the folder.
    }
    Ok(())
}

/// Imports one file of the copy with the tool's own `import` command.
fn import(tool: &str, path: &Path, draft: bool) -> Result<(), String> {
    let mut args = vec!["import".to_string(), path.to_string_lossy().into_owned()];
    if draft {
        args.push("--draft".to_string());
    }
    let code = match tool {
        "Hop" => crate::hop_cmd::run(&args),
        "Pentaho" => crate::kettle_cmd::run(&args),
        "Talend" => crate::talend_cmd::run(&args),
        _ => crate::knime_cmd::run(&args),
    }?;
    if code == 0 {
        Ok(())
    } else {
        Err("the import failed".into())
    }
}

fn convert_all(folder: &Path, out: &Path) -> Result<u8, String> {
    if out.exists() {
        return Err(format!(
            "{} already exists; give a folder that does not",
            out.display()
        ));
    }
    let source = hoppin_core::paths::canonicalize(folder).map_err(|e| e.to_string())?;
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = hoppin_core::paths::canonicalize(parent)
        .map_err(|e| format!("{}: {e}", parent.display()))?;
    if parent.starts_with(&source) {
        return Err("the new folder must be outside the one converted".into());
    }
    // Checked before anything is written.
    let found = report(folder)?;
    copy(folder, out)?;
    let records = found["files"].as_array().cloned().unwrap_or_default();
    let mut manual = Vec::new();
    let mut converted = 0;
    let mut drafts = 0;
    // Pentaho jobs first: they convert what they call, too.
    let mut ordered: Vec<&Value> = records.iter().collect();
    ordered.sort_by_key(|r| {
        !r["path"]
            .as_str()
            .is_some_and(|p| p.to_ascii_lowercase().ends_with(".kjb"))
    });
    for r in ordered {
        let label = r["path"].as_str().unwrap_or("");
        let (tool, relative) = label.split_once(": ").unwrap_or(("", label));
        let mut path = out.join(relative);
        // A folder that is itself one KNIME workflow is listed by name.
        if !path.exists() {
            path = out.to_path_buf();
        }
        if !r["status"].as_str().is_some_and(|s| s.starts_with("ready")) {
            let reasons: Vec<&str> = r["status_notes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let mut reason = reasons.join("; ");
            if tool != "Hop" && import(tool, &path, true).is_ok() {
                drafts += 1;
                reason.push_str("\n    A draft was written: replace its `todo` steps.");
            }
            manual.push((label.to_string(), reason));
            continue;
        }
        // Already converted as part of the job that calls it.
        if tool == "Pentaho" && crate::hop_cmd::default_output(&path).exists() {
            converted += 1;
            continue;
        }
        match import(tool, &path, false) {
            Ok(()) => converted += 1,
            Err(e) => manual.push((label.to_string(), e.replace('\n', " "))),
        }
    }
    for r in found["unreadable"].as_array().into_iter().flatten() {
        manual.push((
            r["path"].as_str().unwrap_or("").to_string(),
            r["error"].as_str().unwrap_or("unreadable").to_string(),
        ));
    }
    manual.sort();
    let mut list = format!(
        "Converted {converted} files; {} are left to do by hand, {drafts} of them with a draft.\n\
         Compare the results with the old tool's before relying on them.\n",
        manual.len()
    );
    let common = common_reasons(&manual);
    if !common.is_empty() {
        list.push_str("\nMost common reasons (files):\n");
        for (reason, count) in common {
            list.push_str(&format!("{count:6}  {reason}\n"));
        }
    }
    for (path, reason) in &manual {
        list.push_str(&format!("\n{path}\n    {reason}\n"));
    }
    let report_path = out.join("migration-report.txt");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&report_path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, list.as_bytes()))
        .map_err(|e| format!("{}: {e}", report_path.display()))?;
    println!(
        "Converted {converted} files into {}; {} are left to do by hand ({drafts} with a draft), listed in {}",
        out.display(),
        manual.len(),
        report_path.display()
    );
    Ok(0)
}

/// The reasons that stop the most files, without the name of the step each
/// is about, so that the same problem counts once per file.
fn common_reasons(manual: &[(String, String)]) -> Vec<(String, usize)> {
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for (_, reason) in manual {
        let mut seen = std::collections::BTreeSet::new();
        for part in reason.split("; ") {
            let part = part.lines().next().unwrap_or("").trim();
            // `step name (Type): problem` counts as `Type: problem`.
            let general = match part.split_once("): ") {
                Some((head, problem)) => match head.rsplit_once('(') {
                    Some((_, ty)) => format!("{ty}: {problem}"),
                    None => part.to_string(),
                },
                None => part.to_string(),
            };
            if !general.is_empty() {
                seen.insert(general);
            }
        }
        for general in seen {
            *counts.entry(general).or_default() += 1;
        }
    }
    let mut counts: Vec<(String, usize)> = counts.into_iter().filter(|c| c.1 > 1).collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counts.truncate(10);
    counts
}

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.is_empty() || args.iter().any(|a| a == "--help") {
        println!("{USAGE}");
        return Ok(0);
    }
    let mut json = false;
    let mut folder = None;
    let mut out = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--out" => out = Some(PathBuf::from(iter.next().ok_or("--out needs a folder")?)),
            a if a.starts_with('-') => return Err(format!("unknown option {a}")),
            a if folder.is_none() => folder = Some(PathBuf::from(a)),
            _ => return Err("give one folder".into()),
        }
    }
    let folder = folder.ok_or("give a folder")?;
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    if let Some(out) = out {
        if json {
            return Err("--json and --out cannot be used together".into());
        }
        return convert_all(&folder, &out);
    }
    let report = report(&folder)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
        return Ok(0);
    }
    let files = report["files"].as_array().cloned().unwrap_or_default();
    let unreadable = report["unreadable"].as_array().cloned().unwrap_or_default();
    println!("Migration check: {}", folder.display());
    for tool in ["Hop", "Pentaho", "Talend", "KNIME"] {
        let prefix = format!("{tool}: ");
        let of_tool = |v: &&Value| v["path"].as_str().is_some_and(|p| p.starts_with(&prefix));
        let all: Vec<&Value> = files.iter().filter(of_tool).collect();
        let broken = unreadable.iter().filter(of_tool).count();
        if all.is_empty() && broken == 0 {
            continue;
        }
        let ready = all
            .iter()
            .filter(|f| f["status"].as_str().is_some_and(|s| s.starts_with("ready")))
            .count();
        println!(
            "  {tool}: {ready} of {} convert{}",
            all.len() + broken,
            if broken > 0 {
                format!(" ({broken} unreadable)")
            } else {
                String::new()
            }
        );
    }
    for f in &files {
        println!(
            "  {}: {}",
            f["path"].as_str().unwrap_or(""),
            f["status"].as_str().unwrap_or("")
        );
    }
    println!("Use --json for the reasons, or open that file on the web UI's migration screen.");
    println!("Trial conversion only; compare outputs before relying on them.");
    Ok(0)
}
