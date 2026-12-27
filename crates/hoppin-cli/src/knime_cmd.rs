//! `hoppin knime`: inventory and conversion of KNIME workflows, from a
//! workflow folder or a `.knwf` export.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use hoppin_hop::knime;

const USAGE: &str = "Usage: hoppin knime analyze [--json] <workflow folder | file.knwf | directory>\n       hoppin knime import [--draft | -o FILE] <workflow folder | file.knwf>";

/// The largest settings file read from an export.
const LIMIT: u64 = 16 * 1024 * 1024;

/// Where a workflow is.
enum Source {
    Folder(PathBuf),
    /// An export and the folder of the workflow inside it.
    Export(PathBuf, String),
    /// An export that cannot be opened.
    Broken(PathBuf, String),
}

impl Source {
    fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        match self {
            Source::Broken(_, error) => Err(error.clone()),
            Source::Folder(folder) => {
                std::fs::read(folder.join(name)).map_err(|e| format!("cannot read {name}: {e}"))
            }
            Source::Export(path, root) => {
                let mut archive = open(path)?;
                let entry = archive
                    .by_name(&format!("{root}{name}"))
                    .map_err(|e| format!("cannot read {name}: {e}"))?;
                let mut bytes = Vec::new();
                entry
                    .take(LIMIT)
                    .read_to_end(&mut bytes)
                    .map_err(|e| format!("cannot read {name}: {e}"))?;
                Ok(bytes)
            }
        }
    }

    fn name(&self) -> String {
        let name = match self {
            Source::Folder(folder) => folder
                .canonicalize()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_owned())),
            Source::Export(path, _) | Source::Broken(path, _) => {
                path.file_stem().map(|n| n.to_owned())
            }
        };
        name.map_or_else(|| "workflow".into(), |n| n.to_string_lossy().into_owned())
    }
}

fn open(path: &Path) -> Result<zip::ZipArchive<std::fs::File>, String> {
    let file =
        std::fs::File::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    zip::ZipArchive::new(file).map_err(|e| format!("{}: {e}", path.display()))
}

/// The workflows of an export: the top-most folders with `workflow.knime`.
fn exported(path: &Path) -> Result<Vec<Source>, String> {
    let archive = open(path)?;
    let mut roots: Vec<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .filter_map(|n| n.strip_suffix("workflow.knime").map(str::to_string))
        .filter(|root| root.is_empty() || root.ends_with('/'))
        .collect();
    roots.sort_by_key(String::len);
    let mut top: Vec<String> = Vec::new();
    for root in roots {
        if !top.iter().any(|t| root.starts_with(t.as_str())) {
            top.push(root);
        }
    }
    Ok(top
        .into_iter()
        .map(|root| Source::Export(path.to_path_buf(), root))
        .collect())
}

fn find(path: &Path, found: &mut Vec<(PathBuf, Source)>) -> Result<(), String> {
    if path.is_file() {
        if path
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| x.eq_ignore_ascii_case("knwf") || x.eq_ignore_ascii_case("knar"))
        {
            match exported(path) {
                Ok(sources) => found.extend(sources.into_iter().map(|s| (path.to_path_buf(), s))),
                Err(e) => found.push((path.to_path_buf(), Source::Broken(path.to_path_buf(), e))),
            }
        }
        return Ok(());
    }
    if path.join("workflow.knime").is_file() {
        // Folders below are its metanodes and components.
        found.push((path.to_path_buf(), Source::Folder(path.to_path_buf())));
        return Ok(());
    }
    let entries =
        std::fs::read_dir(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_type().map_err(|e| e.to_string())?.is_symlink() {
            find(&entry.path(), found)?;
        }
    }
    Ok(())
}

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.is_empty() || args.iter().any(|a| a == "--help") {
        println!("{USAGE}");
        return Ok(0);
    }
    match args[0].as_str() {
        "analyze" => analyze(&args[1..]),
        "import" => import(&args[1..]),
        _ => Err("commands: hoppin knime analyze or hoppin knime import (see --help)".into()),
    }
}

type Assessment = (
    Vec<serde_json::Value>,
    BTreeMap<String, usize>,
    BTreeMap<&'static str, usize>,
);

/// Trial converts every workflow below `input`: one record each, the node
/// counts and the status counts.
pub fn assess(input: &Path) -> Result<Assessment, String> {
    let mut sources = Vec::new();
    find(input, &mut sources)?;
    sources.sort_by(|a, b| a.0.cmp(&b.0));
    if sources.is_empty() {
        return Err(format!("no KNIME workflows in {}", input.display()));
    }
    let mut types = BTreeMap::<String, usize>::new();
    let mut statuses = BTreeMap::<&'static str, usize>::new();
    let mut records = Vec::new();
    for (path, source) in sources {
        let label = match path.strip_prefix(input) {
            Ok(rest) if !rest.as_os_str().is_empty() => rest.to_string_lossy().into_owned(),
            _ => source.name(),
        };
        let read = |name: &str| source.read(name);
        let record = knime::inventory(&read);
        let (status, reason, notes, nodes) = match record {
            Ok(nodes) => {
                for n in &nodes {
                    *types.entry(n.clone()).or_default() += 1;
                }
                match knime::convert(&read, &source.name()) {
                    Ok(w) if w.notes.is_empty() => ("importable", None, Vec::new(), nodes),
                    Ok(w) => ("importable_with_notes", None, w.notes, nodes),
                    Err(e) => ("not_importable", Some(e), Vec::new(), nodes),
                }
            }
            Err(e) => ("unreadable", Some(e), Vec::new(), Vec::new()),
        };
        *statuses.entry(status).or_default() += 1;
        records.push(serde_json::json!({"path": label, "nodes": nodes, "status": status, "reason": reason, "notes": notes}));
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
    let input = input.ok_or("give a workflow folder, a .knwf file or a directory")?;
    let (records, types, statuses) = assess(&input)?;
    if json {
        let report = serde_json::json!({"assessment": "trial_conversion", "files": records, "types": types, "summary": statuses});
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
        return Ok(0);
    }
    println!("KNIME inventory: {}", input.display());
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
    println!("Trial conversion only; compare the output with KNIME's before use.");
    Ok(0)
}

fn import(args: &[String]) -> Result<u8, String> {
    let mut input = None;
    let mut output = None;
    let mut draft = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-o" => output = Some(PathBuf::from(iter.next().ok_or("-o needs a file")?)),
            "--draft" => draft = true,
            a if a.starts_with('-') => return Err(format!("unknown option {a}")),
            a if input.is_none() => input = Some(PathBuf::from(a)),
            _ => return Err("give one workflow".into()),
        }
    }
    let input = input.ok_or("give a workflow folder or a .knwf file")?;
    let mut sources = Vec::new();
    if input.is_dir() && !input.join("workflow.knime").is_file() {
        return Err(format!("{} has no workflow.knime", input.display()));
    }
    find(&input, &mut sources)?;
    let [(_, source)] = sources.as_slice() else {
        return Err(format!(
            "{} holds {} workflows; import one workflow folder at a time",
            input.display(),
            sources.len()
        ));
    };
    if draft && output.is_some() {
        return Err("a draft is named after its input; leave out -o".into());
    }
    let read = |name: &str| source.read(name);
    let converted = if draft {
        knime::convert_draft(&read, &source.name())?
    } else {
        knime::convert(&read, &source.name())?
    };
    // Paths relative to a workflow folder stay valid inside it.
    let output = output.unwrap_or_else(|| match source {
        Source::Folder(folder) => folder.join("workflow.hoppin.toml"),
        Source::Export(path, _) | Source::Broken(path, _) => path.with_extension("hoppin.toml"),
    });
    let output = if draft {
        crate::draft_name(&output)
    } else {
        output
    };
    if matches!(source, Source::Export(..)) && converted.pipeline.contains("${HOPPIN_DIR}") {
        return Err(
            "the workflow reads files stored inside the export; unzip it and import the folder"
                .into(),
        );
    }
    let mut text: String = converted
        .notes
        .iter()
        .flat_map(|n| n.lines())
        .chain(["converted from KNIME; compare the output with KNIME's before relying on it"])
        .map(|line| format!("# {line}\n"))
        .collect();
    text.push_str(&converted.pipeline);
    if draft {
        hoppin_hop::draft::guard(&mut text);
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(|e| format!("{}: {e}", output.display()))?;
    println!("created {}", output.display());
    Ok(0)
}
