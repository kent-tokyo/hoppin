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
                StepKind::Select { columns } => {
                    if columns.iter().any(|s| dynamic(s)) {
                        status = "unknown";
                    } else if columns.contains(column) {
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
    let mut dependencies = Vec::new();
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
