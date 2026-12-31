# CP932 の日本語業務データ

[English](README.md) | 日本語

`sales_cp932.csv` は、日本の業務システムの出力を想定した CP932（Shift_JIS）のファイルです。半角カナ、全角数字、`1,980` や `▲500` と書かれた金額、西暦と和暦の日付が混ざり、1 行は金額が `未定` です。

```sh
hoppin inspect sales_cp932.csv       # CP932 と判定される
hoppin run monthly_by_store.toml
```

| 出力 | 内容 |
| --- | --- |
| `out/details.csv` | 全角・半角をそろえ、日付を ISO 形式、金額を数値にした 5 行（UTF-8） |
| `out/totals.csv` | 店舗ごとの件数と合計 |
| `out/rejected.csv` | 読めなかった行と理由 |

結果は [expected/](expected) のファイルと一致します。BOM のない UTF-8 の CSV は Excel で文字化けすることがあります。`hoppin convert out/totals.csv totals.xlsx` でブックにできます。
