# Apache Hop 2.17.0 プロジェクトの移行確認

[English](hop-project-compatibility.md) | 日本語

比較元は Hoppin v0.8.7（9c9afc1）。前回のSnowflake移行対応と今回の変換修正はローカルブランチにある。社内の1,075定義は検証対象に含めず、提示された形式を使った合成テストで確認した。

## 解析と一括変換

```text
hoppin hop analyze --json --env environment.json ./project
hoppin hop import --dry-run --json --env environment.json ./project
hoppin hop import --json --env environment.json ./project
```

一括インポートではプロジェクト内のHPLとHWFを列挙し、未参照の定義も変換する。子の定義は同じTOMLを共有し、呼出しアクションは生成されたワークフローに残す。出力は元のファイルの隣に置く。JSONの kept は既存TOMLを保持したファイル、review は注意事項がある変換、not_imported は生成できなかったファイルを表す。生成できなかったものがあればインポートは非ゼロで終了する。解析、変換、試行モードはいずれもSQL、S3書込み、通知、外部プログラムを実行しない。

RowGeneratorの文字列が標準の `nullif` ではなく `value` にある場合、解析とインポートは列名を報告する。生成元の互換形式であることを確認した場合は `hop import --generator-value` を指定すると、その値を読み込む。両方に異なる値がある場合、明示的な空文字指定がある場合、文字列以外の型で `value` を使う場合は変換を停止する。

`hop import --guard-csv` はCSV出力に `min-rows = 1`、各CSV入力に `min-file-rows = 1`、対象パイプラインと、そのパイプラインを呼び出すワークフローのアクションに `fail-on-rejected = true` を設定する。各CSV入力の最低行数は発見されたファイルごとの加工前のデータ行を数える。ワイルドカードで発見できなかった予定ファイル、ファイルの鮮度、加工後のファイル別行数は確認しない。適用内容は `--dry-run --json` で確認できる。CSV出力と即時の外部更新が混在する場合や複数の出力がある場合は変換を停止する。予備の切替とS3キーの実行ID別分離はこのオプションでは設定されない。

必要なCSVファイル名とファイルごとの予定件数が分かる場合は、共通JSONを `--csv-manifest` で指定できる。次は `pipelines/input.hpl` の `read` に2ファイルを要求する例で、件数はヘッダーとフッターを除く加工前の読取行数。`modified_after_unix` は任意で、Unix秒の文字列または実行時変数を指定する。

```json
{
  "inputs": [{
    "pipeline": "pipelines/input.hpl",
    "step": "read",
    "files": {"sales_${YYYYMM}.csv": 100, "returns_${YYYYMM}.csv": 10},
    "modified_after_unix": "${BATCH_START_UNIX}"
  }]
}
```

```text
hoppin hop import --csv-manifest manifest.json --dry-run --json ./project
hoppin hop import --csv-manifest manifest.json --json ./project
hoppin run --param YYYYMM=202612 --param BATCH_START_UNIX=1798761600 ./project/pipelines/input.hoppin.toml
```

変換時に `--guard-csv` も適用し、対象のCSV出力は保留する。必要なファイルの欠落、余分な一致ファイル、同名ファイル、ファイル別の件数不一致、基準より古い更新時刻を失敗とする。変数展開後のファイル名はパス区切りやワイルドカードを含まない一意な名前でなければならない。対象はローカルCSVで、ファイル名の比較は大文字小文字を区別する。更新時刻はファイルシステムが返す値を読取前に確認するだけで、取得後のファイル変更や同時書込みを防がず、今回分であることの証明にもならない。加工後やCOPY後のファイル別件数も検査しないため、安定した入力の用意と更新先での照合は別途必要である。`--fallback-policy` と同時に指定する場合は、主処理と予備処理それぞれに必要な入力を設定する。

必要なファイルの内容も照合する場合は、`files` の各値を次の形式にする。1つの入力では、全ファイルにSHA-256を指定する。`bytes` は任意で、生ファイルの正確なバイト数を指定する。従来の整数だけの指定も引き続き使える。

```json
{
  "inputs": [{
    "pipeline": "pipelines/input.hpl",
    "step": "read",
    "files": {
      "sales_${YYYYMM}.csv": {"rows": 100, "sha256": "${SALES_SHA256}", "bytes": 4096},
      "returns_${YYYYMM}.csv": {"rows": 10, "sha256": "${RETURNS_SHA256}"}
    }
  }]
}
```

実行時に64桁の16進SHA-256を渡す。大文字・小文字のどちらも使える。読み取る元のバイト列（BOM、見出し、改行を含む）をストリームで照合し、不一致やバイト数不一致なら確定前に失敗する。期待値は対象バッチを識別できる信頼済みの別の情報から用意する。この検査は非圧縮のローカルCSVに対応する。`--dry-run` と `run --check` は全ファイルを読み切る内容照合ではない。ファイル一覧の確定やファイルへの同時書込みをロックせず、加工後やSnowflakeのCOPY件数も検査しない。

安全設定付きの一括変換で一つでも変換できない定義があれば、TOMLの書込みを行わない。JSONの `not_written` は、変換はできたが別の定義が失敗したため書き出さなかったことを示す。既存のTOMLを安全設定付きの変換結果として再利用する場合は、`--force` で全対象を再変換する。

単独COPYの予備処理は、対象の組をJSONで指定して変換できる。ファイル名はプロジェクトフォルダーからの相対パスとする。

```json
{
  "pairs": [{
    "workflow": "workflows/load.hwf",
    "primary": "主変換",
    "fallback": "予備変換",
    "primary_pipeline": "pipelines/main.hpl",
    "fallback_pipeline": "pipelines/backup.hpl",
    "sql_action": "取込",
    "sql_pipeline": "pipelines/copy.hpl",
    "published_uri": "s3://example-bucket/runs/${HOPPIN_WORKFLOW_RUN_ID}/data.csv"
  }]
}
```

```text
hoppin hop import --fallback-policy fallback.json --dry-run --json ./project
hoppin hop import --fallback-policy fallback.json --json ./project
```

主と予備はそれぞれ実行ID付きの別の一時CSVに書き、最低1行と不良行なしを確認する。成功した候補だけを、実行ID付きS3キーに条件付きで公開する。公開に成功した場合だけ取込を実行する。元のCOPYが引用したS3 URIを参照している場合は、公開したURIを渡すように変換する。公開が失敗した場合と両方の候補が失敗した場合は取込へ進まない。

この安全構成では、COPYによる公開済みファイルの削除を防ぐため、元のSQLに指定がなければ `PURGE = FALSE` を追加する。明示的な `PURGE = FALSE` は保持し、`PURGE = TRUE` や設定を一意に判定できないSQLは変換を停止する。これはテーブル側のCOPY既定値にも対応するためである（[Snowflake COPY INTO の説明](https://docs.snowflake.com/en/sql-reference/sql/copy-into-table)）。予定行数は実行時に1以上の整数でなければならず、空文字や0ではCOPY前に失敗する。以前生成した安全構成のTOMLで `PURGE = FALSE` がない場合は、このバージョンで再変換する。

単独COPYはSnowflakeのトランザクションで実行する。COPY直後にクエリIDとファイル別結果を取得し、対象が公開した1ファイルで、読取・取込件数が候補の出力件数と一致し、エラーが0件である場合だけコミットする。0件、部分取込、別ファイル、件数不一致はロールバックする。コミット応答を確認できなかった場合は、結果が不明として失敗を返す。

予備の失敗後に通知を行う場合、同じ組に `"notification_action": "通知"` と `"notification_pipeline": "pipelines/notify.hpl"` を追加する。通知の成功時と失敗時が同じABORTへ進む接続を確認し、通信エラーとHTTP非2xx応答を通知の失敗として記録する。通知先や本文は診断に出さない。

現在の自動構成は、主の失敗先が予備、両方の成功先が同じSQLである接続と、単独COPYのSQLを対象とする。複数COPY、DELETEやUPDATEを含むスクリプト、判断できない複数分岐は変換を停止して報告する。公開URIのS3オブジェクトキーには `HOPPIN_WORKFLOW_RUN_ID` を含める。年月などの変数も指定でき、実行時に展開したURIを公開前に検査し、公開した同一URIをCOPYに渡す。実行に成功した候補のローカル一時CSVは残るため、運用側で不要になった実行IDの一時フォルダーを削除する。

### レビューしたSQL呼出しを複数ファイル更新に置き換える

元のSQLの意味を自動推測せず、確認済みの呼出し箇所を `snowflake-replace-staged` に置き換える。対象テーブル・更新する組・ファイルと予定件数を、[複数CSVのマニフェスト](hop-snowflake-migration-safety.ja.md#当日分の複数csvを一括反映する)として先に用意する。元のSQLとマニフェストを比較し、更新対象、正規化、入力ファイル、トランザクション境界が意図どおりであることを確認する。元SQLの構文や同等性を自動で証明する機能ではない。

Windows PowerShellで各ファイルの指紋を取得する（本文や接続先を表示する必要はない）。

```powershell
(Get-FileHash -Algorithm SHA256 .\pipelines\update.hpl).Hash
(Get-FileHash -Algorithm SHA256 .\manifests\update.toml).Hash
```

共通の `staged-policy.json` に、取得した各指紋を設定する。各パスはプロジェクトルートからの相対パス。

```json
{
  "replacements": [{
    "workflow": "workflows/load.hwf",
    "action": "更新",
    "sql_pipeline": "pipelines/update.hpl",
    "pipeline_sha256": "<update.hplの64桁の指紋>",
    "manifest": "manifests/update.toml",
    "manifest_sha256": "<update.tomlの64桁の指紋>",
    "confirm_behavior_change": true
  }]
}
```

```text
hoppin hop import --staged-replace-policy staged-policy.json --env environment.json --dry-run --json ./project
hoppin hop import --staged-replace-policy staged-policy.json --env environment.json --json ./project
```

明示したHWFの呼出し箇所だけを置換し、呼出し回数と成功・失敗ホップを残す。同じSQLパイプラインの別の呼出し箇所や単独実行は置換しない。指紋が合わない場合、接続がSnowflakeと確認できない場合、SQL以外の処理を含む場合、子が非同期・再試行・明示パラメーター付きの場合は停止する。置換対象からの無条件ホップと、指定した通知またはABORT以外につながる失敗ホップも停止する。同じSQL呼出しを `--fallback-policy` と重ねて変換する構成は、この自動置換の対象外である。

通知を挟む場合は同じ項目に `"notification_action": "通知"`、`"notification_pipeline": "pipelines/notice.hpl"`、`"notification_sha256": "<notice.hplの64桁の指紋>"` を追加する。通知は1行生成から1回POSTするパイプラインで、更新失敗時だけ呼び出され、通知の成功・失敗のどちらも同じABORTへ進む必要がある。指定した呼出しに限って、通信エラーと非2xx応答を通知失敗として記録し、元の更新失敗も保持する。通知先と本文は診断に表示しない。RowGeneratorが非標準の `value` を使う場合は `--generator-value` を明示する。互換指定なしで本文が空になる設定は変換を止め、実行時の変数展開後に本文が空になった場合もPOSTを送らずに失敗する。

失敗は親の最終結果に保持する。実行時にもマニフェストの指紋を照合し、変更されていればSnowflakeへの接続前に停止する。日ごとの予定件数は固定マニフェストで `rows = "${ACTUAL_ROWS}"` のように変数指定でき、実行時に環境変数から1以上の整数を渡す。`--dry-run` はファイル内容の静的検査であり、実行時変数やSnowflake・S3の確認は行わない。実行IDごとのS3キーを一意にし、公開後に上書きしない運用が必要である。

置換後はSQL子パイプラインを実行せず、代わりにマニフェストに定義した処理を実行する。子パイプラインの実行統計や結果行を後続で使う構成の同等性は保証されないため、利用者が経路を確認する。

接続メタデータがない場合、インポートの環境ファイルに明示割当を指定できる。

```json
{"variables":[{"name":"DEMO_URL","value":"snowflake://"}]}
```

DEMOは接続名。接続名自体が変数 CONN なら CONN_URL を指定できる。Snowflakeの認証は実行時の環境変数で設定する。

## JavaScript文字列操作の互換変換

`ScriptValueMod` の文字列の `length`、`substring`、`charAt`、`indexOf`、`includes`、`startsWith`、`endsWith` と、文字列を検索する `replace` を自動変換できる。`replace` は最初の一致だけを置換し、`$$`、`$&`、`` $` ``、`$'` の置換指定を扱う。位置と長さは JavaScript の UTF-16 単位で数える。数値インデックスは整数に限り、位置指定付きの `includes`、`startsWith`、`endsWith` と正規表現による一般的な `replace` は対象外。UTF-16のサロゲート片だけを取り出す結果は、値を変えて保存せずエラーにする。文字列以外の値に文字列操作を適用した場合もエラーになる。

JavaScript文字列のエスケープ（`\xNN`、`\uNNNN` とサロゲート対を含む）を読み取り、引用符が混在する値も保持する。閉じていない文字列・コメント、不正なエスケープや単独のサロゲートは変換を停止する。

## JavaScriptの値の扱い

演算と型変換は SQL ではなく Hop の JavaScript の規則に従う。空の項目は `null` で、計算では 0、文字列では `null` になる。`+` はどちらかが文字列なら連結する。項目は空でなければ真になり、項目どうしの `==` は両方が空のときだけ真、項目と定数の `===` は常に偽になる。Integer の項目に入る結果は小数部を切り捨て、`Math.round` は `.5` を正の方向に丸め、`replace(値, パターン, 文字列)` は正規表現を使い、`num2str`、`str2num`、`parseInt`、`parseFloat` は Hop と同じように数値を読み書きする。整数と小数の足し算・引き算・掛け算は、Hop の浮動小数点計算と違い正確な値を保つ。数値の項目への結果が数にならないとき（`NaN`、無限大）は行を拒否する。日付を文字列や計算に使う場合も、Hop の結果が Java とタイムゾーンで変わるため拒否する。

## JavaScriptのNULL判定と行制御

`rowMeta.indexOfValue` で列名を指定した `row[index]` と `null` または固定文字列を比較する `if`・`else if`・`else` を、記載順に実行する。`==`、`!=`、`===`、`!==`、左右を入れ替えた比較、否定、AND・ORに対応する。各分岐は `CONTINUE_PIPELINE`、`SKIP_PIPELINE`、`ERROR_PIPELINE` のいずれか一つを設定する。例えば、必須列がNULLならエラー、`フッター` なら除外、それ以外は通過させられる。除外は除外件数に記録し、エラーは処理を停止する。

文字列との比較に使う列は実行時スキーマが `String` であることを確認する。空文字とNULLを区別し、前後の空白や先頭ゼロを保持する。数値型をJavaScriptの暗黙変換で文字列と比較する場合は対象外で、エラーにする。最大64条件まで対応する。

日付の実在性や年の判定、`getVariable`、数値リテラルとの比較、エスケープやブロックコメントを含むスクリプト、フィールドへの代入、独立した複数の `if`、ステータス以外の操作は対象外で、変換を停止する。実定義の年判定を網羅したものではない。旧出力を保護するには、確定を保留できる出力を使い、即時の外部更新を含めない。
## レビュー済み年判定の一括設定

実定義のJavaScriptの意味は推測せず、利用者が確認した行スクリプトだけを厳密な年判定に置き換える。これは元のコードを解析して同等性を証明する機能ではなく、動作変更を伴う明示的な移行設定である。対象スクリプトの本文は表示せず、次のコマンドで指紋を得る。

```text
hoppin hop script-fingerprint --step 年判定 --json pipelines/input.hpl
```

共通設定 `year-policy.json` の各項目に、その出力の `script_sha256` を記入する。`confirm_behavior_change` はレビューした置換を選択する指定。固定年は `"2024"`、実行時変数は次のように指定する。

```json
{
  "overrides": [{
    "pipeline": "pipelines/input.hpl",
    "step": "年判定",
    "script_sha256": "0000000000000000000000000000000000000000000000000000000000000000",
    "field": "日付",
    "year": "${TARGET_YEAR}",
    "footer_values": ["合計"],
    "confirm_behavior_change": true
  }]
}
```

```text
hoppin hop import --year-guard-policy year-policy.json --dry-run --json ./project
hoppin hop import --year-guard-policy year-policy.json --json ./project
```

`script_sha256` は上記の例示値を使わず、対象から取得した値に置き換える。指紋が変わった場合、対象が未接続・重複・別種類の場合、開始／終了スクリプトや列の追加・改名・型変換がある場合は変換を停止する。選択した行スクリプト全体を実行せずに置き換えるため、元のスクリプトが値を変更したり外部処理を行ったりしないことも利用者が確認する。試行結果には置換対象と動作変更を表示する。

検査は `YYYY/MM/DD` または `YYYY-MM-DD` の完全一致と実在する日付を要求する。対象年は通過、別年の実在日は除外、必須日付のNULL・空文字・不正日付は異常終了する。`footer_values` を指定した場合だけ、先頭列がいずれかの完全一致値で、それ以外の列がNULLまたは空文字の行を除外する。フッター検査には2列以上のString列が必要。空白だけの値は空文字と見なさない。除外件数と異常は別に扱う。

この設定は `--guard-csv` を有効にし、保留可能なCSV出力を1つ持ち、即時の外部更新を含まないパイプラインを要求する。`--fallback-policy` と `--csv-manifest` を同時に指定できる。ファイル別の予定件数は年判定前の読取行数を数える。実データを読む `run` で検査し、全行除外や不良行でも既存出力の確定を止める。既存スクリプトと新旧結果の照合、Snowflakeの更新単位での検査は別途必要である。

## 項目別の状況

ワークフロー変換では、名前の欠落・重複、接続元や接続先の欠落・参照不能、自己接続、開始アクションへの入力、開始失敗時の接続、分割後のアクション名の衝突を検出して停止する。開始用 `SPECIAL` が複数ある場合、開始以外の `SPECIAL`、繰り返しスケジュールも自動変換しない。元の定義と実行方法を確認してから再変換する。無効なホップは実行経路に含めない。

| 項目 | v0.8.7 | ローカルで追加した範囲と残る確認 |
|---|---|---|
| A1 一括変換 | ディレクトリ解析と、単一HWFからの子の再帰インポート | ディレクトリの一括インポート、書込みなしの試行、JSON結果、接続の明示割当。未解決の動的参照は実行環境の設定が必要 |
| A2 一回実行 | ExecSql の一部。入力付きの一回実行に制約 | フィールドなし1行の RowGenerator、両方のプラグインID、2種類の変数置換タグをサポート |
| A3 Snowflake SQL | 手書きワークフローSQLでSnowflakeへ送信可能。db-query のドル引用符に制約 | 単一文の転送、引用符を認識した複数文の分割、同一セッション、失敗時のROLLBACK。元SQLの条件とCOPYオプションを維持し、単独TRUNCATEは対象を報告。実機の件数、SQLID、動的SQLとDDLの境界は確認が必要 |
| A4 接続順 | 有効な成功・失敗・無条件ホップと同期の子実行の基本形 | SPECIALから到達できるアクションを生成。付録の3経路を確認。結果ファイルや結果行の全形式での継承は未検証 |
| A5 予備・重複 | 分岐先を順に実行 | 同時に成立する同一接続は位置と条件を報告して変換を止める。複数の失敗分岐は実行順を報告。予備の公開判定を既存HWFに自動挿入する処理は残件 |
| A6 通知・ABORT | REST、SUCCESS、ABORTの基本形。応答列とタイムアウトに差 | result/fieldname、個別タイムアウト、通知再送の抑止、変数指定URLの非展開を追加。通知と元の失敗はアクション別の結果で確認 |
| B1 入力 | 基本のExcel、CSV、ローカルのマスク、文字列列 | CSVの囲みとヘッダー数を検査。ヘッダーなしでは位置で列名を割り当てる。XLSXではPOIをCalamine、SAX_POIを行単位リーダーに割り当てる。行単位リーダーで開けない場合はCalamineも試す。XLSなど他の形式は形式ごとの同じ読取器を使う。予備切替の自動構成と実データ照合は残件 |
| B2 列操作 | 選択・改名の基本形。未指定列を残す際の並べ替えに差 | 指定列を指定順、その後に残りを元順で出力。付録のN・Yを実行確認 |
| B3 JavaScript | 単純な代入、条件式、一部の文字列メソッド | 付録の月初補完を自動変換。Java日時とrowMetaによる行制御を含め、8分類の全書式の網羅は残件 |
| B4 出力 | 基本のCSVとS3出力。強制引用に差 | 強制引用を変換し、空の拡張子でピリオドを付けない。付録のCSVを実行確認。S3とCOPY後のNULL、改行、日本語は実機照合が必要 |
| C1 ファイル判定 | 固定名と分岐の基本変換 | 空のフラグで未着・着信を実行確認。前回のエンジンにはワイルドカードと未着の分離がある。共有フォルダー障害を未着分岐から分ける自動変換は残件 |
| C2 外部コマンド | 引数をコマンド文字列に再構成 | 実行ファイルと引数配列、作業場所を別々に保持。空引数、日本語、引用符、非ゼロ終了をローカルで確認。Windowsでの実行確認は残件 |
| C3 比較・検証 | 静的解析と単一のローカル出力の実行比較 | 一括変換のJSON、試行モード、副作用のあるステップを含む実行比較の拒否。前回のcompare-csvは列別の数値比較・重複・NULLを集計する。新旧のワークフロー経路の自動突合は残件 |

付録1の行生成の値は、Hopのシリアライズ形式に合わせて <value> から <nullif> に直して試験した。付録2では未着、変換成功、子の失敗の3経路を実行し、重複した成功接続を追加した例で報告とインポート停止を確認した。

## 実行時の安全条件

既存のSQLを移す際、別々のトランザクションをまとめない。最低行数、不良行での確定前停止、実行IDで分離したS3公開、一括置換は明示して設定する。これらを有効にすると、従来許容していた空入力や不良行が失敗になる。

本番SQLやWebhookを調べるときは解析かインポートの試行モードを使う。新旧の値を照合する場合は、別途取得したCSVを比較する。実機の受け入れでは、Snowflakeの別セッションから更新前後の全列を確認し、旧データ保持、ファイル別COPY件数、トランザクションの境界、実行したワークフロー経路を照合する。

### JavaScriptの文字列操作

`ScriptValueMod` の文字列操作では、`length`、`indexOf`、`lastIndexOf`、`includes`、`startsWith`、`endsWith`、`substring`、`slice`、`charAt`、文字列検索の `replace` を変換できます。位置はJavaScriptと同じUTF-16コード単位です。文字列検索の `replace` は最初の一致だけを置換し、`$$`、`$&`、`` $` ``、`$'` の置換指定を解釈します。正規表現を使った置換は、別途対応済みの限定されたパターンだけを変換します。

実行時の受け手・検索文字列・置換文字列は文字列、位置は整数である必要があります。JavaScriptの暗黙的な型変換には対応せず、NULLや別の型は行エラーになります。またUTF-16サロゲートペアの片方だけを切り出す結果はHoppinのUTF-8文字列で表現できないため、エラーになります。部分出力を公開しない運用では、子処理の不良行を許容しない設定を併用してください。全JavaScript構文や、実際のHop実行との同値性を保証するものではありません。

`ScriptValueMod` の文字列リテラルは、改行・復帰・タブ・制御文字のエスケープ、`\xNN`、`\uNNNN`、Unicodeサロゲートペア、引用符とバックスラッシュ、行継続を保持する。未終了の文字列やコメント、不正な16進エスケープ、単独サロゲート、旧形式の8進エスケープは変換を止める。JavaScriptの変換診断には、式中の通知本文やURLの値を含めない。

保存済みの新旧実行記録は、[実行記録の比較](compare-runs.ja.md)を参照。Hopの生ログの直接読込みは未対応。


### Text File Inputの変換範囲

宣言された文字列フィールドを、ヘッダー名ではなく定義順に読み取る。フィールド別の `nullif`、`ifnull`、繰返しと空白除去を変換する。`NULL` や `\N` という文字列、前後の空白、先頭ゼロを既定のNULLマーカーとして消さない。ヘッダーのない入力では1行目を読み、フィールド名を位置で割り当てる。区切りは固定のASCII一文字で、TABも指定できる。区切り文字が未指定・複数文字・変数の場合、またはフィールドが未宣言の場合は変換を止める。

任意のローカルファイルは未着またはワイルドカードの一致なしなら0行とする。親フォルダーへのアクセス障害や壊れたリンクは失敗とし、リモート入力の任意指定は未対応。任意入力が0行でも出力先を更新する場合があるため、旧出力の保護には `--guard-csv` を使う。フィールド別設定はHopの既定の `HOP_EMPTY_STRING_DIFFERS_FROM_NULL=N` を前提とし、変数を含む値や大小文字が変化する非ASCIIのNULLマーカーは変換を止める。空文字とNULLの後続処理での扱いは利用者が照合する。

行フィルター、除外マスク、前段からのファイル名、折り返し・ページ形式、空行の保持、ファイル名・行番号などの追加列、エラー抑制やエラー情報列、行数制限、外部スキーマ、非文字列型、明示圧縮などは再現できないため、対象名と理由を示して変換を止める。ユーザーの定義で各設定を確認する必要がある。入力列数が不一致の行はHopと扱いが異なる場合があり、Hoppinでは不良行となる。不良行での出力確定を防ぐには `fail-on-rejected` と、確定を保留できる出力を併用する。
