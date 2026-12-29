# Web UI で除外行を修正して再投入する

`hoppin run --recoverable` で保存した実行が対象です。元の実行ディレクトリ、パイプライン定義、接続設定、パラメーターを用意してください。対応する入力・出力や CLI の手順は [復旧機能の仕様](recoverable-runs.md) に記載しています。

1. Web UI の「復旧」を開きます。「実行ディレクトリ」と「パイプライン定義のパス」には、サーバー上のパスを指定します。パラメーターがある場合は `{"name":"value"}` のように値を文字列で指定して、「開く」を押します。
2. ステップ、列、除外理由、処理済みかどうかで行を絞り込みます。値を直接編集するか、「修正 JSON を読み込む」で `[{"id":1,"set":{"amount":"42"}}]` の形式のファイルを読み込みます。
3. 「修正内容を検証」を押します。この時点ではデータベースに書き込みません。修正内容はすべて検証し、変換後の出力は先頭 100 行まで表示します。
4. 検証エラーとプレビューを確認し、「検証済みの行を再投入」を押します。検証に通った修正が行ごとに確定し、処理件数と失敗した行が表示されます。

画面を離れても、サーバーが起動している間は再投入が続きます。サーバーを再起動したとき、復旧画面を開いたままであれば、実行を開き直して画面に残った修正を再検証できます。ブラウザーを再読み込みする場合は、修正 JSON を手元に残してください。確定済みの行は、データベースに記録した復旧情報で判別します。

復旧作業には既定のローカル接続を使ってください。Web UI にユーザー認証はありません。セッションはサーバーのメモリに最大 8 件保存され、30 分以上操作がないものから削除されます。

欠落・重複の検証範囲は[データの欠落と重複を防ぐ仕組み](data-integrity.ja.md)を参照。

## CLI で復旧する

```sh
hoppin run --recoverable ./run-001 pipeline.toml
hoppin run --resume ./run-001 --connection 'output=sqlite:///path/data.db?mode=rwc'
hoppin rejects show --run ./run-001 --id 1
hoppin rejects list --run ./run-001
hoppin rejects replay --run ./run-001 --id 1 --pipeline pipeline.toml --set 'amount=42'
hoppin rejects replay --run ./run-001 --id 1 --pipeline pipeline.toml --set 'amount=42' --execute
hoppin rejects replay-batch --run ./run-001 --pipeline pipeline.toml --corrections fixes.json
```

`output` は出力ステップ名に置き換える。接続は出力ごとに指定し、URL は認証情報を含め元と同じ必要がある。再開は保存済みの出力を使い、入力を読み直さない。`replay` は既定で検証だけを行い、`--execute` で修正行を書き込む。確定した行と復旧の目印は同じトランザクションに入るため、結果が不明なまま再試行しても二重に挿入されない。出力は個別に確定するので、再開が終わるまで一部の出力だけが見えることがある。再開の可能性がある間は `hoppin_recovery_commits` テーブルを消したり書き換えたりしないこと。

対応するのは、ローカルの CSV・Excel 入力と、追記のみの PostgreSQL・SQLite・MySQL 出力。増分入力、ほかの出力モード、外部への副作用は拒否する。再投入できるのは `cast` か `validate` で除外された行で、型付きの除外行、主キー、出力 1 つ、対応する下流の経路 1 本が必要。すでにあるキーは上書きせず拒否する。保存ファイルは整合性を確認し、壊れていたりパイプラインが変わっていたりすると再投入できない。実行ディレクトリには除外値を含む入力由来のデータがあるので、適切に保護する（Unix では 0700 で作成する）。

`rejects list` は `--step`、`--column`、`--reason` で絞れる。`--status resolved` / `unresolved` は元の出力の `--connection` も必要。`replay-batch` の修正ファイルは `[{"id":1,"set":{"amount":"42"}}]` の形式で、行ごとに確定し、失敗があれば終了コード 2。

## データベースの atomic 増分実行

出力先データベース内で固定のジョブ名を使い、開始も再開も同じコマンドで行う。位置はデータベースに保存されるので、同じ設定と接続なら別のマシンから再開できる。

```sh
hoppin run --atomic-incremental orders --batch-size 10000 orders.toml
```

入力は `incremental` を指定した PostgreSQL・SQLite・MySQL のテーブルの `db-input`。同じ値の行は元の主キーで順序を決め、`incremental-key` を指定する場合は主キー全体を含める。カーソル列は非 NULL。`lookback` がなければ、入力は新しい行がカーソル順に増える必要があり、遅れて届いた行や後ろの変更は別途照合する。経路は select、remove、rename、cast、validate、map、if-null、pass と、データベース出力 1 つまで。除外行が出ると、そのバッチは確定前に止まる。MySQL の出力と台帳は InnoDB が必要で、MariaDB はこのモードの対象外。解決後の設定が変わると、確定済みジョブは拒否する。台帳は出力データと一緒にバックアップする。

`lookback` と upsert を使う条件は [atomic 増分の Lookback](atomic-lookback.ja.md) を参照。

### 古い訂正の照合

lookback 付きの upsert ジョブが完了した後、通常の位置を進めずに、固定した時点の入力と照合できる。

```sh
hoppin run --atomic-incremental orders --reconcile \
  --missing-keys missing-orders.csv orders.toml
hoppin run --atomic-incremental orders --reconcile \
  --reconcile-from '2026-12-01 00:00:00' \
  --reconcile-until '2026-12-02 00:00:00' \
  --missing-keys missing-orders-dec01.csv orders.toml
```

範囲は任意で、`[from, until)` の半開区間。値が違う行だけを更新し、出力にしかない行は削除せず、そのキーを新しい CSV に書き出す（既存ファイルは上書きしない）。変換後の行は一時ディスクに保存し、1 つの出力トランザクションで確定するため、入力量に応じた容量と大きなトランザクションが必要になる。型の丸めや暗黙の数値・日時変換が起きる値は拒否する。確定前に停止すれば取り消され、確定後でレポート公開前に停止した場合は、未使用の別のパスで再実行する。異常終了した場合は、一時ディレクトリの `hoppin-reconcile-*` を、プロセスが動いていないことを確かめて削除する。過去の変更履歴の再現や、入力側の削除の反映はしない。

