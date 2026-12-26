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
    let definition = match hoppin_engine::definition::parse(&composed.toml) {
        Ok(definition) => definition,
        Err(error) => return empty(error),
    };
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
            ..
        } = &step.kind
        {
            if dynamic(lookup) || values.iter().any(|(a, b)| dynamic(a) || dynamic(b)) {
                return None;
            }
            let other = from(lookup, active, budget)?;
            for (source, target) in values {
                if !other.contains(source) || schema.contains(target) {
                    return None;
                }
                schema.push(target.clone());
            }
            return Some(schema);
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
                    from, keys, values, ..
                } => {
                    let links = definition.links();
                    let incoming: Vec<_> = links.iter().filter(|h| h.to == key.step).collect();
                    if !dynamic(from)
                        && !values
                            .iter()
                            .chain(keys)
                            .any(|(a, b)| dynamic(a) || dynamic(b))
                        && incoming
                            .iter()
                            .all(|h| matches!(h.when, Route::Rows | Route::True))
                        && incoming.iter().filter(|h| &h.from == from).count() == 1
                        && incoming.iter().any(|h| &h.from != from)
                    {
                        if let Some((source, _)) =
                            values.iter().find(|(_, target)| target == column)
                        {
                            status = "lookup";
                            let mut deps = vec![Key {
                                step: from.clone(),
                                column: source.clone(),
                            }];
                            'keys: for (main_key, lookup_key) in keys {
                                if deps.len() >= 256 {
                                    *truncated = true;
                                    break;
                                }
                                let lookup = Key {
                                    step: from.clone(),
                                    column: lookup_key.clone(),
                                };
                                if !deps.contains(&lookup) {
                                    deps.push(lookup);
                                }
                                for hop in incoming.iter().filter(|h| &h.from != from) {
                                    let main = Key {
                                        step: hop.from.clone(),
                                        column: main_key.clone(),
                                    };
                                    if !deps.contains(&main) {
                                        if deps.len() >= 256 {
                                            *truncated = true;
                                            break 'keys;
                                        }
                                        deps.push(main);
                                    }
                                }
                            }
                            explicit_dependencies = Some(deps);
                        } else {
                            let main: Vec<_> = incoming
                                .iter()
                                .filter(|h| &h.from != from)
                                .take(257)
                                .map(|h| Key {
                                    step: h.from.clone(),
                                    column: column.clone(),
                                })
                                .collect();
                            if !main.is_empty() {
                                status = "pass";
                                explicit_dependencies = Some(main);
                            }
                        }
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
    for dependency in dependencies {
        visit(definition, dependency, seen, nodes, truncated);
    }
}

#[cfg(test)]
#[path = "../tests/unit/column_lineage_tests.rs"]
mod tests;
