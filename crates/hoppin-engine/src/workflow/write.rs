//! Writing a workflow definition as TOML.

use super::*;

mod kind;

impl WorkflowDef {
    /// The definition as TOML text (what `parse` reads back).
    pub fn to_toml(&self) -> String {
        use std::fmt::Write;
        let q = |s: &str| Value::String(s.to_string()).to_string();
        let key = |s: &str| {
            if !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                s.to_string()
            } else {
                q(s)
            }
        };
        let mut o = String::new();
        let _ = writeln!(
            o,
            "# Hoppin workflow (run it with `hoppin run <this file>`)"
        );
        let _ = writeln!(o, "format = 1");
        if !self.name.is_empty() {
            let _ = writeln!(o, "name = {}", q(&self.name));
        }
        if let Some(d) = &self.description {
            let _ = writeln!(o, "description = {}", q(d));
        }
        definition::write_tags(&mut o, &self.tags);
        definition::write_accept_findings(&mut o, &self.accept_findings);
        if self.keep_failures {
            let _ = writeln!(o, "keep-failures = true");
        }
        if !self.parameters.is_empty() {
            let _ = writeln!(o, "\n[parameters]");
            for (k, v) in &self.parameters {
                let _ = writeln!(o, "{} = {}", key(k), q(v));
            }
        }
        for a in &self.actions {
            let _ = writeln!(o, "\n[[actions]]");
            let _ = writeln!(o, "name = {}", q(&a.name));
            let _ = writeln!(o, "type = {}", q(a.kind.type_name()));
            if let Some(note) = &a.note {
                let _ = writeln!(o, "note = {}", q(note));
            }
            kind::write_kind(&mut o, &a.kind, &q, &key);
            if a.retries > 0 {
                let _ = writeln!(o, "retries = {}", a.retries);
            }
            if a.retry_wait > 0 {
                let _ = writeln!(o, "retry-wait = {}", a.retry_wait);
            }
            if a.parallel {
                let _ = writeln!(o, "parallel = true");
            }
        }
        for h in &self.hops {
            let _ = writeln!(o, "\n[[hops]]");
            let _ = writeln!(o, "from = {}\nto = {}", q(&h.from), q(&h.to));
            if h.when != When::Success {
                let _ = writeln!(o, "when = {}", q(h.when.name()));
            }
        }
        definition::write_canvas_notes(&mut o, &self.canvas_notes);
        definition::write_setting_notes(&mut o, &self.setting_notes);
        definition::write_source_comments(&mut o, &self.source_comments);
        let placed: Vec<_> = self
            .layout
            .iter()
            .filter(|(n, _)| self.actions.iter().any(|a| &a.name == n))
            .collect();
        if !placed.is_empty() {
            let _ = writeln!(o, "\n# Where the web UI's editor draws each action");
            let _ = writeln!(o, "[layout]");
            for (n, (x, y)) in placed {
                let _ = writeln!(o, "{} = [{x}, {y}]", key(n));
            }
        }
        o
    }
}
