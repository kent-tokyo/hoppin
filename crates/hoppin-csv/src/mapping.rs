//! Proposing which column of a source file goes to which column of a target,
//! from names, inferred types and the shape of the first values. A proposal
//! only: nothing is renamed or loaded. Accepted pairs can be kept in a
//! history file and are proposed first the next time.

use std::collections::{BTreeMap, HashSet};
use std::io::{self, Write};
use std::path::Path;

use hoppin_encoding::normalize::normalize_width;
use serde::{Deserialize, Serialize};

use crate::infer::{ColumnInference, ColumnStats, ColumnType};
use crate::{CsvOptions, CsvReader, Row};

const SAMPLE_ROWS: usize = 1000;
/// Below this score, or this close to the runner-up, a person should check.
const SURE: f64 = 0.75;
const MARGIN: f64 = 0.10;
/// Below this, no column is proposed.
const FLOOR: f64 = 0.35;

/// Words that mean the same in column names, in Japanese, English and
/// Chinese. Each group's first word stands for all of them.
const SYNONYMS: &[&[&str]] = &[
    &["customer", "client", "顧客", "得意先", "客户"],
    &["product", "item", "goods", "商品", "品目", "产品"],
    &[
        "id",
        "code",
        "no",
        "number",
        "cd",
        "番号",
        "コード",
        "编号",
        "代码",
    ],
    &["name", "名称", "名前", "氏名", "名"],
    &["sales", "sale", "売上", "销售"],
    &["amount", "amt", "total", "金額", "金额"],
    &["quantity", "qty", "数量"],
    &["price", "単価", "单价", "価格", "价格"],
    &["date", "day", "日", "日付", "年月日", "日期"],
    &["created", "registered", "登録", "作成", "创建", "登记"],
    &["updated", "modified", "更新"],
    &["category", "type", "class", "区分", "分類", "类别"],
    &["store", "shop", "branch", "店舗", "支店", "门店"],
    &["department", "dept", "部門", "部署", "部门"],
    &["address", "住所", "地址"],
    &["phone", "tel", "電話", "电话"],
    &["note", "remarks", "memo", "comment", "備考", "备注"],
];

/// One source column and the target proposed for it.
#[derive(Debug, Clone, Serialize)]
pub struct Proposal {
    pub source: String,
    pub target: Option<String>,
    /// 0 to 1. A ranking score, not a probability.
    pub score: f64,
    /// Whether a person should check it.
    pub review: bool,
    /// The next best targets.
    pub others: Vec<(String, f64)>,
    /// Taken from the history of accepted pairs.
    pub remembered: bool,
}

/// Accepted pairs: a source column name, compared without regard to case or
/// character width, and the target column name it goes to.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct History {
    version: u32,
    columns: BTreeMap<String, String>,
}

fn key(name: &str) -> String {
    normalize_width(name).trim().to_lowercase()
}

impl History {
    /// Reads a history file. A file that does not exist is an empty history.
    pub fn load(path: &Path) -> io::Result<History> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(History::default()),
            Err(e) => return Err(e),
        };
        let invalid = |e: String| io::Error::new(io::ErrorKind::InvalidData, e);
        let history: History = serde_json::from_str(&text).map_err(|e| invalid(e.to_string()))?;
        if history.version != 1 {
            return Err(invalid(format!(
                "history version {} is not supported",
                history.version
            )));
        }
        Ok(history)
    }

    pub fn write(&self, out: &mut dyn Write) -> io::Result<()> {
        let file = History {
            version: 1,
            columns: self.columns.clone(),
        };
        serde_json::to_writer_pretty(&mut *out, &file)?;
        out.write_all(b"\n")
    }

    pub fn remember(&mut self, source: &str, target: &str) {
        self.columns.insert(key(source), target.to_string());
    }

    fn get(&self, source: &str) -> Option<&str> {
        self.columns.get(&key(source)).map(String::as_str)
    }
}

struct Column {
    stats: ColumnStats,
    words: Vec<String>,
    distinct: f64,
    digits: f64,
}

/// The words of a name, each replaced by its synonym group's first word.
fn words(name: &str) -> Vec<String> {
    let name = normalize_width(name);
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut lower = false;
    for c in name.chars() {
        let camel = lower && c.is_uppercase();
        if (!c.is_alphanumeric() || camel) && !part.is_empty() {
            parts.push(std::mem::take(&mut part));
        }
        lower = c.is_lowercase();
        if c.is_alphanumeric() {
            part.extend(c.to_lowercase());
        }
    }
    parts.push(part);
    let mut out = Vec::new();
    for part in parts {
        split_known(&part, &mut out);
    }
    out
}

/// Splits `顧客番号` into the dictionary words it is made of.
fn split_known(part: &str, out: &mut Vec<String>) {
    let mut rest = part;
    let mut unknown = String::new();
    while !rest.is_empty() {
        let found = SYNONYMS
            .iter()
            .flat_map(|g| g.iter().map(move |w| (g[0], *w)))
            .filter(|(_, w)| {
                rest.starts_with(w)
                    // English words only as a whole.
                    && (!w.is_ascii() || rest.len() == w.len() && unknown.is_empty())
            })
            .max_by_key(|(_, w)| w.len());
        match found {
            Some((group, word)) => {
                if !unknown.is_empty() {
                    out.push(std::mem::take(&mut unknown));
                }
                out.push(group.to_string());
                rest = &rest[word.len()..];
            }
            None => {
                let c = rest.chars().next().unwrap_or_default();
                unknown.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    if !unknown.is_empty() {
        out.push(unknown);
    }
}

/// Dice coefficient of two-character pieces.
fn bigrams(a: &str, b: &str) -> f64 {
    let pieces = |s: &str| {
        let c: Vec<char> = s.chars().collect();
        c.windows(2).map(|w| (w[0], w[1])).collect::<HashSet<_>>()
    };
    let (a, b) = (pieces(a), pieces(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    2.0 * a.intersection(&b).count() as f64 / (a.len() + b.len()) as f64
}

fn name_score(a: &[String], b: &[String]) -> f64 {
    let (x, y): (HashSet<&String>, HashSet<&String>) = (a.iter().collect(), b.iter().collect());
    let shared = x.intersection(&y).count();
    let words = 2.0 * shared as f64 / (x.len() + y.len()).max(1) as f64;
    words.max(bigrams(&a.concat(), &b.concat()))
}

fn type_score(a: ColumnType, b: ColumnType) -> f64 {
    use ColumnType::{Date, Decimal, Integer, String, Timestamp};
    match (a, b) {
        _ if a == b => 1.0,
        (Integer, Decimal) | (Date, Timestamp) => 0.8,
        (Decimal, Integer) | (Timestamp, Date) => 0.4,
        (_, String) => 0.3,
        _ => 0.0,
    }
}

fn shape_score(a: &Column, b: &Column) -> f64 {
    let close = |x: f64, y: f64| 1.0 - (x - y).abs();
    let length = {
        let (x, y) = (a.stats.max_chars as f64, b.stats.max_chars as f64);
        if x.max(y) == 0.0 {
            1.0
        } else {
            x.min(y) / x.max(y)
        }
    };
    (close(a.distinct, b.distinct) + close(a.digits, b.digits) + length) / 3.0
}

fn score(a: &Column, b: &Column) -> f64 {
    let name = name_score(&a.words, &b.words);
    let values = if a.stats.values > a.stats.nulls && b.stats.values > b.stats.nulls {
        Some(0.55 * type_score(a.stats.ty, b.stats.ty) + 0.45 * shape_score(a, b))
    } else {
        // A target with only a header: the name is all there is.
        None
    };
    values.map_or(name, |v| 0.65 * name + 0.35 * v)
}

fn columns(path: &Path, options: &CsvOptions) -> io::Result<Vec<Column>> {
    let mut reader = CsvReader::open(path, options.clone())?;
    let headers = reader.headers().to_vec();
    let mut inference = ColumnInference::new(&headers);
    let mut seen = vec![HashSet::new(); headers.len()];
    let mut chars = vec![(0u64, 0u64); headers.len()];
    let mut read = 0;
    while read < SAMPLE_ROWS {
        let Some(row) = reader.next() else { break };
        let Row::Good(r) = row? else { continue };
        read += 1;
        inference.add(&r.fields, options);
        for ((seen, n), v) in seen.iter_mut().zip(&mut chars).zip(r.fields) {
            if !options.is_null(&v) {
                n.0 += v.chars().filter(char::is_ascii_digit).count() as u64;
                n.1 += v.chars().count() as u64;
                seen.insert(v);
            }
        }
    }
    Ok(inference
        .columns()
        .iter()
        .zip(seen)
        .zip(chars)
        .map(|((stats, seen), (digits, all))| Column {
            words: words(&stats.name),
            distinct: seen.len() as f64 / (stats.values - stats.nulls).max(1) as f64,
            digits: digits as f64 / all.max(1) as f64,
            stats: stats.clone(),
        })
        .collect())
}

/// Proposes a target column for each source column, each target at most once.
/// `target` may be a sample of the destination table or only its header.
pub fn propose(
    source: &Path,
    target: &Path,
    options: &CsvOptions,
    history: &History,
) -> io::Result<Vec<Proposal>> {
    // A file with only a header line is a list of names.
    let mut target_options = options.clone();
    target_options.header = crate::HeaderMode::Yes;
    let from = columns(source, options)?;
    let to = columns(target, &target_options)?;
    Ok(assign(&from, &to, history))
}

fn assign(from: &[Column], to: &[Column], history: &History) -> Vec<Proposal> {
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    let mut ranked = Vec::new();
    for (i, a) in from.iter().enumerate() {
        let mut row: Vec<(f64, usize)> = to
            .iter()
            .enumerate()
            .map(|(j, b)| (score(a, b), j))
            .collect();
        pairs.extend(row.iter().map(|&(s, j)| (s, i, j)));
        row.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
        ranked.push(row);
    }
    pairs.sort_by(|x, y| y.0.total_cmp(&x.0).then((x.1, x.2).cmp(&(y.1, y.2))));
    let mut chosen = vec![None; from.len()];
    let mut used = HashSet::new();
    // Accepted pairs first, where the target still has that column.
    let mut remembered = vec![false; from.len()];
    for (i, a) in from.iter().enumerate() {
        let found = history
            .get(&a.stats.name)
            .and_then(|name| to.iter().position(|b| b.stats.name == name));
        if let Some(j) = found
            && used.insert(j)
        {
            chosen[i] = Some((j, 1.0));
            remembered[i] = true;
        }
    }
    for (s, i, j) in pairs {
        if s >= FLOOR && chosen[i].is_none() && used.insert(j) {
            chosen[i] = Some((j, s));
        }
    }
    let round = |v: f64| (v * 100.0).round() / 100.0;
    from.iter()
        .zip(chosen)
        .zip(ranked)
        .zip(remembered)
        .map(|(((a, chosen), ranked), remembered)| {
            let rest = |skip: Option<usize>| {
                ranked
                    .iter()
                    .filter(move |(_, j)| Some(*j) != skip)
                    .copied()
            };
            let next = rest(chosen.map(|c| c.0)).next().map_or(0.0, |n| n.0);
            let (target, s) =
                chosen.map_or((None, 0.0), |(j, s)| (Some(to[j].stats.name.clone()), s));
            Proposal {
                source: a.stats.name.clone(),
                review: !remembered && (target.is_none() || s < SURE || s - next < MARGIN),
                target,
                score: round(s),
                others: rest(chosen.map(|c| c.0))
                    .filter(|(s, _)| *s >= FLOOR)
                    .take(2)
                    .map(|(s, j)| (to[j].stats.name.clone(), round(s)))
                    .collect(),
                remembered,
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "../tests/unit/mapping_tests.rs"]
mod tests;
