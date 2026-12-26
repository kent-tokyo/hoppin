//! `hoppin migrate`: one report over the Apache Hop, Pentaho, Talend and
//! KNIME files of a folder. The JSON has the shape of `hoppin hop analyze
//! --json`, so the web UI's migration screen reads it.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

const USAGE: &str = "Usage: hoppin migrate [--json] <folder>";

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

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.is_empty() || args.iter().any(|a| a == "--help") {
        println!("{USAGE}");
        return Ok(0);
    }
    let mut json = false;
    let mut folder = None;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            a if a.starts_with('-') => return Err(format!("unknown option {a}")),
            a if folder.is_none() => folder = Some(PathBuf::from(a)),
            _ => return Err("give one folder".into()),
        }
    }
    let folder = folder.ok_or("give a folder")?;
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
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
