//! What actions and pipelines write, read and delete, without running
//! them. Names that cannot be known before the run (a variable set on the
//! way, a column with the file name) are left out rather than guessed.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use crate::definition::{self, PipelineDef, StepKind, substitute};
use crate::runner::RunOptions;
use crate::workflow::{self, ActionKind, WorkflowDef};

use super::sql::{self, Does};

/// Children this deep are not looked at.
pub(super) const MAX_DEPTH: usize = 6;

/// A table, files in a folder, or a folder with everything below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Table {
        url: String,
        table: String,
    },
    /// Files in one folder; the name may hold `*` and `?`.
    Files {
        folder: String,
        name: String,
    },
    /// A folder and everything below it.
    Tree(String),
}

impl Target {
    fn table(url: String, table: &str) -> Target {
        let table: String = table.chars().filter(|c| !"\"`[]".contains(*c)).collect();
        Target::Table {
            url,
            table: table.to_lowercase(),
        }
    }

    /// Whether the two can be the same thing.
    pub fn meets(&self, other: &Target) -> bool {
        let below = |tree: &str, folder: &str| {
            folder
                .strip_prefix(tree)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        match (self, other) {
            (Target::Table { .. }, Target::Table { .. }) => self == other,
            (
                Target::Files { folder, name },
                Target::Files {
                    folder: f2,
                    name: n2,
                },
            ) => {
                folder == f2
                    && (name == n2 || workflow::wildcard(name, n2) || workflow::wildcard(n2, name))
            }
            (Target::Tree(t), Target::Files { folder, .. })
            | (Target::Files { folder, .. }, Target::Tree(t)) => below(t, folder),
            (Target::Tree(a), Target::Tree(b)) => below(a, b) || below(b, a),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Reads a table or file.
    Read,
    /// Adds rows whatever is there already.
    Append,
    /// Changes rows, or adds only the ones not there yet.
    Change,
    /// Deletes some rows.
    Delete,
    /// Replaces or deletes every row.
    Wipe,
    /// Writes a file.
    Write,
    /// Deletes a file or moves it away.
    Remove,
}

#[derive(Debug, Clone)]
pub struct Effect {
    pub act: Act,
    pub target: Target,
    /// The table or file as written in the definition, for messages.
    pub shown: String,
    /// The pipeline step.
    pub step: Option<String>,
    /// The child definition it is in; `None`: the definition looked at.
    pub file: Option<PathBuf>,
}

/// A child definition that is run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    /// The caller, when itself a child.
    pub from: Option<PathBuf>,
    pub to: PathBuf,
}

/// An output that adds the same rows again when it runs again.
#[derive(Debug, Clone)]
pub(super) struct Append {
    pub table: Target,
    pub shown: String,
    pub step: Option<String>,
    /// The files its rows come from.
    pub files: Vec<Target>,
    /// Written row by row in the statement (`INSERT ... VALUES` in a script,
    /// often a log): reported, but only as a note.
    pub single: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Effects {
    pub all: Vec<Effect>,
    pub appends: Vec<Append>,
    /// Pipeline steps (step, table) that append rows of an incremental
    /// input: once, unless a stop comes before the position is saved.
    pub resumed: Vec<(String, String)>,
    pub calls: Vec<Call>,
    /// Names, as written, that are only known while running.
    pub unknown: Vec<(Option<PathBuf>, String)>,
    /// The table of an append that can be in place although the whole
    /// (a script, a child workflow) failed, and whether it is a single one.
    pub half_done: Option<(String, bool)>,
}

impl Effects {
    fn push(&mut self, act: Act, target: Option<Target>, shown: &str, step: Option<&str>) {
        let Some(target) = target else {
            self.unknown(shown);
            return;
        };
        self.all.push(Effect {
            act,
            target,
            shown: shown.to_string(),
            step: step.map(str::to_string),
            file: None,
        });
    }

    fn unknown(&mut self, shown: &str) {
        if !shown.is_empty() {
            self.unknown.push((None, shown.to_string()));
        }
    }

    /// Notes an append left in place; one that is not single counts first.
    fn leaves(&mut self, table: &str, single: bool) {
        if self.half_done.as_ref().is_none_or(|(_, s)| *s && !single) {
            self.half_done = Some((table.to_string(), single));
        }
    }

    pub(super) fn take(&mut self, other: Effects) {
        self.all.extend(other.all);
        self.appends.extend(other.appends);
        self.calls.extend(other.calls);
        self.unknown.extend(other.unknown);
    }

    /// Whether running it first makes room for the rows of `append` again.
    pub(super) fn clears(&self, append: &Append) -> bool {
        self.all.iter().any(|e| match e.act {
            Act::Wipe | Act::Delete => e.target.meets(&append.table),
            Act::Remove => append.files.iter().any(|f| f.meets(&e.target)),
            _ => false,
        })
    }

    /// SQL run at `url`. `values_too`: rows written in the statement count
    /// as a full append, not as a single one.
    fn sql(&mut self, url: &str, text: &str, step: Option<&str>, values_too: bool) {
        let statements: Vec<_> = sql::tables(text);
        let count = statements.iter().filter(|s| !s.is_empty()).count();
        let mut seen = 0;
        for s in statements {
            seen += usize::from(!s.is_empty());
            let reads: Vec<String> = s
                .iter()
                .filter(|(d, ..)| *d == Does::Read)
                .map(|(_, t, _)| t.to_lowercase())
                .collect();
            for (does, name, queried) in s {
                let table = Target::table(url.to_string(), &name);
                let act = match does {
                    Does::Read => Act::Read,
                    Does::Append => Act::Append,
                    Does::Change => Act::Change,
                    Does::Delete => Act::Delete,
                    Does::Wipe => Act::Wipe,
                };
                // Rows compared with the table itself are added on purpose.
                if does == Does::Append && !reads.contains(&name.to_lowercase()) {
                    let append = Append {
                        table: table.clone(),
                        shown: name.clone(),
                        step: step.map(str::to_string),
                        files: Vec::new(),
                        single: !queried && !values_too,
                    };
                    if !self.clears(&append) {
                        if seen < count {
                            self.leaves(&name, append.single);
                        }
                        self.appends.push(append);
                    }
                }
                self.push(act, Some(table), &name, step);
            }
        }
    }
}

/// The values known before the run.
#[derive(Clone)]
pub(super) struct Env<'a> {
    opts: &'a RunOptions,
    pub(super) base: PathBuf,
    values: Vec<(String, String)>,
    /// Names whose value is set on the way.
    changing: BTreeSet<String>,
    pub(super) depth: usize,
}

impl<'a> Env<'a> {
    pub(super) fn top(opts: &'a RunOptions, parameters: &[(String, String)]) -> Env<'a> {
        let mut env = Env {
            opts,
            base: opts.base_dir.clone(),
            values: Vec::new(),
            changing: BTreeSet::new(),
            depth: 0,
        };
        env.declare(parameters);
        env
    }

    fn declare(&mut self, parameters: &[(String, String)]) {
        for (k, default) in parameters {
            if self.values.iter().any(|(n, _)| n == k) || self.changing.contains(k) {
                continue;
            }
            let v = self
                .opts
                .given(k)
                .map_or_else(|| default.clone(), |(v, _)| v);
            self.values.push((k.clone(), v));
        }
        // Defaults may name other parameters.
        for i in 0..self.values.len() {
            if self.values[i].1.contains("${") {
                match self.text(&self.values[i].1.clone()) {
                    Some(v) => self.values[i].1 = v,
                    None => {
                        self.changing.insert(self.values[i].0.clone());
                    }
                }
            }
        }
    }

    pub(super) fn changes(&self) -> bool {
        !self.changing.is_empty()
    }

    /// `s` with the known values filled in; names without one stay as they
    /// are. `None` when it uses a value set on the way.
    pub(super) fn text(&self, s: &str) -> Option<String> {
        let changing = RefCell::new(false);
        let find = |n: &str| {
            if self.changing.contains(n) {
                *changing.borrow_mut() = true;
            }
            self.values
                .iter()
                .find(|(k, _)| k == n)
                .map(|(_, v)| v.clone())
                .or_else(|| self.opts.given(n).map(|(v, _)| v))
        };
        let out = match substitute(s, &find) {
            Ok(v) => v,
            Err(missing) => substitute(s, &|n| {
                find(n).or_else(|| missing.iter().any(|m| m == n).then(|| format!("${{{n}}}")))
            })
            .ok()?,
        };
        (!changing.into_inner()).then_some(out)
    }

    fn files(&self, s: &str) -> Option<Target> {
        let s = self.text(s)?;
        if s.contains("://") {
            let (folder, name) = s.rsplit_once('/')?;
            return Some(Target::Files {
                folder: folder.into(),
                name: name.into(),
            });
        }
        let path = tidy(&definition::resolve_path(&s, &self.base));
        let (folder, name) = path.rsplit_once('/')?;
        Some(Target::Files {
            folder: folder.into(),
            name: name.into(),
        })
    }

    fn folder(&self, s: &str) -> Option<String> {
        let s = self.text(s)?;
        Some(if s.contains("://") {
            s.trim_end_matches('/').to_string()
        } else {
            tidy(&definition::resolve_path(&s, &self.base))
        })
    }

    fn table(&self, url: &str, table: &str) -> Option<Target> {
        Some(Target::table(self.text(url)?, &self.text(table)?))
    }

    /// The values a child gets: `params`, then the parent's.
    fn child(
        &self,
        path: &Path,
        params: &[(String, String)],
        declared: Option<&[String]>,
    ) -> Env<'a> {
        let passed = |k: &String| declared.is_none_or(|d| d.contains(k));
        let mut env = Env {
            opts: self.opts,
            base: path.parent().map(PathBuf::from).unwrap_or_default(),
            values: self
                .values
                .iter()
                .filter(|(k, _)| passed(k))
                .cloned()
                .collect(),
            changing: self
                .changing
                .iter()
                .filter(|k| passed(k))
                .cloned()
                .collect(),
            depth: self.depth + 1,
        };
        for (k, v) in params {
            env.values.retain(|(n, _)| n != k);
            env.changing.remove(k);
            match self.text(v) {
                Some(v) => env.values.push((k.clone(), v)),
                None => {
                    env.changing.insert(k.clone());
                }
            }
        }
        env
    }
}

/// An absolute path with `/`, without `.` and `..`.
fn tidy(p: &Path) -> String {
    let p = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out.to_string_lossy().replace('\\', "/")
}

/// A child file, when its name is known and it reads correctly.
pub(super) enum Child {
    Pipeline(PipelineDef),
    Workflow(WorkflowDef),
}

pub(super) fn child<'a>(
    env: &Env<'a>,
    file: &str,
    params: &[(String, String)],
) -> Option<(Child, Env<'a>, PathBuf)> {
    if env.depth >= MAX_DEPTH {
        return None;
    }
    let path = definition::resolve_path(&env.text(file)?, &env.base);
    let src = std::fs::read_to_string(&path).ok()?;
    if workflow::is_workflow(&src) {
        let def = workflow::parse(&src).ok()?;
        let declared: Vec<String> = def.parameters.iter().map(|(k, _)| k.clone()).collect();
        let mut inner = env.child(&path, params, Some(&declared));
        inner.declare(&def.parameters);
        Some((Child::Workflow(def), inner, path))
    } else {
        let def = definition::parse(&src).ok()?;
        let mut inner = env.child(&path, params, None);
        inner.declare(&def.parameters);
        Some((Child::Pipeline(def), inner, path))
    }
}

/// The variables a child pipeline sets.
fn set_by_pipeline(env: &Env, file: &str, params: &[(String, String)]) -> Vec<String> {
    let Some((Child::Pipeline(def), _, _)) = child(env, file, params) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for s in &def.steps {
        if let StepKind::SetVariables { columns, .. } = &s.kind {
            names.extend(columns.iter().map(|(_, v)| v.clone()));
        }
    }
    names
}

/// Adds the names the actions of `def` set while they run.
pub(super) fn note_changing(def: &WorkflowDef, env: &mut Env) {
    let mut names: Vec<String> = Vec::new();
    for a in &def.actions {
        match &a.kind {
            ActionKind::SetVariables { values } => {
                names.extend(values.iter().map(|(k, _)| k.clone()));
            }
            ActionKind::Pipeline {
                file,
                params,
                output_count_variable,
                ..
            } => {
                names.extend(output_count_variable.clone());
                names.extend(set_by_pipeline(env, file, params));
            }
            ActionKind::PipelineEachRow { file, params, .. } => {
                names.extend(set_by_pipeline(env, file, params));
            }
            ActionKind::PublishS3 {
                result_variable: Some(v),
                ..
            } => names.push(v.clone()),
            ActionKind::CheckSite(c) => names.extend(c.result_variable.clone()),
            ActionKind::CheckSystem(c) => names.extend(c.result_variable.clone()),
            ActionKind::CheckTable(c) => names.extend(c.result_variable.clone()),
            _ => {}
        }
    }
    env.changing.extend(names);
}

pub(super) fn of_action(kind: &ActionKind, env: &Env) -> Effects {
    let mut e = Effects::default();
    match kind {
        ActionKind::Pipeline { file, params, .. } | ActionKind::Workflow { file, params, .. } => {
            return of_child(env, file, params);
        }
        ActionKind::Repeat(r) => return of_child(env, &r.file, &r.params),
        ActionKind::PipelineEachRow {
            file,
            params,
            row_params,
        } => {
            let from_row = |k: &String| row_params.iter().any(|(p, _)| p == k);
            let mut inner = env.clone();
            inner.values.retain(|(k, _)| !from_row(k));
            inner
                .changing
                .extend(row_params.iter().map(|(p, _)| p.clone()));
            let fixed: Vec<_> = params
                .iter()
                .filter(|(k, _)| !from_row(k))
                .cloned()
                .collect();
            let mut e = of_child(&inner, file, &fixed);
            // The rows before the one that failed are loaded already.
            if let Some(a) = e.appends.iter().find(|a| !a.single).or(e.appends.first()) {
                let (table, single) = (a.shown.clone(), a.single);
                e.leaves(&table, single);
            }
            return e;
        }
        ActionKind::Sql { url, sql, file, .. } => {
            let text = match file {
                Some(f) => env
                    .text(f)
                    .map(|f| definition::resolve_path(&f, &env.base))
                    .and_then(|p| std::fs::read_to_string(p).ok()),
                None => Some(sql.clone()),
            };
            if let (Some(url), Some(text)) = (env.text(url), text.and_then(|t| env.text(&t)))
                && !crate::neo4j::is_url(&url)
            {
                e.sql(&url, &text, None, false);
            }
        }
        ActionKind::CopyFiles {
            files, to, to_file, ..
        }
        | ActionKind::MoveFiles {
            files, to, to_file, ..
        } => {
            let from = env.files(files);
            let act = if matches!(kind, ActionKind::MoveFiles { .. }) {
                Act::Remove
            } else {
                Act::Read
            };
            // `files` may also be a folder: the files in it.
            if let Some(Target::Files { folder, name }) = &from
                && !name.contains(['*', '?', '.'])
            {
                let inside = Target::Files {
                    folder: format!("{folder}/{name}"),
                    name: "*".into(),
                };
                e.push(act, Some(inside), files, None);
            }
            let target = if *to_file {
                env.files(to)
            } else if let (Some(folder), Some(Target::Files { name, .. })) = (env.folder(to), &from)
            {
                Some(Target::Files {
                    folder,
                    name: name.clone(),
                })
            } else {
                None
            };
            e.push(act, from, files, None);
            e.push(Act::Write, target, to, None);
        }
        ActionKind::DeleteFiles { files, .. } => e.push(Act::Remove, env.files(files), files, None),
        ActionKind::DeleteFolder { folder } => {
            let tree = env.folder(folder).map(Target::Tree);
            e.push(Act::Remove, tree, folder, None);
        }
        ActionKind::Download(d) if !d.append => {
            e.push(Act::Write, env.files(&d.file), &d.file, None);
        }
        ActionKind::WriteFile {
            file,
            append: false,
            ..
        } => e.push(Act::Write, env.files(file), file, None),
        _ => {}
    }
    e
}

fn of_child(env: &Env, file: &str, params: &[(String, String)]) -> Effects {
    let Some((found, mut inner, path)) = child(env, file, params) else {
        let mut e = Effects::default();
        match env.text(file) {
            // Named, but not there or not readable: still a dependency.
            Some(f) if env.depth < MAX_DEPTH => e.calls.push(Call {
                from: None,
                to: definition::resolve_path(&f, &env.base),
            }),
            _ => e.unknown(file),
        }
        return e;
    };
    let mut e = match found {
        Child::Pipeline(def) => of_pipeline(&def, &inner),
        Child::Workflow(def) => {
            let env = &mut inner;
            note_changing(&def, env);
            let each: Vec<Effects> = def
                .actions
                .iter()
                .map(|a| of_action(&a.kind, env))
                .collect();
            let mut e = Effects {
                half_done: super::half_done(&def, &each),
                ..Effects::default()
            };
            for x in each {
                e.take(x);
            }
            // What the workflow itself deletes first is not added twice.
            let appends = std::mem::take(&mut e.appends);
            e.appends = appends.into_iter().filter(|a| !e.clears(a)).collect();
            e
        }
    };
    // Filled in from the inside out: what has no owner yet is this child's.
    let own = |f: &mut Option<PathBuf>| {
        f.get_or_insert_with(|| path.clone());
    };
    e.all.iter_mut().for_each(|x| own(&mut x.file));
    e.calls.iter_mut().for_each(|x| own(&mut x.from));
    e.unknown.iter_mut().for_each(|x| own(&mut x.0));
    e.calls.push(Call {
        from: None,
        to: path,
    });
    e
}

pub(super) fn of_pipeline(def: &PipelineDef, env: &Env) -> Effects {
    let mut e = Effects::default();
    for s in &def.steps {
        let step = Some(s.name.as_str());
        match &s.kind {
            StepKind::CsvOutput {
                file_column: Some(_),
                ..
            } => {
                e.unknown(&format!("{}: file names from the rows", s.name));
            }
            StepKind::CsvOutput { file, .. }
            | StepKind::ExcelOutput { file }
            | StepKind::JsonOutput { file, .. }
            | StepKind::JsonGroupFile { file, .. }
            | StepKind::JsonBlockFile { file, .. }
            | StepKind::XmlOutput { file, .. }
            | StepKind::ParquetOutput { file, .. } => {
                e.push(Act::Write, env.files(file), file, step);
            }
            StepKind::Neo4jCsv(o) => {
                e.push(Act::Write, env.files(&o.folder), &o.folder, step);
            }
            StepKind::ReferenceOutput(o) => {
                e.push(Act::Write, env.files(&o.file), &o.file, step);
            }
            StepKind::FormatOutput(o) => {
                e.push(Act::Write, env.files(&o.file), &o.file, step);
            }
            StepKind::DbOutput {
                url,
                table,
                truncate,
                mode,
                replace_by,
                ..
            } => {
                let act = if *truncate {
                    Act::Wipe
                } else if mode.is_none() && replace_by.is_empty() {
                    Act::Append
                } else {
                    Act::Change
                };
                e.push(act, env.table(url, table), table, step);
            }
            StepKind::ClickHouseOutput(c) => {
                if let Some(table) = &c.table {
                    e.push(Act::Append, env.table(&c.url, table), table, step);
                }
            }
            StepKind::ClickHouseInput(c) => {
                if let Some(table) = &c.table {
                    e.push(Act::Read, env.table(&c.url, table), table, step);
                }
            }
            StepKind::FirebirdOutput(c) => {
                if let Some(table) = &c.table {
                    e.push(Act::Append, env.table(&c.url, table), table, step);
                }
            }
            StepKind::FirebirdInput(c) => {
                if let Some(table) = &c.table {
                    e.push(Act::Read, env.table(&c.url, table), table, step);
                }
            }
            StepKind::CassandraOutput(c) => {
                if let Some(table) = &c.table {
                    e.push(Act::Append, env.table(&c.url, table), table, step);
                }
            }
            StepKind::CassandraInput(c) => {
                if let Some(table) = &c.table {
                    e.push(Act::Read, env.table(&c.url, table), table, step);
                }
            }
            StepKind::DynamoOutput(c) => {
                if let Some(table) = &c.table {
                    e.push(Act::Append, env.table(&c.url, table), table, step);
                }
            }
            StepKind::DynamoInput(c) => {
                if let Some(table) = &c.table {
                    e.push(Act::Read, env.table(&c.url, table), table, step);
                }
            }
            StepKind::ElasticOutput(o) => {
                let act = if o.id_column.is_some() {
                    Act::Change
                } else {
                    Act::Append
                };
                e.push(act, env.table(&o.url, &o.index), &o.index, step);
            }
            StepKind::ElasticInput(o) => {
                e.push(Act::Read, env.table(&o.url, &o.index), &o.index, step);
            }
            StepKind::TrinoInput(t) => {
                if let Some(table) = &t.table {
                    e.push(Act::Read, env.table(&t.url, table), table, step);
                }
            }
            StepKind::Dimension(d) => {
                e.push(Act::Change, env.table(&d.url, &d.table), &d.table, step);
            }
            StepKind::DbSync { url, table, .. } => {
                e.push(Act::Change, env.table(url, table), table, step);
            }
            StepKind::DbInput {
                url, query, table, ..
            }
            | StepKind::DbLookup {
                url, query, table, ..
            } => {
                if let Some(table) = table {
                    e.push(Act::Read, env.table(url, table), table, step);
                }
                if let (Some(url), Some(q)) =
                    (env.text(url), query.as_deref().and_then(|q| env.text(q)))
                {
                    e.sql(&url, &q, step, false);
                }
            }
            StepKind::DbQuery(q) if q.query_column.is_some() => {
                e.unknown(&format!("{}: SQL from the rows", s.name));
            }
            StepKind::Reliability(c) if matches!(&**c, crate::reliability::Definition::ExternalUdf(u) if u.transport!="wasm") =>
            {
                if let Some(file) = input_file(&s.kind) {
                    e.push(Act::Read, env.files(file), file, step);
                }
                e.unknown(&format!(
                    "{}: external UDF may have immediate side effects",
                    s.name
                ));
            }
            StepKind::ParquetRead { .. } => {
                e.unknown(&format!("{}: file names from the rows", s.name));
            }
            StepKind::RunEach(r) if r.file_column.is_some() => {
                e.unknown(&format!("{}: file names from the rows", s.name));
            }
            StepKind::DbQuery(q) if q.query_column.is_none() => {
                if let (Some(url), Some(text)) = (env.text(&q.url), env.text(&q.query)) {
                    // Each row's statement is in place at once, also when a
                    // later row fails.
                    let before = e.appends.len();
                    e.sql(&url, &text, step, true);
                    if let Some(a) = e.appends.get(before)
                        && !q.transaction
                    {
                        let (table, single) = (a.shown.clone(), a.single);
                        e.leaves(&table, single);
                    }
                }
            }
            StepKind::RunEach(r) if r.file_column.is_none() => {
                let mut inner = env.clone();
                for (name, _) in &r.params {
                    inner.values.retain(|(k, _)| k != name);
                    inner.changing.insert(name.clone());
                }
                e.take(of_child(&inner, &r.file, &r.values));
            }
            StepKind::Reliability(c) if matches!(&**c,crate::reliability::Definition::ExternalUdf(u) if u.transport=="wasm") => {
                if let Some(file) = input_file(&s.kind) {
                    e.push(Act::Read, env.files(file), file, step);
                }
            }
            k if k.is_input() => {
                if let Some(file) = input_file(k) {
                    e.push(Act::Read, env.files(file), file, step);
                }
            }
            _ => {}
        }
    }
    for s in &def.steps {
        if let StepKind::DbOutput {
            url,
            table,
            truncate: false,
            mode: None,
            replace_by,
            ..
        } = &s.kind
            && replace_by.is_empty()
            && let Some(target) = env.table(url, table)
            && match adds_again(def, &s.name) {
                Again::Always => true,
                Again::AfterStop => {
                    e.resumed.push((s.name.clone(), table.clone()));
                    false
                }
                Again::Never => false,
            }
        {
            let append = Append {
                table: target,
                shown: table.clone(),
                step: Some(s.name.clone()),
                single: false,
                files: e
                    .all
                    .iter()
                    .filter(|x| x.act == Act::Read && matches!(x.target, Target::Files { .. }))
                    .map(|x| x.target.clone())
                    .collect(),
            };
            // A pipeline that reads the table it adds to looks for what is
            // there already.
            let looks = e
                .all
                .iter()
                .any(|x| x.act == Act::Read && x.target.meets(&append.table));
            if !looks && !e.clears(&append) {
                e.appends.push(append);
            }
        }
    }
    e
}

fn input_file(k: &StepKind) -> Option<&str> {
    match k {
        StepKind::ReferenceInput(c) => Some(&c.file),
        StepKind::Reliability(c) => match &**c {
            crate::reliability::Definition::ExternalUdf(c)
                if ["wasm", "native"].contains(&c.transport.as_str()) =>
            {
                c.module.as_deref()
            }
            crate::reliability::Definition::QualityGate(c) => c.rules_file.as_deref(),
            _ => None,
        },
        StepKind::CsvInput { file, .. }
        | StepKind::ExcelInput { file, .. }
        | StepKind::JsonInput { file, .. }
        | StepKind::XmlInput { file, .. }
        | StepKind::ParquetInput { file, .. }
        | StepKind::PropertiesInput { file, .. } => Some(file),
        StepKind::FormatInput(i) => Some(&i.file),
        _ => None,
    }
}

/// When running the pipeline again gives an output the same rows again.
enum Again {
    Always,
    /// Its rows are incremental: only after a stop between writing them and
    /// saving the position (formal/tla/Checkpoint.tla).
    AfterStop,
    /// They come from the pipeline before, or from the definition.
    Never,
}

fn adds_again(def: &PipelineDef, name: &str) -> Again {
    let links = def.links();
    let mut seen: BTreeSet<&str> = BTreeSet::from([name]);
    let mut todo = vec![name];
    while let Some(n) = todo.pop() {
        for h in links.iter().filter(|h| h.to == n) {
            if seen.insert(&h.from) {
                todo.push(&h.from);
            }
        }
    }
    let inputs: Vec<&StepKind> = def
        .steps
        .iter()
        .filter(|s| seen.contains(s.name.as_str()) && s.kind.is_input())
        .map(|s| &s.kind)
        .collect();
    let incremental = |k: &StepKind| {
        matches!(
            k,
            StepKind::DbInput {
                incremental: Some(_),
                ..
            }
        )
    };
    if inputs.iter().any(|k| incremental(k)) {
        Again::AfterStop
    } else if !inputs
        .iter()
        .any(|k| matches!(k, StepKind::FromResult { .. }))
        && inputs
            .iter()
            .any(|k| !matches!(k, StepKind::DataGrid { .. }))
    {
        Again::Always
    } else {
        Again::Never
    }
}
