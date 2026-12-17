//! `hoppin hop`: Apache Hop projects.

use std::path::PathBuf;

pub const HELP: &str = "\
hoppin hop: Apache Hop projects (.hpl pipelines, .hwf workflows)

Usage:
  hoppin hop analyze [--env FILE]... [--json] <project folder | file.hpl | file.hwf>

analyze   reads every pipeline and workflow (and project-config.json,
          metadata/rdbms connections) and reports what it takes to move
          them to Hoppin: transform and action types with Hoppin's support,
          how many files each roadmap phase covers, and settings to check
          (undefined variables, connections that are not defined, pipelines
          that are run but do not exist). Nothing is changed or run.

Options:
  --env FILE   a Hop environment file (JSON with \"variables\"); its
               variables count as defined. Can be given more than once.
  --json       the report as JSON

Coming next (see ROADMAP.md, Phase 0 and 1): `hoppin hop import` and
`hoppin hop compare`.
";

pub fn run(args: &[String]) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => {
            print!("{HELP}");
            Ok(0)
        }
        Some("analyze") => analyze(&args[1..]),
        Some(cmd @ ("import" | "compare")) => Err(format!(
            "`hoppin hop {cmd}` is not available yet (ROADMAP.md, Phase 0 and 1); \
             `hoppin hop analyze` works today"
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
