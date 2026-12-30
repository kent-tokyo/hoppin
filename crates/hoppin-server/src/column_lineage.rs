//! Conservative definition-level column dependencies. Never reads data.
use crate::pipeline::{self, Pipeline};
use hoppin_engine::definition::{PipelineDef, Route, StepKind};
use hoppin_engine::expr::Expr;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Deserialize)]
pub struct Request {
    pub pipeline: Pipeline,
    pub step: String,
    pub column: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Key {
    pub step: String,
    pub column: String,
}
#[derive(Debug, Serialize)]
pub struct Node {
    pub step: String,
    pub column: String,
    pub status: &'static str,
    pub dependencies: Vec<Key>,
}
#[derive(Serialize)]
pub struct Answer {
    pub nodes: Vec<Node>,
    pub error: Option<String>,
    pub truncated: bool,
}

pub fn analyze(request: Request) -> Answer {
    let empty = |message: String| Answer {
        nodes: Vec::new(),
        error: Some(message),
        truncated: false,
    };
    if request.pipeline.is_workflow() {
        return empty("column lineage is available for pipelines only".into());
    }
    if request.column.is_empty() {
        return empty("enter a column name".into());
    }
    let composed = pipeline::compose(&request.pipeline);
    if let Some(problem) = composed.problem {
        return empty(problem.message);
    }
    let mut definition = match hoppin_engine::definition::parse(&composed.toml) {
        Ok(definition) => definition,
        Err(error) => return empty(error),
    };
    write_out_functions(&mut definition);
    if !definition.steps.iter().any(|s| s.name == request.step) {
        return empty("step not found".into());
    }
    let mut nodes = Vec::new();
    let mut seen = HashSet::new();
    let mut truncated = false;
    visit(
        &definition,
        Key {
            step: request.step,
            column: request.column,
        },
        &mut seen,
        &mut nodes,
        &mut truncated,
    );
    Answer {
        nodes,
        error: None,
        truncated,
    }
}

fn expr_columns(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Col(name) | Expr::Idx(_, name, _) => {
            if !out.contains(name) {
                out.push(name.clone());
            }
        }
        Expr::Lit(_) => {}
        Expr::Neg(a) | Expr::IsNull(a, _) | Expr::Not(a) => expr_columns(a, out),
        Expr::Arith(a, _, b) | Expr::Compare(a, _, b) | Expr::Text(a, _, b, _) => {
            expr_columns(a, out);
            expr_columns(b, out);
        }
        Expr::In(a, values, _) => {
            expr_columns(a, out);
            for v in values {
                expr_columns(v, out);
            }
        }
        Expr::Concat(values) | Expr::And(values) | Expr::Or(values) | Expr::Call(_, values) => {
            for v in values {
                expr_columns(v, out);
            }
        }
        Expr::Bind(_, args, body) => {
            let mut inside = Vec::new();
            expr_columns(body, &mut inside);
            for (_, v) in args {
                expr_columns(v, out);
            }
            for name in inside {
                if !args.iter().any(|a| a.0 == name) && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        Expr::Case(branches, other) => {
            for (a, b) in branches {
                expr_columns(a, out);
                expr_columns(b, out);
            }
            if let Some(other) = other {
                expr_columns(other, out);
            }
        }
    }
}

// Calls of the pipeline's own functions become what they stand for. One that
// cannot be (it is in a file) stays, and its column is not resolved.
fn write_out_functions(definition: &mut PipelineDef) {
    let Ok(functions) = hoppin_engine::user_functions::Functions::new(&definition.functions) else {
        return;
    };
    for step in &mut definition.steps {
        if let StepKind::Calc { columns } = &mut step.kind {
            for (_, text) in columns {
                if let Ok(written) = functions.expand(text) {
                    *text = written;
                }
            }
        }
    }
}

// Resolve a calc expression against earlier assignments in the same step.
fn calc_inputs(
    columns: &[(String, String)],
    name: &str,
    end: usize,
    out: &mut Vec<String>,
) -> Result<(), ()> {
    let mut stack = vec![(name.to_string(), end)];
    let mut seen = HashSet::new();
    while let Some((name, end)) = stack.pop() {
        if !seen.insert((name.clone(), end)) {
            continue;
        }
        if seen.len() > 4096 {
            return Err(());
        }
        if let Some(index) = columns[..end].iter().rposition(|(n, _)| n == &name) {
            let expression = hoppin_engine::expr::parse(&columns[index].1).map_err(|_| ())?;
            let mut referenced = Vec::new();
            expr_columns(&expression, &mut referenced);
            stack.extend(
                referenced
                    .into_iter()
                    .rev()
                    .map(|reference| (reference, index)),
            );
        } else if !out.contains(&name) {
            out.push(name);
        }
    }
    Ok(())
}

// Schema inference is intentionally limited to definitions whose column
// names and order can be established without opening external inputs.
fn known_schema(
    def: &PipelineDef,
    name: &str,
    active: &mut HashSet<String>,
    budget: &mut usize,
) -> Option<Vec<String>> {
    *budget += 1;
    if *budget > 1024 || active.len() >= 256 || !active.insert(name.to_string()) {
        return None;
    }
    let result = (|| {
        let step = def.steps.iter().find(|s| s.name == name)?;
        let dynamic = |s: &str| s.contains("${");
        if let StepKind::ReferenceInput(c) = &step.kind {
            return (!c.columns.is_empty()
                && c.columns.len() <= 1024
                && !c.columns.iter().any(|v| dynamic(&v.name)))
            .then(|| c.columns.iter().map(|v| v.name.clone()).collect());
        }
        if let StepKind::DataGrid { columns, .. } = &step.kind {
            return (columns.len() <= 1024 && !columns.iter().any(|n| dynamic(n)))
                .then(|| columns.clone());
        }
        let links = def.links();
        let incoming: Vec<_> = links.iter().filter(|h| h.to == name).collect();
        if incoming.is_empty()
            || incoming
                .iter()
                .any(|h| !matches!(h.when, Route::Rows | Route::True))
        {
            return None;
        }
        let from = |n: &str, active: &mut HashSet<String>, budget: &mut usize| {
            (incoming.iter().filter(|h| h.from == n).count() == 1)
                .then(|| known_schema(def, n, active, budget))
                .flatten()
        };
        if let StepKind::Join { left, right, .. } = &step.kind {
            if dynamic(left) || dynamic(right) || incoming.len() != 2 || left == right {
                return None;
            }
            let a = from(left, active, budget)?;
            let b = from(right, active, budget)?;
            if a.len() + b.len() > 1024 {
                return None;
            }
            return Some(
                join_layout(left, &a, right, &b)
                    .into_iter()
                    .map(|(name, _)| name)
                    .collect(),
            );
        }
        let second = step.kind.second_input();
        let main: Vec<_> = incoming
            .iter()
            .filter(|h| Some(h.from.as_str()) != second)
            .collect();
        let mut inputs = main.iter();
        let first = inputs.next()?;
        let mut schema = known_schema(def, &first.from, active, budget)?;
        for hop in inputs {
            if known_schema(def, &hop.from, active, budget)? != schema {
                return None;
            }
        }
        if let StepKind::Lookup {
            from: lookup,
            values,
            options,
            ..
        } = &step.kind
        {
            if dynamic(lookup) || values.iter().any(|(a, b)| dynamic(a) || dynamic(b)) {
                return None;
            }
            let other = from(lookup, active, budget)?;
            for (source, target) in values
                .iter()
                .filter(|_| options.mode != Some(hoppin_engine::join::MatchMode::Count))
            {
                if !other.contains(source) || schema.contains(target) {
                    return None;
                }
                schema.push(target.clone());
            }
            for name in [
                &options.match_status,
                &options.match_count,
                &options.matched_key,
                &options.match_score,
            ]
            .into_iter()
            .flatten()
            {
                if dynamic(name) || schema.contains(name) {
                    return None;
                }
                schema.push(name.clone());
            }
            if options.mode == Some(hoppin_engine::join::MatchMode::Count)
                && options.match_count.is_none()
            {
                if schema.contains(&"match_count".into()) {
                    return None;
                }
                schema.push("match_count".into());
            }
            return Some(schema);
        }
        if let StepKind::Reliability(c) = &step.kind {
            use hoppin_engine::reliability::Definition as R;
            match &**c {
                R::Profile(_) => return Some(vec!["profile".into()]),
                R::Reconcile(_) => {
                    return Some(
                        [
                            "metric",
                            "input",
                            "output",
                            "difference",
                            "tolerance",
                            "status",
                            "exclusion_reason",
                            "expected",
                            "excluded",
                        ]
                        .iter()
                        .map(|s| (*s).into())
                        .collect(),
                    );
                }
                R::SchemaContract(c) => {
                    let mut out = c.columns.keys().cloned().collect::<Vec<_>>();
                    if c.allow_extra {
                        out.extend(schema.into_iter().filter(|n| !c.columns.contains_key(n)));
                    }
                    out.push(c.report_column.clone());
                    return Some(out);
                }
                R::QualityGate(c) => schema.push(c.report_column.clone()),
                R::UnitConvert(c) => schema.push(c.into.clone()),
                R::FuzzyCluster(c) => schema.extend([
                    c.cluster_column.clone(),
                    c.size_column.clone(),
                    c.key_column.clone(),
                ]),
                R::Hierarchy(c) => {
                    schema.push("hierarchy_path".into());
                    schema.push("hierarchy_depth".into());
                    if c.mode == hoppin_engine::reliability::HierarchyMode::Ancestors {
                        schema.extend([c.ancestor_column.clone(), c.distance_column.clone()]);
                    }
                }
                R::ExternalUdf(c) => schema.extend(c.outputs.keys().cloned()),
                R::JsonBlock(c) => schema.push(c.column.clone()),
                R::TextChunk(c) => {
                    schema.push(c.chunk_column.clone());
                    for name in [
                        &c.index_column,
                        &c.position_column,
                        &c.id_column,
                        &c.count_column,
                    ] {
                        schema.extend(name.clone());
                    }
                }
                R::FuzzyLookup(c) => {
                    schema.push(c.match_column.clone());
                    schema.extend(c.score_column.clone());
                    if c.mode != hoppin_engine::reliability::FuzzyMode::Concat {
                        schema.extend(c.values.iter().map(|v| v.name.clone()));
                    }
                }
            }
            return (schema.len() <= 1024
                && schema.iter().all(|c| !dynamic(c))
                && schema.iter().collect::<HashSet<_>>().len() == schema.len())
            .then_some(schema);
        }
        if step.kind.is_output() {
            return Some(schema);
        }
        match &step.kind {
            StepKind::Select {
                columns,
                keep_unspecified,
            } => {
                if columns.iter().any(|n| dynamic(n) || !schema.contains(n)) {
                    None
                } else {
                    let mut out = columns.clone();
                    if *keep_unspecified {
                        out.extend(schema.into_iter().filter(|name| !columns.contains(name)));
                    }
                    Some(out)
                }
            }
            StepKind::Remove { columns } => {
                if columns.iter().any(|n| dynamic(n) || !schema.contains(n)) {
                    return None;
                }
                let removed: HashSet<_> = columns
                    .iter()
                    .filter_map(|name| schema.iter().position(|n| n == name))
                    .collect();
                Some(
                    schema
                        .into_iter()
                        .enumerate()
                        .filter_map(|(i, name)| (!removed.contains(&i)).then_some(name))
                        .collect(),
                )
            }
            StepKind::Rename { columns } => {
                if columns.iter().any(|(a, b)| dynamic(a) || dynamic(b)) {
                    return None;
                }
                let original = schema.clone();
                for (old, new) in columns {
                    let index = original.iter().position(|n| n == old)?;
                    schema[index] = new.clone();
                }
                Some(schema)
            }
            StepKind::Constant { columns } => {
                for (n, _) in columns {
                    if dynamic(n) || schema.contains(n) {
                        return None;
                    }
                    schema.push(n.clone());
                }
                Some(schema)
            }
            StepKind::Calc { columns } => {
                for (n, expr) in columns {
                    if dynamic(n) || dynamic(expr) {
                        return None;
                    }
                    if !schema.contains(n) {
                        schema.push(n.clone());
                    }
                }
                Some(schema)
            }
            StepKind::Cast { columns } => {
                if columns
                    .iter()
                    .any(|(n, _)| dynamic(n) || !schema.contains(n))
                {
                    None
                } else {
                    Some(schema)
                }
            }
            StepKind::Filter { .. } | StepKind::Sort { .. } | StepKind::Pass => Some(schema),
            _ => None,
        }
    })()
    .filter(|schema| schema.len() <= 1024);
    active.remove(name);
    result
}

// The engine keeps all left names, then assigns right names with a
// case-insensitive collision check and _1, _2, ... suffixes.
fn join_layout(left: &str, a: &[String], right: &str, b: &[String]) -> Vec<(String, Key)> {
    let mut result: Vec<_> = a
        .iter()
        .map(|column| {
            (
                column.clone(),
                Key {
                    step: left.into(),
                    column: column.clone(),
                },
            )
        })
        .collect();
    for column in b {
        let mut output = column.clone();
        let mut suffix = 1;
        while result
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case(&output))
        {
            output = format!("{column}_{suffix}");
            suffix += 1;
        }
        result.push((
            output,
            Key {
                step: right.into(),
                column: column.clone(),
            },
        ));
    }
    result
}

fn visit(
    definition: &PipelineDef,
    key: Key,
    seen: &mut HashSet<Key>,
    nodes: &mut Vec<Node>,
    truncated: &mut bool,
) {
    let mut pending = vec![key];
    while let Some(key) = pending.pop() {
        if seen.contains(&key) {
            continue;
        }
        if seen.len() >= 256 {
            *truncated = true;
            break;
        }
        visit_one(definition, key, seen, nodes, truncated, &mut pending);
    }
}

fn visit_one(
    definition: &PipelineDef,
    key: Key,
    seen: &mut HashSet<Key>,
    nodes: &mut Vec<Node>,
    truncated: &mut bool,
    pending: &mut Vec<Key>,
) {
    if seen.contains(&key) {
        return;
    }
    if seen.len() >= 256 {
        *truncated = true;
        return;
    }
    seen.insert(key.clone());
    let mut status = "unknown";
    let mut input_columns: Vec<String> = Vec::new();
    let mut explicit_dependencies: Option<Vec<Key>> = None;
    let step = definition.steps.iter().find(|step| step.name == key.step);
    if let Some(step) = step {
        let column = &key.column;
        let dynamic = |s: &str| s.contains("${");
        if dynamic(column) {
            status = "unknown";
        } else if let StepKind::DataGrid { columns, .. } = &step.kind {
            status = if columns.iter().any(|n| dynamic(n)) {
                "unknown"
            } else if columns.contains(column) {
                "source"
            } else {
                "missing"
            };
        } else if step.kind.is_input() {
            status = "unverified";
        } else if matches!(
            step.kind,
            StepKind::Lookup { .. } | StepKind::Reliability(_)
        ) && known_schema(definition, &key.step, &mut HashSet::new(), &mut 0)
            .is_some_and(|schema| !schema.contains(column))
        {
            status = "missing";
        } else if step.kind.is_output() {
            status = "pass";
            input_columns.push(column.clone());
        } else {
            match &step.kind {
                StepKind::Join { left, right, .. } => {
                    let links = definition.links();
                    let incoming: Vec<_> = links.iter().filter(|h| h.to == key.step).collect();
                    if !dynamic(left)
                        && !dynamic(right)
                        && left != right
                        && incoming.len() == 2
                        && incoming
                            .iter()
                            .all(|h| matches!(h.when, Route::Rows | Route::True))
                        && incoming.iter().any(|h| &h.from == left)
                        && incoming.iter().any(|h| &h.from == right)
                        && let (Some(a), Some(b)) = (
                            known_schema(definition, left, &mut HashSet::new(), &mut 0),
                            known_schema(definition, right, &mut HashSet::new(), &mut 0),
                        )
                    {
                        if a.len() + b.len() > 1024 {
                            status = "unknown";
                        } else if let Some((_, origin)) = join_layout(left, &a, right, &b)
                            .into_iter()
                            .find(|(name, _)| name == column)
                        {
                            status = "pass";
                            explicit_dependencies = Some(vec![origin]);
                        } else {
                            status = "missing";
                        }
                    }
                }
                StepKind::Lookup {
                    from,
                    keys,
                    values,
                    options,
                    ..
                } => {
                    let links = definition.links();
                    let incoming: Vec<_> = links.iter().filter(|h| h.to == key.step).collect();
                    if !dynamic(from)
                        && incoming
                            .iter()
                            .all(|h| matches!(h.when, Route::Rows | Route::True))
                    {
                        let source = values
                            .iter()
                            .find(|(_, target)| target == column)
                            .filter(|_| options.mode != Some(hoppin_engine::join::MatchMode::Count))
                            .map(|(s, _)| s);
                        let count = options.match_count.as_deref().or_else(|| {
                            (options.mode == Some(hoppin_engine::join::MatchMode::Count))
                                .then_some("match_count")
                        });
                        let metadata = [
                            options.match_status.as_deref(),
                            count,
                            options.matched_key.as_deref(),
                            options.match_score.as_deref(),
                        ]
                        .contains(&Some(column.as_str()));
                        if source.is_some() || metadata {
                            status = if metadata { "computed" } else { "lookup" };
                            let mut deps = Vec::new();
                            let mut add = |step: &str, col: &str| {
                                let dep = Key {
                                    step: step.into(),
                                    column: col.into(),
                                };
                                if !deps.contains(&dep) {
                                    deps.push(dep);
                                }
                            };
                            if let Some(source) = source {
                                add(from, source);
                            }
                            for (main, reference) in keys {
                                add(from, reference);
                                for hop in incoming.iter().filter(|h| &h.from != from) {
                                    add(&hop.from, main);
                                }
                            }
                            for (main, reference) in &options.block_by {
                                add(from, reference);
                                for hop in incoming.iter().filter(|h| &h.from != from) {
                                    add(&hop.from, main);
                                }
                            }
                            for reference in [
                                &options.valid_from,
                                &options.valid_to,
                                &options.priority,
                                &options.version_column,
                            ]
                            .into_iter()
                            .flatten()
                            {
                                add(from, reference);
                            }
                            if let Some(at) = &options.as_of {
                                for hop in incoming.iter().filter(|h| &h.from != from) {
                                    add(&hop.from, at);
                                }
                            }
                            if deps.len() > 256 {
                                deps.truncate(256);
                                *truncated = true;
                            }
                            if deps.iter().any(|d| dynamic(&d.column)) {
                                status = "unknown";
                            } else {
                                explicit_dependencies = Some(deps);
                            }
                        } else {
                            status = "pass";
                            explicit_dependencies = Some(
                                incoming
                                    .iter()
                                    .filter(|h| &h.from != from)
                                    .map(|h| Key {
                                        step: h.from.clone(),
                                        column: column.clone(),
                                    })
                                    .collect(),
                            );
                        }
                    }
                }
                StepKind::Reliability(c) => {
                    use hoppin_engine::reliability::Definition as R;
                    match &**c {
                        R::UnitConvert(c) if &c.into == column => {
                            status = "computed";
                            input_columns.push(c.column.clone());
                        }
                        R::FuzzyCluster(c)
                            if [&c.cluster_column, &c.size_column, &c.key_column]
                                .contains(&column) =>
                        {
                            status = "computed";
                            input_columns.extend(c.columns.clone());
                            input_columns.extend(c.block_by.clone());
                        }
                        R::Hierarchy(c)
                            if ["hierarchy_path", "hierarchy_depth"].contains(&column.as_str())
                                || (c.mode
                                    == hoppin_engine::reliability::HierarchyMode::Ancestors
                                    && [
                                        c.ancestor_column.as_str(),
                                        c.distance_column.as_str(),
                                    ]
                                    .contains(&column.as_str())) =>
                        {
                            status = "computed";
                            input_columns.extend([c.id.clone(), c.parent.clone()]);
                        }
                        R::QualityGate(c) if &c.report_column == column => {
                            status = "computed";
                            for rule in &c.rules {
                                input_columns.extend(rule.columns.clone());
                                if let Some(condition) = &rule.condition {
                                    if let Ok(expr) = hoppin_engine::expr::parse(condition) {
                                        expr_columns(&expr, &mut input_columns);
                                    } else {
                                        status = "unknown";
                                    }
                                }
                            }
                        }
                        R::SchemaContract(c) if &c.report_column == column => {
                            status = "computed";
                            input_columns.extend(c.columns.keys().cloned());
                        }
                        R::SchemaContract(c)
                            if c.optional.contains(column)
                                && definition.links().iter().filter(|h| h.to == key.step).all(
                                    |h| {
                                        known_schema(
                                            definition,
                                            &h.from,
                                            &mut HashSet::new(),
                                            &mut 0,
                                        )
                                        .is_some_and(|schema| !schema.contains(column))
                                    },
                                ) =>
                        {
                            status = "computed";
                        }
                        R::SchemaContract(c) if c.cast && c.columns.contains_key(column) => {
                            status = "computed";
                            input_columns.push(column.clone());
                        }
                        R::SchemaContract(c)
                            if !c.allow_extra && !c.columns.contains_key(column) =>
                        {
                            status = "missing";
                        }
                        R::ExternalUdf(c) if c.outputs.contains_key(column) => {
                            status = "computed";
                            input_columns.extend(c.columns.clone());
                        }
                        R::Profile(_) => {
                            status = "computed";
                            for h in definition.links().iter().filter(|h| h.to == key.step) {
                                if let Some(names) =
                                    known_schema(definition, &h.from, &mut HashSet::new(), &mut 0)
                                {
                                    input_columns.extend(names);
                                } else {
                                    status = "unknown";
                                }
                            }
                        }
                        R::Reconcile(c) => {
                            status = "computed";
                            let mut deps = Vec::new();
                            for h in definition.links().iter().filter(|h| h.to == key.step) {
                                for m in &c.metrics {
                                    if let Some((_, cols)) = m.split_once(':') {
                                        deps.extend(cols.split(',').map(|col| Key {
                                            step: h.from.clone(),
                                            column: col.into(),
                                        }));
                                    }
                                }
                            }
                            explicit_dependencies = Some(deps);
                        }
                        _ => {
                            status = "pass";
                            input_columns.push(column.clone());
                        }
                    }
                    if input_columns.iter().any(|c| dynamic(c)) {
                        status = "unknown";
                        input_columns.clear();
                    }
                }
                StepKind::Select {
                    columns,
                    keep_unspecified,
                } => {
                    if columns.iter().any(|s| dynamic(s)) {
                        status = "unknown";
                    } else if *keep_unspecified || columns.contains(column) {
                        status = "pass";
                        input_columns.push(column.clone());
                    } else {
                        status = "missing";
                    }
                }
                StepKind::Remove { columns } => {
                    if columns.iter().any(|s| dynamic(s)) {
                        status = "unknown";
                    } else if columns.contains(column) {
                        status = "missing";
                    } else {
                        status = "pass";
                        input_columns.push(column.clone());
                    }
                }
                StepKind::Rename { columns } => {
                    if columns.iter().any(|(a, b)| dynamic(a) || dynamic(b)) {
                        status = "unknown";
                    } else {
                        // Without an input schema, an unchanged column may have
                        // the same name as a renamed one. Keep all candidates.
                        for (from, to) in columns {
                            if to == column && !input_columns.contains(from) {
                                input_columns.push(from.clone());
                            }
                        }
                        if !columns.iter().any(|(from, _)| from == column)
                            && !input_columns.contains(column)
                        {
                            input_columns.push(column.clone());
                        }
                        status = if input_columns.is_empty() {
                            "missing"
                        } else {
                            "pass"
                        };
                    }
                }
                StepKind::Constant { columns } => {
                    if columns.iter().any(|(n, _)| dynamic(n)) {
                        status = "unknown";
                    } else if columns.iter().any(|(n, _)| n == column) {
                        status = "computed";
                    } else {
                        status = "pass";
                        input_columns.push(column.clone());
                    }
                }
                StepKind::Calc { columns } => {
                    if columns
                        .iter()
                        .any(|(n, expression)| dynamic(n) || dynamic(expression))
                    {
                        status = "unknown";
                    } else if columns.iter().any(|(n, _)| n == column) {
                        if calc_inputs(columns, column, columns.len(), &mut input_columns).is_ok() {
                            status = "computed";
                        } else {
                            input_columns.clear();
                            *truncated = true;
                        }
                    } else {
                        status = "pass";
                        input_columns.push(column.clone());
                    }
                }
                StepKind::Cast { columns } => {
                    if columns.iter().any(|(n, _)| dynamic(n)) {
                        status = "unknown";
                    } else {
                        status = "pass";
                        input_columns.push(column.clone());
                    }
                }
                StepKind::Filter { .. } | StepKind::Sort { .. } | StepKind::Pass => {
                    status = "pass";
                    input_columns.push(column.clone());
                }
                _ => {}
            }
        }
    }
    let mut dependencies = explicit_dependencies.unwrap_or_default();
    if !input_columns.is_empty() {
        let links = definition.links();
        let incoming: Vec<_> = links.iter().filter(|h| h.to == key.step).collect();
        if incoming.is_empty()
            || incoming
                .iter()
                .any(|h| !matches!(h.when, Route::Rows | Route::True))
        {
            status = "unknown";
        } else {
            'columns: for col in input_columns {
                for hop in &incoming {
                    let dep = Key {
                        step: hop.from.clone(),
                        column: col.clone(),
                    };
                    if !dependencies.contains(&dep) {
                        if dependencies.len() >= 256 {
                            *truncated = true;
                            break 'columns;
                        }
                        dependencies.push(dep);
                    }
                }
            }
        }
    }
    if dependencies.len() > 256 {
        dependencies.truncate(256);
        *truncated = true;
    }
    nodes.push(Node {
        step: key.step,
        column: key.column,
        status,
        dependencies: dependencies.clone(),
    });
    // An explicit DFS stack keeps instrumented Linux runs independent of graph depth.
    pending.extend(dependencies.into_iter().rev());
}

#[cfg(test)]
#[path = "../tests/unit/column_lineage_tests.rs"]
mod tests;
