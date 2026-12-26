//! tMap: lookups, then one branch per output table.

use std::collections::BTreeMap;

use crate::xml::Element;

use super::components::{Build, Flow, Input, Outputs, backtick, list, table};
use super::expr::{Refs, convert};
use super::job::quote;
use super::{Column, Node, local};

fn tables<'a>(data: &'a Element, name: &'a str) -> impl Iterator<Item = &'a Element> {
    data.children.iter().filter(move |c| local(&c.name) == name)
}

fn entries(t: &Element) -> impl Iterator<Item = &Element> {
    tables(t, "mapperTableEntries")
}

fn yes(e: &Element, name: &str) -> bool {
    e.attr(name) == Some("true")
}

/// The Hoppin column holding each `row.column`, and whether it is text.
#[derive(Default)]
struct Columns(BTreeMap<(String, String), (String, bool)>);

impl Columns {
    fn convert(&self, expression: &str) -> Result<String, String> {
        let column = |row: &str, name: &str| {
            self.0
                .get(&(row.to_string(), name.to_string()))
                .map(|(hoppin, _)| format!("`{hoppin}`"))
        };
        let is_text = |row: &str, name: &str| {
            self.0
                .get(&(row.to_string(), name.to_string()))
                .is_some_and(|(_, text)| *text)
        };
        convert(
            expression,
            &Refs {
                column: &column,
                is_text: &is_text,
            },
        )
    }

    fn add(&mut self, row: &str, columns: &[Column], prefix: &str) -> Result<(), String> {
        for c in columns {
            let hoppin = format!("{prefix}{}", c.name);
            backtick(&hoppin)?;
            self.0
                .insert((row.to_string(), c.name.clone()), (hoppin, c.is_text()));
        }
        Ok(())
    }
}

/// The condition a table keeps rows by, if it has one.
fn expression_filter(t: &Element) -> Option<&str> {
    t.attr("expressionFilter")
        .map(str::trim)
        .filter(|f| !f.is_empty() && yes(t, "activateExpressionFilter"))
}

/// Keeps the rows of `from` for which `condition` holds, leaving a marker
/// column `marker`. Returns the last step.
fn keep(
    flow: &mut Flow,
    from: (&str, &'static str),
    name: &str,
    condition: &str,
    marker: &str,
) -> String {
    let test = format!("{name} test");
    let value = format!("case when {condition} then 'y' else 'n' end");
    flow.step(
        &test,
        "calc",
        &[format!(
            "columns = {}",
            table(&[(marker.to_string(), value)])
        )],
    );
    flow.hop(from.0, &test, from.1);
    flow.step(
        name,
        "filter",
        &[format!(
            "condition = {}",
            quote(&format!("`{marker}` = 'y'"))
        )],
    );
    flow.hop(&test, name, "");
    name.to_string()
}

fn unsupported_table(t: &Element) -> Result<(), String> {
    if yes(t, "activateGlobalMap") || yes(t, "persistent") {
        return Err("stored or global lookup tables are not supported".into());
    }
    Ok(())
}

pub(super) fn tmap(
    node: &Node,
    inputs: &[Input],
    flow: &mut Flow,
    build: &mut Build,
) -> Result<Outputs, String> {
    let data = node.data.as_ref().ok_or("it has no mapping data")?;
    if tables(data, "varTables").flat_map(entries).next().is_some() {
        return Err("tMap variables are not supported".into());
    }
    let input_tables: Vec<&Element> = tables(data, "inputTables").collect();
    let main_table = input_tables.first().ok_or("it has no input table")?;
    let main = inputs
        .iter()
        .find(|i| !i.connection.lookup)
        .ok_or("it has no main input")?;
    let mut columns = Columns::default();
    let main_row = main_table.attr("name").unwrap_or_default();
    unsupported_table(main_table)?;
    columns.add(main_row, main.columns(), "")?;

    // Lookups join on the main flow, in table order.
    let mut last = main.step.clone();
    let mut first_hop = Some(main.when);
    if let Some(filter) = expression_filter(main_table) {
        let marker = format!("__{main_row}_keep");
        let step = format!("{} ({main_row} filter)", node.name);
        let condition = columns.convert(filter)?;
        let from = (last.as_str(), first_hop.take().unwrap_or(""));
        last = keep(flow, from, &step, &condition, &marker);
    }
    for t in &input_tables[1..] {
        unsupported_table(t)?;
        let row = t.attr("name").unwrap_or_default();
        let lookup = inputs
            .iter()
            .find(|i| i.connection.lookup && i.connection.label == row)
            .ok_or_else(|| format!("the lookup `{row}` has no input"))?;
        let inner = yes(t, "innerJoin");
        let mode = t.attr("matchingMode").unwrap_or("UNIQUE_MATCH");
        let mut keys = Vec::new();
        for e in entries(t) {
            let Some(expression) = e.attr("expression").filter(|x| !x.trim().is_empty()) else {
                continue;
            };
            let code = columns.convert(expression.trim())?;
            let Some(column) = code.strip_prefix('`').and_then(|c| c.strip_suffix('`')) else {
                return Err(format!(
                    "the lookup key `{expression}` is not a plain column"
                ));
            };
            if column.contains('`') {
                return Err(format!(
                    "the lookup key `{expression}` is not a plain column"
                ));
            }
            keys.push((
                column.to_string(),
                e.attr("name").unwrap_or_default().to_string(),
            ));
        }
        if keys.is_empty() {
            return Err(format!("the lookup `{row}` has no key"));
        }
        let prefix = format!("{row}__");
        let mut source = (lookup.step.clone(), lookup.when);
        if let Some(filter) = expression_filter(t) {
            let mut own = Columns::default();
            own.add(row, lookup.columns(), "")?;
            let marker = format!("__{row}_keep");
            let step = format!("{} ({row} filter)", node.name);
            let condition = own.convert(filter)?;
            source = (
                keep(flow, (&source.0, source.1), &step, &condition, &marker),
                "",
            );
        }
        let values: Vec<(String, String)> = lookup
            .columns()
            .iter()
            .map(|c| (c.name.clone(), format!("{prefix}{}", c.name)))
            .collect();
        let name = format!("{} ({row})", node.name);
        match mode {
            "UNIQUE_MATCH" | "FIRST_MATCH" => {
                let mut settings = vec![
                    format!("from = {}", quote(&source.0)),
                    format!("keys = {}", table(&keys)),
                    format!("values = {}", table(&values)),
                ];
                if mode == "FIRST_MATCH" {
                    settings.push("first = true".to_string());
                }
                let mut values_with_marker = values.clone();
                let marker = format!("{row}__matched");
                if inner {
                    values_with_marker.push((keys[0].1.clone(), marker.clone()));
                    settings[2] = format!("values = {}", table(&values_with_marker));
                }
                flow.step(&name, "lookup", &settings);
                flow.hop(&last, &name, first_hop.take().unwrap_or(""));
                flow.hop(&source.0, &name, source.1);
                last = name.clone();
                if inner {
                    let filter = format!("{} ({row} inner)", node.name);
                    flow.step(
                        &filter,
                        "filter",
                        &[format!(
                            "condition = {}",
                            quote(&format!("`{marker}` is not null"))
                        )],
                    );
                    flow.hop(&last, &filter, "");
                    last = filter;
                }
            }
            "ALL_MATCHES" => {
                let rename = format!("{} ({row} names)", node.name);
                flow.step(
                    &rename,
                    "rename",
                    &[format!("columns = {}", table(&values))],
                );
                flow.hop(&source.0, &rename, source.1);
                if let Some(when) = first_hop.take()
                    && !when.is_empty()
                {
                    return Err("a join after a filtered route is not supported".into());
                }
                let settings = [
                    format!("left = {}", quote(&last)),
                    format!("right = {}", quote(&rename)),
                    format!("keys = {}", list(keys.iter().map(|k| k.0.clone()))),
                    format!(
                        "right-keys = {}",
                        list(keys.iter().map(|k| format!("{prefix}{}", k.1)))
                    ),
                    format!("how = \"{}\"", if inner { "inner" } else { "left" }),
                ];
                flow.step(&name, "join", &settings);
                flow.hop(&last, &name, "");
                flow.hop(&rename, &name, "");
                last = name;
            }
            other => return Err(format!("the matching mode {other} is not supported")),
        }
        columns.add(row, lookup.columns(), &prefix)?;
    }

    let outputs: Vec<&Element> = tables(data, "outputTables").collect();
    if outputs.is_empty() {
        return Err("it has no output table".into());
    }
    let mut result = Outputs::new();
    for t in outputs {
        unsupported_table(t)?;
        if yes(t, "reject") || yes(t, "rejectInnerJoin") {
            return Err("reject outputs are not supported".into());
        }
        let out = t.attr("name").unwrap_or_default();
        let mut computed = Vec::new();
        let mut temporaries = Vec::new();
        let mut names = Vec::new();
        for (i, e) in entries(t).enumerate() {
            let name = e.attr("name").unwrap_or_default().to_string();
            let temporary = format!("__{out}_{i}");
            let expression = e.attr("expression").map(str::trim).unwrap_or_default();
            let code = if expression.is_empty() {
                "null".to_string()
            } else {
                columns
                    .convert(expression)
                    .map_err(|why| format!("output `{out}.{name}` = `{expression}`: {why}"))?
            };
            computed.push((temporary.clone(), code));
            names.push((temporary.clone(), name));
            temporaries.push(temporary);
        }
        if computed.is_empty() {
            return Err(format!("the output `{out}` has no columns"));
        }
        let mut from = (last.clone(), first_hop.unwrap_or(""));
        if let Some(filter) = expression_filter(t) {
            let marker = format!("__{out}_keep");
            let step = format!("{} ({out} filter)", node.name);
            let condition = columns.convert(filter)?;
            from = (
                keep(flow, (&from.0, from.1), &step, &condition, &marker),
                "",
            );
        }
        let calc = format!("{} ({out} values)", node.name);
        flow.step(&calc, "calc", &[format!("columns = {}", table(&computed))]);
        flow.hop(&from.0, &calc, from.1);
        let pick = format!("{} ({out} columns)", node.name);
        flow.step(
            &pick,
            "select",
            &[format!("columns = {}", list(temporaries))],
        );
        flow.hop(&calc, &pick, "");
        let rename = format!("{} ({out})", node.name);
        flow.step(&rename, "rename", &[format!("columns = {}", table(&names))]);
        flow.hop(&pick, &rename, "");
        result.insert(out.to_string(), (rename, ""));
    }
    build.notes.push(format!(
        "{}: check expressions with empty values; Java and Hoppin treat them differently",
        node.name
    ));
    Ok(result)
}
