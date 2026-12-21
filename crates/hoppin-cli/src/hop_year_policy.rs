//! Explicit opt-in mappings from reviewed Hop row scripts to year guards.
use hoppin_hop::import::YearGuardOverride;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    overrides: Vec<Spec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    pipeline: PathBuf,
    step: String,
    script_sha256: String,
    field: String,
    year: String,
    #[serde(default)]
    footer_values: Vec<String>,
    confirm_behavior_change: bool,
}

pub struct Policy {
    specs: Vec<Spec>,
}

impl Policy {
    pub fn load(root: &Path, path: &Path) -> Result<Self, String> {
        let data = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read year guard policy: {e}"))?;
        let mut config: Config =
            serde_json::from_str(&data).map_err(|e| format!("invalid year guard policy: {e}"))?;
        if config.overrides.is_empty() {
            return Err("year guard policy needs at least one override".into());
        }
        let mut targets = BTreeSet::new();
        for spec in &mut config.overrides {
            if !spec.confirm_behavior_change {
                return Err("year guard replacement requires confirm_behavior_change=true".into());
            }
            spec.pipeline = root
                .join(&spec.pipeline)
                .canonicalize()
                .map_err(|e| format!("year guard pipeline cannot be resolved: {e}"))?;
            if !spec.pipeline.starts_with(root) {
                return Err("year guard pipeline must be inside the project".into());
            }
            if !targets.insert((spec.pipeline.clone(), spec.step.clone())) {
                return Err("year guard policy has duplicate pipeline and step".into());
            }
            let source = hoppin_hop::model::HopFile::read(&spec.pipeline)?;
            if source.kind != hoppin_hop::model::Kind::Pipeline
                || source
                    .steps
                    .iter()
                    .filter(|step| step.name == spec.step && step.type_id == "ScriptValueMod")
                    .count()
                    != 1
            {
                return Err(format!(
                    "{}: year guard must identify one ScriptValueMod in a pipeline",
                    spec.step
                ));
            }
            if spec.step.is_empty() || spec.field.is_empty() || spec.field.contains("${") {
                return Err("year guard needs fixed nonempty step and field names".into());
            }
            if spec.script_sha256.len() != 64
                || !spec.script_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(
                    "year guard script fingerprint must be 64 hexadecimal characters".into(),
                );
            }
            hoppin_engine::hop_year_guard::validate_year_spec(&spec.year)?;
            let unique: BTreeSet<_> = spec.footer_values.iter().collect();
            if unique.len() != spec.footer_values.len()
                || spec
                    .footer_values
                    .iter()
                    .any(|value| value.is_empty() || value.contains("${"))
            {
                return Err("year guard footer values must be distinct nonempty literals".into());
            }
        }
        Ok(Self {
            specs: config.overrides,
        })
    }

    pub fn verify_collected(&self, files: &[(PathBuf, PathBuf)]) -> Result<(), String> {
        let sources: BTreeSet<_> = files
            .iter()
            .filter_map(|(_, source)| source.canonicalize().ok())
            .collect();
        for spec in &self.specs {
            if !sources.contains(&spec.pipeline) {
                return Err(format!(
                    "year guard pipeline was not selected for project import: {}",
                    spec.pipeline.display()
                ));
            }
        }
        Ok(())
    }

    pub fn for_path(&self, path: &Path) -> Result<Vec<YearGuardOverride>, String> {
        let path = path
            .canonicalize()
            .map_err(|e| format!("year guard pipeline cannot be resolved: {e}"))?;
        Ok(self
            .specs
            .iter()
            .filter(|spec| spec.pipeline == path)
            .map(|spec| YearGuardOverride {
                step: spec.step.clone(),
                script_sha256: spec.script_sha256.clone(),
                field: spec.field.clone(),
                year: spec.year.clone(),
                footer_values: spec.footer_values.clone(),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_unconfirmed_ambiguous_or_invalid_policy() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        std::fs::write(root.join("input.hpl"), r#"<pipeline><info><name>x</name></info><transform><name>check</name><type>ScriptValueMod</type></transform></pipeline>"#).unwrap();
        let digest = "a".repeat(64);
        let base = serde_json::json!({"pipeline":"input.hpl","step":"check","script_sha256":digest,"field":"date","year":"2024","footer_values":["合計"],"confirm_behavior_change":true});
        let mut cases = Vec::new();
        let mut x = base.clone();
        x["confirm_behavior_change"] = false.into();
        cases.push((x, "confirm_behavior_change"));
        let mut x = base.clone();
        x["script_sha256"] = "secret-bad".into();
        cases.push((x, "64 hexadecimal"));
        let mut x = base.clone();
        x["year"] = "0000".into();
        cases.push((x, "year"));
        let mut x = base.clone();
        x["year"] = "${YEAR}x".into();
        cases.push((x, "year"));
        let mut x = base.clone();
        x["field"] = "${SECRET}".into();
        cases.push((x, "fixed"));
        let mut x = base.clone();
        x["footer_values"] = serde_json::json!(["合計", "合計"]);
        cases.push((x, "distinct"));
        let mut x = base.clone();
        x["step"] = "missing".into();
        cases.push((x, "ScriptValueMod"));
        let mut x = base.clone();
        x["unknown"] = true.into();
        cases.push((x, "invalid year guard policy"));
        for (spec, expected) in cases {
            let path = root.join("policy.json");
            std::fs::write(&path, serde_json::json!({"overrides":[spec]}).to_string()).unwrap();
            let error = Policy::load(&root, &path).err().expect("invalid policy");
            assert!(error.contains(expected), "{expected}: {error}");
            assert!(!error.contains("secret-bad") && !error.contains("${SECRET}"));
        }
        let path = root.join("policy.json");
        std::fs::write(
            &path,
            serde_json::json!({"overrides":[base.clone(), base]}).to_string(),
        )
        .unwrap();
        assert!(
            Policy::load(&root, &path)
                .err()
                .unwrap()
                .contains("duplicate")
        );
    }
}
