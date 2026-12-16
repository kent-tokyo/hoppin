# 列を追加して取り込む（`--add-column`）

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
- 他の列を使った計算は、変換機能（0.3.0）で予定しています。
