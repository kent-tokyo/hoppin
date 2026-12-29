# データの欠落と重複を防ぐ仕組み

[English](data-integrity.md) | 日本語

取り込みが途中で止まる、2 回実行される、想定外のファイルが混ざる。こうしたときに行が抜けたり、二重に入ったりします。このページは、Hoppin が対処する状況と、それぞれで使う機能、形式手法で検証した範囲をまとめたものです。

ここでいう形式手法は 2 つです。処理の順序（停止、同時実行、再試行で何が起きるか）を [TLA+](../formal/tla/README.md) でモデル検査すること。計算を [Lean 4](../formal/README.md) で証明し、実際のプログラムの結果と突き合わせること。どちらも該当部分の設計の検証であり、エンジン全体の証明ではありません。[限界](#限界)もあわせて読んでください。

## 状況ごとの対処

| 起きうること | 使う機能 | 検証 |
|---|---|---|
| 増分ロードが途中で止まり、行が抜ける・二重に入る | [`--atomic-incremental`](recoverable-runs.ja.md#データベースの-atomic-増分実行) | TLA+ `AtomicIncremental` |
| 通常の増分ロードで、書けていない行より先に読み取り位置が進む | 標準の動作。出力は upsert にする | TLA+ `Checkpoint` |
| 増分ロードが行を読み直す、同じ値や NULL を持つ後から追加された行を飛ばす | 標準の動作。同じ値の行は [`incremental-key`](pipelines.ja.md#増分ロード) で区別する | Lean 4 の[読み取り位置](../formal/checkpoint/README.md) |
| 集計・結合・`unique` が別々のキーを同じものとして扱う | パイプラインの実行 | Lean 4 の[キー](../formal/keys/README.md) |
| 止まった取り込みを 2 回再開して、二重に書く | [`--recoverable` と `--resume`](recoverable-runs.ja.md) | TLA+ `Recovery` |
| ステージ経由の Snowflake 置換が止まり、新旧が混ざる | ワークフローの[ステージ置換](hop-snowflake-migration-safety.ja.md) | TLA+ `SnowflakeReplace` |
| 期間指定の洗い替えで対象外の行が消える、再実行で結果が変わる | [`hoppin replace` / `hoppin db load`](period-replace.ja.md) | Lean 4 の[期間](../formal/period/README.md)と[洗い替え](../formal/replace/README.md) |
| ファイルがない月のデータを消してしまう | `--on-missing`（既定は `skip`） | Lean 4 の[欠けた月](../formal/missing/README.md) |
| 予定時刻の実行が 2 回始まる、記録なしに飛ばされる | `hoppin serve` のスケジュール | TLA+ `Scheduler` |
| 途中のステップが失敗したのに一部の出力が書かれる | パイプラインの実行 | TLA+ `Graph` |
| 端数処理で金額がずれる | `round` などの丸め関数 | Lean 4 の[丸め](../formal/rounding/README.md) |
| 書き出した CSV を読み直すと値が変わる | パイプラインの実行 | Lean 4 の[CSV](../formal/csv/README.md) |
| 結合で行が抜ける・増える | パイプラインの実行 | Lean 4 の[結合](../formal/join/README.md) |
| 同じ入力を取り込み直すと行が二重に入る | `mode = "upsert"` | Lean 4 の[upsert](../formal/upsert/README.md) |
| しきい値ちょうどの割合を誤って判定する | `quality-gate` | Lean 4 の[品質ゲート](../formal/gate/README.md) |
| 小数点以下のずっと後ろだけが違う値を同じとみなす | パイプラインの実行 | Lean 4 の[小数](../formal/decimal/README.md) |
| 現在の版より前の日付の変更で、`dimension` の履歴の期間が重なる | 標準の動作。その行は拒否される | Lean 4 の[ディメンション](../formal/dimension/README.md) |
| メモリに収まらない集計が、収まる場合と違う結果になる | パイプラインの実行 | Lean 4 の[退避](../formal/spill/README.md) |

権限、変更の承認、環境間の移送の検証は [formal/](../formal/README.md) にあります。

このほか、期間指定の洗い替えは、対象テーブルに触る前にファイルを確認し（期間外の行、行のない月、合計）、1 つのトランザクションで入れ替え、取込履歴を残します。[`hoppin run --check`](design-check.ja.md) は、再試行で行が二重に入る設計を警告します。

## 値の扱い

そのままでは保てない値を Hoppin がどう扱うかです。形式手法ではなくテストで確かめています。

| 値 | 扱い |
|---|---|
| 計算（`calc`、`sum`、`avg`）で 28 桁を超える数値や結果 | 行を除外するか実行を止めます。黙って丸めません。`/` と `avg` の丸め方は[パイプライン](pipelines.ja.md)を参照 |
| `dimension` のキーや追跡列の NULL と空文字 | 別の値（Oracle は同じものとして保存するため、Oracle では同じ） |
| `dimension` の文字列列の `"001"` と `"1"` | 別の値。数値の列は数値として比較します |
| MySQL・PostgreSQL の列が保てるより細かい秒の小数を持つ時刻 | ロードを止めます。SQL Server の `datetime2` 列は**検査せず**、丸められます |
| 増分読み込みの末尾に、同じ値とキーを持つ行が複数ある | 後から追加される同様の行は読み落とすと警告します |
| 数値と文字列が混在する SQLite の列 | `hoppin db check --table` で警告します。通常の実行では警告しません |

## 限界

- モデルは Rust のコードそのものではありません。テストと照合で両者をつないでいますが、モデルの証明はプログラムの証明ではありません。
- TLA+ が調べるのは小さな範囲（数行、2〜3 プロセス、数回の障害）で、すべての規模ではありません。
- データベースのトランザクションが不可分であること、主キーが二重挿入を拒むこと、状態ファイルの置き換えが壊れないことを前提にしています。
- 通常の増分ロードで出力が追記の場合、出力の後、位置の保存の前に止まると行が二重に入ることがあります。upsert か `--atomic-incremental` を使ってください。
- 保存した読み取り位置より前に並ぶ行が後から追加されると、増分ロードは読みません。遅れて届くデータには `lookback` を使ってください。
- upsert をもう一度実行すると、キーが空の行はまた追加されます（空のキーはどの行とも一致しません）。そうした行は除くか、キーを埋めてください。
- 1 つのパイプラインの複数の出力は順番に確定します。途中で確定に失敗すると、先の出力は書かれたままになります。
- 外部への影響（REST 呼び出し、shell アクション、ファイル移動）は対象外です。
- テストで本物の Snowflake アカウントは使っていません。Snowflake の挙動はモデル化と代役でのテストです。

## 検証を動かす

それぞれの実行方法は [formal/](../formal/README.md) を参照してください。対象のコードが変わると CI で実行されます。
