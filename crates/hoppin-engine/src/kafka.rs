//! Apache Kafka: `kafka-input` reads the records of a topic (every
//! partition) until it goes quiet, `kafka-output` sends rows as records
//! (Apache Hop's Kafka consumer and Kafka producer).
//!
//! The client speaks the Kafka protocol in Rust (no librdkafka). There are
//! no consumer groups: a read starts at the earliest (or latest) offset of
//! each partition every time, and nothing is committed.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use rskafka::client::partition::{Compression, OffsetAt, PartitionClient, UnknownTopicHandling};
use rskafka::client::{Client, ClientBuilder};
use rskafka::record::Record;

use crate::transform::{Outcome, Transform};

/// The columns `kafka-input` yields, in order.
pub const COLUMNS: &[(&str, DataType)] = &[
    ("key", DataType::String),
    ("message", DataType::String),
    ("topic", DataType::String),
    ("partition", DataType::Integer),
    ("offset", DataType::Integer),
    ("timestamp", DataType::Integer),
];

#[derive(Debug, Clone, PartialEq)]
pub struct KafkaInputOptions {
    /// Bootstrap servers, `host:port`, comma-separated.
    pub servers: String,
    pub topic: String,
    /// Start at the newest records instead of the oldest.
    pub latest: bool,
    /// Stop after this long without a new record (milliseconds).
    pub idle_ms: u64,
    /// Stop after this long in all (milliseconds).
    pub max_ms: Option<u64>,
    /// Stop after this many records.
    pub max_rows: Option<u64>,
}

impl Default for KafkaInputOptions {
    fn default() -> Self {
        KafkaInputOptions {
            servers: String::new(),
            topic: String::new(),
            latest: false,
            idle_ms: 5_000,
            max_ms: None,
            max_rows: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct KafkaOutputOptions {
    pub servers: String,
    pub topic: String,
    /// A column naming each row's topic (instead of `topic`).
    pub topic_column: Option<String>,
    /// The column sent as the record's key (records with the same key go to
    /// the same partition).
    pub key: Option<String>,
    /// The column sent as the record's value.
    pub message: String,
}

fn servers(s: &str) -> Result<Vec<String>, String> {
    let v: Vec<String> = s
        .split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    if v.is_empty() {
        return Err(
            "`servers` is empty; give host:port, for example servers = \"localhost:9092\"".into(),
        );
    }
    Ok(v)
}

async fn connect(
    servers_text: &str,
    topic: &str,
) -> Result<(Client, Vec<PartitionClient>), String> {
    let client = client(servers_text).await?;
    let parts = partitions(&client, topic).await?;
    Ok((client, parts))
}

async fn client(servers_text: &str) -> Result<Client, String> {
    tokio::time::timeout(
        Duration::from_secs(30),
        ClientBuilder::new(servers(servers_text)?)
            .backoff_config(rskafka::BackoffConfig {
                init_backoff: Duration::from_millis(100),
                max_backoff: Duration::from_secs(5),
                base: 2.,
                deadline: Some(Duration::from_secs(10)),
            })
            .build(),
    )
    .await
    .map_err(|_| format!("cannot reach Kafka at {servers_text} (timed out)"))?
    .map_err(|e| format!("cannot connect to Kafka at {servers_text}: {e}"))
}

async fn partitions(client: &Client, topic: &str) -> Result<Vec<PartitionClient>, String> {
    let topics = client
        .list_topics()
        .await
        .map_err(|e| format!("cannot list the topics: {e}"))?;
    let partitions: BTreeSet<i32> = match topics.iter().find(|t| t.name == topic) {
        Some(t) => t.partitions.clone(),
        None => {
            let names: Vec<&str> = topics.iter().map(|t| t.name.as_str()).collect();
            let hint = crate::suggest::closest(topic, names.iter().copied())
                .map(|c| format!("did you mean `{c}`? "))
                .unwrap_or_default();
            return Err(format!(
                "no topic `{topic}` ({hint}topics: {})",
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            ));
        }
    };
    let mut clients = Vec::new();
    for p in partitions {
        clients.push(
            client
                .partition_client(topic, p, UnknownTopicHandling::Error)
                .await
                .map_err(|e| format!("partition {p}: {e}"))?,
        );
    }
    Ok(clients)
}

/// `kafka-input`.
pub struct KafkaSource {
    name: String,
    schema: Schema,
    o: KafkaInputOptions,
    rt: tokio::runtime::Runtime,
    parts: Vec<(PartitionClient, i64)>,
    buffer: std::collections::VecDeque<Row>,
    started: Instant,
    last_record: Instant,
    count: u64,
    done: bool,
}

impl KafkaSource {
    pub fn open(step: &str, o: KafkaInputOptions) -> Result<KafkaSource, String> {
        let rt = crate::db_step::runtime()?;
        let (_client, clients) = rt.block_on(connect(&o.servers, &o.topic))?;
        let mut parts = Vec::new();
        for c in clients {
            let at = if o.latest {
                OffsetAt::Latest
            } else {
                OffsetAt::Earliest
            };
            let start = rt
                .block_on(c.get_offset(at))
                .map_err(|e| format!("partition {}: {e}", c.partition()))?;
            parts.push((c, start));
        }
        let now = Instant::now();
        Ok(KafkaSource {
            name: format!("{step} (Kafka topic {})", o.topic),
            schema: Schema::new(COLUMNS.iter().map(|(n, t)| Field::new(*n, *t)).collect()),
            o,
            rt,
            parts,
            buffer: Default::default(),
            started: now,
            last_record: now,
            count: 0,
            done: false,
        })
    }

    /// One fetch from every partition; false when none had anything.
    fn fetch(&mut self) -> Result<bool, String> {
        let mut any = false;
        let wait = self.o.idle_ms.clamp(10, 500) as i32;
        for (c, next) in &mut self.parts {
            let (records, _high) = self
                .rt
                .block_on(c.fetch_records(*next, 1..4_000_000, wait))
                .map_err(|e| format!("partition {}: {e}", c.partition()))?;
            for r in records {
                any = true;
                *next = r.offset + 1;
                let text = |b: Option<Vec<u8>>| match b {
                    None => Value::Null,
                    Some(b) => Value::Text(String::from_utf8_lossy(&b).into_owned()),
                };
                self.buffer.push_back(Row {
                    row: 0,
                    values: vec![
                        text(r.record.key),
                        text(r.record.value),
                        Value::Text(c.topic().to_string()),
                        Value::Int(i64::from(c.partition())),
                        Value::Int(r.offset),
                        Value::Int(r.record.timestamp.timestamp_millis()),
                    ],
                });
            }
        }
        Ok(any)
    }
}

impl RecordSource for KafkaSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            if self.o.max_rows.is_some_and(|m| self.count >= m) {
                return Ok(None);
            }
            if let Some(mut row) = self.buffer.pop_front() {
                self.count += 1;
                row.row = self.count;
                return Ok(Some(Item::Row(row)));
            }
            if self.done {
                return Ok(None);
            }
            if self
                .o
                .max_ms
                .is_some_and(|m| self.started.elapsed() >= Duration::from_millis(m))
            {
                return Ok(None);
            }
            let got = self
                .fetch()
                .map_err(|e| DataError::new(Location::default(), format!("{}: {e}", self.name)))?;
            if got {
                self.last_record = Instant::now();
            } else if self.last_record.elapsed() >= Duration::from_millis(self.o.idle_ms) {
                self.done = true;
            }
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// `kafka-output`: sends each row as a record and passes it on.
pub struct KafkaOutput {
    step: String,
    o: KafkaOutputOptions,
    rt: Option<tokio::runtime::Runtime>,
    client: Option<Client>,
    /// Per topic: its partitions and the records waiting for each.
    topics: Vec<Topic>,
    key_at: Option<usize>,
    message_at: usize,
    topic_at: Option<usize>,
    waiting: usize,
}

struct Topic {
    name: String,
    parts: Vec<PartitionClient>,
    pending: Vec<Vec<Record>>,
    turn: usize,
}

const BATCH: usize = 1_000;

impl KafkaOutput {
    pub fn new(step: &str, o: KafkaOutputOptions) -> KafkaOutput {
        KafkaOutput {
            step: step.to_string(),
            o,
            rt: None,
            client: None,
            topics: Vec::new(),
            key_at: None,
            message_at: 0,
            topic_at: None,
            waiting: 0,
        }
    }

    fn err(&self, e: String) -> DataError {
        DataError::new(
            Location::default(),
            format!("step `{}` (kafka-output): {e}", self.step),
        )
    }

    /// The index of `name` in `topics`, connecting to it the first time.
    fn topic(&mut self, name: &str) -> Result<usize, DataError> {
        if let Some(i) = self.topics.iter().position(|t| t.name == name) {
            return Ok(i);
        }
        let (Some(rt), Some(client)) = (&self.rt, &self.client) else {
            return Err(self.err("not connected".into()));
        };
        let parts = rt
            .block_on(partitions(client, name))
            .map_err(|e| self.err(e))?;
        self.topics.push(Topic {
            name: name.to_string(),
            pending: parts.iter().map(|_| Vec::new()).collect(),
            parts,
            turn: 0,
        });
        Ok(self.topics.len() - 1)
    }

    fn send(&mut self) -> Result<(), DataError> {
        let Some(rt) = &self.rt else { return Ok(()) };
        for t in &mut self.topics {
            for (i, records) in t.pending.iter_mut().enumerate() {
                if records.is_empty() {
                    continue;
                }
                let batch = std::mem::take(records);
                rt.block_on(t.parts[i].produce(batch, Compression::NoCompression))
                    .map_err(|e| {
                        DataError::new(
                            Location::default(),
                            format!(
                                "step `{}` (kafka-output): cannot send to topic {} partition {i}: {e}",
                                self.step, t.name
                            ),
                        )
                    })?;
            }
        }
        self.waiting = 0;
        Ok(())
    }
}

impl Transform for KafkaOutput {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let step = self.step.clone();
        let col = |c: &str, what: &str| {
            input.index_of(c).ok_or_else(|| {
                DataError::new(
                    Location::default(),
                    format!(
                        "step `{step}` (kafka-output): {what}: {}",
                        crate::suggest::unknown_column(c, input)
                    ),
                )
            })
        };
        let message_at = col(&self.o.message, "message")?;
        let key_at = match &self.o.key {
            None => None,
            Some(k) => Some(col(k, "key")?),
        };
        let topic_at = match &self.o.topic_column {
            None => None,
            Some(t) => Some(col(t, "topic-column")?),
        };
        (self.message_at, self.key_at, self.topic_at) = (message_at, key_at, topic_at);
        let rt = crate::db_step::runtime().map_err(|e| self.err(e))?;
        let client = rt
            .block_on(client(&self.o.servers))
            .map_err(|e| self.err(e))?;
        self.rt = Some(rt);
        self.client = Some(client);
        if self.topic_at.is_none() {
            let t = self.o.topic.clone();
            self.topic(&t)?;
        }
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let bytes = |v: &Value| match v {
            Value::Null => None,
            v => Some(v.to_string().into_bytes()),
        };
        let t = match self.topic_at {
            None => 0,
            Some(i) => {
                let name = match &row.values[i] {
                    Value::Null => {
                        return Err(DataError::new(
                            Location::default().with_row(row.row),
                            format!(
                                "step `{}` (kafka-output): the topic in `{}` is empty",
                                self.step,
                                self.o.topic_column.as_deref().unwrap_or_default()
                            ),
                        ));
                    }
                    v => v.to_string(),
                };
                self.topic(&name)?
            }
        };
        let key = self.key_at.and_then(|i| bytes(&row.values[i]));
        let topic = &mut self.topics[t];
        let n = topic.parts.len().max(1);
        // Same key, same partition; otherwise in turn.
        let p = match &key {
            Some(k) => {
                let h = k.iter().fold(2166136261u32, |h, b| {
                    (h ^ u32::from(*b)).wrapping_mul(16777619)
                });
                h as usize % n
            }
            None => {
                topic.turn = (topic.turn + 1) % n;
                topic.turn
            }
        };
        topic.pending[p].push(Record {
            key,
            value: bytes(&row.values[self.message_at]),
            headers: Default::default(),
            timestamp: chrono::Utc::now(),
        });
        self.waiting += 1;
        if self.waiting >= BATCH {
            self.send()?;
        }
        Ok(Outcome::Keep(row))
    }

    fn finish(&mut self) -> Result<crate::transform::Rows<'_>, DataError> {
        self.send()?;
        Ok(Box::new(std::iter::empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_are_listed() {
        assert_eq!(
            servers(" a:9092, b:9093 ,").unwrap(),
            vec!["a:9092".to_string(), "b:9093".to_string()]
        );
        assert!(servers(" , ").unwrap_err().contains("servers"));
    }

    #[test]
    fn unreachable_server_is_reported() {
        let e = KafkaSource::open(
            "k",
            KafkaInputOptions {
                servers: "127.0.0.1:1".into(),
                topic: "t".into(),
                ..Default::default()
            },
        )
        .err()
        .unwrap();
        assert!(e.contains("Kafka at 127.0.0.1:1"), "{e}");
    }
}
