//! Which commands go to the audit log: those that change or start something.
//! Only the command and the file or name it was about are kept, never the
//! values it was given.

use std::path::PathBuf;

/// What to write down about a command, taken before it runs.
#[derive(Debug, PartialEq)]
pub struct Note {
    pub command: String,
    pub target: String,
    pub folder: PathBuf,
}

/// The value after `flag`, as `--flag V` or `--flag=V`.
fn value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter().enumerate().find_map(|(i, a)| {
        if a == flag {
            args.get(i + 1).map(String::as_str)
        } else {
            a.strip_prefix(flag)?.strip_prefix('=')
        }
    })
}

/// The first argument that names a definition.
fn definition(args: &[String]) -> Option<&str> {
    args.iter().map(String::as_str).find(|a| {
        !a.starts_with('-')
            && !a.contains('=')
            && [".toml", ".hpl", ".hwf", ".ktr", ".kjb"]
                .iter()
                .any(|e| a.to_ascii_lowercase().ends_with(e))
    })
}

pub fn note(args: &[String]) -> Option<Note> {
    let command = args.first()?.as_str();
    let rest = &args[1..];
    let has = |flag: &str| rest.iter().any(|a| a == flag);
    if has("--help") || has("-h") {
        return None;
    }
    let sub = rest.first().map(String::as_str).unwrap_or_default();
    let (words, target) = match command {
        "run" if !has("--check") => (1, definition(rest)),
        "replace" if has("--execute") => (1, value(rest, "--table")),
        "snowflake-copy" | "snowflake-schema" if has("--execute") => (1, value(rest, "--table")),
        "rejects" if has("--execute") => (2, value(rest, "--pipeline")),
        "db" if matches!(sub, "load" | "copy") => (2, value(rest, "--table")),
        "hop" | "kettle" if sub == "import" && !has("--dry-run") => (2, definition(&rest[1..])),
        "users" if matches!(sub, "add" | "password" | "remove") => {
            (2, rest.get(1).map(String::as_str))
        }
        "users" if sub == "off" => (2, None),
        "service" if matches!(sub, "install" | "uninstall") && !has("--dry-run") => {
            (2, value(rest, "--name"))
        }
        "mcp" if sub == "review" => (2, rest.get(2).map(String::as_str)),
        _ => return None,
    };
    let folder = match command {
        "users" | "service" => value(rest, "--folder"),
        "mcp" => rest.get(1).map(String::as_str),
        _ => None,
    };
    Some(Note {
        command: format!("hoppin {}", args[..words].join(" ")),
        target: target.unwrap_or_default().to_string(),
        folder: folder.map_or_else(|| PathBuf::from("."), PathBuf::from),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(line: &str) -> Option<(String, String)> {
        let args: Vec<String> = line.split(' ').map(String::from).collect();
        note(&args).map(|n| (n.command, n.target))
    }

    #[test]
    fn what_changes_is_noted_without_its_values() {
        let some = |c: &str, t: &str| Some((c.to_string(), t.to_string()));
        assert_eq!(
            of("run --param PASSWORD=x.toml job.toml"),
            some("hoppin run", "job.toml")
        );
        assert_eq!(of("users add kim --admin"), some("hoppin users add", "kim"));
        assert_eq!(of("users off"), some("hoppin users off", ""));
        assert_eq!(
            of("db load --url postgres://a:b@c/d --table t x.csv"),
            some("hoppin db load", "t")
        );
        assert_eq!(
            of("replace --table=S --execute a.xlsx"),
            some("hoppin replace", "S")
        );
        for quiet in [
            "run --check job.toml",
            "run --help",
            "users list",
            "replace --table S a.xlsx",
            "hop import a.hpl --dry-run",
            "db check --url u",
            "inspect a.csv",
        ] {
            assert_eq!(of(quiet), None, "{quiet}");
        }
    }
}
