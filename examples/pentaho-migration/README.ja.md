# Pentaho（Kettle）からの移行

[English](README.md) | 日本語

`sales_report.ktr` は Pentaho の変換です。`sales.csv` を読み、金額が 0 より大きい行を残し、店舗順に並べてレポートを書きます。

```sh
hoppin kettle analyze sales_report.ktr    # 変換できるものと確認が必要な点
hoppin kettle import sales_report.ktr     # 同じ場所に sales_report.hoppin.toml を書く
hoppin run sales_report.hoppin.toml       # out/sales_report.csv を書く
hoppin compare-csv expected/sales_report.csv out/sales_report.csv
```

最後のコマンドは、3 行が一致することを表示します。[expected/sales_report.csv](expected/sales_report.csv) は Hoppin の出力で、Pentaho の出力ではありません。自分の変換を移すときは[移行チュートリアル](../../docs/pentaho-migration-tutorial.ja.md)を参照してください。
