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

## 実行のしかた

- どのホップの行き先にもなっていないアクションから、ファイルの順に始まります。
- アクションのあと、そこから出るホップをファイルの順にたどります。`when = "success"`（既定）は成功したとき、`"failure"` は失敗したとき、`"always"` はどちらでもたどります。前の分岐が終わってから次のアクションを実行します。ただしアクションに `parallel = true` があれば、その先の分岐を同時に実行してすべての完了を待ちます。結果はすべての分岐が成功したときだけ成功です。
- ワークフローの結果は、最後に実行したアクションの結果です。失敗したアクションに `failure` のホップがあり、その先のアクションが成功すれば、ワークフローも成功です。
- `success` と `fail` のアクションは、その結果でワークフローをすぐに終えます。
- `hoppin run` はアクションごとに 1 行を表示し、成功なら 0、失敗なら 1 で終了します。`--json` を付けると結果を JSON で出力します（`ok`、`status`、アクションごとの `name`、`type`、`ok`、`message`、`seconds`）。

## アクション

どのアクションにも `name`、`type`、任意の `note` があります。どのアクションにも `retries = N`（失敗したら最大 N 回やり直す）、`retry-wait = 秒`（やり直しの間隔）、`parallel = true`（上記）を書けます。相対パスはワークフローファイルからの相対です。

| 種類 | キー | 内容 |
|---|---|---|
| `pipeline` | `file`, `params` | パイプライン定義を実行します。パイプラインが失敗すると失敗します。 |
| `workflow` | `file`, `params` | 子ワークフローを実行します。 |
| `sql` | `url`, `sql` | データベースで SQL を実行します。 |
| `file-exists` | `file` | ファイルがあれば成功します（ファイル名に `*` と `?` を使えます）。 |
| `copy-files` | `files`, `to`, `if-exists`, `subfolders`, `to-file` | 一致したファイルをフォルダー `to` にコピーします。同名のファイルがあるときは `if-exists = "fail"`（既定、失敗）、`"overwrite"`（上書き）、`"skip"`（残して次へ）、`"rename"`（`name_1.csv` などの別名）。`overwrite = true` は `"overwrite"` と同じです。`subfolders = true` で下のフォルダーのファイルも、`to` の下の同じフォルダーへコピーします。`to-file = true` では `to` がコピー先のファイル名です（一致するファイルは 1 つ）。 |
| `move-files` | 同上 | 一致したファイルを同じ設定で移動します。 |
| `delete-files` | `files` | 一致したファイルを削除します。 |
| `create-folder` | `folder` | フォルダー（と親フォルダー）を作ります。 |
| `log` | `text` | テキストを出力します。 |
| `wait` | `seconds` | 待ちます。 |
| `notify` | `url`, `text` | Webhook（Slack、Teams、独自のもの）に `{"text": ..., "workflow": ...}` を送ります。届かないときやエラーが返ったときは失敗するので、失敗のホップで扱えます。 |
| `success` | | ワークフローを成功で終えます。 |
| `fail` | `message` | ワークフローを失敗で終え、メッセージを表示します。 |

`files` には、最後の部分に `*` と `?` を含められるパス（例: `inbox/売上_*.csv`）か、フォルダー（中のファイルが対象）を指定します。

## パラメーター

値の中の `${NAME}` は[パイプライン](pipelines.ja.md#パラメーター)と同じく置き換えられます。値は `--param NAME=VALUE`、環境変数 `NAME`、`--env-file`、`[parameters]` の既定値の順に決まり、`${NAME:-文字列}` で代わりの値を書けます。知らない名前の `--param` はエラーになり、近い名前を提案します。`hoppin vars monthly.toml` で、すべての値と出どころを確認できます。

子パイプライン・子ワークフローには、子が宣言しているパラメーターのうち親にもあるものの値と、`params` に書いた値が渡されます。`params` の値には親のパラメーターを使えます。

## レイアウト

Web UI のエディター（「パイプライン」画面の「新規」→「ワークフロー」）は、各アクションを描く位置を `[layout]` セクション（`アクション名 = [x, y]`）に保存します。パイプラインファイルと同じで、実行時には使わず、省略や削除もできます。

## Apache Hop からの取り込み

`hoppin hop import monthly.hwf` は `monthly.hoppin.toml` を書き、実行するパイプラインとワークフローもそれぞれの Hop ファイルの隣に取り込みます（`load.hpl` → `load.hoppin.toml`）。[Apache Hop からの移行](hop-migration.ja.md#hoppin-hop-import)を参照してください。

