# 列の対応付け・列名の変換・列の追加

## ファイルの列との対応付け（`--columns`、`--match-columns`）

`--columns` には登録先の列名を並べます。それぞれ次のファイル列から読みます。

| `--columns` の書き方 | 読み込むファイル列 |
|---|---|
| `売上番号` | 見出しが `売上番号` の列（既定：見出し名で対応付け） |
| `sales_no=売上番号` | 見出し `売上番号` の列を `sales_no` に入れる |
| `sales_no=#2` | 見出しに関係なく 2 列目 |

既定は見出し名での対応付けなので、ファイルごとに列順が違っても（余分な列が
あっても）同じように取り込めます。`--match-columns position` にすると列順で
対応付けます：`--columns` の N 番目にファイルの N 列目を入れます
（`登録先=ファイル列` と書いた列は名前で対応付けます）。見出し行は読み飛ばします。

```sh
# 売上番号 → sales_no、金額 → amount（ファイルの列順はばらばらでも可）
hoppin replace ... --columns 'YM=年月,sales_no=売上番号,amount=金額' --month-column YM --sum-columns amount ...
# 列順で：1 列目 → YM、2 列目 → sales_no、3 列目 → amount
hoppin replace ... --columns YM,sales_no,amount --match-columns position ...
```

Hoppin は SQL の中でテーブル名・列名をすべてダブルクォートで囲むため、
日本語・中国語・韓国語の列名を自分で囲む必要はありません。ただし囲んだ名前は
Snowflake と PostgreSQL では大文字・小文字を区別します。引用符なしで作った
Snowflake のテーブルの列は大文字（`SALES_NO`）なので、`sales_no=売上番号` では
なく `SALES_NO=売上番号` と書きます。`--execute` は取込の前に登録先の列を
テーブルと照合し、大文字・小文字だけが違う場合はテーブル側の綴りを示して
止まります（`"sales_no" (did you mean SALES_NO?)`）。

`--sum-columns`・`--month-column`・`--date-column` は登録先の列名で書きます。
対応付けを変えると取込の指紋が変わり、`--skip-unchanged` でも再取込します。

## 列の追加（`--add-column`）

`hoppin replace`・`hoppin replace-plan`・`hoppin db load`（洗い替え・追記）
では、元ファイルにない列を追加して取り込めます。`--add-column 列名=値` で
1 列追加します（ファイルから読む `--columns` の後ろに並びます）。複数なら
繰り返し指定します。

| 値 | 全行に入る値 | 例 |
|---|---|---|
| `now` / `now(ゾーン)` | 実行日時 | `2026-12-17 07:30:05` |
| `now-tz` / `now-tz(ゾーン)` | 実行日時＋UTC オフセット（`TIMESTAMP_TZ` / `timestamptz` 列向け） | `2026-12-17 07:30:05 +08:00` |
| `today` / `today(ゾーン)` | 実行日 | `2026-12-17` |
| `file` | 元ファイル名 | `売上明細表_202611.xlsx` |
| `path` | 指定どおりのファイルパス | `data/売上明細表_202611.xlsx` |
| `sheet` | シート名（CSV は NULL） | `明細` |
| `load-id` | 実行 ID（`--load-id`、取込履歴と同じ値） | `hoppin-202611-…` |
| `text:値` | 固定の文字列 | `text:東京支店` |

ゾーンは `--tz` と同じ書き方です：IANA 名（`Asia/Shanghai`）、`JST`、`UTC`、
日中韓の名前（`北京时间`、`日本時間`）、オフセット（`+08:00`）。
省略すると `--tz` / `HOPPIN_TZ`、なければこのコンピューターのタイムゾーンです。

```sh
# 実行日時を中国時間で、元ファイル名と一緒に取り込む
hoppin replace --table DB.SALES.MONTHLY --month-column 年月 \
  --columns 年月,店舗,金額 --period this-month \
  --add-column 'LOADED_AT=now(Asia/Shanghai)' \
  --add-column SRC=file \
  --execute 売上明細表_*.xlsx
```

ルール：

- 日時は 1 回の実行につき 1 度だけ取得します。同じ実行の全行が同じ値です。
- 追加列は `--columns`・`--sum-columns`・期間列と同じ名前にできません
  （これらはファイルから読みます）。
- `--skip-unchanged` は列の定義を比べ、値は比べません。実行日時が変わった
  だけでは再取込せず、定義を変えると再取込します。
- 他の列を使った計算は、[パイプライン定義](pipelines.ja.md#計算式) の `calc`
  ステップで行います。
