//! Explicit, fail-closed fallback configuration for Hop project imports.
use hoppin_engine::definition::{self, PipelineDef, StepKind};
use hoppin_engine::workflow::{ActionDef, ActionKind, ChildWait, When, WorkflowDef, WorkflowHop};
use serde::Deserialize;
use std::path::{Path, PathBuf};

const OUTPUT: &str = "HOPPIN_FALLBACK_OUTPUT";
const URI: &str = "HOPPIN_FALLBACK_URI";
const EXPECTED: &str = "HOPPIN_FALLBACK_EXPECTED_ROWS";
const PUBLISHED: &str = "HOPPIN_FALLBACK_PUBLISHED_URI";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    pairs: Vec<Spec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    workflow: PathBuf,
    primary: String,
    fallback: String,
    primary_pipeline: PathBuf,
    fallback_pipeline: PathBuf,
    sql_action: String,
    sql_pipeline: PathBuf,
    published_uri: String,
    #[serde(default)]
    notification_action: Option<String>,
    #[serde(default)]
    notification_pipeline: Option<PathBuf>,
}

struct Pair {
    spec: Spec,
    old_uri: String,
    primary_stage: String,
    fallback_stage: String,
}

pub struct Policy {
    pairs: Vec<Pair>,
}

fn canonical_under(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let path = root
        .join(path)
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !path.starts_with(root) {
        return Err("fallback policy references a file outside the project".into());
    }
    Ok(path)
}

fn csv_target(def: &PipelineDef) -> Result<String, String> {
    if def.steps.iter().any(|step| matches!(&step.kind, StepKind::CsvOutput { header, footer, ending_line, line_ending, enclosure, delimiter, .. } if delimiter.as_deref().is_some_and(|value| value.is_empty() || value.contains("${")) || !header || *footer || ending_line.is_some() || line_ending.as_deref() == Some("none") || enclosure.as_deref().is_some_and(|value| value.is_empty() || value.contains("${")))) {
        return Err("fallback candidate requires a header, field and record separators, and enclosure, and no footer or ending line".into());
    }
    let mut outputs = def.steps.iter().filter_map(|s| match &s.kind {
        StepKind::CsvOutput { file, .. } => Some(file.clone()),
        _ => None,
    });
    let target = outputs
        .next()
        .ok_or("fallback pipeline must have a CSV output")?;
    if outputs.next().is_some() || def.steps.iter().filter(|s| s.kind.is_output()).count() != 1 {
        return Err("fallback pipeline must have exactly one output".into());
    }
    if def
        .steps
        .iter()
        .any(|s| s.kind.writes() || matches!(s.kind, StepKind::Http(_) | StepKind::DbQuery(_)))
    {
        return Err("fallback pipeline has an external side effect".into());
    }
    if !target.starts_with("s3://") {
        return Err("fallback output must be an S3 URI".into());
    }
    Ok(target)
}

fn rewrite_copy(def: &mut PipelineDef, old: &str) -> Result<(), String> {
    if old.contains('\'') {
        return Err("fallback source URI contains a SQL quote".into());
    }
    let quoted = format!("'{old}'");
    if def
        .steps
        .iter()
        .filter(|step| {
            step.kind.writes() || matches!(step.kind, StepKind::Http(_) | StepKind::DbQuery(_))
        })
        .count()
        != 1
    {
        return Err("fallback SQL pipeline must have only one SQL or external action".into());
    }
    let mut matches = 0;
    for step in &mut def.steps {
        if let StepKind::DbQuery(query) = &mut step.kind {
            if !query.query.contains(&quoted) {
                continue;
            }
            if query.literal_sql
                || !query.execute
                || !query.params.is_empty()
                || query.query.matches(&quoted).count() != 1
            {
                return Err("fallback SQL must be a single COPY with a directly quoted source URI and variable substitution enabled".into());
            }
            let protected =
                hoppin_engine::db_query::protect_copy_no_purge(&query.query).map_err(|e| {
                    format!("fallback SQL must be a single COPY with safe PURGE settings: {e}")
                })?;
            if hoppin_engine::db_query::checked_copy_source(&protected).ok() != Some(old) {
                return Err("fallback SQL must be a single COPY with a directly quoted source URI and variable substitution enabled".into());
            }
            query.query = protected.replacen(&quoted, &format!("'${{{URI}}}'"), 1);
            query.copy_expected_rows = Some(format!("${{{EXPECTED}}}"));
            matches += 1;
        }
    }
    if matches != 1 {
        return Err(
            "fallback SQL must contain exactly one supported COPY of the original output URI"
                .into(),
        );
    }
    if def
        .parameters
        .iter()
        .any(|(key, _)| key == URI || key == EXPECTED)
    {
        return Err("fallback SQL parameter conflicts with an existing parameter".into());
    }
    def.parameters.push((URI.into(), old.into()));
    def.parameters.push((EXPECTED.into(), String::new()));
    Ok(())
}

impl Policy {
    pub fn load(
        root: &Path,
        config: &Path,
        env: &[PathBuf],
        generator: bool,
        year_policy: Option<&crate::hop_year_policy::Policy>,
    ) -> Result<Self, String> {
        let data =
            std::fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
        let config: Config =
            serde_json::from_str(&data).map_err(|e| format!("invalid fallback policy: {e}"))?;
        if config.pairs.is_empty() {
            return Err("fallback policy has no pairs".into());
        }
        let mut pairs = Vec::new();
        for (index, mut spec) in config.pairs.into_iter().enumerate() {
            spec.workflow = canonical_under(root, &spec.workflow)?;
            spec.primary_pipeline = canonical_under(root, &spec.primary_pipeline)?;
            spec.fallback_pipeline = canonical_under(root, &spec.fallback_pipeline)?;
            spec.sql_pipeline = canonical_under(root, &spec.sql_pipeline)?;
            if spec.notification_action.is_some() != spec.notification_pipeline.is_some() {
                return Err("fallback notification requires both notification_action and notification_pipeline".into());
            }
            if let Some(notification) = &mut spec.notification_pipeline {
                *notification = canonical_under(root, notification)?;
                let source = hoppin_hop::model::HopFile::read(notification)?;
                if source
                    .steps
                    .iter()
                    .any(|step| !matches!(step.type_id.as_str(), "RowGenerator" | "Rest"))
                    || source
                        .steps
                        .iter()
                        .filter(|step| step.type_id == "Rest")
                        .count()
                        != 1
                    || source
                        .steps
                        .iter()
                        .filter(|step| step.type_id == "RowGenerator")
                        .count()
                        != 1
                    || !source.steps.iter().any(|step| {
                        step.type_id == "RowGenerator"
                            && step.element.text_of("limit") == Some("1")
                            && matches!(
                                step.element.text_of("never_ending"),
                                None | Some("N" | "n" | "false" | "False")
                            )
                    })
                {
                    return Err("fallback notification must generate one row and use exactly one Rest transform".into());
                }
                let generator_step = source
                    .steps
                    .iter()
                    .find(|step| step.type_id == "RowGenerator")
                    .expect("count checked");
                let rest = source
                    .steps
                    .iter()
                    .find(|step| step.type_id == "Rest")
                    .expect("count checked");
                let hops: Vec<_> = source.enabled_hops().collect();
                if hops.len() != 1
                    || hops[0].from != generator_step.name
                    || hops[0].to != rest.name
                    || !source.error_routes.is_empty()
                {
                    return Err("fallback notification must call Rest exactly once".into());
                }
                let mut pipeline =
                    crate::hop_cmd::import_pipeline(notification, env, generator, year_policy)?
                        .definition;
                configure_notification(&mut pipeline)?;
            }
            if hoppin_hop::model::HopFile::read(&spec.workflow)?.kind
                != hoppin_hop::model::Kind::Workflow
            {
                return Err("fallback workflow must name a workflow definition".into());
            }
            if spec.primary_pipeline == spec.fallback_pipeline {
                return Err("primary and fallback must reference different definitions".into());
            }
            let run_id = "${HOPPIN_WORKFLOW_RUN_ID}";
            let Some((bucket, key)) = spec
                .published_uri
                .strip_prefix("s3://")
                .and_then(|uri| uri.split_once('/'))
            else {
                return Err("published_uri must name an S3 object".into());
            };
            if bucket.is_empty()
                || key.is_empty()
                || key.ends_with('/')
                || !key.contains(run_id)
                || spec
                    .published_uri
                    .chars()
                    .any(|c| c == '\'' || c == '\\' || c.is_control())
            {
                return Err("published_uri must have a run ID in its object key and contain no SQL quote, backslash or control character".into());
            }
            let sample_uri = hoppin_engine::definition::substitute(&spec.published_uri, &|_| {
                Some("example".into())
            })
            .map_err(|_| "invalid published_uri variables")?;
            if hoppin_engine::db_query::checked_copy_source(&format!(
                "COPY INTO T FROM '{sample_uri}' PURGE = FALSE"
            ))
            .is_err()
            {
                return Err("published_uri cannot be represented by a checked direct COPY".into());
            }
            let primary = crate::hop_cmd::import_pipeline(
                &spec.primary_pipeline,
                env,
                generator,
                year_policy,
            )?;
            let backup = crate::hop_cmd::import_pipeline(
                &spec.fallback_pipeline,
                env,
                generator,
                year_policy,
            )?;
            let old_uri = csv_target(&primary.definition)
                .map_err(|error| format!("{}: {error}", spec.primary_pipeline.display()))?;
            let backup_uri = csv_target(&backup.definition)
                .map_err(|error| format!("{}: {error}", spec.fallback_pipeline.display()))?;
            if old_uri != backup_uri {
                return Err(format!(
                    "{} / {}: primary and fallback have different S3 output URIs",
                    spec.primary, spec.fallback
                ));
            }
            let mut sql =
                crate::hop_cmd::import_pipeline(&spec.sql_pipeline, env, generator, year_policy)?
                    .definition;
            rewrite_copy(&mut sql, &old_uri)
                .map_err(|error| format!("{}: {error}", spec.sql_pipeline.display()))?;
            let prefix =
                format!("${{HOPPIN_TEMP}}/hoppin-fallback/${{HOPPIN_WORKFLOW_RUN_ID}}/{index}");
            pairs.push(Pair {
                spec,
                old_uri,
                primary_stage: format!("{prefix}/primary.csv"),
                fallback_stage: format!("{prefix}/fallback.csv"),
            });
        }
        for (i, a) in pairs.iter().enumerate() {
            if a.spec.notification_action.as_deref().is_some_and(|name| {
                [
                    a.spec.primary.as_str(),
                    a.spec.fallback.as_str(),
                    a.spec.sql_action.as_str(),
                ]
                .contains(&name)
            }) {
                return Err(
                    "notification action must be distinct from fallback and SQL actions".into(),
                );
            }
            for b in &pairs[i + 1..] {
                if a.spec.published_uri == b.spec.published_uri {
                    return Err("fallback pairs have the same publication URI".into());
                }
                if a.spec.workflow == b.spec.workflow
                    && [
                        a.spec.primary.as_str(),
                        a.spec.fallback.as_str(),
                        a.spec.sql_action.as_str(),
                        a.spec.notification_action.as_deref().unwrap_or(""),
                    ]
                    .iter()
                    .any(|name| {
                        !name.is_empty()
                            && [
                                b.spec.primary.as_str(),
                                b.spec.fallback.as_str(),
                                b.spec.sql_action.as_str(),
                                b.spec.notification_action.as_deref().unwrap_or(""),
                            ]
                            .contains(name)
                    })
                {
                    return Err(
                        "fallback pairs share an action; resolve the workflow before importing"
                            .into(),
                    );
                }
                if a.spec.sql_pipeline == b.spec.sql_pipeline && a.old_uri != b.old_uri {
                    return Err("one SQL definition uses multiple fallback source URIs".into());
                }
            }
        }
        Ok(Self { pairs })
    }

    pub fn pipeline(
        &self,
        src: &Path,
        def: &mut PipelineDef,
        notes: &mut Vec<String>,
    ) -> Result<(), String> {
        let path = src.canonicalize().map_err(|e| e.to_string())?;
        if let Some(pair) = self
            .pairs
            .iter()
            .find(|p| p.spec.primary_pipeline == path || p.spec.fallback_pipeline == path)
        {
            if def.parameters.iter().any(|(name, _)| name == OUTPUT) {
                return Err(
                    "fallback output parameter conflicts with an existing parameter".into(),
                );
            }
            if csv_target(def)? != pair.old_uri {
                return Err("fallback output URI changed during import".into());
            }
            for step in &mut def.steps {
                if let StepKind::CsvInput { min_file_rows, .. } = &mut step.kind {
                    *min_file_rows = (*min_file_rows).max(1);
                    notes.push(format!(
                        "{}: require at least one parsed row per input CSV file",
                        step.name
                    ));
                }
                if let StepKind::CsvOutput {
                    file,
                    min_rows,
                    hop_compat,
                    validate_csv,
                    ..
                } = &mut step.kind
                {
                    *file = format!("${{{OUTPUT}}}");
                    *min_rows = (*min_rows).max(1);
                    if *hop_compat {
                        *validate_csv = true;
                    }
                }
            }
            def.parameters.push((OUTPUT.into(), pair.old_uri.clone()));
            def.fail_on_rejected = true;
            notes.push("fallback output is staged separately for each run and attempt".into());
        }
        if let Some(pair) = self.pairs.iter().find(|p| p.spec.sql_pipeline == path) {
            rewrite_copy(def, &pair.old_uri)?;
            notes.push(
                "fallback COPY uses the published URI and explicitly disables source-file PURGE"
                    .into(),
            );
        }
        if self
            .pairs
            .iter()
            .any(|pair| pair.spec.notification_pipeline.as_ref() == Some(&path))
        {
            configure_notification(def)?;
            notes.push("notification fails on transport errors and non-success HTTP status".into());
        }
        Ok(())
    }

    pub fn workflow(
        &self,
        src: &Path,
        def: &mut WorkflowDef,
        notes: &mut Vec<String>,
    ) -> Result<(), String> {
        let path = src.canonicalize().map_err(|e| e.to_string())?;
        let folder = path.parent().ok_or("workflow has no parent folder")?;
        let mut protected: std::collections::HashMap<PathBuf, Vec<(&Path, &str)>> =
            std::collections::HashMap::new();
        for pair in &self.pairs {
            for (source, action) in [
                (
                    Some(&pair.spec.primary_pipeline),
                    Some(pair.spec.primary.as_str()),
                ),
                (
                    Some(&pair.spec.fallback_pipeline),
                    Some(pair.spec.fallback.as_str()),
                ),
                (
                    Some(&pair.spec.sql_pipeline),
                    Some(pair.spec.sql_action.as_str()),
                ),
                (
                    pair.spec.notification_pipeline.as_ref(),
                    pair.spec.notification_action.as_deref(),
                ),
            ] {
                if let (Some(source), Some(action)) = (source, action) {
                    protected
                        .entry(source_output_path(source)?)
                        .or_default()
                        .push((&pair.spec.workflow, action));
                }
            }
        }
        for action in &def.actions {
            if !matches!(action.kind, ActionKind::Pipeline { .. }) {
                continue;
            }
            let output = action_output_path(def, folder, &action.name)?;
            if protected.get(&output).is_some_and(|calls| {
                !calls
                    .iter()
                    .any(|(workflow, name)| *workflow == path && *name == action.name)
            }) {
                return Err(format!(
                    "{}: shared fallback pipeline is called outside the selected pairs",
                    action.name
                ));
            }
        }
        for (index, pair) in self
            .pairs
            .iter()
            .enumerate()
            .filter(|(_, p)| p.spec.workflow == path)
        {
            for (name, source) in [
                (&pair.spec.primary, &pair.spec.primary_pipeline),
                (&pair.spec.fallback, &pair.spec.fallback_pipeline),
                (&pair.spec.sql_action, &pair.spec.sql_pipeline),
            ] {
                verify_action_file(def, folder, name, source)?;
            }
            if let (Some(name), Some(source)) = (
                &pair.spec.notification_action,
                &pair.spec.notification_pipeline,
            ) {
                verify_action_file(def, folder, name, source)?;
            }
            configure_pair(def, pair, index)?;
            notes.push(format!(
                "{}: stage primary and fallback separately and publish only a validated candidate",
                pair.spec.primary
            ));
        }
        Ok(())
    }
}

fn configure_notification(def: &mut PipelineDef) -> Result<(), String> {
    let mut count = 0;
    for step in &mut def.steps {
        if let StepKind::Http(options) = &mut step.kind {
            if options.method.as_deref() != Some("POST")
                || !options.no_retry
                || !options.hide_endpoint
            {
                return Err(
                    "fallback notification must use a redacted POST with retries disabled".into(),
                );
            }
            options.fail_on_error = true;
            count += 1;
        } else if step.kind.writes() {
            return Err("fallback notification has another external side effect".into());
        }
    }
    if count != 1 || def.steps.iter().any(|step| step.kind.is_output()) || def.fail_on_rejected {
        return Err(
            "fallback notification must contain one HTTP step without output or strict-row mode"
                .into(),
        );
    }
    Ok(())
}

pub(crate) fn verify_action_file(
    def: &WorkflowDef,
    folder: &Path,
    name: &str,
    source: &Path,
) -> Result<(), String> {
    if action_output_path(def, folder, name)? != source_output_path(source)? {
        return Err(format!(
            "{name}: pipeline path does not match the fallback policy"
        ));
    }
    Ok(())
}

pub(crate) fn action_output_path(
    def: &WorkflowDef,
    folder: &Path,
    name: &str,
) -> Result<PathBuf, String> {
    let action = def
        .actions
        .iter()
        .find(|action| action.name == name)
        .ok_or_else(|| format!("fallback action {name:?} not found"))?;
    let ActionKind::Pipeline { file, .. } = &action.kind else {
        return Err(format!("{name}: expected a pipeline"));
    };
    let mut resolved = file.clone();
    for _ in 0..8 {
        if !resolved.contains("${") {
            break;
        }
        resolved = definition::substitute(&resolved, &|key| {
            if key == "HOPPIN_DIR" {
                return Some(folder.to_string_lossy().into_owned());
            }
            def.parameters
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
        })
        .map_err(|_| format!("{name}: fallback pipeline path contains an unresolved variable"))?;
    }
    if resolved.contains("${") {
        return Err(format!("{name}: fallback pipeline path is unresolved"));
    }
    let path = definition::resolve_path(&resolved, folder);
    let parent = path
        .parent()
        .ok_or("pipeline path has no parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    Ok(parent.join(path.file_name().ok_or("pipeline path has no filename")?))
}

pub(crate) fn source_output_path(source: &Path) -> Result<PathBuf, String> {
    let expected = super::hop_cmd::default_output(source);
    let expected_parent = expected
        .parent()
        .ok_or("source path has no parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let expected_name = expected.file_name().ok_or("source path has no filename")?;
    Ok(expected_parent.join(expected_name))
}

fn configure_pair(def: &mut WorkflowDef, pair: &Pair, index: usize) -> Result<(), String> {
    let p = &pair.spec;
    if def
        .parameters
        .iter()
        .any(|(name, _)| name == EXPECTED || name == PUBLISHED)
    {
        return Err(
            "fallback row count variable conflicts with an existing workflow parameter".into(),
        );
    }
    let find = |name: &str| {
        def.actions
            .iter()
            .position(|action| action.name == name)
            .ok_or_else(|| format!("fallback action {name:?} not found"))
    };
    let main = find(&p.primary)?;
    let backup = find(&p.fallback)?;
    let sql = find(&p.sql_action)?;
    if main == backup || main == sql || backup == sql {
        return Err("fallback actions must be distinct".into());
    }
    for at in [main, backup, sql] {
        if def.actions[at].parallel
            || !matches!(
                &def.actions[at].kind,
                ActionKind::Pipeline {
                    wait: ChildWait::UntilFinished,
                    ..
                }
            )
        {
            return Err(format!(
                "{}: fallback policy needs a synchronous pipeline",
                def.actions[at].name
            ));
        }
    }
    let outgoing = |name: &str| {
        def.hops
            .iter()
            .filter(|hop| hop.from == name)
            .map(|hop| (hop.to.as_str(), hop.when))
            .collect::<Vec<_>>()
    };
    let primary = outgoing(&p.primary);
    let fallback = outgoing(&p.fallback);
    if primary.len() != 2
        || !primary.contains(&(p.sql_action.as_str(), When::Success))
        || !primary.contains(&(p.fallback.as_str(), When::Failure))
    {
        return Err(
            "primary fallback hops are ambiguous; select one success and one fallback failure hop"
                .into(),
        );
    }
    if fallback.len() != 2 || !fallback.contains(&(p.sql_action.as_str(), When::Success)) {
        return Err("fallback hops are ambiguous; select one success and one failure hop".into());
    }
    let failed = fallback
        .iter()
        .find(|(_, when)| *when == When::Failure)
        .map(|(name, _)| *name)
        .ok_or("fallback must have a failure hop")?;
    let is_abort = |name: &str| {
        def.actions
            .iter()
            .any(|action| action.name == name && matches!(action.kind, ActionKind::Fail { .. }))
    };
    if let Some(notification) = &p.notification_action {
        if failed != notification {
            return Err("fallback failure does not lead to the configured notification".into());
        }
        let action = def
            .actions
            .iter()
            .find(|action| action.name == *notification)
            .ok_or("notification action not found")?;
        if action.parallel
            || !matches!(
                action.kind,
                ActionKind::Pipeline {
                    wait: ChildWait::UntilFinished,
                    ..
                }
            )
            || def
                .hops
                .iter()
                .filter(|hop| hop.to == *notification)
                .count()
                != 1
        {
            return Err(
                "fallback notification must be a synchronous pipeline reached only from fallback"
                    .into(),
            );
        }
        let routes = outgoing(notification);
        let valid = match routes.as_slice() {
            [(target, When::Always)] => is_abort(target),
            [(a, first), (b, second)] => {
                a == b
                    && is_abort(a)
                    && ((*first == When::Success && *second == When::Failure)
                        || (*first == When::Failure && *second == When::Success))
            }
            _ => false,
        };
        if !valid {
            return Err("notification success and failure must both lead to the same ABORT".into());
        }
    } else if !is_abort(failed) {
        return Err("fallback failure must lead to ABORT or the configured notification".into());
    }
    if def.hops.iter().filter(|h| h.to == p.fallback).count() != 1
        || def.hops.iter().filter(|h| h.to == p.sql_action).count() != 2
    {
        return Err("fallback or SQL action has additional incoming hops".into());
    }
    let mut pending = vec![p.sql_action.as_str()];
    let mut visited = std::collections::HashSet::new();
    while let Some(name) = pending.pop() {
        if !visited.insert(name) {
            continue;
        }
        for hop in def.hops.iter().filter(|hop| hop.from == name) {
            if hop.to == p.primary || hop.to == p.fallback {
                return Err("fallback workflow loops back to a candidate after SQL".into());
            }
            pending.push(&hop.to);
        }
    }
    for (at, parameter, value) in [
        (main, OUTPUT, &pair.primary_stage),
        (backup, OUTPUT, &pair.fallback_stage),
        (sql, URI, &format!("${{{PUBLISHED}}}")),
    ] {
        if let ActionKind::Pipeline {
            params,
            fail_on_rejected,
            output_count_variable,
            fallback_check,
            ..
        } = &mut def.actions[at].kind
        {
            if params.iter().any(|(name, _)| name == parameter) {
                return Err(format!(
                    "{}: fallback parameter already set",
                    def.actions[at].name
                ));
            }
            params.push((parameter.into(), value.clone()));
            if fallback_check.is_some() {
                return Err(format!(
                    "{}: fallback check is already set",
                    def.actions[at].name
                ));
            }
            if at != sql {
                *fail_on_rejected = true;
                *fallback_check = Some("candidate".into());
                if output_count_variable.is_some() {
                    return Err(format!(
                        "{}: output count variable is already set",
                        def.actions[at].name
                    ));
                }
                *output_count_variable = Some(EXPECTED.into());
            } else {
                *fallback_check = Some("copy".into());
                if params.iter().any(|(name, _)| name == EXPECTED) {
                    return Err(format!(
                        "{}: fallback row count parameter is already set",
                        def.actions[at].name
                    ));
                }
                params.push((EXPECTED.into(), format!("${{{EXPECTED}}}")));
            }
        }
    }
    let main_publish = format!("__hoppin_publish_{index}_primary");
    let backup_publish = format!("__hoppin_publish_{index}_fallback");
    if def
        .actions
        .iter()
        .any(|a| a.name == main_publish || a.name == backup_publish)
    {
        return Err("fallback publication action name conflicts with an existing action".into());
    }
    for (name, file) in [
        (&main_publish, &pair.primary_stage),
        (&backup_publish, &pair.fallback_stage),
    ] {
        def.actions.push(ActionDef {
            name: name.clone(),
            kind: ActionKind::PublishS3 {
                file: file.clone(),
                to: p.published_uri.clone(),
                result_variable: Some(PUBLISHED.into()),
            },
            note: None,
            retries: 0,
            retry_wait: 0,
            parallel: false,
        });
    }
    for hop in &mut def.hops {
        if hop.from == p.primary && hop.to == p.sql_action && hop.when == When::Success {
            hop.to = main_publish.clone();
        }
        if hop.from == p.fallback && hop.to == p.sql_action && hop.when == When::Success {
            hop.to = backup_publish.clone();
        }
    }
    for from in [main_publish, backup_publish] {
        def.hops.push(WorkflowHop {
            from,
            to: p.sql_action.clone(),
            when: When::Success,
        });
    }
    Ok(())
}

#[cfg(test)]
mod output_format_tests {
    use super::*;

    #[test]
    fn fallback_rejects_formats_that_cannot_be_safely_counted() {
        let source = r#"
[[steps]]
name = "source"
type = "data-grid"
columns = ["code"]
rows = [["1"]]
[[steps]]
name = "out"
type = "csv-output"
file = "s3://bucket/output.csv"
"#;
        assert!(csv_target(&definition::parse(source).unwrap()).is_ok());
        for option in [
            "header = false",
            "footer = true",
            "ending-line = 'END'",
            "line-ending = 'none'",
            "enclosure = ''",
            "enclosure = '${QUOTE}'",
        ] {
            let input = format!("{source}\n{option}\n");
            assert!(
                csv_target(&definition::parse(&input).unwrap()).is_err(),
                "{option}"
            );
        }
    }
}

#[cfg(test)]
mod checked_copy_tests {
    use super::*;

    fn definition(sql: &str) -> PipelineDef {
        hoppin_engine::definition::parse(&format!(
            r#"name = "copy"
[[steps]]
name = "source"
type = "data-grid"
columns = ["trigger"]
rows = [["1"]]
[[steps]]
name = "sql"
type = "db-query"
url = "snowflake://"
execute = true
query = """{sql}"""
"#
        ))
        .unwrap()
    }

    #[test]
    fn fallback_copy_disables_purge_without_overriding_explicit_true() {
        let uri = "s3://bucket/data.csv";
        let mut omitted = definition(&format!("COPY INTO T FROM '{uri}' FILE_FORMAT=(TYPE=CSV);"));
        rewrite_copy(&mut omitted, uri).unwrap();
        let toml = omitted.to_toml();
        assert!(toml.contains("PURGE = FALSE"), "{toml}");
        assert!(
            toml.contains("${HOPPIN_FALLBACK_URI}")
                && toml.contains("${HOPPIN_FALLBACK_EXPECTED_ROWS}")
        );
        let mut safe = definition(&format!("COPY INTO T FROM '{uri}' purge=false"));
        rewrite_copy(&mut safe, uri).unwrap();
        assert!(safe.to_toml().contains("purge=false"));
        for option in ["PURGE=TRUE", "PURGE='FALSE'", "PURGE=FALSE PURGE=TRUE"] {
            let mut bad = definition(&format!("COPY INTO T FROM '{uri}' {option}"));
            assert!(rewrite_copy(&mut bad, uri).is_err(), "{option}");
        }
    }
}
