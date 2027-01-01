# 意図的な異常でチェックを試す

[English](mutate.md) | 日本語

一度も失敗したことのないチェックは、機能していない可能性があります。
`hoppin mutate` は異常を混ぜたCSVの複製を作り、変更内容を表示します。

```sh
hoppin mutate --count 5 --seed 1 sales.csv broken.csv > faults.json
hoppin compare-csv sales.csv broken.csv
```

普段使っているパイプラインやテストに `broken.csv` を渡し、`faults.json` の
異常をいくつ検出できるか確認します。異常は、行の欠落、行の重複、数値の+1、
値の消去、コードの先頭ゼロの欠落で、それぞれ別の行に入ります。同じ seed なら
同じファイルになります。合計の照合や実行間の変化の検出には、
[信頼性](generic-reliability.ja.md)の `reconcile` と `hoppin profile-trend`
を使います。
