//! `hoppin hop analyze`: what it takes to move a Hop project to Hoppin.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::catalog::{self, Support};
use crate::model::{HopFile, Kind};
use crate::project::Project;

/// The last roadmap phase (Phase 7: migration validation).
pub const LAST_PHASE: u8 = 7;

/// The roadmap phases this version of Hoppin has shipped.
pub const RELEASED_PHASE: u8 = 7;

/// What a file needs to run on this version of Hoppin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// `hoppin hop import` converts it and nothing is left out.
    Ready,
    /// Converts, but some settings are not carried over or behave
    /// differently, or a variable or file needs checking.
    ReadyWithWarnings,
    /// Every part is supported, but the import stops on a setting (or a
    /// file it runs is not ready), or known differences need a manual change.
    Partial,
    /// Needs a later roadmap phase.
    Planned,
    /// Needs a rewrite or a plugin that is not planned.
    Unsupported,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Ready => "Ready",
            Status::ReadyWithWarnings => "Ready with warnings",
            Status::Partial => "Partial",
            Status::Planned => "Planned",
            Status::Unsupported => "Unsupported",
        }
    }

    const ALL: [Status; 5] = [
        Status::Ready,
        Status::ReadyWithWarnings,
        Status::Partial,
        Status::Planned,
        Status::Unsupported,
    ];
}

/// Analysis of a Hop project (or of single files).
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub project: Project,
    /// Hop projects found below the folder analysed (each with its own
    /// `project-config.json`); their files use their own settings.
    pub subprojects: Vec<PathBuf>,
    pub files: Vec<FileReport>,
    /// Files that could not be read or parsed.
    pub unreadable: Vec<Unreadable>,
    pub transforms: Vec<TypeUse>,
    pub actions: Vec<TypeUse>,
    pub connections: Vec<ConnectionUse>,
    pub summary: Summary,
    /// Import coverage, including files that could not be parsed.
    pub coverage: Coverage,
}

#[derive(Debug, Clone, Serialize)]
pub struct Coverage {
    pub total: usize,
    pub parsed: usize,
    pub ready: usize,
    pub ready_without_warnings: usize,
    /// Fractions are null when their denominator is zero.
    pub all_files_rate: Option<f64>,
    pub parsed_files_rate: Option<f64>,
    pub warning_free_rate: Option<f64>,
    /// The same counts for the files that work only with databases and
    /// files (see [`FileReport::other_systems`]).
    pub database_and_file_work: WorkCoverage,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkCoverage {
    pub total: usize,
    pub ready: usize,
    pub ready_without_warnings: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Unreadable {
    pub path: PathBuf,
    pub error: String,
}

/// One pipeline or workflow.
#[derive(Debug, Clone, Serialize)]
pub struct FileReport {
    /// Relative to the project folder.
    pub path: PathBuf,
    pub kind: Kind,
    pub name: String,
    pub steps: usize,
    /// The roadmap phase after which Hoppin covers every part of it
    /// (`None`: some parts need a rewrite or are not planned).
    pub ready_after: Option<u8>,
    /// What it needs with this version (a trial import decides between
    /// ready, ready with warnings and partial).
    pub status: Status,
    /// Why it is not simply ready: what the import leaves out, or why it
    /// stops.
    pub status_notes: Vec<String>,
    /// What keeps it from running on Hoppin today, by phase.
    pub needs: Vec<String>,
    /// Settings to check (undefined variables, missing connections or files).
    pub warnings: Vec<String>,
    /// Classified diagnostics. Unknown warnings remain explicitly unclassified.
    pub warning_details: Vec<WarningDetail>,
    pub parameters: Vec<String>,
    pub variables: BTreeSet<String>,
    pub connections: BTreeSet<String>,
    pub external_programs: Vec<ExternalProgram>,
    /// Resolved direct workflow dependencies within the analyzed project.
    pub dependencies: Vec<FileDependency>,
    /// Transforms and actions, here or in a file it runs, that work with
    /// something other than a relational database or files: a graph or
    /// NoSQL database, a queue, Beam / Spark, a cloud application, an AI
    /// model.
    pub other_systems: BTreeSet<String>,
}

/// External SHELL dependency without expanded parameters or argument values.
#[derive(Debug, Clone, Serialize)]
pub struct ExternalProgram {
    pub action: String,
    pub executable: Option<String>,
    pub working_directory: Option<String>,
    pub argument_count: usize,
    pub status: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct WarningDetail {
    pub code: &'static str,
    pub impact: &'static str,
    pub message: String,
}

fn classify_warning(message: &str) -> WarningDetail {
    let (code, impact) = if message
        == "Hop canvas note styles are approximated; other display settings are preserved but not displayed"
    {
        ("hop_note_style", "display")
    } else if message
        == "XML comments are saved as metadata; exact XML layout cannot be restored. Keep the original file"
    {
        ("hop_xml_comment_layout", "information_loss")
    } else if message.ends_with(": verify Formula blank, #N/A, type conversion, rounding and numeric precision against Hop") {
        ("formula_semantics", "data")
    } else if message.ends_with(": decoded values use Hoppin's type conversions; check locale-specific formats and invalid values against Hop") {
        ("type_conversion", "data")
    } else if message.ends_with(": JDBC timestamps with ordinary one- or two-digit fields are accepted before the mask; Java overflow normalization, unusual numeric fields and time-zone behavior may differ") {
        ("timestamp_jdbc_subset", "data")
    } else if message.ends_with(crate::import_wf::ASYNC_CHILD_NOTE) {
        ("child_async_mismatch", "data")
    } else if message.ends_with(crate::import_wf::CHILD_TIMEOUT_NOTE) {
        ("child_timeout_mismatch", "data")
    } else if message.ends_with(": TextFileInput applies declared String fields in order using Hop's default empty-string setting. Short or long rows are rejected; verify other Hop settings and Unicode NULL marker case behavior") {
        ("text_input_semantics", "data")
    } else if message.ends_with(": TextFileInput encoding was not specified; Hoppin detects it while Hop uses its runtime default, so verify the file encoding") {
        ("text_input_encoding", "data")
    } else if message.ends_with(": TextFileInput trim uses Hoppin whitespace rules; compare non-ASCII whitespace with Hop") {
        ("text_input_trim", "data")
    } else if message.ends_with(crate::import::UNDECLARED_CSV_FIELDS) {
        ("csv_undeclared_fields", "data")
    } else if message.ends_with("has a value element that RowGenerator does not import; review nullif and set_empty_string") {
        ("row_generator_value_ignored", "data")
    } else if message.ends_with(": CSV NULL markers, duplicate headers, invalid rows and locale-specific conversions may differ from Hop; verify the input") {
        ("csv_semantics", "data")
    } else if message.contains(": field types or formats for ") && message.ends_with(" are not applied; verify them and add conversions") {
        ("field_formats_not_applied", "data")
    } else if message.contains(": validation `") && message.ends_with(": the conversion mask is not used (values are read like input data)") {
        ("validation_conversion_mask", "data")
    } else {
        ("unclassified", "review")
    };
    WarningDetail {
        code,
        impact,
        message: message.to_owned(),
    }
}

/// A workflow action and the analyzed file it runs.
#[derive(Debug, Clone, Serialize)]
pub struct FileDependency {
    pub action: String,
    pub path: PathBuf,
    pub status: Status,
}

/// How often a plugin is used, and Hoppin's support for it.
#[derive(Debug, Clone, Serialize)]
pub struct TypeUse {
    pub type_id: String,
    pub uses: usize,
    pub files: usize,
    pub support: Support,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConnectionUse {
    pub name: String,
    /// Hop database type, if the connection is defined in the metadata.
    pub database: Option<String>,
    /// Steps that use it.
    pub uses: usize,
    pub support: Option<Support>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Summary {
    pub pipelines: usize,
    pub workflows: usize,
    pub transforms: usize,
    /// Transforms with a Hoppin equivalent today.
    pub transforms_with_equivalent: usize,
    pub actions: usize,
    /// Cumulative: pipelines / workflows fully covered after each phase
    /// (index 0 = Phase 1).
    pub pipelines_ready_after: Vec<usize>,
    pub workflows_ready_after: Vec<usize>,
    /// Need a rewrite or a plugin that is not planned.
    pub pipelines_not_covered: usize,
    pub workflows_not_covered: usize,
    /// With this version, by status (in the order of [`Status`]).
    pub pipelines_by_status: Vec<usize>,
    pub workflows_by_status: Vec<usize>,
}

impl Summary {
    /// Share of transforms with a Hoppin equivalent, in percent.
    pub fn transform_rate(&self) -> f64 {
        if self.transforms == 0 {
            0.0
        } else {
            self.transforms_with_equivalent as f64 * 100.0 / self.transforms as f64
        }
    }
}

/// Analyses a project folder or a single `.hpl` / `.hwf` file.
/// `env_files` are Hop environment files whose variables count as defined.
pub fn analyze(path: &Path, env_files: &[PathBuf]) -> Result<Report, String> {
    if !path.exists() {
        return Err(format!("{} does not exist", path.display()));
    }
    let path = &hoppin_core::paths::canonicalize(path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut project = Project::find(path);
    for f in env_files {
        project.add_environment_file(f)?;
    }
    let mut paths = Vec::new();
    if path.is_file() {
        paths.push(path.to_path_buf());
    } else {
        collect_files(path, &mut paths)?;
    }
    paths.sort();
    if paths.is_empty() {
        return Err(format!(
            "no .hpl or .hwf files in {} (give a Hop project folder or a pipeline / workflow file)",
            path.display()
        ));
    }

    let mut parsed = Vec::new();
    let mut unreadable = Vec::new();
    for p in paths {
        match HopFile::read(&p) {
            Ok(f) => parsed.push((p, f)),
            Err(error) => unreadable.push(Unreadable {
                path: relative(&p, &project.root),
                error,
            }),
        }
    }
    let mut env_values = Vec::new();
    for f in env_files {
        env_values.extend(crate::import::environment_values(f)?);
    }
    Ok(build(project, parsed, unreadable, &env_values))
}

/// The project of each file: the nearest `project-config.json` at or above
/// its folder, or the project analysed.
struct Projects {
    top: Project,
    by_root: HashMap<PathBuf, Project>,
    root_of_folder: HashMap<PathBuf, PathBuf>,
}

impl Projects {
    fn for_file(&mut self, file: &Path) -> &Project {
        let folder = file.parent().unwrap_or(Path::new(".")).to_path_buf();
        if !self.root_of_folder.contains_key(&folder) {
            let mut root = self.top.root.clone();
            let mut dir = Some(folder.as_path());
            while let Some(d) = dir {
                if d == self.top.root {
                    break;
                }
                if d.join("project-config.json").is_file() {
                    root = d.to_path_buf();
                    break;
                }
                dir = d.parent();
            }
            if root != self.top.root && !self.by_root.contains_key(&root) {
                let mut p = Project::load(&root);
                p.variables.extend(self.top.variables.iter().cloned());
                self.by_root.insert(root.clone(), p);
            }
            self.root_of_folder.insert(folder.clone(), root);
        }
        let root = &self.root_of_folder[&folder];
        self.by_root.get(root).unwrap_or(&self.top)
    }
}

/// Collect project definitions for analysis and project import. Directory
/// symlinks are omitted so an inventory cannot recurse or escape the project.
pub fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let err = |e: std::io::Error| format!("cannot enumerate {}: {e}", dir.display());
    for entry in std::fs::read_dir(dir).map_err(err)? {
        let entry = entry.map_err(err)?;
        let ty = entry.file_type().map_err(err)?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if ty.is_dir() {
            if !name.starts_with('.') && name != "target" && name != "node_modules" {
                collect_files(&path, out)?;
            }
        } else if ty.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("hpl") || ext.eq_ignore_ascii_case("hwf")
                })
        {
            out.push(path);
        }
    }
    Ok(())
}

fn relative(p: &Path, root: &Path) -> PathBuf {
    hoppin_core::paths::slashed(p.strip_prefix(root).unwrap_or(p))
}

fn builtin(name: &str) -> bool {
    name == "PROJECT_HOME"
        || [
            "Internal.",
            "HOP_",
            "java.",
            "user.",
            "os.",
            "file.",
            "line.",
            "path.",
        ]
        .iter()
        .any(|p| name.starts_with(p))
}

fn build(
    project: Project,
    parsed: Vec<(PathBuf, HopFile)>,
    unreadable: Vec<Unreadable>,
    env_values: &[(String, String)],
) -> Report {
    let mut projects = Projects {
        top: project,
        by_root: HashMap::new(),
        root_of_folder: HashMap::new(),
    };
    let (set_anywhere, caller_params) = passed_variables(&parsed, &mut projects);
    // Connection types by name, from every project (for the summary).
    let mut all_connections: BTreeMap<String, String> = BTreeMap::new();

    let mut files = Vec::new();
    let mut transforms: BTreeMap<String, (usize, BTreeSet<usize>)> = BTreeMap::new();
    let mut actions: BTreeMap<String, (usize, BTreeSet<usize>)> = BTreeMap::new();
    let mut connection_uses: BTreeMap<String, usize> = BTreeMap::new();
    let mut summary = Summary {
        pipelines_ready_after: vec![0; LAST_PHASE as usize],
        workflows_ready_after: vec![0; LAST_PHASE as usize],
        ..Summary::default()
    };

    for (i, (path, f)) in parsed.iter().enumerate() {
        let folder = path.parent().unwrap_or(Path::new("."));
        let project = projects.for_file(path);
        let defined_connections: BTreeMap<&str, &str> = project
            .connections
            .iter()
            .map(|c| (c.name.as_str(), c.database.as_str()))
            .collect();
        for (name, db) in &defined_connections {
            all_connections.insert(name.to_string(), db.to_string());
        }
        let mut needs: BTreeMap<u8, Vec<String>> = BTreeMap::new();
        let mut warnings = Vec::new();
        let mut ready: Option<u8> = Some(1);
        let mut need = |phase: Option<u8>, what: String, ready: &mut Option<u8>| {
            *ready = match (*ready, phase) {
                (Some(a), Some(b)) => Some(a.max(b)),
                _ => None,
            };
            needs
                .entry(phase.unwrap_or(u8::MAX))
                .or_default()
                .push(what);
        };

        let mut workflow_engine = 0;
        let support_of = |t: &str| match f.kind {
            Kind::Pipeline => catalog::transform(t),
            Kind::Workflow => catalog::action(t),
        };
        for s in &f.steps {
            let support = support_of(&s.type_id);
            let table = match f.kind {
                Kind::Pipeline => &mut transforms,
                Kind::Workflow => &mut actions,
            };
            let e = table.entry(s.type_id.clone()).or_default();
            e.0 += 1;
            e.1.insert(i);
            match f.kind {
                Kind::Pipeline => {
                    summary.transforms += 1;
                    if matches!(support, Support::Equivalent { .. }) {
                        summary.transforms_with_equivalent += 1;
                    }
                }
                Kind::Workflow => summary.actions += 1,
            }
            if f.kind == Kind::Workflow
                && matches!(
                    support,
                    Support::Planned { phase: 4 } | Support::Equivalent { .. }
                )
            {
                workflow_engine += 1;
            } else if f.kind == Kind::Workflow || !matches!(support, Support::Equivalent { .. }) {
                // JavaScript made of plain assignments is translated on
                // import; the trial import below tells whether this one is.
                let after = if s.type_id == "ScriptValueMod"
                    || (s.type_id == "MetaInject" && crate::import::can_inject(f, project, folder))
                {
                    Some(1)
                } else {
                    support.ready_after()
                };
                need(after, format!("{} ({})", s.name, s.type_id), &mut ready);
            }
            if let Some(c) = &s.connection {
                *connection_uses.entry(c.clone()).or_default() += 1;
                let override_key = crate::import::connection_parameter(c);
                let explicit_snowflake = env_values
                    .iter()
                    .find(|(key, _)| key == &override_key)
                    .is_some_and(|(_, value)| value == "snowflake://");
                match if explicit_snowflake {
                    Some(&"SNOWFLAKE")
                } else {
                    defined_connections.get(c.as_str())
                } {
                    None if !c.contains("${") => warnings.push(format!(
                        "connection \"{c}\" (used by {}) is not defined in {}",
                        s.name,
                        relative(&project.metadata_folder.join("rdbms"), &project.root).display()
                    )),
                    Some(db) => {
                        let support = catalog::database(db);
                        if !matches!(support, Support::Equivalent { .. }) {
                            need(
                                support.ready_after(),
                                format!("connection \"{c}\" ({db})"),
                                &mut ready,
                            );
                        }
                    }
                    None => {}
                }
            }
            for r in &s.runs {
                if !r.contains("://")
                    && let Some(target) = project.resolve_path(r, folder)
                    && !target.is_file()
                {
                    warnings.push(format!("{} runs {r}, which does not exist", s.name));
                }
            }
        }

        if workflow_engine > 0 {
            need(
                Some(4),
                format!("workflow engine ({workflow_engine} actions)"),
                &mut ready,
            );
        }
        if f.kind == Kind::Pipeline {
            if !is_linear(f) {
                need(
                    Some(2),
                    "branches or merges between transforms".into(),
                    &mut ready,
                );
            }
            for (from, to) in &f.error_routes {
                need(
                    Some(2),
                    format!("error rows from {from} to {to}"),
                    &mut ready,
                );
            }
        }

        // Variables.
        let own: BTreeSet<&str> = f.parameters.iter().map(|p| p.name.as_str()).collect();
        let callers = caller_params.get(&normalize(path));
        let mut undefined = BTreeSet::new();
        for s in &f.steps {
            for v in &s.variables {
                let known = builtin(v)
                    || own.contains(v.as_str())
                    || project.variables.iter().any(|p| p == v)
                    || set_anywhere.contains(v.as_str())
                    || callers.is_some_and(|c| c.contains(v.as_str()));
                if !known {
                    undefined.insert(v.as_str());
                }
            }
        }
        if !undefined.is_empty() {
            let list: Vec<String> = undefined.iter().map(|v| format!("${{{v}}}")).collect();
            warnings.push(format!(
                "variables not defined in the project, an environment file or a parameter: {}",
                list.join(", ")
            ));
        }

        let external_programs = external_programs(f, project, folder, &mut warnings);

        let counts = match f.kind {
            Kind::Pipeline => {
                summary.pipelines += 1;
                &mut summary.pipelines_ready_after
            }
            Kind::Workflow => {
                summary.workflows += 1;
                &mut summary.workflows_ready_after
            }
        };
        match ready {
            Some(p) => {
                for c in counts.iter_mut().skip(p.saturating_sub(1) as usize) {
                    *c += 1;
                }
            }
            None => match f.kind {
                Kind::Pipeline => summary.pipelines_not_covered += 1,
                Kind::Workflow => summary.workflows_not_covered += 1,
            },
        }

        // Only what this version does not have yet.
        let needs = needs
            .into_iter()
            .filter(|(phase, _)| *phase > RELEASED_PHASE)
            .map(|(phase, what)| {
                let label = match phase {
                    u8::MAX => "rewrite or not planned".to_string(),
                    p => format!("Phase {p}"),
                };
                format!("{label}: {}", what.join(", "))
            })
            .collect();
        let (status, status_notes) = match ready {
            None => (Status::Unsupported, Vec::new()),
            Some(p) if p > RELEASED_PHASE => (Status::Planned, Vec::new()),
            Some(_) => trial_import(f, project, folder, env_values, &warnings),
        };
        let warning_details = status_notes
            .iter()
            .filter(|note| {
                status == Status::ReadyWithWarnings
                    || (status == Status::Partial && semantic_mismatch(note))
            })
            .chain(warnings.iter())
            .map(|w| classify_warning(w))
            .collect();
        files.push(FileReport {
            path: relative(path, &projects.top.root),
            kind: f.kind,
            name: f.name.clone(),
            steps: f.steps.len(),
            ready_after: ready,
            status,
            status_notes,
            needs,
            warnings,
            warning_details,
            parameters: f.parameters.iter().map(|p| p.name.clone()).collect(),
            variables: f
                .steps
                .iter()
                .flat_map(|step| step.variables.iter().cloned())
                .collect(),
            connections: f
                .steps
                .iter()
                .filter_map(|step| step.connection.clone())
                .collect(),
            external_programs,
            dependencies: Vec::new(),
            other_systems: f
                .steps
                .iter()
                .filter(|s| is_other_system(&s.type_id))
                .map(|s| s.type_id.clone())
                .collect(),
        });
    }
    link_dependencies(&mut files, &parsed, &mut projects);
    summary.pipelines_by_status = vec![0; Status::ALL.len()];
    summary.workflows_by_status = vec![0; Status::ALL.len()];
    for r in &files {
        let i = Status::ALL
            .iter()
            .position(|s| *s == r.status)
            .expect("listed");
        match r.kind {
            Kind::Pipeline => summary.pipelines_by_status[i] += 1,
            Kind::Workflow => summary.workflows_by_status[i] += 1,
        }
    }

    let uses = |m: BTreeMap<String, (usize, BTreeSet<usize>)>, f: fn(&str) -> Support| {
        let mut v: Vec<TypeUse> = m
            .into_iter()
            .map(|(type_id, (uses, files))| TypeUse {
                support: f(&type_id),
                type_id,
                uses,
                files: files.len(),
            })
            .collect();
        v.sort_by(|a, b| b.uses.cmp(&a.uses).then(a.type_id.cmp(&b.type_id)));
        v
    };
    let connections = connection_uses
        .into_iter()
        .map(|(name, uses)| {
            let database = all_connections.get(&name).cloned();
            ConnectionUse {
                support: database.as_deref().map(catalog::database),
                database,
                name,
                uses,
            }
        })
        .collect();
    let mut subprojects: Vec<PathBuf> = projects
        .by_root
        .keys()
        .map(|r| relative(r, &projects.top.root))
        .collect();
    subprojects.sort();
    let coverage = coverage(&files, unreadable.len());
    Report {
        project: projects.top,
        subprojects,
        files,
        unreadable,
        transforms: uses(transforms, catalog::transform),
        actions: uses(actions, catalog::action),
        connections,
        summary,
        coverage,
    }
}

/// Variables set anywhere (Set Variables), and parameters passed down to
/// each file by the pipelines / workflows that run it.
fn passed_variables<'a>(
    parsed: &'a [(PathBuf, HopFile)],
    projects: &mut Projects,
) -> (BTreeSet<&'a str>, HashMap<PathBuf, BTreeSet<&'a str>>) {
    let mut set_anywhere: BTreeSet<&str> = BTreeSet::new();
    let mut caller_params: HashMap<PathBuf, BTreeSet<&str>> = HashMap::new();
    for (path, f) in parsed {
        let folder = path.parent().unwrap_or(Path::new("."));
        let project = projects.for_file(path);
        for s in &f.steps {
            set_anywhere.extend(s.sets_variables.iter().map(String::as_str));
            for r in &s.runs {
                if let Some(target) = project.resolve_path(r, folder) {
                    caller_params
                        .entry(normalize(&target))
                        .or_default()
                        .extend(f.parameters.iter().map(|p| p.name.as_str()));
                }
            }
        }
    }
    (set_anywhere, caller_params)
}

/// The programs a workflow's Shell actions start, and whether each one can
/// be found.
fn external_programs(
    f: &HopFile,
    project: &Project,
    folder: &Path,
    warnings: &mut Vec<String>,
) -> Vec<ExternalProgram> {
    f.steps
        .iter()
        .filter(|s| s.type_id == "SHELL")
        .map(|s| {
            let source = s
                .element
                .text_of("filename")
                .filter(|value| !value.is_empty());
            let inline = s.element.text_of("insertScript") == Some("Y");
            let status = match source {
                _ if inline => "inline",
                None => "missing_setting",
                Some(path) if path.contains(':') || path.contains('\\') => "runtime_path",
                Some(path) if path.contains("${") && !path.contains("${PROJECT_HOME}") => {
                    "runtime_variable"
                }
                Some(path) if !path.contains('/') => "runtime_path_lookup",
                Some(path) => match project.resolve_path(path, folder) {
                    Some(path) if path.is_file() => "found",
                    Some(_) => "missing_file",
                    None => "runtime_variable",
                },
            };
            if matches!(status, "missing_setting" | "missing_file") {
                warnings.push(format!(
                    "{}: external program requires a valid filename or executable file",
                    s.name
                ));
            }
            ExternalProgram {
                action: s.name.clone(),
                executable: source.map(str::to_owned),
                working_directory: s.element.text_of("work_directory").map(str::to_owned),
                argument_count: s
                    .element
                    .child("arguments")
                    .map_or(0, |node| node.children_named("argument").count()),
                status,
            }
        })
        .collect()
}

/// Marks a workflow partial when a file it runs is not ready, and records
/// what each workflow runs.
fn link_dependencies(
    files: &mut [FileReport],
    parsed: &[(PathBuf, HopFile)],
    projects: &mut Projects,
) {
    // A workflow is only as ready as the files it runs, and those may be
    // workflows themselves: repeat until nothing changes. Statuses only move
    // from ready to partial, so this ends, also when workflows run each other.
    let index_of: HashMap<PathBuf, usize> = parsed
        .iter()
        .enumerate()
        .map(|(i, (p, _))| (normalize(p), i))
        .collect();
    let mut runs: Vec<(usize, Vec<(usize, String)>)> = Vec::new();
    for (i, (path, f)) in parsed.iter().enumerate() {
        if f.kind != Kind::Workflow {
            continue;
        }
        let folder = path.parent().unwrap_or(Path::new("."));
        let project = projects.for_file(path);
        let children: Vec<(usize, String)> = f
            .steps
            .iter()
            .flat_map(|s| s.runs.iter().map(move |run| (s, run)))
            .filter_map(|(s, run)| {
                let target = project.resolve_path(run, folder)?;
                let child = *index_of.get(&normalize(&target))?;
                Some((child, s.name.clone()))
            })
            .collect();
        if !children.is_empty() {
            runs.push((i, children));
        }
    }
    loop {
        let mut changed = false;
        for (i, children) in &runs {
            let notes: Vec<String> = children
                .iter()
                .filter(|(c, _)| files[*c].status > Status::ReadyWithWarnings)
                .map(|(c, step)| {
                    format!(
                        "runs {} ({step}), which is {}",
                        files[*c].path.display(),
                        files[*c].status.label().to_lowercase()
                    )
                })
                .collect();
            if !notes.is_empty() && files[*i].status <= Status::ReadyWithWarnings {
                files[*i].status = Status::Partial;
                changed = true;
            }
            for note in notes {
                if !files[*i].status_notes.contains(&note) {
                    files[*i].status_notes.push(note);
                }
            }
        }
        if !changed {
            break;
        }
    }
    // Capture all resolved edges, including dependencies of workflows that
    // were already partial for another reason. Populate statuses only after
    // propagation has reached its fixed point.
    for (i, children) in &runs {
        let dependencies = children
            .iter()
            .map(|(child, action)| FileDependency {
                action: action.clone(),
                path: files[*child].path.clone(),
                status: files[*child].status,
            })
            .collect();
        files[*i].dependencies = dependencies;
    }
    loop {
        let mut changed = false;
        for (i, children) in &runs {
            for (child, _) in children {
                let more = files[*child].other_systems.clone();
                let before = files[*i].other_systems.len();
                files[*i].other_systems.extend(more);
                changed |= files[*i].other_systems.len() != before;
            }
        }
        if !changed {
            break;
        }
    }
}

/// Whether a transform or action type needs a system other than a
/// relational database or files.
fn is_other_system(type_id: &str) -> bool {
    let t = type_id.to_ascii_lowercase();
    [
        "neo4j",
        "beam",
        "spark",
        "kafka",
        "mongo",
        "cassandra",
        "splunk",
        "redis",
        "salesforce",
        "google",
        "azure",
        "ldap",
        "languagemodel",
    ]
    .iter()
    .any(|p| t.starts_with(p))
        || matches!(
            t.as_str(),
            "graphvectorsearch"
                | "getgraphschema"
                | "extractgraph"
                | "create_property_graph"
                | "pgvectorsearch"
                | "pgvectorupsert"
                | "embedtext"
                | "textchunker"
                | "structuredextract"
                | "detectlanguage"
                | "stanfordsimplenlp"
                | "sstableoutput"
                | "snsnotify"
                | "mql"
        )
}

fn coverage(files: &[FileReport], unreadable: usize) -> Coverage {
    let parsed_count = files.len();
    let total = parsed_count + unreadable;
    let ready = files
        .iter()
        .filter(|f| matches!(f.status, Status::Ready | Status::ReadyWithWarnings))
        .count();
    let warning_free = files.iter().filter(|f| f.status == Status::Ready).count();
    let fraction = |n: usize, d: usize| (d != 0).then_some(n as f64 / d as f64);
    Coverage {
        total,
        parsed: parsed_count,
        ready,
        ready_without_warnings: warning_free,
        all_files_rate: fraction(ready, total),
        parsed_files_rate: fraction(ready, parsed_count),
        warning_free_rate: fraction(warning_free, total),
        database_and_file_work: {
            let work = || files.iter().filter(|f| f.other_systems.is_empty());
            WorkCoverage {
                total: work().count(),
                ready: work()
                    .filter(|f| matches!(f.status, Status::Ready | Status::ReadyWithWarnings))
                    .count(),
                ready_without_warnings: work().filter(|f| f.status == Status::Ready).count(),
            }
        },
    }
}

fn normalize(p: &Path) -> PathBuf {
    hoppin_core::paths::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn semantic_mismatch(note: &str) -> bool {
    note.ends_with(crate::import::UNDECLARED_CSV_FIELDS)
        || note.ends_with(crate::import::MISSING_FEATURE)
        || note.ends_with(crate::import_wf::ASYNC_CHILD_NOTE)
        || note.ends_with(crate::import_wf::CHILD_TIMEOUT_NOTE)
        || note.ends_with("has a value element that RowGenerator does not import; review nullif and set_empty_string")
}

/// Converts the file as `hoppin hop import` would, without writing
/// anything: ready (nothing left out), ready with warnings (notes from
/// the import or the analysis), or partial (import stops or a known execution difference remains).
fn trial_import(
    f: &HopFile,
    project: &Project,
    folder: &Path,
    env_values: &[(String, String)],
    warnings: &[String],
) -> (Status, Vec<String>) {
    // A file is importable only if what is written for it can be read again.
    let result = match f.kind {
        Kind::Pipeline => crate::import::convert(f, project, folder, env_values).and_then(|i| {
            hoppin_engine::definition::parse(&i.definition.to_toml())
                .map_err(|e| format!("the converted definition cannot be read: {e}"))?;
            Ok(i.notes)
        }),
        Kind::Workflow => crate::import_wf::convert(f, project, folder, env_values).and_then(|i| {
            hoppin_engine::workflow::parse(&i.definition.to_toml())
                .map_err(|e| format!("the converted definition cannot be read: {e}"))?;
            Ok(i.notes)
        }),
    };
    match result {
        Ok(notes) if notes.iter().any(|note| semantic_mismatch(note)) => (Status::Partial, notes),
        Ok(notes) if notes.is_empty() && warnings.is_empty() => (Status::Ready, notes),
        Ok(notes) => (Status::ReadyWithWarnings, notes),
        Err(e) => (
            Status::Partial,
            e.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with("Run `hoppin hop analyze`"))
                .map(str::to_string)
                .collect(),
        ),
    }
}

/// One chain of transforms: at most one enabled hop into and out of each
/// transform, and every transform connected.
fn is_linear(f: &HopFile) -> bool {
    let mut inputs: HashMap<&str, usize> = HashMap::new();
    let mut outputs: HashMap<&str, usize> = HashMap::new();
    let mut hops = 0;
    for h in f.enabled_hops() {
        *outputs.entry(h.from.as_str()).or_default() += 1;
        *inputs.entry(h.to.as_str()).or_default() += 1;
        hops += 1;
    }
    let n = f.steps.len();
    inputs.values().all(|&c| c <= 1)
        && outputs.values().all(|&c| c <= 1)
        && (n <= 1 || hops == n - 1)
}

impl Report {
    /// The report as text, for the terminal.
    pub fn to_text(&self) -> String {
        let s = &self.summary;
        let mut o = String::new();
        let _ = writeln!(o, "Hop project: {}", self.project.root.display());
        if !self.project.has_config {
            let _ = writeln!(
                o,
                "  (no project-config.json found here or above; project variables are not known)"
            );
        }
        for p in &self.project.problems {
            let _ = writeln!(o, "  warning: {p}");
        }
        if !self.subprojects.is_empty() {
            let _ = writeln!(
                o,
                "  {} projects below it (own project-config.json), analysed with their own settings",
                self.subprojects.len()
            );
        }
        let _ = writeln!(o);
        let _ = writeln!(o, "Pipelines            {}", s.pipelines);
        let _ = writeln!(o, "Workflows            {}", s.workflows);
        let c = &self.coverage;
        let rate =
            |r: Option<f64>| r.map_or_else(|| "n/a".to_string(), |v| format!("{:.1}%", v * 100.0));
        let _ = writeln!(
            o,
            "Importable / all     {} / {} ({})",
            c.ready,
            c.total,
            rate(c.all_files_rate)
        );
        let _ = writeln!(
            o,
            "Importable / parsed  {} / {} ({})",
            c.ready,
            c.parsed,
            rate(c.parsed_files_rate)
        );
        let _ = writeln!(
            o,
            "Warning-free / all   {} / {} ({})",
            c.ready_without_warnings,
            c.total,
            rate(c.warning_free_rate)
        );
        let w = &c.database_and_file_work;
        let share = |n: usize| rate((w.total != 0).then_some(n as f64 / w.total as f64));
        let _ = writeln!(
            o,
            "Database / file work {} importable ({}), {} warning-free ({}), of {}",
            w.ready,
            share(w.ready),
            w.ready_without_warnings,
            share(w.ready_without_warnings),
            w.total
        );
        if !self.unreadable.is_empty() {
            let _ = writeln!(o, "Could not be read    {}", self.unreadable.len());
        }
        let _ = writeln!(
            o,
            "Transforms           {} ({} types)",
            s.transforms,
            self.transforms.len()
        );
        let _ = writeln!(
            o,
            "  with a Hoppin equivalent  {} ({:.1}%)",
            s.transforms_with_equivalent,
            s.transform_rate()
        );
        let _ = writeln!(
            o,
            "Workflow actions     {} ({} types)",
            s.actions,
            self.actions.len()
        );
        let _ = writeln!(o);

        let _ = writeln!(
            o,
            "With Hoppin {} (roadmap Phases 1-{RELEASED_PHASE} released):",
            hoppin_core::VERSION
        );
        let _ = writeln!(o, "  {:<20} {:>9} {:>10}", "", "pipelines", "workflows");
        for (i, st) in Status::ALL.iter().enumerate() {
            let _ = writeln!(
                o,
                "  {:<20} {:>9} {:>10}",
                st.label(),
                s.pipelines_by_status[i],
                s.workflows_by_status[i]
            );
        }
        let _ = writeln!(
            o,
            "  (Ready: `hoppin hop import` converts it and nothing is left out. Ready with warnings: converts, check the notes. Partial: needs a manual change or has a known execution difference. Planned: needs a later phase. Unsupported: needs a rewrite.)"
        );
        let _ = writeln!(o);
        let _ = writeln!(
            o,
            "Covered after each roadmap phase, including planned work (cumulative):"
        );
        let _ = writeln!(o, "  {:<14} {:>9} {:>10}", "", "pipelines", "workflows");
        let names = [
            "1 import",
            "2 graph",
            "3 transforms",
            "4 workflows",
            "5 connectors",
            "6 GUI, tests",
            "7 migration",
        ];
        for (i, name) in names.iter().enumerate() {
            let _ = writeln!(
                o,
                "  {:<14} {:>9} {:>10}",
                name, s.pipelines_ready_after[i], s.workflows_ready_after[i]
            );
        }
        let _ = writeln!(
            o,
            "  {:<14} {:>9} {:>10}",
            "rewrite/other", s.pipelines_not_covered, s.workflows_not_covered
        );
        let _ = writeln!(o);

        for (title, list) in [
            ("Transform types", &self.transforms),
            ("Action types", &self.actions),
        ] {
            if list.is_empty() {
                continue;
            }
            let _ = writeln!(o, "{title} (uses, files, Hoppin):");
            for t in list {
                let _ = writeln!(
                    o,
                    "  {:<28} {:>5} {:>5}  {}",
                    t.type_id,
                    t.uses,
                    t.files,
                    t.support.label()
                );
            }
            let _ = writeln!(o);
        }

        if !self.connections.is_empty() {
            let _ = writeln!(o, "Connections (uses, database, Hoppin):");
            for c in &self.connections {
                let _ = writeln!(
                    o,
                    "  {:<28} {:>5}  {:<12} {}",
                    c.name,
                    c.uses,
                    c.database.as_deref().unwrap_or("?"),
                    c.support
                        .map(|s| s.label())
                        .unwrap_or_else(|| "not defined in the metadata".into())
                );
            }
            let _ = writeln!(o);
        }

        let _ = writeln!(o, "Files:");
        for f in &self.files {
            let label = match (f.status, f.ready_after) {
                (Status::Planned, Some(p)) => format!("Planned: Phase {p}"),
                (st, _) => st.label().to_string(),
            };
            let _ = writeln!(o, "  {}  [{label}]", f.path.display());
            for n in &f.status_notes {
                if f.status == Status::ReadyWithWarnings {
                    let detail = classify_warning(n);
                    let _ = writeln!(o, "      [{}] {n}", detail.impact);
                } else {
                    let _ = writeln!(o, "      {n}");
                }
            }
            for n in &f.needs {
                let _ = writeln!(o, "      {n}");
            }
            for w in &f.warnings {
                let detail = classify_warning(w);
                let _ = writeln!(o, "      warning [{}]: {w}", detail.impact);
            }
        }
        for u in &self.unreadable {
            let _ = writeln!(
                o,
                "  {}  [could not be read: {}]",
                u.path.display(),
                u.error
            );
        }
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) {
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn pipeline(transforms: &[(&str, &str)], hops: &[(&str, &str)], extra: &str) -> String {
        let mut s = String::from("<pipeline><info><name>p</name></info><order>");
        for (a, b) in hops {
            s += &format!("<hop><from>{a}</from><to>{b}</to><enabled>Y</enabled></hop>");
        }
        s += "</order>";
        for (n, t) in transforms {
            s += &format!("<transform><name>{n}</name><type>{t}</type>{extra}</transform>");
        }
        s + "</pipeline>"
    }

    #[test]
    fn warning_classification_does_not_guess_unknown_impact() {
        let note = classify_warning(
            "Hop canvas note styles are approximated; other display settings are preserved but not displayed",
        );
        assert_eq!((note.code, note.impact), ("hop_note_style", "display"));
        let xml = classify_warning(
            "XML comments are saved as metadata; exact XML layout cannot be restored. Keep the original file",
        );
        assert_eq!(
            (xml.code, xml.impact),
            ("hop_xml_comment_layout", "information_loss")
        );
        assert_eq!(
            classify_warning("potential data conversion difference").impact,
            "review"
        );
        let text = classify_warning(
            "read: TextFileInput applies declared String fields in order using Hop's default empty-string setting. Short or long rows are rejected; verify other Hop settings and Unicode NULL marker case behavior",
        );
        assert_eq!((text.code, text.impact), ("text_input_semantics", "data"));
        let encoding = classify_warning(
            "read: TextFileInput encoding was not specified; Hoppin detects it while Hop uses its runtime default, so verify the file encoding",
        );
        assert_eq!(
            (encoding.code, encoding.impact),
            ("text_input_encoding", "data")
        );
        let trim = classify_warning(
            "read: TextFileInput trim uses Hoppin whitespace rules; compare non-ASCII whitespace with Hop",
        );
        assert_eq!((trim.code, trim.impact), ("text_input_trim", "data"));
        let csv = classify_warning(
            "input: CSV NULL markers, duplicate headers, invalid rows and locale-specific conversions may differ from Hop; verify the input",
        );
        assert_eq!((csv.code, csv.impact), ("csv_semantics", "data"));
        let format = classify_warning(
            "input: field types or formats for id are not applied; verify them and add conversions",
        );
        assert_eq!(
            (format.code, format.impact),
            ("field_formats_not_applied", "data")
        );
    }

    #[test]
    fn project_report() {
        let dir = std::env::temp_dir().join(format!("hoppin-hop-analyze-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write(
            &dir,
            "project-config.json",
            r#"{"metadataBaseFolder":"${PROJECT_HOME}/metadata","config":{"variables":[{"name":"DATA_DIR","value":"/d"}]}}"#,
        );
        write(
            &dir,
            "metadata/rdbms/dwh.json",
            r#"{"name":"dwh","rdbms":{"POSTGRESQL":{"pluginId":"POSTGRESQL"}}}"#,
        );
        write(
            &dir,
            "linear.hpl",
            &pipeline(
                &[
                    ("in", "CSVInput"),
                    ("sel", "SelectValues"),
                    ("out", "TableOutput"),
                ],
                &[("in", "sel"), ("sel", "out")],
                "<connection>dwh</connection><filename>${DATA_DIR}/a.csv</filename>",
            ),
        );
        write(
            &dir,
            "sub/branch.hpl",
            &pipeline(
                &[
                    ("in", "CSVInput"),
                    ("a", "Dummy"),
                    ("b", "MultiwayMergeJoin"),
                ],
                &[("in", "a"), ("in", "b")],
                "<filename>${MISSING}/x.csv</filename>",
            ),
        );
        write(
            &dir,
            "js.hpl",
            &pipeline(
                &[("inject", "MetaInject")],
                &[],
                "<connection>nowhere</connection>",
            ),
        );
        write(
            &dir,
            "main.hwf",
            r#"<workflow><name>main</name><actions>
              <action><name>Start</name><type>SPECIAL</type></action>
              <action><name>run</name><type>PIPELINE</type><filename>${PROJECT_HOME}/linear.hpl</filename></action>
              <action><name>gone</name><type>PIPELINE</type><filename>${PROJECT_HOME}/gone.hpl</filename></action>
            </actions><hops/></workflow>"#,
        );
        write(&dir, "broken.hpl", "<pipeline><info>");

        let r = analyze(&dir, &[]).unwrap();
        let s = &r.summary;
        assert!(r.project.has_config);
        assert_eq!((s.pipelines, s.workflows, r.unreadable.len()), (3, 1, 1));
        assert_eq!((r.coverage.total, r.coverage.parsed), (5, 4));
        assert_eq!(
            r.coverage.all_files_rate,
            Some(r.coverage.ready as f64 / 5.0)
        );
        assert_eq!(
            r.coverage.parsed_files_rate,
            Some(r.coverage.ready as f64 / 4.0)
        );
        assert_eq!((s.transforms, s.transforms_with_equivalent), (7, 5));
        assert_eq!(s.pipelines_ready_after, [1, 1, 2, 2, 2, 2, 2]);
        assert_eq!(s.workflows_ready_after, [0, 0, 0, 1, 1, 1, 1]);
        assert_eq!(s.pipelines_not_covered, 1);

        let file = |name: &str| r.files.iter().find(|f| f.path == Path::new(name)).unwrap();
        let linear = file("linear.hpl");
        assert_eq!(linear.ready_after, Some(1));
        assert!(
            linear.needs.is_empty() && linear.warnings.is_empty(),
            "{linear:?}"
        );
        let branch = file("sub/branch.hpl");
        assert_eq!(branch.ready_after, Some(3));
        // Phases 2 and 3 are released: nothing left to wait for.
        assert!(branch.needs.is_empty(), "{branch:?}");
        assert!(branch.status <= Status::Partial, "{branch:?}");
        assert!(branch.warnings[0].contains("${MISSING}"), "{branch:?}");
        let js = file("js.hpl");
        assert_eq!(js.ready_after, None);
        assert_eq!(js.status, Status::Unsupported);
        let counted: usize = s.pipelines_by_status.iter().sum::<usize>()
            + s.workflows_by_status.iter().sum::<usize>();
        assert_eq!(counted, 4);
        assert!(js.warnings[0].contains("\"nowhere\""), "{js:?}");
        let main = file("main.hwf");
        assert!(
            main.warnings.iter().any(|w| w.contains("gone.hpl")),
            "{main:?}"
        );

        let pg = r.connections.iter().find(|c| c.name == "dwh").unwrap();
        assert_eq!(pg.database.as_deref(), Some("POSTGRESQL"));
        let text = r.to_text();
        assert!(
            text.contains("with a Hoppin equivalent  5 (71.4%)"),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn workflow(runs: &[(&str, &str)]) -> String {
        let mut s = String::from(
            "<workflow><name>w</name><actions><action><name>Start</name><type>SPECIAL</type><start>Y</start></action>",
        );
        for (kind, file) in runs {
            s += &format!(
                "<action><name>{file}</name><type>{kind}</type><filename>${{PROJECT_HOME}}/{file}</filename><wait_until_finished>Y</wait_until_finished></action>"
            );
        }
        s += "</actions><hops>";
        let mut from = "Start";
        for (_, file) in runs {
            s += &format!(
                "<hop><from>{from}</from><to>{file}</to><enabled>Y</enabled><evaluation>Y</evaluation><unconditional>Y</unconditional></hop>"
            );
            from = file;
        }
        s + "</hops></workflow>"
    }

    #[test]
    fn child_wait_modes_and_timeouts_are_not_reported_equivalent() {
        let dir =
            std::env::temp_dir().join(format!("hoppin-hop-child-wait-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write(
            &dir,
            "project-config.json",
            r#"{"config":{"variables":[]}}"#,
        );
        write(
            &dir,
            "child.hpl",
            &pipeline(
                &[("in", "CSVInput"), ("out", "TextFileOutput")],
                &[("in", "out")],
                "<filename>input.csv</filename><fields><field><name>value</name><type>String</type></field></fields><file><name>output</name><extention>csv</extention></file>",
            ),
        );
        let base = workflow(&[("PIPELINE", "child.hpl")]);
        for (setting, partial, code) in [
            ("", true, Some("child_async_mismatch")),
            (
                "<wait_until_finished>N</wait_until_finished>",
                true,
                Some("child_async_mismatch"),
            ),
            ("<wait_until_finished>Y</wait_until_finished>", false, None),
            (
                "<wait_until_finished>Y</wait_until_finished><wait_timeout>0</wait_timeout>",
                false,
                None,
            ),
            (
                "<wait_until_finished>Y</wait_until_finished><wait_timeout>500</wait_timeout>",
                true,
                Some("child_timeout_mismatch"),
            ),
            (
                "<wait_until_finished>Y</wait_until_finished><wait_timeout>${TIMEOUT}</wait_timeout>",
                true,
                Some("child_timeout_mismatch"),
            ),
        ] {
            write(
                &dir,
                "parent.hwf",
                &base.replace("<wait_until_finished>Y</wait_until_finished>", setting),
            );
            let report = analyze(&dir, &[]).unwrap();
            let parent = report
                .files
                .iter()
                .find(|f| f.path == Path::new("parent.hwf"))
                .unwrap();
            assert_eq!(
                parent.status == Status::Partial,
                partial,
                "{setting}: {parent:?}"
            );
            if let Some(code) = code {
                assert!(
                    parent
                        .warning_details
                        .iter()
                        .any(|w| w.code == code && w.impact == "data"),
                    "{parent:?}"
                );
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn undeclared_csv_fields_make_parent_workflows_partial() {
        let dir = std::env::temp_dir().join(format!(
            "hoppin-hop-undeclared-parent-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        write(
            &dir,
            "project-config.json",
            r#"{"config":{"variables":[]}}"#,
        );
        write(
            &dir,
            "child.hpl",
            &pipeline(
                &[("in", "CSVInput"), ("out", "TextFileOutput")],
                &[("in", "out")],
                "<filename>input.csv</filename><file><name>output</name><extention>csv</extention></file>",
            ),
        );
        let parent_workflow = workflow(&[("PIPELINE", "child.hpl")])
            .replace("<wait_until_finished>Y</wait_until_finished>", "");
        write(&dir, "parent.hwf", &parent_workflow);
        let report = analyze(&dir, &[]).unwrap();
        let child = report
            .files
            .iter()
            .find(|f| f.path == Path::new("child.hpl"))
            .unwrap();
        let parent = report
            .files
            .iter()
            .find(|f| f.path == Path::new("parent.hwf"))
            .unwrap();
        assert_eq!(child.status, Status::Partial);
        assert!(
            child
                .warning_details
                .iter()
                .any(|w| w.code == "csv_undeclared_fields" && w.impact == "data")
        );
        assert_eq!(parent.status, Status::Partial);
        assert!(
            parent
                .status_notes
                .iter()
                .any(|note| note.ends_with(crate::import_wf::ASYNC_CHILD_NOTE))
        );
        assert!(
            parent
                .status_notes
                .iter()
                .any(|note| note.contains("child.hpl") && note.contains("partial"))
        );
        assert_eq!(report.coverage.ready, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn nested_workflow_status_propagates() {
        let dir = std::env::temp_dir().join(format!("hoppin-hop-nested-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write(
            &dir,
            "project-config.json",
            r#"{"config":{"variables":[]}}"#,
        );
        // a → b → c (unsupported): a sorts before b, so b's new status must
        // reach a in a later round.
        write(&dir, "a.hwf", &workflow(&[("WORKFLOW", "b.hwf")]));
        write(&dir, "b.hwf", &workflow(&[("PIPELINE", "c.hpl")]));
        write(
            &dir,
            "c.hpl",
            &pipeline(&[("inject", "MetaInject")], &[], ""),
        );
        // x ⇄ y run each other and z is fine: the loop ends, both stay ready.
        write(
            &dir,
            "x.hwf",
            &workflow(&[("WORKFLOW", "y.hwf"), ("PIPELINE", "z.hpl")]),
        );
        write(&dir, "y.hwf", &workflow(&[("WORKFLOW", "x.hwf")]));
        write(
            &dir,
            "z.hpl",
            &pipeline(
                &[("in", "CSVInput"), ("out", "TextFileOutput")],
                &[("in", "out")],
                "<filename>/d/a.csv</filename><fields><field><name>value</name><type>String</type></field></fields><file><name>/d/b</name><extention>csv</extention></file>",
            ),
        );
        // p ⇄ q run each other and q also runs c: both end partial.
        write(&dir, "p.hwf", &workflow(&[("WORKFLOW", "q.hwf")]));
        write(
            &dir,
            "q.hwf",
            &workflow(&[("WORKFLOW", "p.hwf"), ("PIPELINE", "c.hpl")]),
        );

        // An independently unsupported workflow still reports its child edge.
        write(
            &dir,
            "d.hwf",
            &workflow(&[("PIPELINE", "c.hpl"), ("EVAL", "unused")]),
        );

        let r = analyze(&dir, &[]).unwrap();
        let file = |name: &str| r.files.iter().find(|f| f.path == Path::new(name)).unwrap();
        assert!(
            file("z.hpl").status <= Status::ReadyWithWarnings,
            "{:?}",
            file("z.hpl")
        );
        assert_eq!(file("c.hpl").status, Status::Unsupported);
        let d = file("d.hwf");
        assert!(d.status > Status::ReadyWithWarnings);
        assert_eq!(d.dependencies.len(), 1);
        assert_eq!(d.dependencies[0].path, Path::new("c.hpl"));
        assert_eq!(d.dependencies[0].status, Status::Unsupported);
        let b = file("b.hwf");
        assert_eq!(b.status, Status::Partial, "{b:?}");
        assert!(
            b.status_notes
                .iter()
                .any(|n| n.contains("c.hpl") && n.contains("unsupported")),
            "{b:?}"
        );
        assert_eq!(b.dependencies[0].path, Path::new("c.hpl"));
        assert_eq!(b.dependencies[0].status, Status::Unsupported);
        let a = file("a.hwf");
        assert_eq!(a.dependencies[0].path, Path::new("b.hwf"));
        assert_eq!(a.dependencies[0].status, Status::Partial);
        assert_eq!(a.status, Status::Partial, "{a:?}");
        assert!(
            a.status_notes
                .iter()
                .any(|n| n.contains("b.hwf") && n.contains("partial")),
            "{a:?}"
        );
        for name in ["x.hwf", "y.hwf"] {
            assert!(
                file(name).status <= Status::ReadyWithWarnings,
                "{:?}",
                file(name)
            );
        }
        for name in ["p.hwf", "q.hwf"] {
            let f = file(name);
            assert_eq!(f.status, Status::Partial, "{f:?}");
            let notes: Vec<_> = f
                .status_notes
                .iter()
                .filter(|n| n.starts_with("runs "))
                .collect();
            let unique: BTreeSet<_> = notes.iter().collect();
            assert_eq!(notes.len(), unique.len(), "notes are not repeated: {f:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_to_analyze() {
        let dir = std::env::temp_dir().join(format!("hoppin-hop-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(analyze(&dir, &[]).unwrap_err().contains("no .hpl or .hwf"));
        assert!(
            analyze(&dir.join("nope"), &[])
                .unwrap_err()
                .contains("does not exist")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
