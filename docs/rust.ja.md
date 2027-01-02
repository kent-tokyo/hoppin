# Rust から使う

[English](rust.md) | 日本語

`hoppin` クレートは、コマンドラインツールであると同時にライブラリでもあります。ライブラリでは、`hoppin run` と同じ定義ファイルの実行と、その中で使っている読み込み機能を利用できます。

## 依存に追加する

```toml
[dependencies]
hoppin = { version = "0.8", default-features = false, features = ["pipeline"] }
```

`default-features = false` を付けないと、Web UI など、コマンドだけが使うものもビルドに入ります。`cargo install hoppin` は既定の feature を使います。

| Feature | モジュール |
| --- | --- |
| `pipeline` | `hoppin::pipeline`、`hoppin::workflow` |
| `csv` | `hoppin::csv` |
| `excel` | `hoppin::excel` |
| `db` | `hoppin::db` |
| `hop`（`pipeline` を含む） | `hoppin::hop` |
| `full` | 上のすべて |
| `ldap`、`mongodb` | パイプラインにこのコネクタを追加 |

`hoppin::data`（値、列、行）は常に使えます。`pipeline` には、定義に書けるすべての読み込み機能とコネクタが入るため、`csv` や `excel` だけの場合よりかなり大きくなります。`csv` と `excel` は、依存ライブラリーを含めて pure Rust です。`pipeline`、`db`、`hop` のビルドには C コンパイラが必要です（[pure Rust の範囲](native-code.ja.md)）。

## パイプラインを実行する

```rust
use hoppin::pipeline::{Pipeline, RunOptions};

let pipeline = Pipeline::open("sales.hoppin.toml")?;
let report = pipeline.run(&RunOptions::new().param("YM", "202611"))?;
if report.rows_rejected > 0 {
    for r in &report.rejects {
        eprintln!("{}: {}", r.location, r.reason);
    }
}
```

- 拒否された行があっても、実行は失敗になりません。`rows_rejected` を確認するか、`RunOptions::fail_on_rejected(true)` を指定してください。指定すると、その場合は何も書き込みません。
- `Pipeline::collect("ステップ名", &options)` は、出力ステップの行を書き込まずに返します。ほかの出力ステップは書き込みます。
- `Pipeline::check` は入力を開き、各ステップの列を返します。
- `Pipeline::parse` は文字列から定義を読みます。増分読み込みはチェックポイントを定義ファイルの隣に保存するため、`Pipeline::open` が必要です。
- 実行が終わるまで呼び出し元は待ちます。非同期のコードからは `tokio::task::spawn_blocking` の中で呼んでください。

定義の書き方は[パイプライン定義](pipelines.ja.md)を参照してください。[ワークフロー](workflows.ja.md)は `hoppin::workflow::Workflow` で同じように実行できます。結果の `succeeded` を確認してください。

## Apache Hop から取り込む

```rust
let imported = hoppin::hop::import("sales.hpl", &[])?;
std::fs::write("sales.hoppin.toml", imported.definition.to_toml())?;
```

動作が変わる点は `imported.notes` に入ります。プロジェクト全体の状況は `hoppin::hop::analyze` で調べられます。

## 互換性

[互換性とバージョンアップ](compatibility.ja.md)を参照してください。`hoppin` を構成する `hoppin-*` クレートは、`hoppin` が必要とするため公開しています。その API はマイナーリリースで変わることがあります。
