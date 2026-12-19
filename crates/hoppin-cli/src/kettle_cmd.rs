//! Inventory of Pentaho Data Integration transformation and job files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hoppin_hop::xml::{self, Element};

fn files(path: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    if path.is_file() {
        found.push(path.to_path_buf());
    } else {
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
                    .is_some_and(|s| s.eq_ignore_ascii_case("ktr") || s.eq_ignore_ascii_case("kjb"))
            {
                found.push(path);
            }
        }
    }
    Ok(())
}

fn inventory(root: &Element) -> Result<(&'static str, Vec<String>), String> {
    let (kind, nodes): (&str, Vec<&Element>) = match root.name.as_str() {
        "transformation" => ("transformation", root.children_named("step").collect()),
        "job" => (
            "job",
            root.child("entries")
                .map(|e| e.children_named("entry").collect())
                .unwrap_or_default(),
        ),
        other => return Err(format!("unexpected root element <{other}>")),
    };
    let mut types = Vec::with_capacity(nodes.len());
    for node in nodes {
        let kind = node
            .text_of("type")
            .ok_or("a step or job entry has no type")?;
        types.push(kind.to_string());
    }
    Ok((kind, types))
}

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.is_empty() || args == ["--help"] || args == ["analyze", "--help"] {
        println!("Usage: hoppin kettle analyze [--json] <file.ktr | file.kjb | directory>");
        return Ok(0);
    }
    if args[0] != "analyze" {
        return Err("use: hoppin kettle analyze [--json] <file.ktr | file.kjb | directory>".into());
    }
    let mut json = false;
    let mut input = None;
    for arg in &args[1..] {
        if arg == "--json" {
            json = true;
        } else if arg.starts_with('-') {
            return Err(format!("unknown option {arg}"));
        } else if input.replace(PathBuf::from(arg)).is_some() {
            return Err("give one file or directory".into());
        }
    }
    let input = input.ok_or("give a .ktr, .kjb or directory")?;
    let mut paths = Vec::new();
    files(&input, &mut paths)?;
    paths.sort();
    if paths.is_empty() {
        return Err(format!("no .ktr or .kjb files in {}", input.display()));
    }
    let mut types = BTreeMap::<String, usize>::new();
    let mut records = Vec::new();
    for path in paths {
        let record = (|| {
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            let root = xml::parse(&bytes)?;
            let (kind, steps) = inventory(&root)?;
            for ty in &steps {
                *types.entry(ty.clone()).or_default() += 1;
            }
            Ok::<_, String>((kind, steps.len()))
        })();
        let label = if input.is_file() {
            path.file_name().unwrap_or_default().to_string_lossy()
        } else {
            path.strip_prefix(&input).unwrap_or(&path).to_string_lossy()
        };
        match record {
            Ok((kind, steps)) => {
                records.push(serde_json::json!({"path": label, "kind": kind, "steps": steps}))
            }
            Err(error) => records.push(serde_json::json!({"path": label, "error": error})),
        }
    }
    let report =
        serde_json::json!({"assessment": "not_assessed", "files": records, "types": types});
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
    } else {
        println!("Pentaho inventory: {}", input.display());
        for file in report["files"].as_array().expect("files") {
            if let Some(error) = file.get("error") {
                println!(
                    "  {}: error: {}",
                    file["path"].as_str().unwrap_or(""),
                    error.as_str().unwrap_or("")
                );
            } else {
                println!(
                    "  {}: {} ({} steps)",
                    file["path"].as_str().unwrap_or(""),
                    file["kind"].as_str().unwrap_or(""),
                    file["steps"]
                );
            }
        }
        println!("This inventory does not yet assess importability.");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_pentaho_xml_roots() {
        let ktr = xml::parse(
            br#"<transformation><step><name>x</name><type>Dummy</type></step></transformation>"#,
        )
        .unwrap();
        assert_eq!(
            inventory(&ktr).unwrap(),
            ("transformation", vec!["Dummy".into()])
        );
        let kjb = xml::parse(
            br#"<job><entries><entry><name>s</name><type>SPECIAL</type></entry></entries></job>"#,
        )
        .unwrap();
        assert_eq!(inventory(&kjb).unwrap(), ("job", vec!["SPECIAL".into()]));
        let malformed = xml::parse(b"<transformation><step/></transformation>").unwrap();
        assert!(inventory(&malformed).is_err());
    }
}
