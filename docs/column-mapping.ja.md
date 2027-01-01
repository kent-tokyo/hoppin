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
ください。何も変更しません。採用する名前は `rename` ステップに設定します
（[列](columns.ja.md)）。過去の選択の記憶は未対応です。
