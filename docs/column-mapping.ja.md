# 列の対応の候補

[English](column-mapping.md) | 日本語

```console
$ hoppin map-columns sales.csv destination.csv
顧客番号  ->  CUSTOMER_ID  1.00
商品名称  ->  PRODUCT_NAME  1.00
売上金額  ->  SALES_AMOUNT  1.00
```

2番目のファイルは出力先の表のサンプル、またはヘッダー行だけでも構いません。
列名は日本語・英語・中国語の用語辞書を適用して比較します。サンプル行がある
場合は、型と値の形も使います。出力先の各列は1回だけ提案します。スコアは候補の
順位付け用で、確率ではありません。`check` と表示された列は人が確認して
ください。入力ファイルは変更しません。採用する名前は `rename` ステップに設定します
（[列](columns.ja.md)）。

## 採用した対応の記憶

```console
$ hoppin map-columns --history mapping.json --accept 区分=KBN --remember sales.csv destination.csv
```

`--history` を付けると、ファイルに保存した対応を最初に提案し、`remembered` と
表示します。`--accept` は対応を1件追加し、`--remember` は `check` の付かない
対応をすべて追加します。この2つがなければ、ファイルは読むだけです。入力側の
列名は大文字小文字と全角半角を区別せずに比較します。保存した出力先の列が
なくなっていれば、その対応は無視します。
