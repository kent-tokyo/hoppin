# ワークフロー

ワークフローは、パイプライン、子ワークフロー、SQL 文、ファイル操作などのアクションを順に実行します。Apache Hop のワークフロー（`.hwf`）に相当します。ワークフローは `[[actions]]` と `[[hops]]` を持つ TOML ファイルで、`hoppin run` は `actions` があることでワークフローと判断します。

```toml
name = "月次"

[parameters]
YM = "202611"

[[actions]]
name = "ファイル確認"
type = "file-exists"
file = "inbox/売上_${YM}.csv"

[[actions]]
name = "取込"
type = "pipeline"
file = "load.toml"
params = { YM = "${YM}" }

[[actions]]
name = "退避"
type = "move-files"
files = "inbox/売上_*.csv"
to = "done"

[[actions]]
name = "ファイルなし"
type = "fail"
message = "売上_${YM}.csv がありません"

[[hops]]
from = "ファイル確認"
to = "取込"

[[hops]]
from = "取込"
to = "退避"

[[hops]]
from = "ファイル確認"
to = "ファイルなし"
when = "failure"
```

```sh
hoppin run monthly.toml --param YM=202612
hoppin run monthly.toml --check   # ワークフローと実行するパイプラインを読み込むだけで、何も実行しない
```

`--check` は、結果に表れない失敗など、間違いがありそうな箇所も警告します。[設計チェック](design-check.ja.md)を参照してください。

## 実行のしかた

- どのホップの行き先にもなっていないアクションから、ファイルの順に始まります。
- アクションのあと、そこから出るホップをファイルの順にたどります。`when = "success"`（既定）は成功したとき、`"failure"` は失敗したとき、`"always"` はどちらでもたどります。前の分岐が終わってから次のアクションを実行します。ただしアクションに `parallel = true` があれば、その先の分岐を同時に実行してすべての完了を待ちます。結果はすべての分岐が成功したときだけ成功です。
- ワークフローの結果は、最後に実行したアクションの結果です。失敗したアクションに `failure` のホップがあり、その先のアクションが成功すれば、ワークフローも成功です。
- `success` と `fail` のアクションは、その結果でワークフローをすぐに終えます。
- `hoppin run` はアクションごとに 1 行を表示し、成功なら 0、失敗なら 1 で終了します。`--json` を付けると結果を JSON で出力します（`ok`、`status`、アクションごとの `name`、`type`、`ok`、`message`、`seconds`）。

## SFTP フォルダー

`sftp-put` は `local` の通常ファイルを `remote` に送り、`sftp-get` は逆方向に受信する。`pattern` はファイル名全体に照合する正規表現で、既定は `.*`。どちらも設定済みの `known_hosts` を使う。場所が違う場合は `HOPPIN_SFTP_KNOWN_HOSTS` を指定する。認証は `HOPPIN_SFTP_KEY` か `HOPPIN_SFTP_PASSWORD`、または `password` に `${SFTP_PASSWORD}` のような変数参照を指定する。アクションにパスワードを直接書くと拒否する。

```toml
[[actions]]
name = "send files"
type = "sftp-put"
host = "${SFTP_HOST}"
port = "22"
user = "${SFTP_USER}"
remote = "/upload"
local = "export"
pattern = '.*\.csv'
create-target = true
preserve-time = true
fail-if-empty = true
```

`create-target` は送り先のフォルダーを作り、`preserve-time` は更新日時を SFTP の 1 秒精度で保ち、`fail-if-empty` は一致するファイルがないと失敗にする。転送はファイルごとに確定するため、後で失敗しても先に送ったファイルは残る。サブフォルダーとシンボリックリンクは飛ばす。送り先の既存ファイルは、サーバーが対応していれば不可分に置き換える。対応していない場合は、既存ファイルを消さずに失敗する。

## アクション

どのアクションにも `name`、`type`、任意の `note` があります。どのアクションにも `retries = N`（失敗したら最大 N 回やり直す）、`retry-wait = 秒`（やり直しの間隔）、`parallel = true`（上記）を書けます。相対パスはワークフローファイルからの相対です。

| 種類 | キー | 内容 |
|---|---|---|
| `pipeline` | `file`, `params` | パイプライン定義を実行します。パイプラインが失敗すると失敗します。`to-result` ステップが渡す行は、次のパイプラインの `from-result` ステップに届きます。 |
| `pipeline-each-row` | `file`, `params`, `row-params`（パラメータ = 結果行の列） | 結果行 1 行ごとにパイプラインまたはワークフローを順に実行します。その行が `from-result` の行になります。行がなければ実行しません。 |
| `workflow` | `file`, `params` | 子ワークフローを実行します。 |
| `sql` | `url`。`sql` または `file`（実行時に読む `.sql` ファイル。中の `${...}` も置き換える） | データベースで SQL を実行します。 |
| `snowflake-warehouse` | `warehouse`、`operation`。サイズ変更時は `size`。`connection` | Snowflake ウェアハウスの状態確認・操作を行います。 |
| `file-exists` | `file` | ファイルがあれば成功します（ファイル名に `*` と `?` を使えます）。 |
| `file-fresh` | `file`、`max-age`。`allow-missing` | ファイルの更新から `max-age` 未満なら成功します。`"90s"`、`"30m"`、`"24h"`、`"2d"`、`"1d12h"` のように書きます。ファイル名に `*` や `?` を使うか、フォルダーを指定すると、最も新しいファイルで判断します。ファイルがなければ失敗します。`allow-missing = true` なら、代わりに `when = "missing"` のホップへ進みます。ローカルファイルだけに対応します。[古いファイルを通知する](#古いファイルを通知する)を参照してください。 |
| `folder-empty` | `folder`、`regex`（省略可）、`subfolders`（既定 `false`） | 名前全体が正規表現に一致するファイルがなければ成功します。空のサブフォルダーはファイルとして数えません。シンボリックリンクとリモートフォルダーは未対応です。 |
| `file-metrics` | `source`、`metric`（`count` または `size`）、`is`、`value`、省略可能な `regex`、`subfolders`、`scale`（`bytes`、`kbytes`、`mbytes`、`gbytes`） | 一致するローカルファイルの件数または合計サイズを比較します。ファイルを直接指定すると `regex` は使われません。存在しないファイルとシンボリックリンクは失敗します。 |
| `copy-files` | `files`, `to`, `if-exists`, `subfolders`, `to-file` | 一致したファイルをフォルダー `to` にコピーします。同名のファイルがあるときは `if-exists = "fail"`（既定、失敗）、`"overwrite"`（上書き）、`"skip"`（残して次へ）、`"rename"`（`name_1.csv` などの別名）。`overwrite = true` は `"overwrite"` と同じです。`subfolders = true` で下のフォルダーのファイルも、`to` の下の同じフォルダーへコピーします。`to-file = true` では `to` がコピー先のファイル名です（一致するファイルは 1 つ）。 |
| `move-files` | 同上 | 一致したファイルを同じ設定で移動します。 |
| `delete-files` | `files`、`subfolders` | 一致したファイルを削除します。`subfolders = true` なら下のフォルダーも対象にします。 |
| `create-folder` | `folder` | フォルダー（と親フォルダー）を作ります。 |
| `log` | `text` | テキストを出力します。 |
| `wait` | `seconds` | 待ちます。 |
| `notify` | `url`, `text` | Webhook（Slack、Teams、独自のもの）に `{"text": ..., "workflow": ...}` を送ります。届かないときやエラーが返ったときは失敗するので、失敗のホップで扱えます。 |
| `mail` | `server`、`from`、`to`。`port`、`security`（`starttls`（既定）、`tls`、`none`）、`user`、`password`、`from-name`、`cc`、`bcc`、`reply-to`、`subject`、`body`、`html`、`date` | SMTP でメールを 1 通送る。複数の宛先は空白かカンマで区切る。`date = true` は本文の下に `Message date: ...` を付ける。パスワードは変数（`${MAIL_PASSWORD}`）にする。添付は無い。 |
| `delete-folder` | `folder` | フォルダーを中身ごと削除します。フォルダーがなければ成功です。 |
| `compare-files` | `file`, `other` | 2 つのファイルの中身（バイト）が同じなら成功です。 |
| `create-file` | `file`、`fail-if-exists` | 空のファイルを作ります。既にあるファイルはそのまま残します（`fail-if-exists = true` なら失敗）。 |
| `write-file` | `file`, `text`、`append` | `text`（UTF-8。`${...}` は置き換え）をファイルに書きます。フォルダーがなければ作ります。`append = true` なら末尾に追加します。 |
| `set-variables` | `values` | `values = { YM = "202612" }`: 後のアクションと、それが実行するパイプライン・ワークフロー（宣言しているパラメーターと、パイプラインが宣言せずに `${NAME}` で使っている名前）に値を設定します。 |
| `check` | `value`, `is`、`to`, `as` | `value`（ふつうは `"${COUNT}"`）を `to` と `is` の方法で比べ、成り立てば成功です: `equal`、`not-equal`、`less`、`less-or-equal`、`greater`、`greater-or-equal`、`contains`、`not-contains`、`starts-with`、`ends-with`、`empty`、`not-empty`、`in`、`not-in`（`to` はカンマ区切りの一覧）。`as = "number"` で数値として比べます（指定がなければ、両方が数値なら数値、それ以外は文字列として比べます）。 |
| `row-count` | `url`、`table` か `query`、`is`, `to` | 行数を数え、`to`（既定 0）と `is`（既定 `greater`: 行があれば成功）で比べます。 |
| `check-db` | `url` か `urls` | すべての接続を開ければ成功です。 |
| `check-table` | `url`。`table` か `query`。`where`。`min-rows`、`max-rows`、`max-decrease`、`max-increase`（%）。`column` と `max-age`、`time-zone`。`result-variable` | 行数、前回の実行からの増減、`column` のいちばん新しい日付が範囲内なら成功します。何も指定しないと、テーブルが空のとき失敗します。[テーブルを監視する](#テーブルを監視する)を参照してください。 |
| `check-system` | `max-cpu`、`max-memory`、`max-disk`（%）。`folder`、`seconds`、`result-variable` | Hoppin を実行しているコンピューターの使用率が、指定したすべての上限を下回っていれば成功します。上限を 1 つも指定しなければ、3 つとも 90 で確認します。CPU 使用率は `seconds` 秒間（既定 10）の平均です。`max-disk` は `folder`（既定はワークフローのフォルダー）があるディスクを確認します。`result-variable` に名前を書くと、測った値をその名前で後の `notify` などに渡せます。[コンピューターの負荷を通知する](#コンピューターの負荷を通知する)を参照してください。 |
| `run-tests` | `file` か `files` | [パイプラインのテスト](tests.ja.md)を実行します。すべて成功すれば成功し、失敗した内容をメッセージに出します。 |
| `shell` | `command`、または `program` と `arguments`、`folder`、`timeout`（秒）、`encoding` | コマンド、プログラム、バッチファイルを実行します（[プログラムの実行](#プログラムの実行)）。`command` は `sh -c`（Linux、macOS）か `cmd /C`（Windows）で `folder`（既定はワークフローのフォルダー）で実行し、終了コード 0 なら成功です。`${NAME}` にはワークフローの値を入れ、環境変数としても渡します。それ以外の `${...}` はシェルの変数としてそのまま残します。失敗したときは標準エラーを表示します。 |
| `success` | | ワークフローを成功で終えます。 |
| `download` | `url`、`file`。`headers`（`{ Accept = "text/csv" }`）、`append`、`proxy`（`http://host:port`。なければ `HTTP_PROXY` / `HTTPS_PROXY`）、`insecure`（テスト用サーバー向けに、どの証明書も受け入れる） | URL の応答（HTTP GET）をファイルに保存します。2xx 以外の応答は失敗です。 |
| `check-site` | `url` か `urls`。`status`（`200` や `"200, 401"`）、`cert-days`（既定 14）、`timeout`（秒。既定 30）、`result-variable` | すべてのサイトが期待する HTTP ステータスを返し、証明書が信頼でき、期限まで `cert-days` 日以上あれば成功です。[サイトの監視](#サイトの監視)を参照。 |
| `repeat` | `file`、`params`。`until`、`until-value`、`wait`（実行の間の秒数）、`max`（既定 10,000） | パイプラインまたはワークフローを繰り返し実行します。`end-repeat` アクションが動いた回、または `until` に値が入った回（`until-value` があればその値と等しいとき）の後で成功として止まります。実行が失敗したとき、`max` に達したときは失敗です。 |
| `end-repeat` | | このワークフローを実行している `repeat` アクションに、今回で止まるよう伝えます。 |
| `join` | | 並列の分岐が合流する場所。すべての分岐が終わるまで待ち、その後 1 回だけ先へ進みます。入ってくるホップの元のアクションがすべてここへ到達したときに成功します（`success` のホップの元が失敗した分岐があれば失敗）。 |
| `fail` | `message` | ワークフローを失敗で終え、メッセージを表示します。 |

`files` には、最後の部分に `*` と `?` を含められるパス（例: `inbox/売上_*.csv`）か、フォルダー（中のファイルが対象）を指定します。

## プログラムの実行

`shell` アクションは、プログラムや Windows のバッチファイルを実行します。ワークフローをスケジュールに登録すれば、決まった時刻に実行できます。

```toml
[[actions]]
name = "夜間バッチ"
type = "shell"
program = 'C:\jobs\nightly.bat'
arguments = ["202612"]
folder = 'C:\jobs'
timeout = 1800
```

`timeout` は秒数です（`"${LIMIT}"` のようにパラメーターも使えます）。時間を超えると、プログラムと、そこから起動したプログラムをすべて止めてアクションを失敗にし、出力の最後の行をメッセージに表示します。省略すると上限はありません。実行をキャンセルしたときも同じように止めます。`program` 自体が終了した後もバックグラウンドで動き続けるプログラムは止めず、`program` の終了コードで成否を決めます。Linux と macOS では、起動元から切り離されたプログラムも止めません。

出力は、UTF-8 の行は UTF-8 として読みます。それ以外の行は、Windows ではコンソールのコードページ（日本語版 Windows では CP932）、Linux と macOS では内容から判定した文字コードで読みます。判定が合わないときは `encoding`（`"cp932"`、`"utf-16le"` など）を指定すると、出力全体をその文字コードで読みます。

プログラムへのキーボード入力はありません。ウィンドウを表示したりクリックを待ったりするプログラムは止まったままになることがあるため、`timeout` を指定してください。

## 古いファイルを通知する

`file-fresh` は、ファイルが `max-age` 以上更新されていないと失敗します。そこから `failure` のホップで `notify` へ進むと、Webhook を送ります。

```toml
name = "sales.csv の監視"

[[actions]]
name = "更新の確認"
type = "file-fresh"
file = "/data/inbox/sales.csv"
max-age = "24h"

[[actions]]
name = "通知"
type = "notify"
url = "${WEBHOOK_URL}"
text = "sales.csv がないか、24 時間以上更新されていません"

[[hops]]
from = "更新の確認"
to = "通知"
when = "failure"
```

Web UI のスケジュールや cron で定期的に実行します。ファイルが古い間は、確認のたびに通知します。

## サイトの監視

`check-site` は、サイトが応答しない、期待と違うステータスを返す、証明書の期限が近い、のどれかで失敗します。失敗のホップで `notify` につなぐと、Webhook に通知できます。

```toml
name = "サイト監視"

[parameters]
WEBHOOK_URL = ""

[[actions]]
name = "確認"
type = "check-site"
urls = ["https://example.com/", "https://shop.example.com/health"]
cert-days = 30
result-variable = "RESULT"
retries = 2
retry-wait = 10

[[actions]]
name = "通知"
type = "notify"
url = "${WEBHOOK_URL}"
text = "${RESULT}"

[[hops]]
from = "確認"
to = "通知"
when = "failure"
```

定期的に実行するには、Web 画面の **スケジュール**（`hoppin serve` の起動中に動きます）に登録するか、cron やタスク スケジューラから `hoppin run` を呼び出します。

- `status`: 指定しなければ、2xx の応答を正常とし、リダイレクトは転送先までたどります。3xx を含めて指定すると、リダイレクトをたどりません。
- `cert-days`: 証明書の残り日数がこれより少ないと失敗します。`0` なら、期限が切れたときだけ失敗します。確認するのは URL のホストの証明書で、リダイレクト先の証明書の残り日数は見ません。期限切れの証明書、ホスト名が違う証明書、公的な認証局のものではない証明書（自己署名や社内の認証局）は、必ず失敗します。
- `result-variable`: メッセージを入れる変数です。後のアクションで `${RESULT}` として使えます。失敗したときは問題のあるサイトだけが入ります（例: `https://example.com/: the certificate expires on 2027-01-10 (9 days left)`）。日付は UTC です。
- 問題が続いている間は、実行のたびに通知します。
- `HTTP_PROXY` / `HTTPS_PROXY` / `NO_PROXY` に従います。証明書を確認できるプロキシは `http://` のものだけです。

## テーブルを監視する

`check-table` は、読み込みが終わっているはずのテーブルを調べます。行数、前回の実行からの増減、いちばん新しい日付の古さを確かめます。`failure` のホップで `notify` につなぐと、結果を通知できます。

```toml
name = "売上テーブルの監視"

[parameters]
DWH_URL = ""
WEBHOOK_URL = ""

[[actions]]
name = "sales"
type = "check-table"
url = "${DWH_URL}"
table = "sales"
min-rows = 1000
max-decrease = 30
column = "updated_at"
max-age = "24h"
time-zone = "Asia/Tokyo"
result-variable = "RESULT"

[[actions]]
name = "tell"
type = "notify"
url = "${WEBHOOK_URL}"
text = "${RESULT}"

[[hops]]
from = "sales"
to = "tell"
when = "failure"
```

通知の本文は、たとえば `sales: 612 rows (1,040 the run before, -41.2%); newest updated_at 2026-12-25 09:00:00, 1d 2h ago: fewer than min-rows 1,000, fell by more than max-decrease 30%, older than max-age 1d` のようになります。

- 対応する DB は PostgreSQL、MySQL、MariaDB、SQLite、SQL Server、Oracle、Snowflake（`snowflake://`）です。`table` と `column` は DB に保存されている名前で書きます。Snowflake ではふつう大文字です。Snowflake はモックでのみ確認しています。
- `where` を指定すると、条件に合う行だけを調べます（行数と最新の日付の両方）。例: `where = "region = 'east'"`。`${...}` を展開したあと、その DB の SQL としてそのまま問い合わせに入れるので、外部から受け取った値は入れないでください。前回との比較は、展開前の条件の文が同じ実行どうしで行います。
- `query` を使うと、テーブルの代わりに `SELECT` の結果の行数を数えます。1 日分の行だけを数える場合などに使います。
- `max-decrease` と `max-increase` は、同じ接続先、テーブル、クエリ（`${...}` を展開する前の文）を使った前回の実行の行数と比べます。初回は比べる相手がないため成功します。失敗した回の行数も次の基準になるので、急な増減の通知は 1 回だけです。行が足りない間は毎回知らせたいときは、`min-rows` を使います。行数は、ワークフローと同じ場所の `.hoppin/table-checks.json` に、パスワードを含まない形で保存します。同じ実行の中の再試行は、同じ前回と比べます。
- `max-age` は `"90s"`、`"30m"`、`"24h"`、`"2d"`、`"1d12h"` の形で書きます。時間帯のない値は、`time-zone`（`Asia/Tokyo` などの名前、`UTC`、`+09:00`）で読みます。指定がなければ、Hoppin を実行しているコンピューターの時間帯です。SQLite の `CURRENT_TIMESTAMP` は UTC で書き込むので、`time-zone = "UTC"` を指定してください。日付だけの値は、その日の終わりから数えます。日付や時刻でない文字列、値がひとつもない列、1 日より先の日付は失敗になります。

## コンピューターの負荷を通知する

`check-system` は、CPU、メモリ、ディスクのどれかの使用率が上限に達すると失敗します。そこから `failure` のホップで `notify` へ進むと、測った値を Webhook で送ります。

```toml
name = "このコンピューターの監視"

[[actions]]
name = "負荷の確認"
type = "check-system"
max-cpu = 90
max-memory = 90
max-disk = 85
seconds = 30
result-variable = "STATUS"

[[actions]]
name = "通知"
type = "notify"
url = "${WEBHOOK_URL}"
text = "負荷が高くなっています: ${STATUS}"

[[hops]]
from = "負荷の確認"
to = "通知"
when = "failure"
```

通知の本文は `負荷が高くなっています: CPU 97.2% (limit 90%), memory 41.0%, disk 62.3%` のようになります。Web UI のスケジュールや cron で定期的に実行します。上限に達している間は、確認のたびに通知します。`負荷の確認` に `retries = 2` と `retry-wait = 60` を足すと、3 回続けて上限に達したときだけ通知します。

コンテナの中では、CPU とメモリはコンテナの割り当てではなくホスト全体の値です。ディスクのうちシステム用に予約された領域は、使用中として数えます。

## パラメーター

値の中の `${NAME}` は[パイプライン](pipelines.ja.md#パラメーター)と同じく置き換えられます。値は `--param NAME=VALUE`、環境変数 `NAME`、`--env-file`、`[parameters]` の既定値の順に決まり、`${NAME:-文字列}` で代わりの値を書けます。知らない名前の `--param` はエラーになり、近い名前を提案します。`hoppin vars monthly.toml` で、すべての値と出どころを確認できます。

パイプライン・ワークフローのアクションは、既定で子の終了を待つ。`wait = false` は開始後すぐに次へ進み、`timeout-ms = "500"` は500ミリ秒後に停止を要求して、子が停止してから失敗分岐へ進む。時間には `"${TIMEOUT}"` のようなパラメーターも使える。停止は協調的なため、キャンセルを確認しないアクションやコネクタは、処理が終わるまで停止しない場合がある。待たない子はプロセスが動いている間は実行を続けることがあり、その結果やエラーは親に返らない。入れ子の「待たない」子は、外側のワークフローがタイムアウトしても終了を待たれず、実行が続く場合がある。

子パイプライン・子ワークフローには、子が宣言しているパラメーターのうち親にもあるものの値（パイプラインでは、宣言せずに `${NAME}` で使っている名前も。Hop の変数が子パイプラインに届くのと同じ）と、`params` に書いた値が渡されます。`params` の値には親のパラメーターを使えます。

## レイアウト

Web UI のエディター（「パイプライン」画面の「新規」→「ワークフロー」）は、各アクションを描く位置を `[layout]` セクション（`アクション名 = [x, y]`）に保存します。パイプラインファイルと同じで、実行時には使わず、省略や削除もできます。

## Apache Hop からの取り込み

`hoppin hop import monthly.hwf` は `monthly.hoppin.toml` を書き、実行するパイプラインとワークフローもそれぞれの Hop ファイルの隣に取り込みます（`load.hpl` → `load.hoppin.toml`）。[Apache Hop からの移行](hop-migration.ja.md#hoppin-hop-import)を参照してください。


Web エディターでは Apache Hop の `.hwf` ファイルを直接開くか、サーバーのフォルダー内から検索できます。ワークフローを開いても、子パイプライン・子ワークフロー・テストは自動では取り込まれません。実行前にそれぞれを取り込み、保存してください。

アクションの任意の `note` は値として保存され、エディターで複数行の文章として編集できます。Hop のアクションの説明は対応するアクションに取り込みます。

## Snowflake ウェアハウス

`type = "snowflake-warehouse"` の `operation` に `status`、`resume`、
`suspend`、`resize` を指定できます。`resize` では `size = "X-Small"`
のようにサイズを指定します。Adaptive ウェアハウスでは `enable` と
`disable` を使います。接続設定は `HOPPIN_SNOWFLAKE_*` 環境変数から
読みます。`connection = "名前"` を指定すると `HOPPIN_SNOWFLAKE_名前_*` を使います
（`snowflake-replace-staged` でも指定できます）。操作には Snowflake 側の権限が必要で、起動やサイズ変更により
クレジットが消費される場合があります。`status` は種類・状態・サイズを
アクション結果に表示します。サイズが返らない種類もあります。

アクションの各設定にも `[[setting_notes]]` で説明を付けられます。[パイプラインの設定への説明](pipelines.ja.md)と同じ形式で、実行には影響しません。
