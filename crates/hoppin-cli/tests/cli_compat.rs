//! The commands and options that `docs/compatibility.md` promises to keep.
//!
//! `fixtures/compat/cli.json` lists, for each command, the `--options` its help
//! names. A name in it must stay; adding new ones is fine (add them to the file
//! when they are released, with
//! `HOPPIN_UPDATE_COMPAT=1 cargo test -p hoppin --test cli_compat`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

mod common;
use common::hoppin;

/// Commands listed by `hoppin --help`, as the words after `hoppin`.
fn commands(usage: &str) -> BTreeSet<Vec<String>> {
    let mut found = BTreeSet::new();
    for line in usage.lines() {
        let Some(rest) = line.strip_prefix("  hoppin ") else {
            continue;
        };
        let mut words = rest.split_whitespace();
        let Some(first) = words.next().filter(|w| !w.starts_with('-')) else {
            continue;
        };
        let second = words.next().unwrap_or("");
        let plain = |w: &str| {
            !w.is_empty()
                && w.chars()
                    .all(|c| c.is_ascii_lowercase() || c == '-' || c == '|')
        };
        if plain(second) && !second.starts_with('-') {
            for sub in second.split('|') {
                found.insert(vec![first.to_string(), sub.to_string()]);
            }
        }
        found.insert(vec![first.to_string()]);
    }
    found
}

fn options(help: &str) -> BTreeSet<String> {
    help.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|w| w.starts_with("--") && w.len() > 2 && !w.ends_with('-'))
        .map(str::to_string)
        .collect()
}

fn surface() -> BTreeMap<String, BTreeSet<String>> {
    let (_, usage, _) = hoppin(&["--help"]);
    let mut found = BTreeMap::new();
    for words in commands(&usage) {
        let mut args: Vec<&str> = words.iter().map(String::as_str).collect();
        args.push("--help");
        let (_, out, err) = hoppin(&args);
        found.insert(words.join(" "), options(&format!("{out}{err}")));
    }
    found
}

#[test]
fn released_commands_and_options_are_still_there() {
    let record = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/compat/cli.json");
    let now = surface();
    if std::env::var_os("HOPPIN_UPDATE_COMPAT").is_some() {
        let text = serde_json::to_string_pretty(&now).unwrap();
        std::fs::write(&record, text + "\n").unwrap();
    }
    let released: BTreeMap<String, BTreeSet<String>> =
        serde_json::from_str(&std::fs::read_to_string(&record).unwrap()).unwrap();
    for (command, flags) in released {
        let current = now
            .get(&command)
            .unwrap_or_else(|| panic!("`hoppin {command}` is no longer listed"));
        let gone: Vec<&String> = flags.difference(current).collect();
        assert!(gone.is_empty(), "`hoppin {command}` lost {gone:?}");
    }
}
