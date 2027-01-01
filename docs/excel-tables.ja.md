# シート内の表を見つける

[English](excel-tables.md) | 日本語

帳票のシートには、タイトルの下に複数の表が並ぶことがあります。
`hoppin inspect --tables` はそれぞれの範囲を表示します。

```console
$ hoppin inspect --tables report.xlsx
File   report.xlsx
Sheet  S
Table 1  A3:C6  4 rows x 3 columns  商品, 数量, 売上
         possible total: A6:C6
Table 2  E3:F5  3 rows x 2 columns  支店, 売上
Text   A1  12月営業報告
```

範囲を指定して読み込みます。

```sh
hoppin convert --range E3:F5 report.xlsx branches.csv
```

- 表は空行と空列で区切ります。表の中の空行1行は、下が同じ列で数値や日付が
  続く場合はつなげます。
- 合計らしい行は表示するだけで、表に含めたままにします。
- 罫線と色は使いません。隣り合った2つの表は1つとして扱います。
- `--sheet` と `--merged` が使えます。値のあるセルが200万を超えるシートは
  対象外です。

Web画面（`hoppin serve`）では、表が2つ以上あるシートの上に一覧が出ます。
選ぶとその範囲を読み込みます。
