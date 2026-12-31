//! Writing a definition back as TOML.

use super::*;

mod external;
mod fields;
mod files;
mod formats;
mod rows;

pub(super) fn q(s: &str) -> String {
    Value::String(s.to_string()).to_string()
}

/// A TOML string kept readable over several lines: a literal `'''`
/// string when it can be one.
pub(super) fn multiline(s: &str) -> String {
    if s.contains('\n') && !s.contains("'''") && !s.ends_with('\'') && !s.contains('\r') {
        format!("'''\n{s}'''")
    } else {
        q(s)
    }
}

/// `explode`, `explode-index`, `explode-empty` of a JSON input.
pub(super) fn write_explode(o: &mut String, e: &crate::json::Explode) {
    let one_or_list = |v: &[String]| -> String {
        match v {
            [one] => q(one),
            _ => format!(
                "[{}]",
                v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ")
            ),
        }
    };
    if e.is_empty() {
        return;
    }
    let _ = writeln!(o, "explode = {}", one_or_list(&e.paths));
    if !e.index.is_empty() {
        let _ = writeln!(o, "explode-index = {}", one_or_list(&e.index));
    }
    if !e.keep_empty {
        let _ = writeln!(o, "explode-empty = \"drop\"");
    }
}

pub(super) fn key(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        s.to_string()
    } else {
        q(s)
    }
}

pub(super) fn opt(o: &mut String, k: &str, v: &Option<String>) {
    if let Some(v) = v {
        let _ = writeln!(o, "{k} = {}", q(v));
    }
}

pub(super) fn table(o: &mut String, v: &[(String, String)]) {
    let items: Vec<String> = v
        .iter()
        .map(|(a, b)| format!("{} = {}", key(a), q(b)))
        .collect();
    let _ = writeln!(o, "columns = {{ {} }}", items.join(", "));
}

pub(super) fn arr(o: &mut String, v: &[String]) {
    let items: Vec<String> = v.iter().map(|a| q(a)).collect();
    let _ = writeln!(o, "columns = [{}]", items.join(", "));
}

pub(super) fn hdrs(o: &mut String, v: &[(String, String)]) {
    if !v.is_empty() {
        let items: Vec<String> = v
            .iter()
            .map(|(a, b)| format!("{} = {}", key(a), q(b)))
            .collect();
        let _ = writeln!(o, "headers = {{ {} }}", items.join(", "));
    }
}

/// Writes `accept-findings = [...]`, or nothing without any.
pub fn write_accept_findings(out: &mut String, accept: &[String]) {
    if !accept.is_empty() {
        let list: Vec<String> = accept.iter().map(|t| q(t)).collect();
        let _ = writeln!(out, "accept-findings = [{}]", list.join(", "));
    }
}

/// Writes `function-files = [...]` (before any section) and the
/// `[functions]` section, or nothing without any.
pub fn write_functions(out: &mut String, files: &[String], functions: &[(String, String)]) {
    if !files.is_empty() {
        let list: Vec<String> = files.iter().map(|t| q(t)).collect();
        let _ = writeln!(out, "function-files = [{}]", list.join(", "));
    }
    if !functions.is_empty() {
        let _ = writeln!(out, "\n[functions]");
        for (k, v) in functions {
            let _ = writeln!(out, "{} = {}", key(k), q(v));
        }
    }
}

/// Writes `tags = [...]`, or nothing without tags.
pub fn write_tags(out: &mut String, tags: &[String]) {
    if !tags.is_empty() {
        let list: Vec<String> = tags.iter().map(|t| q(t)).collect();
        let _ = writeln!(out, "tags = [{}]", list.join(", "));
    }
}

impl PipelineDef {
    /// The definition as TOML text (the format [`parse`] reads).
    pub fn to_toml(&self) -> String {
        let mut o = String::new();
        let _ = writeln!(
            o,
            "# Hoppin pipeline (run it with `hoppin run <this file>`)"
        );
        let _ = writeln!(o, "format = 1");
        let _ = writeln!(o, "name = {}", q(&self.name));
        if self.fail_on_rejected {
            let _ = writeln!(o, "fail-on-rejected = true");
        }
        if let Some(d) = &self.description {
            let _ = writeln!(o, "description = {}", q(d));
        }
        write_tags(&mut o, &self.tags);
        write_accept_findings(&mut o, &self.accept_findings);
        write_functions(&mut o, &self.function_files, &[]);
        if !self.parameters.is_empty() {
            let _ = writeln!(o, "\n[parameters]");
            for (k, v) in &self.parameters {
                let _ = writeln!(o, "{} = {}", key(k), q(v));
            }
        }
        write_functions(&mut o, &[], &self.functions);
        for s in &self.steps {
            let _ = writeln!(o, "\n[[steps]]");
            let _ = writeln!(o, "name = {}", q(&s.name));
            let _ = writeln!(o, "type = {}", q(s.kind.type_name()));
            match &s.kind {
                StepKind::ReferenceInput(c) => {
                    for (k, v) in toml::Table::try_from(&**c).expect("reference input serializes") {
                        let _ = writeln!(o, "{k} = {v}");
                    }
                }
                StepKind::ReferenceOutput(c) => {
                    for (k, v) in toml::Table::try_from(&**c).expect("reference output serializes")
                    {
                        let _ = writeln!(o, "{k} = {v}");
                    }
                }
                StepKind::Reliability(c) => {
                    let mut table =
                        toml::Table::try_from(&**c).expect("reliability definition serializes");
                    table.remove("type");
                    for (k, v) in table {
                        let _ = writeln!(o, "{k} = {v}");
                    }
                }
                k @ (StepKind::CsvInput { .. }
                | StepKind::ExcelInput { .. }
                | StepKind::CsvOutput { .. }
                | StepKind::ExcelOutput { .. }
                | StepKind::JsonInput { .. }
                | StepKind::JsonOutput { .. }
                | StepKind::XmlOutput { .. }
                | StepKind::XmlInput { .. }
                | StepKind::ParquetInput { .. }
                | StepKind::ParquetOutput { .. }
                | StepKind::DataGrid { .. }
                | StepKind::PropertiesInput { .. }
                | StepKind::FileList { .. }) => files::step(&mut o, k),
                StepKind::FormatInput(i) => formats::input(&mut o, i),
                StepKind::FormatOutput(out) => formats::output(&mut o, out),
                k @ (StepKind::JsonGroupFile { .. }
                | StepKind::JsonBlockFile { .. }
                | StepKind::Select { .. }
                | StepKind::Remove { .. }
                | StepKind::FromResult { .. }
                | StepKind::CopyField { .. }
                | StepKind::SetConstant { .. }
                | StepKind::Rename { .. }
                | StepKind::Constant { .. }
                | StepKind::Cast { .. }
                | StepKind::Calc { .. }
                | StepKind::Map { .. }
                | StepKind::IfNull { .. }
                | StepKind::Split { .. }
                | StepKind::Flatten { .. }
                | StepKind::SplitRows { .. }
                | StepKind::FileExists { .. }
                | StepKind::JsonExplode { .. }
                | StepKind::XmlExplode { .. }
                | StepKind::YamlFields { .. }
                | StepKind::HopFieldSplit { .. }
                | StepKind::CsvFields { .. }
                | StepKind::JsonGroup { .. }
                | StepKind::Mask { .. }
                | StepKind::JavaScript { .. }
                | StepKind::IfNullType { .. }) => fields::step(&mut o, k),
                k @ (StepKind::RestInput { .. }
                | StepKind::DbInput { .. }
                | StepKind::DbOutput { .. }
                | StepKind::DbSync { .. }
                | StepKind::Dimension { .. }
                | StepKind::Diff { .. }
                | StepKind::KafkaInput { .. }
                | StepKind::KafkaOutput { .. }
                | StepKind::DbQuery { .. }
                | StepKind::Cypher(_)
                | StepKind::LdapInput(_)
                | StepKind::LdapOutput(_)
                | StepKind::Neo4jCsv(_)
                | StepKind::MongoInput(_)
                | StepKind::MongoOutput(_)
                | StepKind::MongoDelete(_)
                | StepKind::ClickHouseInput(_)
                | StepKind::ClickHouseOutput(_)
                | StepKind::FirebirdInput(_)
                | StepKind::FirebirdOutput(_)
                | StepKind::CassandraInput(_)
                | StepKind::CassandraOutput(_)
                | StepKind::DynamoInput(_)
                | StepKind::DynamoOutput(_)
                | StepKind::ElasticInput(_)
                | StepKind::ElasticOutput(_)
                | StepKind::TrinoInput(_)
                | StepKind::RunEach { .. }
                | StepKind::ParquetRead { .. }
                | StepKind::SftpUpload { .. }
                | StepKind::Http { .. }) => external::step(&mut o, k),
                k @ (StepKind::SetVariables { .. }
                | StepKind::Filter { .. }
                | StepKind::HopRowStatus { .. }
                | StepKind::HopYearGuard { .. }
                | StepKind::Sort { .. }
                | StepKind::GroupBy { .. }
                | StepKind::GroupByAll { .. }
                | StepKind::Unique { .. }
                | StepKind::UniqueConsecutive { .. }
                | StepKind::Join { .. }
                | StepKind::Lookup { .. }
                | StepKind::DbLookup { .. }
                | StepKind::Switch { .. }
                | StepKind::Append { .. }
                | StepKind::DetectLastRow { .. }
                | StepKind::CloneRows { .. }
                | StepKind::Sequence { .. }
                | StepKind::Pivot { .. }
                | StepKind::HopPivot { .. }
                | StepKind::Repeat { .. }
                | StepKind::Window { .. }
                | StepKind::Sql(_)
                | StepKind::Unpivot { .. }
                | StepKind::Validate { .. }
                | StepKind::DynamicDelay { .. }
                | StepKind::Delay { .. }
                | StepKind::Pass
                | StepKind::DetectEmpty
                | StepKind::ToResult
                | StepKind::Abort { .. }
                | StepKind::Log { .. }) => rows::step(&mut o, k),
            }
            if self.distribute.contains(&s.name) {
                let _ = writeln!(o, "send = \"distribute\"");
            }
            opt(&mut o, "note", &s.note);
        }
        for h in &self.hops {
            let _ = writeln!(o, "\n[[hops]]\nfrom = {}\nto = {}", q(&h.from), q(&h.to));
            if h.when != Route::Rows {
                let _ = writeln!(o, "when = {}", q(h.when.name()));
            }
        }
        write_canvas_notes(&mut o, &self.canvas_notes);
        write_setting_notes(&mut o, &self.setting_notes);
        write_source_comments(&mut o, &self.source_comments);
        let placed: Vec<_> = self
            .layout
            .iter()
            .filter(|(n, _)| self.steps.iter().any(|s| &s.name == n))
            .collect();
        if !placed.is_empty() {
            let _ = writeln!(o, "\n# Where the web UI's editor draws each step");
            let _ = writeln!(o, "[layout]");
            for (n, (x, y)) in placed {
                let _ = writeln!(o, "{} = [{x}, {y}]", key(n));
            }
        }
        o
    }
}
