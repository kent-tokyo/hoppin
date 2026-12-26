# 他の ETL ツールからの乗り換え

[English](migration.md) | 日本語

まず手元のファイルをまとめて調べます。

```sh
hoppin migrate ./project
hoppin migrate --json ./project > report.json
```

Apache Hop（`.hpl`、`.hwf`）、Pentaho（`.ktr`、`.kjb`）、Talend（`.item`）、KNIME（`workflow.knime`、`.knwf`）のファイルを探して試しに変換します。ファイルは書きません。`report.json` は `hoppin serve` の移行診断画面で開くと絞り込めます。

| 現在のツール | ガイド | 現時点で変換できる割合 |
|---|---|---|
| Apache Hop | [Apache Hop からの移行](hop-migration.ja.md) | [互換性レポート](hop-compat-report.ja.md)を参照 |
| Pentaho Data Integration | [Pentaho](pentaho.ja.md) | Pentaho ソースのサンプル 406 本中 150 本 |
| Talend Studio | [Talend](talend.ja.md) | 公開書籍 2 冊のサンプルジョブ 128 本中 29 本 |
| KNIME | [KNIME](knime.ja.md) | 公開ワークフロー例 183 本中 2 本（分析系が中心） |

「変換できる」は定義ファイルを書けるという意味で、結果が一致する保証ではありません。上記サンプルの出力は各ツールと比較していません。使う前に、ご自身のファイルで比較してください。

## 出力の比較

1. 現在のツールでジョブを実行し、CSV 出力を残します。
2. 取り込んで `hoppin run` で実行します。出力先は別のファイル名にします。
3. 2 つを比較します。

```sh
hoppin compare-csv old.csv new.csv
hoppin compare-csv --key id old.csv new.csv   # 行の順序が違う場合
```
