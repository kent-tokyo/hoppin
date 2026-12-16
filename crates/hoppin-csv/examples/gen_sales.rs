//! Generates a CJK sales CSV for benchmarks.
//!
//! cargo run --release -p hoppin-csv --example gen_sales -- ROWS ENCODING OUT
//! e.g. `... -- 1000000 cp932 /tmp/sales_1m.cp932.csv`

use std::fs::File;
use std::io::{BufWriter, Write};

use hoppin_encoding::{TextEncoding, encode_strict};

const STORES: [&str; 8] = [
    "東京本店",
    "大阪梅田店",
    "名古屋店",
    "札幌店",
    "福岡天神店",
    "横浜店",
    "神戸店",
    "仙台店",
];
const ITEMS: [&str; 8] = [
    "ソース表示能力テスト",
    "ｶﾞｲﾄﾞﾌﾞｯｸ",
    "髙島屋コラボノート",
    "カレー, 中辛",
    "おにぎり（鮭）",
    "緑茶 500ml",
    "㈱山﨑商事 特選品",
    "①初回特典付き",
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rows: u64 = args
        .first()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1_000_000);
    let enc: TextEncoding = args.get(1).map_or("cp932", String::as_str).parse().unwrap();
    let out = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| format!("sales_{rows}.{enc}.csv"));
    let mut w = BufWriter::new(File::create(&out).unwrap());
    w.write_all(enc.bom()).unwrap();
    let mut chunk = String::from("伝票番号,売上日,店舗,商品名,数量,単価,金額,備考\n");
    let mut state: u64 = 42;
    for i in 0..rows {
        // xorshift: deterministic, no dependency.
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let qty = state % 20 + 1;
        let price = (state >> 8) % 5000 + 100;
        let day = (i % 30) + 1;
        let item = ITEMS[(state >> 16) as usize % ITEMS.len()];
        let quoted = if item.contains(',') {
            format!("\"{item}\"")
        } else {
            item.to_string()
        };
        chunk.push_str(&format!(
            "A-{i:08},2026/11/{day:02},{},{quoted},{qty},{price},{},備考{}\n",
            STORES[(state >> 24) as usize % STORES.len()],
            qty * price,
            i % 100
        ));
        if chunk.len() > 1 << 20 {
            let bytes = encode_strict(&chunk, enc).unwrap();
            w.write_all(&bytes[enc.bom().len()..]).unwrap();
            chunk.clear();
        }
    }
    let bytes = encode_strict(&chunk, enc).unwrap();
    w.write_all(&bytes[enc.bom().len()..]).unwrap();
    w.flush().unwrap();
    eprintln!("wrote {rows} rows to {out}");
}
