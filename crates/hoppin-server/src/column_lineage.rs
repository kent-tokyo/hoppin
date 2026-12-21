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
mod tests {
    use super::*;
    const PIPELINE: &str = r#"
[[steps]]
name = "source"
type = "data-grid"
columns = ["price", "quantity"]
rows = [["2", "3"]]
[[steps]]
name = "rename"
type = "rename"
columns = { price = "unit" }
[[steps]]
name = "calculate"
type = "calc"
columns = { subtotal = "unit * quantity", total = "subtotal + unit", label = "'quantity'" }
[[steps]]
name = "select"
type = "select"
columns = ["total", "label"]
[[steps]]
name = "out"
type = "csv-output"
file = "ignored.csv"
"#;
    fn run(src: &str, step: &str, column: &str) -> Answer {
        let pipeline = pipeline::parse_text(src).pipeline.expect("valid pipeline");
        analyze(Request {
            pipeline,
            step: step.into(),
            column: column.into(),
        })
    }
    #[test]
    fn follows_renames_and_sequential_expression_dependencies() {
        let answer = run(PIPELINE, "out", "total");
        assert!(answer.error.is_none(), "{:?}", answer.error);
        let items: Vec<_> = answer
            .nodes
            .iter()
            .map(|n| (n.step.as_str(), n.column.as_str(), n.status))
            .collect();
        assert!(items.contains(&("source", "price", "source")), "{items:?}");
        assert!(
            items.contains(&("source", "quantity", "source")),
            "{items:?}"
        );
        assert!(
            items.contains(&("calculate", "total", "computed")),
            "{items:?}"
        );
        assert!(!items.iter().any(|(_, c, _)| *c == "subtotal"), "{items:?}");
        let label = run(PIPELINE, "out", "label");
        assert_eq!(label.nodes.last().unwrap().status, "computed");
        assert!(label.nodes.last().unwrap().dependencies.is_empty());
        assert_eq!(
            run(PIPELINE, "out", "unit").nodes.last().unwrap().status,
            "missing"
        );
    }
    #[test]
    fn unknown_steps_and_external_sources_are_not_claimed_as_proven() {
        let unknown = PIPELINE.replace(
            "name = \"select\"\ntype = \"select\"\ncolumns = [\"total\", \"label\"]",
            "name = \"select\"\ntype = \"unique\"\ncolumns = [\"total\"]",
        );
        let answer = run(&unknown, "out", "total");
        assert_eq!(answer.nodes.last().unwrap().status, "unknown");
        let source = PIPELINE.replace(
            "type = \"data-grid\"\ncolumns = [\"price\", \"quantity\"]\nrows = [[\"2\", \"3\"]]",
            "type = \"csv-input\"\nfile = \"not-read.csv\"",
        );
        let answer = run(&source, "out", "total");
        assert!(
            answer
                .nodes
                .iter()
                .any(|n| n.step == "source" && n.status == "unverified")
        );
    }
    #[test]
    fn rename_collision_keeps_both_possible_sources() {
        let pipeline = PIPELINE
            .replace(
                "columns = [\"price\", \"quantity\"]",
                "columns = [\"price\", \"unit\", \"quantity\"]",
            )
            .replace("rows = [[\"2\", \"3\"]]", "rows = [[\"2\", \"4\", \"3\"]]");
        let answer = run(&pipeline, "out", "total");
        assert!(
            answer
                .nodes
                .iter()
                .any(|n| n.step == "source" && n.column == "price" && n.status == "source")
        );
        assert!(
            answer
                .nodes
                .iter()
                .any(|n| n.step == "source" && n.column == "unit" && n.status == "source")
        );
    }

    #[test]
    fn multiple_incoming_routes_report_each_possible_origin() {
        let src = r#"
[[steps]]
name='a'
type='data-grid'
columns=['x']
rows=[]
[[steps]]
name='b'
type='data-grid'
columns=['x']
rows=[]
[[steps]]
name='merge'
type='pass'
[[hops]]
from='a'
to='merge'
[[hops]]
from='b'
to='merge'
"#;
        let answer = run(src, "merge", "x");
        assert!(answer.error.is_none(), "{:?}", answer.error);
        assert!(
            answer
                .nodes
                .iter()
                .any(|n| n.step == "a" && n.status == "source")
        );
        assert!(
            answer
                .nodes
                .iter()
                .any(|n| n.step == "b" && n.status == "source")
        );
    }

    const JOIN: &str = r#"
[[steps]]
name='left'
type='data-grid'
columns=['id', 'Name', 'Name_1']
rows=[]
[[steps]]
name='right'
type='data-grid'
columns=['id', 'name', 'name_1', 'other']
rows=[]
[[steps]]
name='join'
type='join'
left='left'
right='right'
how='cross'
[[hops]]
from='left'
to='join'
[[hops]]
from='right'
to='join'
"#;
    #[test]
    fn join_traces_collisions_using_engine_naming_rules() {
        for (output, input, column) in [
            ("Name", "left", "Name"),
            ("id_1", "right", "id"),
            ("name_2", "right", "name"),
            ("name_1_1", "right", "name_1"),
            ("other", "right", "other"),
        ] {
            let answer = run(JOIN, "join", output);
            assert!(answer.error.is_none(), "{:?}", answer.error);
            assert_eq!(answer.nodes[0].status, "pass", "{output}");
            assert_eq!(
                answer.nodes[0].dependencies,
                [Key {
                    step: input.into(),
                    column: column.into()
                }]
            );
            assert!(
                answer
                    .nodes
                    .iter()
                    .any(|n| n.step == input && n.column == column && n.status == "source")
            );
        }
        let executable = format!(
            "{JOIN}\n[[steps]]\nname='out'\ntype='csv-output'\nfile='unused.csv'\n[[hops]]\nfrom='join'\nto='out'\n"
        );
        let definition = hoppin_engine::definition::parse(&executable).unwrap();
        let plan = hoppin_engine::runner::plan(&definition, &Default::default()).unwrap();
        let index = plan
            .steps
            .iter()
            .position(|step| step.name == "join")
            .unwrap();
        let actual: Vec<String> = plan.schemas[index].names().map(str::to_owned).collect();
        let inferred = known_schema(&definition, "join", &mut HashSet::new(), &mut 0).unwrap();
        assert_eq!(inferred, actual);
        assert_eq!(
            run(JOIN, "join", "does-not-exist").nodes[0].status,
            "missing"
        );
        let external = JOIN.replace(
            "type='data-grid'\ncolumns=['id', 'Name', 'Name_1']\nrows=[]",
            "type='csv-input'\nfile='never-read.csv'",
        );
        assert_eq!(run(&external, "join", "name_2").nodes[0].status, "unknown");
    }

    #[test]
    fn inferred_join_schema_agrees_with_engine_after_transforms() {
        let src = r#"
[[steps]]
name='source'
type='data-grid'
columns=['a','b']
rows=[]
[[steps]]
name='rename'
type='rename'
columns={a='item'}
[[steps]]
name='calc'
type='calc'
columns={total='item'}
[[steps]]
name='drop'
type='remove'
columns=['b']
[[steps]]
name='other'
type='data-grid'
columns=['item']
rows=[]
[[steps]]
name='join'
type='join'
left='drop'
right='other'
how='cross'
[[steps]]
name='out'
type='csv-output'
file='unused.csv'
[[hops]]
from='source'
to='rename'
[[hops]]
from='rename'
to='calc'
[[hops]]
from='calc'
to='drop'
[[hops]]
from='drop'
to='join'
[[hops]]
from='other'
to='join'
[[hops]]
from='join'
to='out'
"#;
        let def = hoppin_engine::definition::parse(src).unwrap();
        let plan = hoppin_engine::runner::plan(&def, &Default::default()).unwrap();
        let index = plan.steps.iter().position(|s| s.name == "join").unwrap();
        let actual: Vec<String> = plan.schemas[index].names().map(str::to_owned).collect();
        assert_eq!(
            known_schema(&def, "join", &mut HashSet::new(), &mut 0).unwrap(),
            actual
        );
        assert_eq!(actual, ["item", "total", "item_1"]);
        let answer = run(src, "out", "total");
        assert!(
            answer
                .nodes
                .iter()
                .any(|n| n.step == "source" && n.column == "a" && n.status == "source")
        );
    }

    #[test]
    fn lookup_traces_mapped_values_and_main_input_separately() {
        let src = r#"
[[steps]]
name='main'
type='data-grid'
columns=['id','amount']
rows=[]
[[steps]]
name='table'
type='data-grid'
columns=['id','description']
rows=[]
[[steps]]
name='lookup'
type='lookup'
from='table'
keys=['id']
values={description='label'}
defaults={label='unknown'}
[[hops]]
from='main'
to='lookup'
[[hops]]
from='table'
to='lookup'
"#;
        let label = run(src, "lookup", "label");
        assert!(label.error.is_none(), "{:?}", label.error);
        assert_eq!(label.nodes[0].status, "lookup");
        assert_eq!(
            label.nodes[0].dependencies,
            [
                Key {
                    step: "table".into(),
                    column: "description".into()
                },
                Key {
                    step: "table".into(),
                    column: "id".into()
                },
                Key {
                    step: "main".into(),
                    column: "id".into()
                }
            ]
        );
        let amount = run(src, "lookup", "amount");
        assert_eq!(
            amount.nodes[0].dependencies,
            [Key {
                step: "main".into(),
                column: "amount".into()
            }]
        );
        assert!(amount.nodes.iter().all(|n| n.step != "table"));
    }

    #[test]
    fn large_graph_reports_truncation() {
        let mut src =
            String::from("[[steps]]\nname='source'\ntype='data-grid'\ncolumns=['x']\nrows=[]\n");
        for i in 0..300 {
            src.push_str(&format!("[[steps]]\nname='s{i}'\ntype='pass'\n"));
        }
        let definition = hoppin_engine::definition::parse(&src).unwrap();
        let mut nodes = Vec::new();
        let mut seen = HashSet::new();
        let mut truncated = false;
        visit(
            &definition,
            Key {
                step: "s299".into(),
                column: "x".into(),
            },
            &mut seen,
            &mut nodes,
            &mut truncated,
        );
        assert!(truncated);
        assert_eq!(nodes.len(), 256);
    }

    #[test]
    fn expression_dependencies_are_bounded() {
        let columns: Vec<_> = (0..5000)
            .map(|i| {
                (
                    format!("v{i}"),
                    if i == 0 {
                        "input".into()
                    } else {
                        format!("v{} + v{}", i - 1, i - 1)
                    },
                )
            })
            .collect();
        assert!(calc_inputs(&columns, "v4999", columns.len(), &mut Vec::new()).is_err());
    }
}
