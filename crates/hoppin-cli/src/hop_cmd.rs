//! `hoppin hop`: Apache Hop projects.

use std::path::PathBuf;

pub const HELP: &str = "\
hoppin hop: Apache Hop projects (.hpl pipelines, .hwf workflows)

Usage:
  hoppin hop analyze [--env FILE]... [--json] <project folder | file.hpl | file.hwf>
  hoppin hop import  [--env FILE]... [-o FILE] [--force] <file.hpl>

analyze   reads every pipeline and workflow (and project-config.json,
          metadata/rdbms connections) and reports what it takes to move
          them to Hoppin: transform and action types with Hoppin's support,
          how many files each roadmap phase covers, and settings to check
          (undefined variables, connections that are not defined, pipelines
          that are run but do not exist). Nothing is changed or run.

import    converts a pipeline to a Hoppin pipeline definition (run it with
          `hoppin run`). Written next to the .hpl as <name>.hoppin.toml
          unless -o says otherwise; an existing file is kept unless --force.
          Settings Hoppin does not carry over are listed. Phase 1 imports one
          chain from one input to one output (CSV / text / Excel input,
          Select Values, Filter Rows, Add Constants, Dummy, text / Excel
          output); `analyze` says what other pipelines need.

Options:
  --env FILE   a Hop environment file (JSON with \"variables\"); its
               variables count as defined. Can be given more than once.
  --json       the report as JSON

Coming next (see ROADMAP.md): database steps in `import`, `hoppin hop compare`.
";

pub fn run(args: &[String]) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => {
            print!("{HELP}");
            Ok(0)
        }
        Some("analyze") => analyze(&args[1..]),
        Some("import") => import(&args[1..]),
        Some(cmd @ "compare") => Err(format!(
            "`hoppin hop {cmd}` is not available yet (ROADMAP.md, Phase 0 and 1); \
             `hoppin hop analyze` and `hoppin hop import` work today"
        )),
        Some(other) => Err(format!(
            "unknown command `hoppin hop {other}` (try `hoppin hop analyze <folder>`)"
        )),
    }
}

fn analyze(args: &[String]) -> Result<u8, String> {
    let mut env = Vec::new();
    let mut json = false;
    let mut path: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(0);
            }
            "--json" => json = true,
            "--env" => env.push(PathBuf::from(
                it.next()
                    .ok_or("--env needs a file (a Hop environment JSON file)")?,
            )),
            s if s.starts_with('-') => {
                return Err(format!("unknown option {s} (see `hoppin hop --help`)"));
            }
            s => {
                if let Some(p) = &path {
                    return Err(format!(
                        "give one project folder or file (got {} and {s})",
                        p.display()
                    ));
                }
                path = Some(PathBuf::from(s));
            }
        }
    }
    let path = path.ok_or(
        "give a Hop project folder or a .hpl / .hwf file, for example: hoppin hop analyze ./hop-project",
    )?;
    let report = hoppin_hop::analyze(&path, &env)?;
    if json {
        let s = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
        println!("{s}");
    } else {
        print!("{}", report.to_text());
    }
    Ok(0)
}

fn import(args: &[String]) -> Result<u8, String> {
    let mut env = Vec::new();
    let mut out: Option<PathBuf> = None;
    let mut force = false;
    let mut path: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(0);
            }
            "--force" => force = true,
            "-o" | "--output" => {
                out = Some(PathBuf::from(it.next().ok_or("-o needs a file name")?))
            }
            "--env" => env.push(PathBuf::from(
                it.next()
                    .ok_or("--env needs a file (a Hop environment JSON file)")?,
            )),
            s if s.starts_with('-') => {
                return Err(format!("unknown option {s} (see `hoppin hop --help`)"));
            }
            s => {
                if path.is_some() {
                    return Err("give one .hpl file".into());
                }
                path = Some(PathBuf::from(s));
            }
        }
    }
    let path = path.ok_or("give a .hpl file, for example: hoppin hop import sales.hpl")?;
    let imported = hoppin_hop::import::import(&path, &env)?;
    let out = out.unwrap_or_else(|| {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        path.with_file_name(format!("{stem}.hoppin.toml"))
    });
    if out.exists() && !force {
        return Err(format!(
            "{} already exists; use --force to replace it or -o for another name",
            out.display()
        ));
    }
    let same_folder =
        out.parent().map(|p| p.canonicalize().ok()) == path.parent().map(|p| p.canonicalize().ok());
    let mut text = imported.definition.to_toml();
    if !imported.notes.is_empty() {
        let mut head = String::from("# Imported from ");
        head.push_str(
            &path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        head.push_str(". Not carried over:\n");
        for n in &imported.notes {
            head.push_str("#   ");
            head.push_str(n);
            head.push('\n');
        }
        text = head + &text;
    }
    std::fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))?;
    println!(
        "{} -> {} ({} steps)",
        path.display(),
        out.display(),
        imported.definition.steps.len()
    );
    for n in &imported.notes {
        println!("  note: {n}");
    }
    if !same_folder {
        println!(
            "  note: relative paths in the definition are relative to its own folder ({})",
            out.parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        );
    }
    println!("Run it with: hoppin run {}", out.display());
    Ok(0)
}
