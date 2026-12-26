//! The line an import writes on top of a definition: which Hoppin converted
//! it, from which Hop file, with which options, and a mark of what it wrote.
//! `hop audit` and `hop reimport` use it to tell an edit by hand from a
//! difference between two versions of the import.

use std::path::Path;

use sha2::{Digest, Sha256};

const PREFIX: &str = "# Hoppin import: ";

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Stamp {
    /// The version that converted it.
    pub version: String,
    /// The Hop file's name, in the same folder.
    pub source: String,
    pub content: String,
    pub guard_csv: bool,
    pub generator_value: bool,
    /// Converted with `--env`.
    pub env: bool,
    /// Converted with a policy file, which only `hop import` applies.
    pub policy: bool,
}

/// The mark of what a definition does; comments, positions, notes, tags and
/// accepted findings do not count.
pub(crate) fn mark(text: &str) -> Result<String, String> {
    Ok(Sha256::digest(crate::hop_diff::canonical(text)?.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect())
}

impl Stamp {
    pub(crate) fn line(&self) -> String {
        let mut options = Vec::new();
        for (on, name) in [
            (self.guard_csv, "guard-csv"),
            (self.generator_value, "generator-value"),
            (self.env, "env"),
            (self.policy, "policy"),
        ] {
            if on {
                options.push(name);
            }
        }
        // The source comes last: a file name may hold anything.
        format!(
            "{PREFIX}version={} content={} options={} source={}\n",
            self.version,
            self.content,
            options.join(","),
            self.source
        )
    }

    pub(crate) fn read(text: &str) -> Option<Stamp> {
        let line = text.lines().find_map(|l| l.strip_prefix(PREFIX))?;
        let (line, source) = line.split_once(" source=")?;
        let mut stamp = Stamp {
            source: source.to_string(),
            ..Stamp::default()
        };
        for part in line.split_whitespace() {
            let (key, value) = part.split_once('=')?;
            match key {
                "version" => stamp.version = value.to_string(),
                "content" => stamp.content = value.to_string(),
                "options" => {
                    for o in value.split(',') {
                        match o {
                            "guard-csv" => stamp.guard_csv = true,
                            "generator-value" => stamp.generator_value = true,
                            "env" => stamp.env = true,
                            "policy" => stamp.policy = true,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        Some(stamp)
    }
}

/// `text` with the stamp of an import of `source` on top. A definition that
/// cannot be read back is left without one.
pub(crate) fn add(text: String, source: &Path, options: &Stamp) -> String {
    let Ok(content) = mark(&text) else {
        return text;
    };
    let stamp = Stamp {
        version: env!("CARGO_PKG_VERSION").to_string(),
        source: source
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        content,
        ..options.clone()
    };
    stamp.line() + &text
}
