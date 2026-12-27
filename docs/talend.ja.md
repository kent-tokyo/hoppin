# Talend Studio からの乗り換え

[English](talend.md) | 日本語

Talend のジョブは、ワークスペースやエクスポートの `process/` にある `.item` ファイルです。

```sh
hoppin talend analyze ./workspace          # 変換できるもの、できない理由
hoppin talend import MyJob_0.1.item        # 同じ場所に MyJob.hoppin.toml を作成
hoppin run MyJob.hoppin.toml
```

サブジョブが 1 つならパイプライン、複数ならワークフローとサブジョブごとのパイプラインになります。既存ファイルは上書きしません。正確に対応できないコンポーネントや設定があると、名前を示して取り込みを中止します。

## 変換できるもの

| Talend | Hoppin |
|---|---|
| `tFileInputDelimited`、`tFileOutputDelimited` | `csv-input`、`csv-output` |
| `tFileInputExcel`、`tFileOutputExcel`（`.xlsx`） | `excel-input`、`excel-output` |
| MySQL、PostgreSQL、Oracle、SQL Server、MariaDB、SQLite、Snowflake の `t*Input`、`t*Output` | `db-input`、`db-output` |
| `tFixedFlowInput` | `data-grid` |
| `tMap`（ルックアップ、変数、式フィルター、複数出力、リジェクト出力） | `lookup` / `join`、`filter`、`calc`、`select`、`rename` |
| `tNormalize`、`tDenormalize`、`tExtractDelimitedFields`、`tFileInputFullRow` | `split-rows`、`group-by`、`split`、`csv-input` |
| `tHashOutput`、`tHashInput` | 定義ファイルの横の CSV ファイル |
| `tJoin`、`tFilterRow`、`tSortRow`、`tAggregateRow`、`tUniqRow` | `lookup`、`filter`、`sort`、`group-by`、`unique` |
| `tFilterColumns`、`tReplicate`、`tUnite`、`tLogRow`、`tMsgBox` | `select`、`pass`、`log` |
| `tRunJob`、`tDie`、`tWarn`、`t*Row`、`tFileDelete`、`tFileCopy` | ワークフローのアクション |
| 固定の文字列を表示するだけの `tJava` | `log` アクション |

式の Java で変換できるのは、列の値、文字列、数値、`+ - *`、比較、`&& || !`、`? :`、`equals`、`toUpperCase`、`toLowerCase`、`trim`、`startsWith`、`true`、`false`、`StringHandling.UPCASE/DOWNCASE/TRIM`、`Relational.ISNULL`、`TalendDate.getPartOfDate`（年と日）だけです。割り算は、Java の整数除算と小数除算が異なるため変換しません。`tJava`、`tJavaRow`、独自ルーチン、XML、FTP、繰り返しのコンポーネントは未対応です。

テーブル操作の「なければ作成」「削除して作成」は、既存のテーブルに対して行を入れる（または空にして入れる）変換になります。テーブルは先に作成してください。メモにも示します。

## パスワードとパス

パスワードは引き継ぎません。データベースは `${NAME_URL}` パラメーターになり、実行時に指定します。コンテキスト変数はパラメーターになり、秘密の値は空にします。Talend を使っていたマシンの絶対パスはそのまま残し、メモに列挙します。

## 結果の確認

取り込んだファイル先頭の `#` メモを読み、Talend と[出力を比較](migration.ja.md#出力の比較)してください。
