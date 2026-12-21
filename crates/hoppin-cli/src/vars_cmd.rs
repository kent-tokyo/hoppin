//! `hoppin vars`: every parameter of a pipeline or workflow definition with
//! its resolved value and where the value came from.

use std::path::PathBuf;

use hoppin_engine::definition::{self, substitute};
use hoppin_engine::runner::{RunOptions, Source, read_env_file};
use hoppin_engine::workflow;

pub const HELP: &str = "\
hoppin vars: show the values a definition would run with

Usage:
  hoppin vars [--param NAME=VALUE]... [--env-file FILE] [--json] <file.toml>

Lists every parameter of a pipeline or workflow definition with the value
`hoppin run` would use and where it comes from, in this order:
  --param NAME=VALUE  >  environment variable  >  --env-file  >  default
Values of names with PASSWORD, PWD, SECRET, TOKEN, KEY or CREDENTIAL in
them, and passwords inside URLs, are masked. A ${NAME} in the file that no
parameter, environment variable or environment file defines is listed as
undefined, and the exit status is then 1.

Options:
  --param NAME=VALUE  a value, as for `hoppin run`
  --env-file FILE     NAME=VALUE lines (# comments), as for `hoppin run`
  --json              the list as JSON
";

/// One resolved value.
struct Var {
    name: String,
    value: Option<String>,
    source: Option<Source>,
    secret: bool,
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut params = Vec::new();
    let mut env_file = Vec::new();
    let mut json = false;
    let mut file: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(0);
            }
            "--json" => json = true,
            "--param" | "-p" => {
                let v = it
                    .next()
                    .ok_or("--param needs NAME=VALUE, for example --param YM=202611")?;
                params.push(crate::run_cmd::split_param(v)?);
            }
            "--env-file" => {
                let f = it
                    .next()
                    .ok_or("--env-file needs a file of NAME=VALUE lines")?;
                env_file.extend(read_env_file(std::path::Path::new(f))?);
            }
            s if s.starts_with('-') => {
                return Err(format!("unknown option {s} (see `hoppin vars --help`)"));
            }
            s => {
                if file.is_some() {
                    return Err(format!("give one definition file (got a second one: {s})"));
                }
                file = Some(PathBuf::from(s));
            }
        }
    }
    let file = file.ok_or("give a definition file, for example: hoppin vars sales.toml")?;
    let src = std::fs::read_to_string(&file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let declared = if workflow::is_workflow(&src) {
        workflow::parse(&src)
            .map_err(|e| format!("{}: {e}", file.display()))?
            .parameters
    } else {
        definition::read(&file)?.parameters
    };
    let opts = RunOptions {
        base_dir: PathBuf::from("."),
        params,
        use_env: true,
        env_file,
        state_file: None,
        full: false,
        progress: None,
        cancel: None,
        reject_file: None,
        resume_from: None,
        result_rows: None,
        capture: None,
        fail_on_rejected: false,
    };
    let vars = resolve(&declared, &opts, &src);
    let undefined = vars.iter().filter(|v| v.value.is_none()).count();
    if json {
        let list: Vec<serde_json::Value> = vars
            .iter()
            .map(|v| {
                serde_json::json!({
                    "name": v.name,
                    "value": v.value.as_ref().map(|x| shown(v, x)),
                    "source": v.source.map(|s| s.name()).unwrap_or("undefined"),
                    "masked": v.secret,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "variables": list })).expect("JSON")
        );
    } else {
        let width = vars
            .iter()
            .map(|v| v.name.chars().count())
            .max()
            .unwrap_or(0);
        for v in &vars {
            let pad = " ".repeat(width - v.name.chars().count());
            match (&v.value, v.source) {
                (Some(x), Some(s)) => {
                    println!("{}{pad}  {}  ({})", v.name, shown(v, x), s.name())
                }
                _ => println!("{}{pad}  (undefined)", v.name),
            }
        }
        if undefined > 0 {
            eprintln!(
                "{undefined} name(s) have no value; add them under [parameters], set the environment variable or pass --param NAME=VALUE"
            );
        }
    }
    Ok(if undefined > 0 { 1 } else { 0 })
}

/// The declared parameters, then other names the file uses.
fn resolve(declared: &[(String, String)], opts: &RunOptions, src: &str) -> Vec<Var> {
    let mut vars: Vec<Var> = declared
        .iter()
        .map(|(k, d)| {
            let (value, source) = match opts.given(k) {
                Some((v, s)) => (v, s),
                None => (d.clone(), Source::Default),
            };
            Var {
                name: k.clone(),
                value: Some(value),
                source: Some(source),
                secret: is_secret(k),
            }
        })
        .collect();
    for name in used_names(src) {
        if vars.iter().any(|v| v.name == name) {
            continue;
        }
        let given = opts.given(&name);
        vars.push(Var {
            secret: is_secret(&name),
            source: given.as_ref().map(|(_, s)| *s),
            value: given.map(|(v, _)| v),
            name,
        });
    }
    // Values may use other values.
    for _ in 0..8 {
        let snapshot: Vec<(String, Option<String>)> = vars
            .iter()
            .map(|v| (v.name.clone(), v.value.clone()))
            .collect();
        for v in &mut vars {
            if let Some(x) = &v.value
                && x.contains("${")
            {
                let lookup = |n: &str| {
                    snapshot
                        .iter()
                        .find(|(k, _)| k == n)
                        .and_then(|(_, v)| v.clone())
                        .or_else(|| opts.given(n).map(|(v, _)| v))
                };
                if let Ok(r) = substitute(x, &lookup) {
                    v.value = Some(r);
                }
            }
        }
    }
    vars
}

/// Names in `${NAME}` without a `:-default`.
fn used_names(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(i) = rest.find("${") {
        let after = &rest[i + 2..];
        let Some(j) = after.find('}') else { break };
        let inner = after[..j].trim();
        if !inner.contains(":-") && !inner.is_empty() && !out.iter().any(|n| n == inner) {
            out.push(inner.to_string());
        }
        rest = &after[j + 1..];
    }
    out
}

pub fn is_secret(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["PASS", "PWD", "SECRET", "TOKEN", "KEY", "CREDENTIAL"]
        .iter()
        .any(|s| n.contains(s))
}

fn shown(v: &Var, value: &str) -> String {
    if v.secret && !value.is_empty() {
        return "********".into();
    }
    mask_url_password(value)
}

/// `postgres://etl:secret@host/db` → `postgres://etl:********@host/db`.
pub fn mask_url_password(s: &str) -> String {
    let Some(scheme) = s.find("://") else {
        return s.to_string();
    };
    let rest = &s[scheme + 3..];
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let auth = &rest[..end];
    let Some(at) = auth.rfind('@') else {
        return s.to_string();
    };
    let Some(colon) = auth[..at].find(':') else {
        return s.to_string();
    };
    format!(
        "{}{}:********{}",
        &s[..scheme + 3],
        &auth[..colon],
        &s[scheme + 3 + at..]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks() {
        assert_eq!(
            mask_url_password("postgres://etl:p@ss@db:5432/dwh"),
            "postgres://etl:********@db:5432/dwh"
        );
        assert_eq!(mask_url_password("sqlite://a.db"), "sqlite://a.db");
        assert!(is_secret("DWH_PASSWORD") && !is_secret("YM"));
        assert_eq!(used_names("a ${YM} ${X:-1} ${YM}"), ["YM"]);
    }
}
