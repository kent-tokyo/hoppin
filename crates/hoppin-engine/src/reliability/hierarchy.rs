//! Validate a forest before releasing any paths or ancestor rows.
use super::*;
use crate::transform::Outcome;
use hoppin_core::data::DataType;
use std::collections::HashMap;
pub struct Hierarchy {
    config: HierarchyOptions,
    id: usize,
    parent: usize,
    width: usize,
    rows: Vec<Row>,
    lookup: HashMap<String, usize>,
    bytes: usize,
    budget: usize,
    max_row: usize,
    max_id: usize,
    failed: Option<String>,
    finished: bool,
}
impl Hierarchy {
    pub fn new(config: HierarchyOptions) -> Self {
        let budget = config
            .memory
            .as_deref()
            .map(|s| crate::spill::parse_memory(s).expect("validated memory"))
            .unwrap_or(DEFAULT_MEMORY);
        Self {
            config,
            id: 0,
            parent: 0,
            width: 0,
            rows: vec![],
            lookup: HashMap::new(),
            bytes: 0,
            budget,
            max_row: 0,
            max_id: 0,
            failed: None,
            finished: false,
        }
    }
    fn apply_row(&mut self, row: Row) -> Result<Outcome, DataError> {
        if row.values.len() != self.width {
            return Err(err("hierarchy row width differs from its schema"));
        }
        if row.values[self.id].is_null() {
            return Err(err("hierarchy id cannot be NULL"));
        }
        if [self.id, self.parent]
            .iter()
            .any(|&i| matches!(row.values[i],Value::Float(n) if !n.is_finite()))
        {
            return Err(err("hierarchy keys must be finite"));
        }
        let size = row_size(&row).saturating_add(256);
        if self.bytes.saturating_add(size) > self.budget {
            return Err(err("hierarchy index exceeds memory"));
        }
        let key = dataset_key(&[&row.values[self.id]]);
        let parent_key = dataset_key(&[&row.values[self.parent]]);
        if key.len() > 65536 || parent_key.len() > 65536 {
            return Err(err("hierarchy key exceeds 64 KiB"));
        }
        if self.lookup.contains_key(&key) {
            return Err(err("hierarchy contains duplicate ids"));
        }
        let bytes = self.bytes.saturating_add(size).saturating_add(key.len());
        if bytes > self.budget {
            return Err(err("hierarchy index exceeds memory"));
        }
        self.bytes = bytes;
        self.max_row = self.max_row.max(row_size(&row));
        self.max_id = self.max_id.max(key.len());
        self.lookup.insert(key, self.rows.len());
        self.rows.push(row);
        Ok(Outcome::Hold)
    }
    fn plan(&self) -> Result<Plan, DataError> {
        let count = self.rows.len();
        if count == 0 {
            return Ok(Plan {
                parents: Vec::new(),
                depths: Vec::new(),
            });
        }
        // Parents, depths, colors, path lengths and a worst-case DFS work stack.
        let metadata = count.saturating_mul(std::mem::size_of::<usize>() * 5 + 2);
        if self.bytes.saturating_add(metadata) > self.budget {
            return Err(err("hierarchy validation state exceeds memory"));
        }
        let parents = self
            .rows
            .iter()
            .map(|r| {
                if r.values[self.parent].is_null() {
                    Ok(None)
                } else {
                    self.lookup
                        .get(&dataset_key(&[&r.values[self.parent]]))
                        .copied()
                        .map(Some)
                        .ok_or_else(|| err("hierarchy parent does not exist"))
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut colors = vec![0u8; count];
        let mut depths = vec![0usize; count];
        let mut path_bytes = vec![0usize; count];
        let mut work = Vec::new();
        for i in 0..count {
            if colors[i] == 2 {
                continue;
            }
            let mut at = Some(i);
            while let Some(j) = at {
                if colors[j] == 2 {
                    break;
                }
                if colors[j] == 1 {
                    return Err(err("hierarchy cycle detected"));
                }
                colors[j] = 1;
                work.push(j);
                at = parents[j];
            }
            while let Some(j) = work.pop() {
                depths[j] = parents[j].map_or(0, |p| depths[p] + 1);
                if depths[j] >= self.config.max_depth {
                    return Err(err("hierarchy max-depth exceeded"));
                }
                let item = serde_json::to_string(&self.rows[j].values[self.id].to_string())
                    .expect("text serializes");
                path_bytes[j] = parents[j]
                    .map_or(2, |p| path_bytes[p].saturating_add(1))
                    .saturating_add(item.len());
                colors[j] = 2;
            }
        }
        if self.config.mode == HierarchyMode::Ancestors {
            let mut total = 0u64;
            for depth in &depths {
                total = total
                    .checked_add(*depth as u64 + u64::from(self.config.include_self))
                    .ok_or_else(|| err("hierarchy expanded row count overflow"))?;
                if total > self.config.max_rows {
                    return Err(err("hierarchy expansion exceeds max-rows; output withheld"));
                }
            }
        }
        let scratch = path_bytes
            .iter()
            .copied()
            .max()
            .unwrap_or(0)
            .saturating_mul(3)
            .saturating_add(
                depths.iter().copied().max().unwrap_or(0).saturating_add(1)
                    * (std::mem::size_of::<usize>() + 32),
            )
            .saturating_add(self.max_row)
            .saturating_add(self.max_id)
            .saturating_add(1024);
        if self.bytes.saturating_add(metadata).saturating_add(scratch) > self.budget {
            return Err(err("hierarchy paths and output scratch exceed memory"));
        }
        Ok(Plan { parents, depths })
    }
}
struct Plan {
    parents: Vec<Option<usize>>,
    depths: Vec<usize>,
}
struct Output<'a> {
    hierarchy: &'a Hierarchy,
    plan: Plan,
    input: usize,
    ancestor: Option<usize>,
    distance: usize,
    path: String,
    started: bool,
}
impl Iterator for Output<'_> {
    type Item = Result<Row, DataError>;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.input >= self.hierarchy.rows.len() {
                return None;
            }
            if !self.started {
                let mut indices = Vec::with_capacity(self.plan.depths[self.input] + 1);
                let mut at = Some(self.input);
                while let Some(j) = at {
                    indices.push(j);
                    at = self.plan.parents[j];
                }
                indices.reverse();
                let path: Vec<String> = indices
                    .into_iter()
                    .map(|i| self.hierarchy.rows[i].values[self.hierarchy.id].to_string())
                    .collect();
                self.path = serde_json::to_string(&path).expect("text serializes");
                self.ancestor = if self.hierarchy.config.include_self {
                    Some(self.input)
                } else {
                    self.plan.parents[self.input]
                };
                self.distance = usize::from(!self.hierarchy.config.include_self);
                self.started = true;
            }
            if self.hierarchy.config.mode == HierarchyMode::Paths {
                let mut row = self.hierarchy.rows[self.input].clone();
                row.values.push(Value::Text(std::mem::take(&mut self.path)));
                row.values
                    .push(Value::Int(self.plan.depths[self.input] as i64));
                self.input += 1;
                self.started = false;
                return Some(Ok(row));
            }
            if let Some(ancestor) = self.ancestor {
                let mut row = self.hierarchy.rows[self.input].clone();
                row.values.push(Value::Text(self.path.clone()));
                row.values
                    .push(Value::Int(self.plan.depths[self.input] as i64));
                row.values
                    .push(self.hierarchy.rows[ancestor].values[self.hierarchy.id].clone());
                row.values.push(Value::Int(self.distance as i64));
                self.distance += 1;
                self.ancestor = self.plan.parents[ancestor];
                return Some(Ok(row));
            }
            self.input += 1;
            self.started = false;
        }
    }
}
impl Transform for Hierarchy {
    fn output_schema(&mut self, s: &Schema) -> Result<Schema, DataError> {
        self.id = column(s, &self.config.id)?;
        self.parent = column(s, &self.config.parent)?;
        self.width = s.len();
        if s.fields[self.id].ty != s.fields[self.parent].ty {
            return Err(err("hierarchy id and parent types differ"));
        }
        let mut out = s.clone();
        add(&mut out, "hierarchy_path", DataType::String)?;
        add(&mut out, "hierarchy_depth", DataType::Integer)?;
        if self.config.mode == HierarchyMode::Ancestors {
            add(&mut out, &self.config.ancestor_column, s.fields[self.id].ty)?;
            add(&mut out, &self.config.distance_column, DataType::Integer)?;
        }
        Ok(out)
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if self.finished {
            return Err(err("hierarchy has already finished"));
        }
        if let Some(e) = &self.failed {
            return Err(err(e.clone()));
        }
        let result = self.apply_row(row);
        if let Err(e) = &result {
            self.failed = Some(e.to_string());
        }
        result
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if self.finished {
            return Err(err("hierarchy has already finished"));
        }
        self.finished = true;
        if let Some(e) = &self.failed {
            return Err(err(e.clone()));
        }
        let plan = self.plan()?;
        Ok(Box::new(Output {
            hierarchy: self,
            plan,
            input: 0,
            ancestor: None,
            distance: 0,
            path: String::new(),
            started: false,
        }))
    }
}
