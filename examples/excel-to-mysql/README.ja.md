# Excel から MySQL

[English](README.md) | 日本語

`sales_202612.xlsx` は 7 行で、うち 2 行が不正です（注文 ID が空の行と、区分が `sample` の行）。パイプラインはこの 2 行を理由つきで `out/rejected.csv` に書き、残り 5 行を `order_id` をキーに `sales` テーブルへ upsert します。もう一度実行しても行は増えません。

## 実行

```sh
mysql -u USER -p DATABASE < create_table.sql
export HOPPIN_DB_URL='mysql://USER:PASSWORD@HOST:3306/DATABASE'
hoppin run --check sales_to_mysql.toml   # 列を確認するだけで、何も書かない
hoppin run sales_to_mysql.toml
```

`out/rejected.csv` は [expected/rejected.csv](expected/rejected.csv) と一致します。パスワードは環境変数に置き、定義ファイルには書きません。

## AI クライアントで作る

`--root` にこのフォルダーを指定し、サーバーの環境変数に `HOPPIN_DB_URL` を設定して [`hoppin mcp`](../../docs/mcp.ja.md) を接続します。あとは日本語で頼めます。

> sales_202612.xlsx を MySQL の sales テーブルに入れたい（create_table.sql を参照）。不正な行は入れずに out/rejected.csv に分けて、2 回実行しても安全にして。Hoppin のパイプラインとして書き、hoppin のツールで確認して、まだ何もロードしないで。

[sales_to_mysql.toml](sales_to_mysql.toml) は、この依頼で作られるべき定義です。定義を書くのは AI クライアントで、`hoppin mcp` はデータベースを変えずに確認する手段を渡します。

1. `inspect` で Excel の列名、型、空の値を読む
2. `pipeline_check` で全ステップの列を確認する
3. `pipeline_preview` に `"step": "check"` を指定し、ロードされる行と除外される行（理由つき）を見る

![このサンプルの MCP ツール呼び出しと結果](../../docs/images/mcp-excel-to-mysql.gif)

このアニメーションは hoppin 0.8.37 で記録した呼び出しと結果（省略あり）で、チャット画面の録画ではありません。ロードは自分で `hoppin run` を実行します。`--allow-execute` を付けないかぎり、サーバーにパイプラインを実行するツールはありません。

ID で upsert せず月ごと置き換える場合は、[データベース](../../docs/databases.ja.md)の `hoppin db load --period` を参照してください。
