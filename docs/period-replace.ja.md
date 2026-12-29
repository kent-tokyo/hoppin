# 期間指定の洗い替え（Quick Import 月次置換モード）

[English](period-replace.md) | 日本語

月次の Excel・CSV（`売上明細表_202611.xlsx` など）を、指定した月・年だけ Snowflake や PostgreSQL / MySQL / MariaDB / SQLite に再登録する仕組み。`hoppin replace-plan` でドライラン（SQL の表示）、`hoppin replace … --execute` で Snowflake に実行、`hoppin db load` で他のデータベースに実行する（[databases.ja.md](databases.ja.md)）。

欠落・重複の検証範囲は[データの欠落と重複を防ぐ仕組み](data-integrity.ja.md)を参照。

## 期間の指定（`--period`、カンマ区切りで複数可）

| 指定 | 意味 |
|---|---|
| `202611` / `2026-11` | 指定月 |
| `2026` | 指定年（1〜12月） |
| `this-month,last-month` | 実行日の今月と先月（毎日の定期実行向け） |
| `last-N-months` | 今月を含む直近 N か月 |
| `this-year` / `last-year` | 今年 / 去年 |
| `20261216` / `2026-12-16` | 指定日 |
| `today` / `yesterday` | 実行日の今日 / 昨日 |
| `last-N-days` | 今日を含む直近 N 日（最大 366） |

日の指定と月・年の指定は混ぜられない（`today,this-month` はエラー）。1 回の実行で洗い替えるのは「日単位」か「月単位」のどちらか。

相対指定は、実行するコンピューターのタイムゾーンで今日・今月を決める。サーバーが UTC で動いている場合などは `--tz`（または環境変数 `HOPPIN_TZ`）で指定する。

| 指定 | 例 |
|---|---|
| IANA 名（大文字小文字は区別しない） | `Asia/Tokyo`、`Asia/Shanghai`、`Asia/Taipei`、`Asia/Hong_Kong`、`Asia/Seoul`、`America/New_York` |
| 略称 | `JST`、`KST`、`HKT`、`SGT`、`UTC` |
| 日本語・中国語・韓国語の名前 | `日本時間`、`中国時間`、`北京时间`、`台灣`、`香港`、`한국` |
| 時差 | `+09:00`、`+08:00`、`-05:00` |

- 夏時間のある地域（`America/New_York` など）も、実行時点の時差で正しく日付を決める。
- `CST`（中国 / 米国中部）や `IST` のように複数の意味がある略称は、取り違えを防ぐため止める。`Asia/Shanghai` などの IANA 名を使う。
- 従来の `--tz-offset` / `HOPPIN_TZ_OFFSET` も同じ指定を受け付ける。

## 日単位の洗い替え

日次ファイル（`売上_20261216.csv` など）を日ごとに洗い替える。

- 期間列は日付型の `--date-column` が必要。`--month-column`（`'202611'` 形式）では日を区別できないため止める。
- ファイル名の中の 8 桁の `YYYYMMDD` で日を判定（6 桁の `YYYYMM` は対象外）。月次のファイル名 `売上_202612.csv` は「日を判定できないファイル」として止める。月次ファイルを欠けた日と取り違えないため。
- 安全策は月単位と同じ: ファイルが無い日は既定（`--on-missing skip`）で触らない、判定できないファイルや複数の日を含むファイル名で止める、一時テーブルで検査してから 1 トランザクションで `DELETE`→`INSERT`。
- 削除条件は半開区間（`売上日 >= '2026-12-15' AND 売上日 < '2026-12-17'`）。
- `--period-from-name pattern:売上_{YYYYMMDD}_*.csv` で日の位置を指定できる。
- `--today 20261216` で実行日を指定してテストできる。

```sh
# 毎日、今日と昨日の日次ファイルで洗い替え（今日のファイルがまだ無ければ今日は触らない）
hoppin replace --table SALES.PUBLIC.売上明細 --date-column 売上日 \
  --columns 売上日,店舗,金額 --sum-columns 金額 --period today,yesterday \
  data/売上_*.csv
```

## ファイルの選び方

- ファイル名の中の 6 桁の `YYYYMM` で月を判定（`20261130` のような 8 桁は対象外。日単位では逆に 8 桁だけを使う）。
- `売上_202610_修正202611.csv` のように**異なる月が複数ある**ファイル名は、既定（`--period-from-name strict`）では止めて一覧を表示する。どの月として扱うかは業務によって違うため、推測しない。指定方法:
  - `first` / `last`: 最初 / 最後の月
  - `pattern:売上_{YYYYMM}_*.csv`: ファイル名全体を型と照合し、`{YYYYMM}` の位置の月を使う（`*` は任意の文字列）。型に合わないファイルは「月を判定できないファイル」として扱う
- 指定期間に入るファイルだけを使う。
- 月を判定できないファイルがあれば止める（欠損月と区別するため。欠損扱いにすると、その月のデータを消すおそれがある）。`--skip-unrecognized` で無視できるが、すべての入力が判定不能なら常に止める。
- `--skip-unrecognized` で除外したファイルがあり、かつ `--on-missing delete` で新しいデータなしに削除する月があるときは、ドライランに「CHECK BEFORE RUNNING」として両方を並べて表示する（除外したファイルが削除される月のファイルかもしれないため）。この組み合わせで `--execute` するには `--allow-delete-all` も必要。
- `--columns` / `--sum-columns` に同じ列名が 2 回あればエラー。
- 同じファイルを重複して指定した場合（パスの書き方が違うだけのものを含む）は 1 回だけ読み込む。
- ファイルが無い月の扱いは `--on-missing` で選ぶ。
  - `skip`（既定）: その月は連携せず、既存データもそのまま残す。他の月は連携する。スキップした月は取込履歴の `skipped_periods` に記録する。毎日の `this-month,last-month` 実行で今月分のファイルがまだ無い場合など。
  - `error`: 何も連携せずに止める。
  - `delete`: その月のデータを削除する（`--allow-missing` と同じ）。削除する月はファイルの検査対象にならない。削除した月は取込履歴の `cleared_periods` に記録する。
- 対象のファイルが 1 つも無ければ何もしない。`delete` で削除だけになる場合は、`--allow-delete-all` を明示したときだけ実行する。
- 期間カラムが `--columns` に含まれていなければ止める。
- 実行 ID（`--load-id`）の既定値は実行ごとに一意（例: `hoppin-202611-20261216T073500Z-1a2b3c4d`）。
- 同じ月のファイルが複数ある場合（店舗別など）は、既定でまとめて 1 か月分として取り込む。`--same-month error` で止めることもできる。

## 実行内容

1. 取込履歴テーブル（既定 `<DB.SCHEMA>.HOPPIN_LOAD_HISTORY`）が無ければ作成
2. 対象テーブルと同じ形の一時テーブルを作成し、ファイルの行をバッチ `INSERT` で投入（値は対象列の型に変換し、合わない値があれば行・列を示して中止）
3. チェック（0 件でなければ中止。本テーブルは触らない）
   - 指定期間外の行、期間列が NULL の行がある
   - 指定した月の行が 1 件も無い
   - `--sum-columns` の列で、ファイルから正確に計算した合計と一時テーブルの合計が一致しない
4. 1 トランザクションで `DELETE`（指定月）→ `INSERT`（一時テーブルから）→ 件数と合計の突合 → 取込履歴に記録 → `COMMIT`。失敗したら `ROLLBACK`

期間列は 2 種類に対応: `--month-column 対象月`（`'202611'` 形式の文字列）と `--date-column 売上日`（日付。`>= '2026-11-01' AND < '2026-12-01'` の範囲条件で削除）。

## 合計行・小計行などを除いて取り込む（`--skip-total-rows`、`--skip-rows`）

Excel の帳票には、明細の途中や最後に「小計」「合計」の行がよくあります。そのまま取り込むと金額が二重に数えられたり、期間列が空のため「指定期間外の行がある」で止まったりします。

```sh
# 合計・小計の行を除く（日本語・中国語・韓国語・英語の表記に対応）
hoppin replace ... --skip-total-rows 売上明細表_*.xlsx

# 条件を指定して除く（何回でも指定可）
hoppin replace ... --skip-rows 売上番号=        # 売上番号が空の行（合計行は番号が空のことが多い）
hoppin replace ... --skip-rows 店舗=合計        # 店舗が「合計」の行
hoppin replace ... --skip-rows '区分=返品|テスト'  # 区分が「返品」か「テスト」の行
hoppin replace ... --skip-rows 品名~小計        # 品名に「小計」を含む行
```

- `--skip-total-rows` は、いずれかのセルが「合計・小計・総計・計」「合计・小计・总计・總計」「합계・소계・총계」「Total・Subtotal」であるか、それで終わる行（`【小計】`、`東京都 小計`、`11月合計` も）を除きます。`合計金額` や `時計` のような語は対象外です。
- 条件の列は、取り込まない列でもかまいません。ファイルに無い列名を指定すると、そのファイルの列一覧と似た名前を示して止まります。
- 除いた行は件数と最初の数行（ファイル・行・理由）を実行後に表示します。合計の照合（`--sum-columns`）は除いた後の行で行います。
- 除外の条件は取込の指紋（`--skip-unchanged`）に含まれるため、条件を変えると再取込されます。
- `hoppin replace` と `hoppin db load`（洗い替え・追加の両方）で使えます。

## 月が列に並ぶ帳票を縦持ちにする（`--unpivot`）

`店舗, 2026年4月, 2026年5月, …` のように月ごとの列が並ぶ帳票（横持ち）を、`店舗, 対象月, 金額` の行（縦持ち）にして取り込みます。

```sh
hoppin replace --table SALES.PUBLIC.売上 --month-column 対象月 \
  --columns 店舗,対象月,金額 --period this-month \
  --unpivot 2026年4月..2027年3月 --unpivot-to 対象月,金額 \
  --skip-total-rows 売上推移_202611.xlsx
```

- `--unpivot` は列の一覧（`4月,5月,6月`）か、ファイルでの並び順の範囲（`2026年4月..2027年3月`）。
- `--unpivot-to 名前列,値列` で新しい 2 列の名前を指定します。`--columns` は縦持ちにした後の列名で書きます。
- 名前列が `--month-column`（または `--date-column`）のときは、`2026年4月`、`令和8年4月`、`2026/04`、`202604`、`2026년 4월` などの列名を `202604`（日付列なら `2026-04-01`）に変換します。年の無い `4月` は月として扱えないため、列名を直すよう案内して止まります。
- その場合、取り込む月（ファイル名の月のうち `--period` で選ばれた月）の列だけを使います。過去の月も並んでいる累計帳票でも、今月分だけを洗い替えできます。使わなかった列は実行後に表示します。
- 値が空のセルは行にしません（件数を表示）。`--unpivot-keep-empty` で NULL の行として取り込みます。
- `--skip-rows` / `--skip-total-rows` は縦持ちにする前の行（ファイルの列）に対して働きます。
- `hoppin db load --mode append` でも使えます（名前列は列名のまま入ります）。

## 既存データとの差分ガード（`--max-change`）

月次ファイルが途中で切れている、別の月のファイルを同じ名前で置いた、テスト用の出力を置いたままにした、といった場合でも、ファイル名の月が正しければほかのチェックはすべて通ってしまいます。`--max-change 30` を付けると、削除の前に、置き換える各月について「今テーブルにある行」と「新しいファイルの行」を比べ、件数または `--sum-columns` の合計が 30% を超えて変わる月があれば、何も削除・投入せずに止めます。

```text
error: the new data differs from the rows already in the table by more than --max-change 30% (old → new):
  202611  rows  12,345 → 3,210  (-74.0%)
  202611  金額  98,765,432 → 20,000,000  (-79.7%)
This often means a truncated file, a file from another month, or a test export. Nothing was deleted or loaded.
If the new files are right, run again with --max-change 80 (or leave --max-change out to skip this comparison).
```

- 比較はステージ（一時テーブル）への投入とチェックの後、トランザクションの前に行います。止まった場合も本テーブルは変わらず、取込履歴に `failed` として残ります。
- まだテーブルに無い月（初回の取込）は比較しません。合計の比較は、元の合計が 0 の月も比較しません。
- 成功した場合も、比較結果（前 → 後、増減率）を表示します。
- `hoppin replace` と `hoppin db load`（期間指定の洗い替え）で使えます。`--mode append` は削除しないため使えません。
- `30` と `30%` のどちらでも指定できます（整数のパーセント）。

## 例（ドライラン）

```sh
hoppin replace-plan --table SALES.PUBLIC.売上明細 --month-column 対象月 \
  --columns 対象月,売上日,金額 --period this-month,last-month \
  data/売上明細表_*.xlsx
```

## 未実装（今後）

- Snowflake の `PUT` + `COPY INTO` による大容量ステージ、PostgreSQL の `COPY`・MySQL の `LOAD DATA LOCAL INFILE`

Snowflake での実行（`hoppin replace --execute`）、取込履歴へのファイルハッシュ記録と `--skip-unchanged` は [snowflake.ja.md](snowflake.ja.md) を参照。
