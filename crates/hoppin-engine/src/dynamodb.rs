//! Amazon DynamoDB: read a table, and write items by primary key.
//!
//! The url is `dynamodb://ap-northeast-1` (the region), or
//! `dynamodb+http://localhost:8000` for another endpoint. Credentials come
//! from `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and `AWS_SESSION_TOKEN`
//! as for S3, never from the url.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Seek, Write};
use std::time::Duration;

use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use serde_json::{Map, Value as Json};
use sha2::{Digest, Sha256};

use crate::http_service::{USER_AGENT, agent, text_of};
use crate::transform::Commit;

/// Items of one `BatchWriteItem`.
const BATCH: usize = 25;
/// Tries of a request the service is too busy for.
const TRIES: u32 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamoOptions {
    pub url: String,
    pub table: Option<String>,
}

const EXAMPLE: &str = "dynamodb://ap-northeast-1 (or dynamodb+http://localhost:8000)";

#[derive(Debug, Clone)]
struct Server {
    /// `https://host` or `http://host:port`.
    base: String,
    host: String,
    region: String,
}

fn server(url: &str) -> Result<Server, String> {
    let bad = || format!("the DynamoDB url must look like {EXAMPLE}");
    let (scheme, rest) = url.split_once("://").ok_or_else(bad)?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() || rest.contains(['/', '?', '#']) {
        return Err(bad());
    }
    if rest.contains('@') {
        return Err("put the AWS keys in the environment, not in the url".into());
    }
    let region_variable = || {
        std::env::var("AWS_REGION")
            .or_else(|_| std::env::var("AWS_DEFAULT_REGION"))
            .unwrap_or_else(|_| "us-east-1".into())
    };
    let (base, host, region) = match scheme {
        "dynamodb" => {
            if !rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return Err(bad());
            }
            let suffix = if rest.starts_with("cn-") { ".cn" } else { "" };
            let host = format!("dynamodb.{rest}.amazonaws.com{suffix}");
            (format!("https://{host}"), host, rest.to_string())
        }
        "dynamodb+http" => (
            format!("http://{rest}"),
            rest.to_string(),
            region_variable(),
        ),
        "dynamodb+https" => (
            format!("https://{rest}"),
            rest.to_string(),
            region_variable(),
        ),
        _ => return Err(bad()),
    };
    Ok(Server { base, host, region })
}

/// Whether the url is well formed (`${...}` is filled in at run time).
pub(crate) fn check_url(url: &str) -> Result<(), String> {
    if url.contains("${") {
        return Ok(());
    }
    server(url).map(|_| ())
}

struct Keys {
    id: String,
    secret: String,
    token: Option<String>,
}

fn keys() -> Result<Keys, String> {
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    match (var("AWS_ACCESS_KEY_ID"), var("AWS_SECRET_ACCESS_KEY")) {
        (Some(id), Some(secret)) => Ok(Keys {
            id,
            secret,
            token: var("AWS_SESSION_TOKEN"),
        }),
        _ => Err("set AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY".into()),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn mac(key: &[u8], data: &str) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("any length");
    mac.update(data.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// The headers of a request signed with AWS Signature Version 4.
/// `at` is `YYYYMMDDTHHMMSSZ`.
fn sign(
    server: &Server,
    keys: &Keys,
    target: &str,
    body: &[u8],
    at: &str,
) -> Vec<(&'static str, String)> {
    let mut headers = vec![
        ("content-type", "application/x-amz-json-1.0".to_string()),
        ("host", server.host.clone()),
        ("x-amz-date", at.to_string()),
    ];
    if let Some(token) = &keys.token {
        headers.push(("x-amz-security-token", token.clone()));
    }
    headers.push(("x-amz-target", target.to_string()));
    let names: Vec<&str> = headers.iter().map(|h| h.0).collect();
    let names = names.join(";");
    let canonical: String = headers
        .iter()
        .map(|(n, v)| format!("{n}:{}\n", v.trim()))
        .collect();
    let request = format!(
        "POST\n/\n\n{canonical}\n{names}\n{}",
        hex(&Sha256::digest(body))
    );
    let day = &at[..8];
    let scope = format!("{day}/{}/dynamodb/aws4_request", server.region);
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{at}\n{scope}\n{}",
        hex(&Sha256::digest(request.as_bytes()))
    );
    let mut key = mac(format!("AWS4{}", keys.secret).as_bytes(), day);
    for part in [server.region.as_str(), "dynamodb", "aws4_request"] {
        key = mac(&key, part);
    }
    let signature = hex(&mac(&key, &to_sign));
    headers.push((
        "authorization",
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={signature}",
            keys.id
        ),
    ));
    // `ureq` writes the host itself.
    headers.retain(|h| h.0 != "host");
    headers
}

struct Client {
    server: Server,
    keys: Keys,
}

impl Client {
    fn new(url: &str) -> Result<Client, String> {
        Ok(Client {
            server: server(url)?,
            keys: keys()?,
        })
    }

    fn call(&self, operation: &str, body: &Json) -> Result<Json, String> {
        let target = format!("DynamoDB_20120810.{operation}");
        let body = body.to_string();
        let mut tries = 0;
        loop {
            let at = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
            let mut request = agent()
                .post(&self.server.base)
                .header("User-Agent", USER_AGENT);
            for (name, value) in sign(&self.server, &self.keys, &target, body.as_bytes(), &at) {
                request = request.header(name, value);
            }
            let response = request
                .send(body.as_str())
                .map_err(|e| format!("cannot reach DynamoDB at {}: {e}", self.server.base))?;
            let status = response.status().as_u16();
            let mut reader = response.into_body().into_reader();
            if status == 200 {
                return serde_json::from_reader(BufReader::new(reader))
                    .map_err(|e| format!("the answer from DynamoDB is not readable: {e}"));
            }
            let answer = text_of(&mut reader);
            let busy = status >= 500
                || answer.contains("ThrottlingException")
                || answer.contains("ProvisionedThroughputExceededException")
                || answer.contains("RequestLimitExceeded");
            if busy && tries < TRIES {
                tries += 1;
                wait(tries);
                continue;
            }
            return Err(format!("DynamoDB {operation} failed ({status}): {answer}"));
        }
    }
}

fn wait(tries: u32) {
    std::thread::sleep(Duration::from_millis(50 << tries.min(8)));
}

/// An attribute as a JSON value of its own (lists and maps keep their shape).
fn plain(attribute: &Json) -> Result<Json, String> {
    let unknown = || format!("an attribute this cannot read: {attribute}");
    let (kind, v) = attribute
        .as_object()
        .and_then(|o| o.iter().next())
        .ok_or_else(unknown)?;
    let number = |v: &Json| {
        v.as_str()
            .and_then(|s| s.parse::<serde_json::Number>().ok())
            .map(Json::Number)
            .ok_or_else(unknown)
    };
    let items = || v.as_array().ok_or_else(unknown);
    Ok(match kind.as_str() {
        "S" | "BOOL" => v.clone(),
        "N" => number(v)?,
        "B" => Json::String(binary(v)?),
        "NULL" => Json::Null,
        "SS" => v.clone(),
        "NS" => Json::Array(items()?.iter().map(number).collect::<Result<_, _>>()?),
        "BS" => Json::Array(
            items()?
                .iter()
                .map(|x| binary(x).map(Json::String))
                .collect::<Result<_, _>>()?,
        ),
        "L" => Json::Array(items()?.iter().map(plain).collect::<Result<_, _>>()?),
        "M" => Json::Object(
            v.as_object()
                .ok_or_else(unknown)?
                .iter()
                .map(|(k, x)| Ok((k.clone(), plain(x)?)))
                .collect::<Result<_, String>>()?,
        ),
        _ => return Err(unknown()),
    })
}

/// Bytes come as base64 and are shown as hex, as elsewhere.
fn binary(v: &Json) -> Result<String, String> {
    v.as_str()
        .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
        .map(|b| hex(&b))
        .ok_or_else(|| "a binary value that is not base64".into())
}

/// What the values of one attribute are, over the whole table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Int,
    Bool,
    Text,
}

fn kind_of(attribute: &Json) -> Option<Kind> {
    if attribute.get("NULL").is_some() {
        return None;
    }
    Some(if attribute.get("BOOL").is_some() {
        Kind::Bool
    } else if attribute["N"]
        .as_str()
        .is_some_and(|n| n.parse::<i64>().is_ok())
    {
        Kind::Int
    } else {
        Kind::Text
    })
}

fn value(kind: Kind, attribute: &Json) -> Result<Value, String> {
    Ok(match plain(attribute)? {
        Json::Null => Value::Null,
        Json::Bool(b) if kind == Kind::Bool => Value::Bool(b),
        Json::Number(n) if kind == Kind::Int => Value::Int(
            n.as_i64()
                .ok_or_else(|| format!("{n} is not a whole number"))?,
        ),
        Json::String(s) => Value::Text(s),
        // Other numbers keep every digit as text.
        v => Value::Text(v.to_string()),
    })
}

/// The whole table is read into a temporary file first: DynamoDB does not
/// say what attributes items have, and every one must become a column.
pub(crate) struct Source {
    schema: Schema,
    kinds: Vec<Kind>,
    items: std::io::Lines<BufReader<File>>,
    n: u64,
}

impl Source {
    pub(crate) fn open(o: &DynamoOptions) -> Result<Source, String> {
        let client = Client::new(&o.url)?;
        let table = o.table.as_deref().ok_or("`table` is missing")?;
        let description =
            client.call("DescribeTable", &serde_json::json!({ "TableName": table }))?;
        let keys: Vec<String> = description["Table"]["KeySchema"]
            .as_array()
            .ok_or("DynamoDB did not describe the table")?
            .iter()
            .filter_map(|k| k["AttributeName"].as_str().map(str::to_string))
            .collect();
        let temp = |e: std::io::Error| format!("cannot write the temporary file: {e}");
        let mut file = BufWriter::new(tempfile::tempfile().map_err(temp)?);
        let mut kinds: BTreeMap<String, Option<Kind>> = BTreeMap::new();
        let mut from = None;
        loop {
            let mut request = serde_json::json!({ "TableName": table, "ConsistentRead": true });
            if let Some(key) = from.take() {
                request["ExclusiveStartKey"] = key;
            }
            let mut answer = client.call("Scan", &request)?;
            for item in answer["Items"]
                .as_array()
                .ok_or("DynamoDB answered without items")?
            {
                for (name, attribute) in item.as_object().ok_or("an item that is not a map")? {
                    let kind = kinds.entry(name.clone()).or_insert(None);
                    if let Some(new) = kind_of(attribute) {
                        *kind = Some(match *kind {
                            Some(old) if old != new => Kind::Text,
                            _ => new,
                        });
                    }
                }
                writeln!(file, "{item}").map_err(temp)?;
            }
            match answer["LastEvaluatedKey"].take() {
                Json::Null => break,
                key => from = Some(key),
            }
        }
        let mut file = file.into_inner().map_err(|e| temp(e.into_error()))?;
        file.rewind().map_err(temp)?;
        // The key first, then the others by name.
        let others: Vec<String> = kinds
            .keys()
            .filter(|n| !keys.contains(n))
            .cloned()
            .collect();
        let mut fields = Vec::new();
        let mut types = Vec::new();
        for name in keys.into_iter().chain(others) {
            let kind = kinds.get(&name).copied().flatten().unwrap_or(Kind::Text);
            fields.push(Field::new(
                name,
                match kind {
                    Kind::Int => DataType::Integer,
                    Kind::Bool => DataType::Boolean,
                    Kind::Text => DataType::String,
                },
            ));
            types.push(kind);
        }
        Ok(Source {
            schema: Schema::new(fields),
            kinds: types,
            items: BufReader::new(file).lines(),
            n: 0,
        })
    }

    fn item(&self, line: &str) -> Result<Vec<Value>, String> {
        let item: Map<String, Json> =
            serde_json::from_str(line).map_err(|_| "a damaged temporary file")?;
        self.schema
            .fields
            .iter()
            .zip(&self.kinds)
            .map(|(f, k)| {
                item.get(&f.name)
                    .map_or(Ok(Value::Null), |a| value(*k, a))
                    .map_err(|e| format!("column `{}`: {e}", f.name))
            })
            .collect()
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let row = self.n + 1;
        let fail = |e: String| DataError::new(Location::default(), format!("row {row}: {e}"));
        let Some(line) = self.items.next() else {
            return Ok(None);
        };
        let line = line.map_err(|e| fail(e.to_string()))?;
        let values = self.item(&line).map_err(fail)?;
        self.n = row;
        Ok(Some(Item::Row(Row { row, values })))
    }

    fn name(&self) -> String {
        "DynamoDB".into()
    }
}

/// A column as it is written.
#[derive(Debug, Clone)]
struct Column {
    name: String,
    /// `N`, `S`, `B` or `BOOL`.
    kind: &'static str,
    key: bool,
}

/// The number as DynamoDB takes it: up to 38 significant digits.
fn number(text: &str) -> Option<String> {
    let plain = text.strip_prefix('+').unwrap_or(text);
    Value::decimal(plain)?;
    let digits: String = plain.chars().filter(char::is_ascii_digit).collect();
    let significant = digits.trim_start_matches('0').trim_end_matches('0');
    (significant.len() <= 38).then(|| plain.to_string())
}

/// The item of a row; absent and empty values are left out.
fn item(columns: &[Column], values: &[Value]) -> Result<Map<String, Json>, String> {
    let mut item = Map::new();
    for (column, v) in columns.iter().zip(values) {
        let text = match v {
            Value::Null => None,
            v => Some(v.to_string()),
        };
        let fail = |what: &str| format!("column `{}`: {what}", column.name);
        let Some(text) = text.filter(|t| column.kind == "S" || !t.trim().is_empty()) else {
            if column.key {
                return Err(fail("the key has no value"));
            }
            continue;
        };
        let attribute = match column.kind {
            "N" => Json::String(number(text.trim()).ok_or_else(|| {
                fail(&format!(
                    "`{text}` is not a number of at most 38 significant digits"
                ))
            })?),
            "BOOL" => match text.trim().to_ascii_lowercase().as_str() {
                "true" => Json::Bool(true),
                "false" => Json::Bool(false),
                _ => return Err(fail(&format!("`{text}` is not true or false"))),
            },
            "B" => {
                if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(fail(&format!("`{text}` is not hexadecimal")));
                }
                let bytes = (0..text.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&text[i..i + 2], 16))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| fail("not hexadecimal"))?;
                Json::String(base64::engine::general_purpose::STANDARD.encode(bytes))
            }
            _ => Json::String(text),
        };
        let mut typed = Map::new();
        typed.insert(column.kind.to_string(), attribute);
        item.insert(column.name.clone(), Json::Object(typed));
    }
    Ok(item)
}

/// Keeps the items until the run succeeds, then writes them.
pub(crate) struct Output {
    step: String,
    options: DynamoOptions,
    columns: Vec<Column>,
    client: Option<Client>,
    spool: Option<BufWriter<File>>,
    rows: u64,
}

impl Output {
    pub(crate) fn new(step: &str, options: DynamoOptions) -> Output {
        Output {
            step: step.to_string(),
            options,
            columns: Vec::new(),
            client: None,
            spool: None,
            rows: 0,
        }
    }

    fn error(&self, row: u64, m: impl std::fmt::Display) -> DataError {
        let at = if row > 0 {
            format!("row {row}: ")
        } else {
            String::new()
        };
        DataError::new(
            Location::default(),
            format!("step `{}`: {at}{m}", self.step),
        )
    }

    fn open(&mut self, input: &Schema) -> Result<(), String> {
        let client = Client::new(&self.options.url)?;
        let table = self.options.table.as_deref().ok_or("`table` is missing")?;
        let description =
            client.call("DescribeTable", &serde_json::json!({ "TableName": table }))?;
        let list = |name: &str| description["Table"][name].as_array().cloned();
        let keys: Vec<String> = list("KeySchema")
            .ok_or("DynamoDB did not describe the table")?
            .iter()
            .filter_map(|k| k["AttributeName"].as_str().map(str::to_string))
            .collect();
        let declared = list("AttributeDefinitions").unwrap_or_default();
        if let Some(missing) = keys
            .iter()
            .find(|k| !input.names().any(|n| n == k.as_str()))
        {
            return Err(format!(
                "the rows have no column `{missing}`, a key of table {table}; they have: {}",
                input.names().collect::<Vec<_>>().join(", ")
            ));
        }
        self.columns = input
            .fields
            .iter()
            .map(|f| {
                let key = keys.contains(&f.name);
                let of_key = declared
                    .iter()
                    .find(|d| key && d["AttributeName"] == f.name.as_str())
                    .and_then(|d| d["AttributeType"].as_str());
                let kind = match (of_key, f.ty) {
                    (Some("N"), _) => "N",
                    (Some("B"), _) => "B",
                    (Some(_), _) => "S",
                    (None, DataType::Integer | DataType::Decimal { .. } | DataType::Float) => "N",
                    (None, DataType::Boolean) => "BOOL",
                    (None, DataType::String | DataType::Date | DataType::Timestamp) => "S",
                };
                Column {
                    name: f.name.clone(),
                    kind,
                    key,
                }
            })
            .collect();
        self.client = Some(client);
        self.spool =
            Some(BufWriter::new(tempfile::tempfile().map_err(|e| {
                format!("cannot create a temporary file: {e}")
            })?));
        Ok(())
    }

    fn keep(&mut self, row: &Row) -> Result<(), String> {
        let item = item(&self.columns, &row.values)?;
        let spool = self.spool.as_mut().ok_or("the table was not opened")?;
        writeln!(spool, "{}", Json::Object(item))
            .map_err(|e| format!("cannot write the temporary file: {e}"))?;
        self.rows += 1;
        Ok(())
    }

    pub(crate) fn begin(&mut self, input: &Schema) -> Result<(), DataError> {
        self.open(input).map_err(|e| self.error(0, e))
    }

    pub(crate) fn write(&mut self, row: &Row) -> Result<(), DataError> {
        self.keep(row).map_err(|e| self.error(row.row, e))
    }

    pub(crate) fn pending(&mut self) -> Option<Box<dyn Commit + Send>> {
        let client = self.client.take()?;
        let spool = self.spool.take()?;
        (self.rows > 0).then(|| {
            Box::new(Put {
                step: self.step.clone(),
                client,
                table: self.options.table.clone().unwrap_or_default(),
                keys: self
                    .columns
                    .iter()
                    .filter(|c| c.key)
                    .map(|c| c.name.clone())
                    .collect(),
                spool,
                rows: self.rows,
            }) as Box<dyn Commit + Send>
        })
    }
}

struct Put {
    step: String,
    client: Client,
    table: String,
    keys: BTreeSet<String>,
    spool: BufWriter<File>,
    rows: u64,
}

/// Sends the items, again for those the service did not take.
fn put(client: &Client, table: &str, items: &mut Vec<Json>) -> Result<(), String> {
    let mut requests: Vec<Json> = items
        .drain(..)
        .map(|i| serde_json::json!({ "PutRequest": { "Item": i } }))
        .collect();
    let mut tries = 0;
    loop {
        let mut tables = Map::new();
        tables.insert(table.to_string(), Json::Array(requests));
        let mut answer = client.call(
            "BatchWriteItem",
            &serde_json::json!({ "RequestItems": tables }),
        )?;
        requests = match answer["UnprocessedItems"][table].take() {
            Json::Array(left) if !left.is_empty() => left,
            _ => return Ok(()),
        };
        tries += 1;
        if tries > TRIES {
            return Err(format!(
                "DynamoDB did not take {} items after {TRIES} tries; the table may need more write capacity",
                requests.len()
            ));
        }
        wait(tries);
    }
}

impl Put {
    /// `written` counts the rows of the batches DynamoDB confirmed.
    fn send(&self, file: File, written: &mut u64) -> Result<(), String> {
        let temp = |e: std::io::Error| format!("cannot read the temporary file: {e}");
        let mut batch = Vec::with_capacity(BATCH);
        // One batch may not name a key twice; the later row must win.
        let mut seen = HashSet::new();
        for line in BufReader::new(file).lines() {
            let item: Json = serde_json::from_str(&line.map_err(temp)?)
                .map_err(|_| "a damaged temporary file")?;
            let key: String = self.keys.iter().map(|k| format!("{}\n", item[k])).collect();
            if batch.len() == BATCH || seen.contains(&key) {
                let n = batch.len() as u64;
                put(&self.client, &self.table, &mut batch)?;
                *written += n;
                seen.clear();
            }
            seen.insert(key);
            batch.push(item);
        }
        if !batch.is_empty() {
            let n = batch.len() as u64;
            put(&self.client, &self.table, &mut batch)?;
            *written += n;
        }
        Ok(())
    }
}

impl Commit for Put {
    fn commit(mut self: Box<Self>) -> Result<(), String> {
        let step = self.step.clone();
        let rows = self.rows;
        let spool = std::mem::replace(
            &mut self.spool,
            BufWriter::new(
                tempfile::tempfile()
                    .map_err(|e| format!("step `{step}`: cannot create a temporary file: {e}"))?,
            ),
        );
        let mut file = spool
            .into_inner()
            .map_err(|e| format!("step `{step}`: cannot write the temporary file: {e}"))?;
        file.rewind()
            .map_err(|e| format!("step `{step}`: cannot read the temporary file: {e}"))?;
        let mut written = 0;
        self.send(file, &mut written).map_err(|e| {
            format!(
                "step `{step}`: {e}. At least {written} of {rows} rows were written; running again writes them again by primary key"
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The signatures botocore gives for the same request.
    #[test]
    fn signs_as_the_aws_sdk_does() {
        let server = server("dynamodb+http://localhost:8000").unwrap();
        let server = Server {
            region: "ap-northeast-1".into(),
            ..server
        };
        for (token, signature) in [
            (
                None,
                "d6fb9fb197d177d2a2fcc861c2a1ee714dd879de9feb00e5ccd1187594955a00",
            ),
            (
                Some("TOKEN".to_string()),
                "d888768537aa11bc7f4c708131d324d2304cb60ff5fcecb5c5f8a94dcdb07798",
            ),
        ] {
            let keys = Keys {
                id: "AKIDEXAMPLE".into(),
                secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
                token,
            };
            let headers = sign(
                &server,
                &keys,
                "DynamoDB_20120810.Scan",
                br#"{"TableName":"t"}"#,
                "20261227T010203Z",
            );
            let authorization = &headers.last().unwrap().1;
            assert!(authorization.ends_with(signature), "{authorization}");
        }
    }

    #[test]
    fn numbers_beyond_38_digits_are_refused() {
        assert!(number(&"9".repeat(38)).is_some());
        assert!(number(&"9".repeat(39)).is_none());
        assert_eq!(number("-0.5").unwrap(), "-0.5");
        assert!(number("1e3").is_none());
    }
}
