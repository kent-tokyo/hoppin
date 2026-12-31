//! Candidate clusters are connected components, never silent record merges.
use super::*;
use crate::{fuzzy, transform::Outcome};
use hoppin_core::data::DataType;
use std::{collections::HashMap, sync::Arc};
struct Node {
    parent: usize,
    rows: usize,
    first: i64,
    key: Arc<str>,
    terms: Vec<Option<String>>,
}
pub(super) struct Cluster {
    config: ClusterOptions,
    columns: Vec<usize>,
    blocks: Vec<usize>,
    groups: HashMap<String, HashMap<String, usize>>,
    nodes: Vec<Node>,
    buffer: Buffer,
    state_bytes: usize,
    state_budget: usize,
    ordinal: i64,
    failed: Option<String>,
}
impl Cluster {
    pub(super) fn new(config: ClusterOptions) -> Self {
        let budget = config
            .memory
            .as_deref()
            .map(|s| crate::spill::parse_memory(s).expect("validated memory"))
            .unwrap_or(DEFAULT_MEMORY);
        let mut buffer = Buffer::new(None);
        buffer.budget = budget / 2;
        Self {
            config,
            columns: vec![],
            blocks: vec![],
            groups: HashMap::new(),
            nodes: vec![],
            buffer,
            state_bytes: 0,
            state_budget: budget / 2,
            ordinal: 0,
            failed: None,
        }
    }
    fn root(&mut self, mut i: usize) -> usize {
        let mut root = i;
        while self.nodes[root].parent != root {
            root = self.nodes[root].parent;
        }
        while self.nodes[i].parent != i {
            let next = self.nodes[i].parent;
            self.nodes[i].parent = root;
            i = next;
        }
        root
    }
    fn unite(&mut self, a: usize, b: usize) -> Result<(), DataError> {
        let mut a = self.root(a);
        let mut b = self.root(b);
        if a == b {
            return Ok(());
        }
        if self.nodes[a].rows < self.nodes[b].rows {
            std::mem::swap(&mut a, &mut b);
        }
        self.nodes[a].rows = self.nodes[a]
            .rows
            .checked_add(self.nodes[b].rows)
            .ok_or_else(|| err("cluster row count overflow"))?;
        if self.nodes[b].first < self.nodes[a].first {
            self.nodes[a].first = self.nodes[b].first;
            self.nodes[a].key = Arc::clone(&self.nodes[b].key);
        }
        self.nodes[b].parent = a;
        Ok(())
    }
}
impl Cluster {
    fn apply_row(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        self.ordinal = self
            .ordinal
            .checked_add(1)
            .ok_or_else(|| err("cluster input ordinal overflow"))?;
        if row_size(&row).saturating_add(64) > self.buffer.budget {
            return Err(err("fuzzy-cluster row exceeds buffer memory allowance"));
        }
        let terms = fuzzy::terms(
            self.columns.iter().map(|&i| {
                if row.values[i].is_null() {
                    None
                } else {
                    Some(row.values[i].to_string())
                }
            }),
            self.config.normalize,
        )
        .map_err(err)?;
        let singleton = !self.config.nulls_equal
            && (terms.iter().any(Option::is_none)
                || self.blocks.iter().any(|&i| row.values[i].is_null()));
        let node = if singleton {
            None
        } else {
            let block = dataset_key(
                &self
                    .blocks
                    .iter()
                    .map(|&i| &row.values[i])
                    .collect::<Vec<_>>(),
            );
            if block.len() > 65536 {
                return Err(err("cluster blocking key exceeds 64 KiB"));
            }
            let key = serde_json::to_string(&terms).unwrap();
            if let Some(&node) = self.groups.get(&block).and_then(|g| g.get(&key)) {
                let root = self.root(node);
                self.nodes[root].rows = self.nodes[root]
                    .rows
                    .checked_add(1)
                    .ok_or_else(|| err("cluster row count overflow"))?;
                Some(node)
            } else {
                let group = self.groups.get(&block);
                if self.config.threshold < 1.0 && group.is_some_and(|g| g.len() >= fuzzy::MAX_KEYS)
                {
                    return Err(err(
                        "cluster block exceeds 10000 distinct keys; use narrower block-by groups",
                    ));
                }
                let display = serde_json::to_string(
                    &self
                        .columns
                        .iter()
                        .map(|&i| {
                            if row.values[i].is_null() {
                                None
                            } else {
                                Some(row.values[i].to_string())
                            }
                        })
                        .collect::<Vec<_>>(),
                )
                .unwrap();
                let size = key
                    .len()
                    .saturating_add(display.len())
                    .saturating_add(terms.iter().flatten().map(String::len).sum::<usize>())
                    .saturating_add(terms.len() * std::mem::size_of::<Option<String>>())
                    .saturating_add(192)
                    .saturating_add(if group.is_none() {
                        block.len() + 128
                    } else {
                        0
                    });
                if self.state_bytes.saturating_add(size) > self.state_budget {
                    return Err(err(
                        "fuzzy-cluster candidate index exceeds memory; increase memory or partition input",
                    ));
                }
                let mut matches = Vec::new();
                let mut remaining = fuzzy::WORK;
                if let Some(group) = group.filter(|_| self.config.threshold < 1.0) {
                    let query = fuzzy::Query::new(&terms, self.config.threshold);
                    for &id in group.values() {
                        if query
                            .score(&self.nodes[id].terms, &mut remaining)
                            .map_err(err)?
                            .is_some_and(|s| s >= self.config.threshold)
                        {
                            matches.push(id);
                        }
                    }
                }
                self.state_bytes += size;
                let id = self.nodes.len();
                self.nodes.push(Node {
                    parent: id,
                    rows: 1,
                    first: self.ordinal,
                    key: Arc::from(display),
                    terms,
                });
                self.groups.entry(block).or_default().insert(key, id);
                for other in matches {
                    self.unite(id, other)?;
                }
                Some(id)
            }
        };
        row.values.push(if let Some(n) = node {
            Value::Int(i64::try_from(n).map_err(|_| err("cluster node ordinal overflow"))?)
        } else {
            Value::Null
        });
        row.values.push(Value::Int(self.ordinal));
        self.buffer.push(row)?;
        Ok(Outcome::Hold)
    }
}

impl Transform for Cluster {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.columns = self
            .config
            .columns
            .iter()
            .map(|n| column(input, n))
            .collect::<Result<_, _>>()?;
        self.blocks = self
            .config
            .block_by
            .iter()
            .map(|n| column(input, n))
            .collect::<Result<_, _>>()?;
        if self
            .columns
            .iter()
            .any(|&i| input.fields[i].ty != DataType::String)
        {
            return Err(err("fuzzy-cluster columns must be strings"));
        }
        let mut output = input.clone();
        for (name, ty) in [
            (&self.config.cluster_column, DataType::Integer),
            (&self.config.size_column, DataType::Integer),
            (&self.config.key_column, DataType::String),
        ] {
            add(&mut output, name, ty)?;
        }
        Ok(output)
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if let Some(problem) = &self.failed {
            return Err(err(problem.clone()));
        }
        let result = self.apply_row(row);
        if let Err(problem) = &result {
            self.failed = Some(problem.message.clone());
        }
        result
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if let Some(problem) = &self.failed {
            return Err(err(format!(
                "fuzzy-cluster could not classify all inputs; output withheld: {problem}"
            )));
        }
        for i in 0..self.nodes.len() {
            self.root(i);
            if self.nodes[i].rows > i64::MAX as usize {
                return Err(err("cluster row count exceeds supported range"));
            }
        }
        let nodes = &self.nodes;
        let columns = self.columns.clone();
        Ok(Box::new(self.buffer.take().map(move |row| {
            let mut row = row?;
            let ordinal = row
                .values
                .pop()
                .ok_or_else(|| err("missing cluster ordinal"))?;
            let node = row
                .values
                .pop()
                .ok_or_else(|| err("missing cluster node"))?;
            let (id, size, key) = if let Value::Int(i) = node {
                let root = &nodes[nodes[i as usize].parent];
                (
                    Value::Int(root.first),
                    Value::Int(root.rows as i64),
                    Value::Text(root.key.to_string()),
                )
            } else {
                let key = serde_json::to_string(
                    &columns
                        .iter()
                        .map(|&i| {
                            if row.values[i].is_null() {
                                None
                            } else {
                                Some(row.values[i].to_string())
                            }
                        })
                        .collect::<Vec<_>>(),
                )
                .unwrap();
                (ordinal, Value::Int(1), Value::Text(key))
            };
            row.values.extend([id, size, key]);
            Ok(row)
        })))
    }
}
