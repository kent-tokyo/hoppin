# Pentaho の変換を Hoppin に移す

[English](pentaho-migration-tutorial.md) | 日本語

[`examples/pentaho-migration`](../examples/pentaho-migration/README.ja.md) の小さな変換を移し、そのあと自分のファイルで行うことを説明します。必要なのは Hoppin だけです。比較用の出力が欲しい場合は Pentaho でも実行します。

## 1. 変換する前に確認する

```sh
hoppin kettle analyze sales_report.ktr
```

`importable_with_notes` は、変換できるものの確認が必要な点がある、という意味です。フォルダーごと指定することもできます。`hoppin kettle analyze --json ./project` は、何も書かずにすべての `.ktr` と `.kjb`、子への参照を一覧にします。

## 2. 取り込んで注意を読む

```sh
hoppin kettle import sales_report.ktr
```

元のファイルと同じ場所に `sales_report.hoppin.toml` ができます。先頭の注意に、動きが違う可能性がある箇所が書かれます。この例では、CSV の読み取り（NULL、不正な行）とフィルターの比較です。`${Internal.Transformation.Filename.Directory}` は、定義ファイルのフォルダーを表す `${HOPPIN_DIR}` になります。

## 3. 実行して比べる

```sh
hoppin run sales_report.hoppin.toml
hoppin compare-csv pentaho-output.csv out/sales_report.csv
```

両方が同じ場所に書くため、先に Pentaho を同じ入力で実行して出力を別名で保存します。`compare-csv` は一致で `0`、差分ありで `2` を返します。

## 自分のプロジェクトで

1. まずファイルだけを書く変換から、テスト用にコピーして始めます。
2. 対応するものがないステップや設定があると、取り込みは止まります。`hoppin kettle import --draft file.ktr` は、変換できる部分を `file.draft.toml` に書きます。残りは手で書きます。
3. データベース接続は引き継ぎません。実行時に `HOPPIN_DB_URL` やパラメーターで URL を渡し、テスト用のテーブルで確認します。
4. ジョブ（`.kjb`）は、子の変換を移してから移します。

変換できるものは [Pentaho の取り込み](pentaho.ja.md)、Pentaho 本体と比較した内容は[移行（英語版と同じ節）](migration.ja.md)を参照してください。
