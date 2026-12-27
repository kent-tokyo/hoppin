# 他の ETL ツールからの乗り換え

[English](migration.md) | 日本語

まず手元のファイルをまとめて調べます。

```sh
hoppin migrate ./project
hoppin migrate --json ./project > report.json
```

Apache Hop（`.hpl`、`.hwf`）、Pentaho（`.ktr`、`.kjb`）、Talend（`.item`）、KNIME（`workflow.knime`、`.knwf`）のファイルを探して試しに変換します。ファイルは書きません。`report.json` は `hoppin serve` の移行診断画面で開くと絞り込めます。

まとめて変換する場合:

```sh
hoppin migrate --out ./converted ./project
```

フォルダーを `./converted` にコピーし（データファイルも含み、リンクは除く）、変換できるファイルをコピー側の同じ場所に変換します。相対パスはそのまま使えます。変換できないものは理由とともに `./converted/migration-report.txt` に一覧にします。元のファイルは変更しません。一覧の先頭には、影響するファイルが多い理由を示します。

### 変換できないファイルの下書き

Pentaho、Talend、KNIME のファイルに対応できないものがあっても、変換できる部分は下書きとして書き出せます。

```sh
hoppin kettle import --draft job.ktr          # job.draft.toml を作成
hoppin talend import --draft MyJob_0.1.item   # MyJob.draft.toml を作成
hoppin knime import --draft ./MyWorkflow      # MyWorkflow/workflow.draft.toml を作成
```

`migrate --out` もこの下書きを書き出します。変換できなかった部分は `todo` という種類のステップになり、`note` に理由が入ります。`todo` が残っている下書きは実行できません。Hoppin のステップに置き換え、接続（hops）と先頭のメモを確認し、ファイル名を変えてから、[出力を比較](#出力の比較)してください。下書きは出発点なので、`todo` の前後の変換済みステップも確認してください。

| 現在のツール | ガイド | 現時点で変換できる割合 |
|---|---|---|
| Apache Hop | [Apache Hop からの移行](hop-migration.ja.md) | [互換性レポート](hop-compat-report.ja.md)を参照 |
| Pentaho Data Integration | [Pentaho](pentaho.ja.md) | Pentaho ソースのサンプル 406 本中 149 本 |
| Talend Studio | [Talend](talend.ja.md) | 公開書籍 2 冊のサンプルジョブ 128 本中 44 本 |
| KNIME | [KNIME](knime.ja.md) | 公開ワークフロー例 183 本中 3 本（分析系が中心） |

「変換できる」は定義ファイルを書けるという意味で、結果が一致する保証ではありません。

## 本物のツールと比較した範囲

2026-12-26 に確認しました。見つかった差は修正したか、変換したファイルのメモに示します。

| ツール | 比較対象 | 結果 |
|---|---|---|
| Pentaho Data Integration 9.0 | Pentaho でエラーなく動くサンプル変換 101 本 | 約 61 本が一致、10 本は行の順序だけが違う。残りは乱数、ファイルのパスや時刻、合流した流れの順序、またはメモに示した事項による差 |
| KNIME Analytics Platform 5.5.3 | 変換対象ノードの検証ワークフロー 109 件 | 74 件が一致（行の順序だけの差を含む）。既知の差は、値が 1 つの標準偏差と、キーが欠けた行の完全外部結合。その他は取り込み時に拒否 |
| Talend Open Studio | 未比較 | 実行できるエンジンがないため |

使う前に、ご自身のファイルで比較してください。

## 出力の比較

1. 現在のツールでジョブを実行し、CSV 出力を残します。
2. 取り込んで `hoppin run` で実行します。出力先は別のファイル名にします。
3. 2 つを比較します。

```sh
hoppin compare-csv old.csv new.csv
hoppin compare-csv --key id old.csv new.csv   # 行の順序が違う場合
```
