//! `hoppin lineage`: what reads, writes and runs what, in a folder.

use std::path::PathBuf;

use hoppin_server::map::{self, Map};

const HELP: &str = "\
hoppin lineage: show how the pipelines and workflows of a folder depend on
each other through tables, files and calls

Usage:
  hoppin lineage [--folder DIR] [--json | --mermaid]

Reads the definitions below DIR (default: current folder) without running
them or opening any table or data file. Relative paths in a definition are
read from its own folder, as `hoppin run` does. --json prints every node and
link; --mermaid prints a diagram for Markdown.";

fn mermaid(m: &Map) -> String {
    let id = |s: &str| {
        let n = m.nodes.iter().position(|n| n.id == s).unwrap_or_default();
        format!("n{n}")
    };
    let text = |s: &str| {
        s.replace('"', "'")
            .replace(['\n', '\r'], " ")
            .replace(['<', '>'], "")
    };
    let mut out = String::from("flowchart LR\n");
    for n in &m.nodes {
        let label = if n.detail.is_empty() {
            text(&n.label)
        } else {
            format!("{}<br/>{}", text(&n.label), text(&n.detail))
        };
        let shape = match n.kind {
            "table" | "files" | "folder" => format!("([\"{label}\"])"),
            _ => format!("[\"{label}\"]"),
        };
        out.push_str(&format!("  {}{shape}\n", id(&n.id)));
    }
    for e in &m.edges {
        out.push_str(&format!(
            "  {} -->|{}| {}\n",
            id(&e.from),
            e.kind,
            id(&e.to)
        ));
    }
    out
}

fn text(m: &Map) -> String {
    let label = |id: &str| {
        m.nodes.iter().find(|n| n.id == id).map_or_else(
            || id.to_string(),
            |n| {
                n.path.clone().unwrap_or_else(|| {
                    let at = if n.detail.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", n.detail)
                    };
                    format!("{} {}{at}", n.kind, n.label)
                })
            },
        )
    };
    let mut out = String::new();
    for e in m.edges.iter().filter(|e| e.kind != "match") {
        out.push_str(&format!(
            "{} --{}--> {}\n",
            label(&e.from),
            e.kind,
            label(&e.to)
        ));
    }
    for u in &m.unknown {
        out.push_str(&format!(
            "{}: {} is only known while running, or was not found\n",
            label(&u.node),
            u.name
        ));
    }
    for n in m.nodes.iter().filter(|n| n.problem.is_some()) {
        out.push_str(&format!(
            "{}: not read: {}\n",
            label(&n.id),
            n.problem.as_deref().unwrap_or_default()
        ));
    }
    if out.is_empty() {
        out.push_str("No pipelines or workflows that read, write or run anything.\n");
    }
    out
}

pub fn run(args: &[String]) -> Result<(), String> {
    let mut folder = PathBuf::from(".");
    let (mut json, mut diagram) = (false, false);
    let mut i = 0;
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
            "--mermaid" => diagram = true,
            option => {
                return Err(format!(
                    "unknown option `{option}`; use hoppin lineage --help"
                ));
            }
        }
        i += 1;
    }
    if json && diagram {
        return Err("choose one of --json and --mermaid".into());
    }
    if !folder.is_dir() {
        return Err(format!("{}: not a folder", folder.display()));
    }
    let map = map::build(&folder, true, &[]);
    if json {
        let out = serde_json::to_string_pretty(&map).map_err(|e| e.to_string())?;
        println!("{out}");
    } else if diagram {
        print!("{}", mermaid(&map));
    } else {
        print!("{}", text(&map));
    }
    Ok(())
}
