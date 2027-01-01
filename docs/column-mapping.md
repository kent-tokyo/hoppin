# Proposing column mappings

English | [Japanese](column-mapping.ja.md)

```console
$ hoppin map-columns sales.csv destination.csv
顧客番号  ->  CUSTOMER_ID  1.00
商品名称  ->  PRODUCT_NAME  1.00
売上金額  ->  SALES_AMOUNT  1.00
```

The target file is a sample of the destination table, or only its header line.
Names are compared after a Japanese, English and Chinese word list is applied;
with sample rows, types and the shape of the values count too. Each target is
proposed once. The score ranks candidates and is not a probability; columns
marked `check` need a person. Nothing is renamed: put the names you accept in
a `rename` step ([columns](columns.md)).

## Remembering accepted pairs

```console
$ hoppin map-columns --history mapping.json --accept 区分=KBN --remember sales.csv destination.csv
```

`--history` proposes the pairs saved in the file first, marked `remembered`.
`--accept` adds one pair; `--remember` adds every pair not marked `check`.
Without those two the file is only read. Source names are compared without
regard to case or character width. A saved target that the destination no
longer has is ignored.
