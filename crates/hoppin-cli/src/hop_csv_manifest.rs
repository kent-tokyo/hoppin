//! Explicit file sets and expected row counts for guarded Hop imports.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hoppin_engine::definition::{PipelineDef, StepKind, parse_sha256, validate_expected_file_name};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    inputs: Vec<Input>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    pipeline: PathBuf,
    step: String,
    #[serde(deserialize_with = "unique_files")]
    files: BTreeMap<String, FileSpec>,
    #[serde(default)]
    modified_after_unix: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FileSpec {
    Count(u64),
    Verified(VerifiedFile),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifiedFile {
    rows: u64,
    sha256: String,
    #[serde(default)]
    bytes: Option<u64>,
}

impl FileSpec {
    fn rows(&self) -> u64 {
        match self {
            Self::Count(n) => *n,
            Self::Verified(file) => file.rows,
        }
    }
}

fn unique_files<'de, D>(deserializer: D) -> Result<BTreeMap<String, FileSpec>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct Files;
    impl<'de> serde::de::Visitor<'de> for Files {
        type Value = BTreeMap<String, FileSpec>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a map of unique file names to row counts")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut files = BTreeMap::new();
            while let Some((name, count)) = map.next_entry::<String, FileSpec>()? {
                if files.insert(name, count).is_some() {
                    return Err(serde::de::Error::custom("duplicate expected file name"));
                }
            }
            Ok(files)
        }
    }
    deserializer.deserialize_map(Files)
}

pub struct Policy {
    inputs: Vec<Input>,
}

impl Policy {
    pub fn load(root: &Path, config: &Path) -> Result<Self, String> {
        let json = std::fs::read_to_string(config)
            .map_err(|e| format!("cannot read CSV manifest policy: {e}"))?;
        let mut config: Config =
            serde_json::from_str(&json).map_err(|e| format!("invalid CSV manifest policy: {e}"))?;
        if config.inputs.is_empty() {
            return Err("CSV manifest policy must contain inputs".into());
        }
        let mut targets = BTreeSet::new();
        for input in &mut config.inputs {
            input.pipeline = root
                .join(&input.pipeline)
                .canonicalize()
                .map_err(|e| format!("CSV manifest pipeline cannot be resolved: {e}"))?;
            if !input.pipeline.starts_with(root) {
                return Err("CSV manifest pipeline must be inside the project".into());
            }
            if !targets.insert((input.pipeline.clone(), input.step.clone())) {
                return Err("CSV manifest has a duplicate pipeline and step".into());
            }
            if let Some(value) = &input.modified_after_unix
                && (value.is_empty()
                    || (!value.contains("${")
                        && value.parse::<u64>().ok().is_none_or(|n| {
                            n == 0
                                || std::time::UNIX_EPOCH
                                    .checked_add(std::time::Duration::from_secs(n))
                                    .is_none()
                        })))
            {
                return Err("CSV manifest modification cutoff must be positive Unix seconds or an execution variable".into());
            }
            if input.files.is_empty() {
                return Err("CSV manifest files must not be empty".into());
            }
            let verified = input
                .files
                .values()
                .filter(|file| matches!(file, FileSpec::Verified(_)))
                .count();
            if verified != 0 && verified != input.files.len() {
                return Err(
                    "CSV manifest must specify a SHA-256 digest for every file or none".into(),
                );
            }
            for (name, file) in &input.files {
                validate_expected_file_name(name)?;
                let count = file.rows();
                if count == 0 || count > i64::MAX as u64 {
                    return Err("CSV manifest row counts must be positive TOML integers".into());
                }
                if let FileSpec::Verified(file) = file {
                    if !file.sha256.contains("${") {
                        parse_sha256(&file.sha256)?;
                    }
                    if file.bytes.is_some_and(|n| n > i64::MAX as u64) {
                        return Err(
                            "CSV manifest byte counts must be nonnegative TOML integers".into()
                        );
                    }
                }
            }
            let source = hoppin_hop::model::HopFile::read(&input.pipeline)?;
            if source.kind != hoppin_hop::model::Kind::Pipeline
                || source
                    .steps
                    .iter()
                    .filter(|step| {
                        step.name == input.step
                            && matches!(
                                step.type_id.as_str(),
                                "TextFileInput" | "TextFileInput2" | "CSVInput" | "CsvInput"
                            )
                    })
                    .count()
                    != 1
            {
                return Err(format!(
                    "CSV manifest step {:?} must identify one CSV input",
                    input.step
                ));
            }
        }
        Ok(Self {
            inputs: config.inputs,
        })
    }

    pub fn verify_collected(&self, files: &[(PathBuf, PathBuf)]) -> Result<(), String> {
        let collected: BTreeSet<PathBuf> = files
            .iter()
            .filter_map(|(_, source)| source.canonicalize().ok())
            .collect();
        for input in &self.inputs {
            if !collected.contains(&input.pipeline) {
                return Err(format!(
                    "CSV manifest pipeline was not selected for project import: {}",
                    input.pipeline.display()
                ));
            }
        }
        Ok(())
    }

    pub fn pipeline(
        &self,
        path: &Path,
        def: &mut PipelineDef,
        notes: &mut Vec<String>,
    ) -> Result<(), String> {
        let path = path
            .canonicalize()
            .map_err(|e| format!("CSV manifest pipeline cannot be resolved: {e}"))?;
        for input in self.inputs.iter().filter(|input| input.pipeline == path) {
            if !def.fail_on_rejected
                || def
                    .steps
                    .iter()
                    .filter(|step| matches!(step.kind, StepKind::CsvOutput { .. }))
                    .count()
                    != 1
                || def
                    .steps
                    .iter()
                    .filter(|step| step.kind.is_output())
                    .count()
                    != 1
                || def.steps.iter().any(|step| {
                    step.kind.writes()
                        || matches!(step.kind, StepKind::Http(_) | StepKind::DbQuery(_))
                })
            {
                return Err("CSV manifest requires one guarded CSV output and no immediate external side effects".into());
            }
            let mut found = 0;
            for step in &mut def.steps {
                if step.name == input.step
                    && let StepKind::CsvInput {
                        file,
                        expected_files,
                        expected_sha256,
                        expected_bytes,
                        min_modified_unix,
                        ..
                    } = &mut step.kind
                {
                    if hoppin_engine::remote::Remote::parse(file).is_some() {
                        return Err("CSV manifest supports local inputs only".into());
                    }
                    *min_modified_unix = input.modified_after_unix.clone();
                    *expected_files = Some(
                        input
                            .files
                            .iter()
                            .map(|(name, file)| (name.clone(), file.rows()))
                            .collect(),
                    );
                    if input
                        .files
                        .values()
                        .all(|file| matches!(file, FileSpec::Verified(_)))
                    {
                        *expected_sha256 = Some(
                            input
                                .files
                                .iter()
                                .filter_map(|(name, file)| match file {
                                    FileSpec::Verified(file) => {
                                        Some((name.clone(), file.sha256.clone()))
                                    }
                                    _ => None,
                                })
                                .collect(),
                        );
                        let sizes: Vec<_> = input
                            .files
                            .iter()
                            .filter_map(|(name, file)| match file {
                                FileSpec::Verified(file) => {
                                    file.bytes.map(|size| (name.clone(), size))
                                }
                                _ => None,
                            })
                            .collect();
                        if !sizes.is_empty() {
                            *expected_bytes = Some(sizes);
                        }
                    }
                    found += 1;
                }
            }
            if found != 1 {
                return Err(format!(
                    "CSV manifest step {:?} did not produce one CSV input",
                    input.step
                ));
            }
            notes.push(format!(
                "{}: enforce the configured file set and exact input row counts",
                input.step
            ));
            if input
                .files
                .values()
                .all(|file| matches!(file, FileSpec::Verified(_)))
            {
                notes.push(format!(
                    "{}: verify SHA-256 and any configured byte counts while reading",
                    input.step
                ));
            }
            if input.modified_after_unix.is_some() {
                notes.push(format!(
                    "{}: require files at or after the configured modification cutoff",
                    input.step
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_partial_hashes_malformed_values_and_duplicate_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join("input.hpl"), r#"<pipeline><info><name>x</name></info><transform><name>source</name><type>TextFileInput2</type></transform></pipeline>"#).unwrap();
        let good = "a".repeat(64);
        for (json, want) in [
            (format!(r#"{{"inputs":[{{"pipeline":"input.hpl","step":"source","files":{{"a.csv":1,"b.csv":{{"rows":1,"sha256":"{good}"}}}}}}]}}"#), "every file"),
            (r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":{"rows":1,"sha256":"secret-invalid"}}}]}"#.to_string(), "64 hexadecimal"),
            (format!(r#"{{"inputs":[{{"pipeline":"input.hpl","step":"source","files":{{"a.csv":{{"rows":1,"sha256":"{good}","bytes":-1}}}}}}]}}"#), "invalid CSV manifest"),
            (format!(r#"{{"inputs":[{{"pipeline":"input.hpl","step":"source","files":{{"a.csv":{{"rows":1,"sha256":"{good}","other":1}}}}}}]}}"#), "invalid CSV manifest"),
            (r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":1,"a.csv":2}}]}"#.to_string(), "duplicate expected"),
        ] {
            let path = root.join("manifest.json");
            std::fs::write(&path, json).unwrap();
            let error = Policy::load(&root, &path).err().expect("invalid manifest");
            assert!(error.contains(want), "{want}: {error}");
            assert!(!error.contains("secret-invalid"));
        }
    }
}
