//! The shape of the step graph.

use super::*;

impl PipelineDef {
    /// The hops, with the order written standing in for missing hops.
    pub fn links(&self) -> Vec<HopDef> {
        if !self.hops.is_empty() {
            return self.hops.clone();
        }
        self.steps
            .windows(2)
            .map(|w| HopDef {
                from: w[0].name.clone(),
                to: w[1].name.clone(),
                when: Route::Rows,
            })
            .collect()
    }

    /// The steps in an order where every step comes after the steps it
    /// gets rows from; checks the shape of the graph: inputs start it,
    /// outputs end it, no loops, every step connected, routes that fit
    /// their step.
    pub fn order(&self) -> Result<Vec<&StepDef>, String> {
        let links = self.links();
        let step = |n: &str| self.steps.iter().find(|s| s.name == n).expect("checked");
        let incoming = |n: &str| links.iter().filter(|h| h.to == n).count();
        for (i, s) in self.steps.iter().enumerate() {
            if self.steps[..i].iter().any(|x| x.name == s.name) {
                return Err(format!(
                    "step names must be unique, but two are called `{}`",
                    s.name
                ));
            }
        }
        let outgoing = |n: &str| {
            links
                .iter()
                .filter(|h| h.from == n && matches!(h.when, Route::Rows | Route::True))
                .count()
        };
        for s in &self.steps {
            let (i, o) = (incoming(&s.name), outgoing(&s.name));
            let ty = s.kind.type_name();
            if s.kind.is_input() && i > 0 {
                return Err(format!(
                    "step `{}` ({ty}) reads data, so no hop can lead to it",
                    s.name
                ));
            }
            if !s.kind.is_input() && i == 0 {
                return Err(format!(
                    "no rows reach step `{}` ({ty}); add a hop from an earlier step, for example\n\n[[hops]]\nfrom = \"...\"\nto = {}",
                    s.name,
                    q(&s.name)
                ));
            }
            if s.kind.is_output() && links.iter().any(|h| h.from == s.name) {
                return Err(format!(
                    "step `{}` ({ty}) writes data, so no hop can start from it",
                    s.name
                ));
            }
            if !s.kind.is_output() && o == 0 && !s.kind.may_end_branch() {
                return Err(format!(
                    "the rows of step `{}` ({ty}) go nowhere; add a hop to an output (or end the branch with a `pass` step to drop them on purpose)",
                    s.name
                ));
            }
        }
        for s in &self.steps {
            let second = match &s.kind {
                StepKind::Join { left, right, .. } => Some((Some(left.as_str()), right.as_str())),
                StepKind::Lookup { from, .. } => Some((None, from.as_str())),
                StepKind::Append { head, tail, .. } => Some((Some(head.as_str()), tail.as_str())),
                StepKind::Diff {
                    reference, compare, ..
                } => Some((Some(reference.as_str()), compare.as_str())),
                StepKind::Reliability(c) => c.second_input().map(|s| (None, s)),
                StepKind::Sql(o) => o.with.as_deref().map(|s| (None, s)),
                _ => None,
            };
            let Some((first, second)) = second else {
                continue;
            };
            let ty = s.kind.type_name();
            let froms: Vec<&str> = links
                .iter()
                .filter(|h| h.to == s.name)
                .map(|h| h.from.as_str())
                .collect();
            let hop = |from: &str| format!("[[hops]]\nfrom = {}\nto = {}", q(from), q(&s.name));
            for need in first.into_iter().chain([second]) {
                if !self.steps.iter().any(|x| x.name == need) {
                    let hint = closest(need, self.steps.iter().map(|x| x.name.as_str()))
                        .map(|c| format!(" (did you mean `{c}`?)"))
                        .unwrap_or_default();
                    return Err(format!(
                        "step `{}` ({ty}) names step `{need}`, which does not exist{hint}",
                        s.name
                    ));
                }
                if froms.iter().filter(|f| **f == need).count() != 1 {
                    return Err(format!(
                        "step `{}` ({ty}) needs one hop from `{need}`:\n\n{}",
                        s.name,
                        hop(need)
                    ));
                }
            }
            match first {
                Some(left) => {
                    if let Some(other) = froms.iter().find(|f| **f != left && **f != second) {
                        return Err(format!(
                            "step `{}` ({ty}) gets rows only from `{left}` and `{second}`, not from `{other}`; put a merge step in front if several steps feed one side",
                            s.name
                        ));
                    }
                }
                None => {
                    if froms.len() < 2 {
                        return Err(format!(
                            "step `{}` ({}) needs main rows besides the {} from `{second}`; add a hop from the main step:\n\n{}",
                            s.name,
                            if ty == "sql" { "sql" } else { "lookup" },
                            if ty == "sql" { "rows" } else { "lookup table" },
                            hop("...")
                        ));
                    }
                }
            }
        }
        for s in &self.steps {
            let StepKind::Switch { cases, default, .. } = &s.kind else {
                continue;
            };
            let targets: Vec<&str> = links
                .iter()
                .filter(|h| h.from == s.name && h.when == Route::Rows)
                .map(|h| h.to.as_str())
                .collect();
            let named: Vec<&str> = cases
                .iter()
                .map(|(_, t)| t.as_str())
                .chain(default.as_deref())
                .collect();
            for t in &named {
                if !targets.contains(t) {
                    let hint = match closest(t, targets.iter().copied()) {
                        Some(c) => format!(" (did you mean `{c}`?)"),
                        None if !targets.is_empty() => {
                            format!(" (its hops lead to: {})", targets.join(", "))
                        }
                        None => String::new(),
                    };
                    return Err(format!(
                        "step `{}` (switch) sends rows to `{t}`, but no hop leads there from it{hint}; add\n\n[[hops]]\nfrom = {}\nto = {}",
                        s.name,
                        q(&s.name),
                        q(t)
                    ));
                }
            }
            if let Some(t) = targets.iter().find(|t| !named.contains(t)) {
                return Err(format!(
                    "step `{}` (switch) has a hop to `{t}`, but no case and not `default` names it",
                    s.name
                ));
            }
        }
        for h in &links {
            let from = step(&h.from);
            match h.when {
                Route::True | Route::False if !matches!(from.kind, StepKind::Filter { .. }) => {
                    return Err(format!(
                        "hop `{}` -> `{}`: `when = \"{}\"` needs a filter step; `{}` is {}",
                        h.from,
                        h.to,
                        h.when.name(),
                        h.from,
                        from.kind.type_name()
                    ));
                }
                Route::Error if from.kind.is_output() => {
                    return Err(format!(
                        "hop `{}` -> `{}`: an output has no error route",
                        h.from, h.to
                    ));
                }
                _ => {}
            }
            if h.from == h.to {
                return Err(format!(
                    "hop `{}` -> `{}` leads back to the same step",
                    h.from, h.to
                ));
            }
        }
        // Kahn's algorithm, keeping the written order among ready steps.
        let mut left: Vec<usize> = self.steps.iter().map(|s| incoming(&s.name)).collect();
        let mut done = vec![false; self.steps.len()];
        let mut order = Vec::new();
        while order.len() < self.steps.len() {
            let Some(i) = (0..self.steps.len()).find(|&i| !done[i] && left[i] == 0) else {
                let names: Vec<&str> = (0..self.steps.len())
                    .filter(|&i| !done[i])
                    .map(|i| self.steps[i].name.as_str())
                    .collect();
                return Err(format!(
                    "the hops form a loop through: {}",
                    names.join(", ")
                ));
            };
            done[i] = true;
            let name = &self.steps[i].name;
            for h in links.iter().filter(|h| h.from == *name) {
                let j = self
                    .steps
                    .iter()
                    .position(|s| s.name == h.to)
                    .expect("checked");
                left[j] -= 1;
            }
            order.push(&self.steps[i]);
        }
        Ok(order)
    }
}
