# KNIME からの乗り換え

[English](knime.md) | 日本語

ワークフローのフォルダー（`workflow.knime` があるもの）か、`.knwf` エクスポートを指定します。

```sh
hoppin knime analyze ./knime-workspace
hoppin knime import ./MyWorkflow           # MyWorkflow/workflow.hoppin.toml を作成
hoppin run ./MyWorkflow/workflow.hoppin.toml
```

`.knwf` の中に保存されたファイルを読むワークフローは、展開してからフォルダーを取り込んでください。既存ファイルは上書きしません。

## 変換できるもの

| KNIME | Hoppin |
|---|---|
| CSV Reader、Excel Reader、Table Creator | `csv-input`、`excel-input`、`data-grid` |
| CSV Writer、Excel Writer | `csv-output`、`excel-output` |
| Column Filter、Row Filter、Column Renamer、Constant Value Column | `select` / `remove`、`filter`、`rename`、`calc` |
| GroupBy、Joiner、Sorter、Concatenate、Duplicate Row Filter | `group-by`、`join`、`sort`、`append`、`unique` |
| Math Formula（四則演算、比較、`if`、`abs`、`mod`、`pow`、`round`、`floor`、`ceil`）、String Manipulation（`upperCase`、`lowerCase`、`strip`、`join`、`replace`、`substr`） | `calc` |
| Rule Engine、Rule-based Row Filter、Column Resorter、Number To String、String To Number | `calc`、`filter`、`select`、`cast` |
| メタノードとコンポーネント内のノード | 上記と同じ |
| Table View、どこにもつながらない結果 | `log` |

フロー変数、ループ、データベース、Python、R、Java、分析系（学習、予測、グラフ）のノードは未対応です。名前を示して、何も書き出しません。KNIME の分析機能は Hoppin の対象外です。

## 結果の確認

KNIME の行 ID は引き継ぎません。取り込んだファイル先頭の `#` メモを読み、KNIME と[出力を比較](migration.ja.md#出力の比較)してください。
