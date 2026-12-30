# Apache Hop からの移行

[English](README.md) | 日本語

`sales.hpl` は Apache Hop のパイプラインです。CSV を読み、金額が 0 以上で区分が `sale` か `return` の行を残し、2 列の名前を変え、1 列を足して、月次レポートを書きます。

```sh
hoppin hop analyze sales.hpl       # 変換できるものと確認が必要な点
hoppin hop import sales.hpl        # 同じ場所に sales.hoppin.toml を書く
hoppin run sales.hoppin.toml       # out/sales_202612.csv を書く
hoppin compare-csv expected/sales_202612.csv out/sales_202612.csv
```

`analyze` は `Ready with warnings` と注意を 2 件（CSV の読み取りと、出力の引用符）表示します。自分のパイプラインを移す前に読んでください。最後のコマンドは、2 行が一致することを表示します。

[expected/sales_202612.csv](expected/sales_202612.csv) は Hoppin の出力で、Apache Hop の出力ではありません。Hop と比べるには、同じ `.hpl` を Hop で実行し、[移行チュートリアル](../../docs/hop-migration-tutorial.ja.md)のように 2 つのファイルを `compare-csv` にかけます。
