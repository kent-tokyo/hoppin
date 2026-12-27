//! Explicit call-site replacement of a reviewed Hop SQL pipeline.
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use hoppin_engine::definition::{self, StepKind};
use hoppin_engine::workflow::{ActionKind, ChildWait, When, WorkflowDef};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    replacements: Vec<Spec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    workflow: PathBuf,
    action: String,
    sql_pipeline: PathBuf,
    pipeline_sha256: String,
    manifest: PathBuf,
    manifest_sha256: String,
    confirm_behavior_change: bool,
    #[serde(default)]
    notification_action: Option<String>,
    #[serde(default)]
    notification_pipeline: Option<PathBuf>,
    #[serde(default)]
    notification_sha256: Option<String>,
}

pub struct Policy {
    specs: Vec<Spec>,
}

fn inside(root: &Path, path: &Path, label: &str) -> Result<PathBuf, String> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!(
            "{label} must be a project-relative path without parent components"
        ));
    }
    let resolved = hoppin_core::paths::canonicalize(&root.join(path))
        .map_err(|_| format!("{label} cannot be resolved"))?;
    if !resolved.starts_with(root) || !resolved.is_file() {
        return Err(format!("{label} must be a regular file inside the project"));
    }
    Ok(resolved)
}

fn matches_fingerprint(path: &Path, expected: &str, label: &str) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|_| format!("cannot read reviewed {label}"))?;
    let actual: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(format!(
            "reviewed {label} fingerprint changed; review the source again"
        ));
    }
    Ok(())
}

fn relative_path(from: &Path, target: &Path) -> Result<String, String> {
    let left: Vec<_> = from.components().collect();
    let right: Vec<_> = target.components().collect();
    let shared = left.iter().zip(&right).take_while(|(a, b)| a == b).count();
    if shared == 0 {
        return Err("manifest and workflow are on different roots".into());
    }
    let mut path = PathBuf::new();
    for _ in shared..left.len() {
        path.push("..");
    }
    for component in &right[shared..] {
        path.push(component.as_os_str());
    }
    let text = path.to_str().ok_or("manifest path must be valid Unicode")?;
    Ok(text.replace('\\', "/"))
}

fn check_sql_pipeline(path: &Path, env: &[PathBuf]) -> Result<(), String> {
    let source = hoppin_hop::model::HopFile::read(path)?;
    let trigger = source
        .steps
        .iter()
        .filter(|step| step.type_id == "RowGenerator")
        .collect::<Vec<_>>();
    let sql = source
        .steps
        .iter()
        .filter(|step| matches!(step.type_id.as_str(), "ExecSQL" | "ExecSql"))
        .collect::<Vec<_>>();
    if source.kind != hoppin_hop::model::Kind::Pipeline
        || source.steps.len() != 2
        || trigger.len() != 1
        || sql.len() != 1
        || !source.error_routes.is_empty()
    {
        return Err(
            "reviewed SQL pipeline must contain only one RowGenerator and one ExecSQL".into(),
        );
    }
    let trigger = trigger[0];
    let sql = sql[0];
    if trigger.element.text_of("limit") != Some("1")
        || !matches!(
            trigger.element.text_of("never_ending"),
            None | Some("N" | "n" | "F" | "false")
        )
        || trigger
            .element
            .child("fields")
            .is_some_and(|f| f.children_named("field").next().is_some())
        || !matches!(
            sql.element.text_of("execute_each_row"),
            Some("N" | "n" | "F" | "false")
        )
        || sql.element.text_of("sql").is_none()
    {
        return Err("reviewed SQL pipeline must execute once from one empty generated row".into());
    }
    let hops: Vec<_> = source.enabled_hops().collect();
    if hops.len() != 1 || hops[0].from != trigger.name || hops[0].to != sql.name {
        return Err(
            "reviewed SQL pipeline must have exactly one enabled trigger-to-SQL hop".into(),
        );
    }
    let imported = crate::hop_cmd::import_pipeline(path, env, false, None)?;
    let queries: Vec<_> = imported
        .definition
        .steps
        .iter()
        .filter_map(|step| match &step.kind {
            StepKind::DbQuery(query) => Some(query),
            _ => None,
        })
        .collect();
    if imported.definition.steps.len() != 2 || queries.len() != 1 {
        return Err("reviewed SQL pipeline must import as exactly one SQL operation".into());
    }
    let query = queries[0];
    let url = definition::substitute(&query.url, &|name| {
        imported
            .definition
            .parameters
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    })
    .map_err(|_| "reviewed SQL pipeline requires an explicit Snowflake connection mapping")?;
    if url != "snowflake://"
        || !query.execute
        || query.query_column.is_some()
        || !query.params.is_empty()
        || query.inserted.is_some()
        || query.updated.is_some()
        || query.deleted.is_some()
        || query.read.is_some()
    {
        return Err(
            "reviewed SQL pipeline must use Snowflake without input parameters or result counters"
                .into(),
        );
    }
    Ok(())
}

fn check_notification(path: &Path, env: &[PathBuf], generator: bool) -> Result<(), String> {
    let source = hoppin_hop::model::HopFile::read(path)?;
    let generator_step: Vec<_> = source
        .steps
        .iter()
        .filter(|step| step.type_id == "RowGenerator")
        .collect();
    let rest: Vec<_> = source
        .steps
        .iter()
        .filter(|step| step.type_id == "Rest")
        .collect();
    if source.kind != hoppin_hop::model::Kind::Pipeline
        || source.steps.len() != 2
        || generator_step.len() != 1
        || rest.len() != 1
        || !source.error_routes.is_empty()
        || generator_step[0].element.text_of("limit") != Some("1")
        || !matches!(
            generator_step[0].element.text_of("never_ending"),
            None | Some("N" | "n" | "F" | "false")
        )
    {
        return Err(
            "notification must generate exactly one row and invoke one Rest transform".into(),
        );
    }
    let hops: Vec<_> = source.enabled_hops().collect();
    if hops.len() != 1 || hops[0].from != generator_step[0].name || hops[0].to != rest[0].name {
        return Err("notification needs one generator-to-Rest hop".into());
    }
    let mut imported = crate::hop_cmd::import_pipeline(path, env, generator, None)?.definition;
    hoppin_engine::workflow::protect_notification_pipeline(&mut imported)
}

impl Policy {
    pub fn load(
        root: &Path,
        path: &Path,
        env: &[PathBuf],
        generator: bool,
    ) -> Result<Self, String> {
        let data =
            std::fs::read_to_string(path).map_err(|_| "cannot read staged replacement policy")?;
        let mut config: Config =
            serde_json::from_str(&data).map_err(|_| "invalid staged replacement policy JSON")?;
        if config.replacements.is_empty() {
            return Err("staged replacement policy needs at least one replacement".into());
        }
        let mut seen = BTreeSet::new();
        for spec in &mut config.replacements {
            if !spec.confirm_behavior_change {
                return Err("staged replacement requires confirm_behavior_change=true".into());
            }
            if spec.action.trim().is_empty() || spec.action.contains("${") {
                return Err("staged replacement needs a fixed nonempty action name".into());
            }
            if spec.pipeline_sha256.len() != 64
                || !spec.pipeline_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(
                    "staged replacement pipeline fingerprint must be 64 hexadecimal characters"
                        .into(),
                );
            }
            if spec.manifest_sha256.len() != 64
                || !spec.manifest_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(
                    "staged replacement manifest fingerprint must be 64 hexadecimal characters"
                        .into(),
                );
            }
            spec.workflow = inside(root, &spec.workflow, "workflow")?;
            spec.sql_pipeline = inside(root, &spec.sql_pipeline, "SQL pipeline")?;
            spec.manifest = inside(root, &spec.manifest, "staged replacement manifest")?;
            if !seen.insert((spec.workflow.clone(), spec.action.clone())) {
                return Err("duplicate staged replacement workflow and action".into());
            }
            if hoppin_hop::model::HopFile::read(&spec.workflow)?.kind
                != hoppin_hop::model::Kind::Workflow
            {
                return Err("staged replacement workflow must be a Hop workflow".into());
            }
            matches_fingerprint(&spec.sql_pipeline, &spec.pipeline_sha256, "SQL pipeline")?;
            matches_fingerprint(&spec.manifest, &spec.manifest_sha256, "manifest")?;
            check_sql_pipeline(&spec.sql_pipeline, env)?;
            match (
                &spec.notification_action,
                &mut spec.notification_pipeline,
                &spec.notification_sha256,
            ) {
                (None, None, None) => (),
                (Some(name), Some(path), Some(hash)) => {
                    if name.trim().is_empty() || name == &spec.action || name.contains("${") {
                        return Err("notification requires a distinct fixed action name".into());
                    }
                    if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                        return Err(
                            "notification fingerprint must be 64 hexadecimal characters".into()
                        );
                    }
                    *path = inside(root, path, "notification pipeline")?;
                    matches_fingerprint(path, hash, "notification pipeline")?;
                    check_notification(path, env, generator)?;
                }
                _ => {
                    return Err(
                        "notification requires action, pipeline and fingerprint together".into(),
                    );
                }
            }
            let manifest = std::fs::read_to_string(&spec.manifest)
                .map_err(|_| "cannot read staged replacement manifest")?;
            hoppin_engine::workflow::validate_staged_replacement_template(&manifest)?;
        }
        Ok(Self {
            specs: config.replacements,
        })
    }

    pub fn verify_collected(&self, queue: &[(PathBuf, PathBuf)]) -> Result<(), String> {
        let sources: BTreeSet<_> = queue
            .iter()
            .filter_map(|(_, source)| hoppin_core::paths::canonicalize(source).ok())
            .collect();
        for spec in &self.specs {
            if !sources.contains(&spec.workflow) || !sources.contains(&spec.sql_pipeline) {
                return Err("staged replacement workflow and SQL pipeline must both be included in project import".into());
            }
            if spec
                .notification_pipeline
                .as_ref()
                .is_some_and(|path| !sources.contains(path))
            {
                return Err("notification pipeline must be included in project import".into());
            }
        }
        Ok(())
    }

    pub fn workflow(
        &self,
        source: &Path,
        def: &mut WorkflowDef,
        notes: &mut Vec<String>,
    ) -> Result<(), String> {
        let path =
            hoppin_core::paths::canonicalize(source).map_err(|_| "cannot resolve workflow path")?;
        let folder = path.parent().ok_or("workflow has no parent folder")?;
        for spec in self.specs.iter().filter(|spec| spec.workflow == path) {
            matches_fingerprint(&spec.sql_pipeline, &spec.pipeline_sha256, "SQL pipeline")?;
            matches_fingerprint(&spec.manifest, &spec.manifest_sha256, "manifest")?;
            if let (Some(path), Some(hash)) =
                (&spec.notification_pipeline, &spec.notification_sha256)
            {
                matches_fingerprint(path, hash, "notification pipeline")?;
            }
            let manifest = std::fs::read_to_string(&spec.manifest)
                .map_err(|_| "cannot read staged replacement manifest")?;
            hoppin_engine::workflow::validate_staged_replacement_template(&manifest)?;
            if crate::hop_fallback::action_output_path(def, folder, &spec.action)?
                != crate::hop_fallback::source_output_path(&spec.sql_pipeline)?
            {
                return Err(format!(
                    "{}: selected action does not call the reviewed SQL pipeline",
                    spec.action
                ));
            }
            for hop in def.hops.iter().filter(|hop| hop.from == spec.action) {
                if hop.when == When::Always {
                    return Err(format!(
                        "{}: unconditional outgoing hops may run after a failed replacement",
                        spec.action
                    ));
                }
                if hop.when == When::Failure
                    && spec.notification_action.as_deref() != Some(&hop.to)
                    && !def.actions.iter().any(|action| {
                        action.name == hop.to && matches!(action.kind, ActionKind::Fail { .. })
                    })
                {
                    return Err(format!(
                        "{}: replacement failure hops must lead directly to ABORT",
                        spec.action
                    ));
                }
            }
            if let (Some(notification), Some(source)) =
                (&spec.notification_action, &spec.notification_pipeline)
            {
                if def
                    .hops
                    .iter()
                    .filter(|hop| {
                        hop.from == spec.action
                            && hop.when == When::Failure
                            && &hop.to == notification
                    })
                    .count()
                    != 1
                    || def
                        .hops
                        .iter()
                        .filter(|hop| &hop.to == notification)
                        .count()
                        != 1
                {
                    return Err(
                        "notification must be reached only from the selected replacement failure"
                            .into(),
                    );
                }
                if crate::hop_fallback::action_output_path(def, folder, notification)?
                    != crate::hop_fallback::source_output_path(source)?
                {
                    return Err(
                        "notification action does not call the reviewed notification pipeline"
                            .into(),
                    );
                }
                let routes: Vec<_> = def
                    .hops
                    .iter()
                    .filter(|hop| &hop.from == notification)
                    .collect();
                let is_abort = |name: &str| {
                    def.actions.iter().any(|action| {
                        action.name == name && matches!(action.kind, ActionKind::Fail { .. })
                    })
                };
                let valid = match routes.as_slice() {
                    [one] => one.when == When::Always && is_abort(&one.to),
                    [a, b] => {
                        a.to == b.to
                            && is_abort(&a.to)
                            && ((a.when == When::Success && b.when == When::Failure)
                                || (a.when == When::Failure && b.when == When::Success))
                    }
                    _ => false,
                };
                if !valid {
                    return Err(
                        "notification success and failure must both lead to the same ABORT".into(),
                    );
                }
                let action = def
                    .actions
                    .iter_mut()
                    .find(|action| action.name == *notification)
                    .ok_or("notification action not found")?;
                if action.retries != 0 || action.parallel {
                    return Err(
                        "notification cannot use action retries or parallel execution".into(),
                    );
                }
                match &mut action.kind {
                    ActionKind::Pipeline { params, wait: ChildWait::UntilFinished, fallback_check, .. }
                        if params.is_empty() && fallback_check.is_none() => *fallback_check = Some("notification".into()),
                    _ => return Err("notification must be a synchronous child without explicit parameters or other checks".into()),
                }
                notes.push(format!("{notification}: one redacted POST; transport and non-success responses fail without retries"));
            }
            let action = def
                .actions
                .iter_mut()
                .find(|action| action.name == spec.action)
                .ok_or("selected workflow action not found")?;
            if action.retries != 0 || action.parallel {
                return Err(format!(
                    "{}: retries and parallel execution are not supported for staged replacement",
                    spec.action
                ));
            }
            match &action.kind {
                ActionKind::Pipeline {
                    params,
                    wait: ChildWait::UntilFinished,
                    ..
                } if params.is_empty() => (),
                _ => {
                    return Err(format!(
                        "{}: staged replacement requires a synchronous child without explicit parameters",
                        spec.action
                    ));
                }
            }
            action.kind = ActionKind::SnowflakeReplaceStaged {
                file: relative_path(folder, &spec.manifest)?,
                retain_failure: true,
                manifest_sha256: Some(spec.manifest_sha256.clone()),
                connection: None,
            };
            notes.push(format!("{}: reviewed SQL child is replaced by staged multi-file transaction; confirm target, scope, source files and counts in the manifest", spec.action));
            notes.push(format!("{}: child execution statistics and result-row propagation are not reproduced; review downstream dependencies", spec.action));
        }
        Ok(())
    }
}
