# AI クライアント（MCP）

[English](mcp.md) | 日本語

`hoppin mcp` は標準入出力で動く [Model Context Protocol](https://modelcontextprotocol.io/) サーバーです。Claude などの AI クライアントから、ファイルの検査、変換、ロードの計画、パイプラインとワークフローの確認と実行、Apache Hop プロジェクトの解析と取り込みを Hoppin で実行できます。Claude Desktop の設定（`claude_desktop_config.json`）:

```json
{
  "mcpServers": {
    "hoppin": { "command": "hoppin", "args": ["mcp", "--root", "/Users/me/data"] }
  }
}
```

Claude Code: `claude mcp add hoppin -- hoppin mcp --root ~/data`

### Rust なしで入れる

0.8.37 から、[リリース](https://github.com/kent-tokyo/hoppin/releases/latest)に `hoppin-<バージョン>.mcpb` が付きます。Claude Desktop など MCPB に対応したクライアントでこのファイルを開き、データフォルダーを選びます。データベースの URL は任意です。1 つのファイルで macOS（Apple シリコンと Intel）、Windows x64、Linux x64 に対応します。ロード、パイプライン、ワークフローを実行するツールは含みません。使うには `hoppin` を入れて `--allow-execute` を付けて起動します。中のプログラムに Apple と Microsoft の署名はないため、初回の起動時に OS が確認を求めることがあります。

上の設定例を使うには、先に `cargo install hoppin --locked` か Windows 用 ZIP で `hoppin` を入れておきます。[MCP Registry](https://registry.modelcontextprotocol.io/) での名前は `io.github.kent-tokyo/hoppin` です（0.8.37 から登録）。通しの例は [Excel から MySQL](../examples/excel-to-mysql/README.ja.md) を参照してください。

| ツール | 内容 |
| --- | --- |
| `doctor` | バージョン、文字コード、接続先 |
| `inspect` | CSV / TSV / Excel ファイルの読み取り結果（JSON） |
| `convert` | 新しい CSV / .xlsx ファイルを書き出す（上書きしない） |
| `replace_plan` | Snowflake の期間洗い替えのドライラン |
| `db_check` | CJK の文字が失われるデータベース設定の確認 |
| `db_load_plan` | データベースへのロードのドライラン |
| `pipeline_check` | パイプラインやワークフローを実行せずに確認（`hoppin run --check`） |
| `pipeline_preview` | ローカルの入力を使って指定ステップをプレビュー。列型と件数、経路ごとに最大 100 行を返す |
| `hop_analyze` | Apache Hop のプロジェクトやファイルを Hoppin へ移す見通し（JSON） |
| `hop_import` | Hop のパイプライン、ワークフロー、ユニットテストを Hoppin の定義に変換（新しいファイルだけ） |
| `pipeline_steps` | パイプラインとワークフローのステップ種別、役割、設定項目を一覧表示 |
| `pipeline_validate` | 保存前の TOML やエディター形式の定義を検証。指定ステップをローカルデータで確認できる |
| `load_prepare`、`load_execute` | 端末で確認するためのロード計画を保存し、承認済みの計画を実行 |
| `load_run_status`、`load_run_history` | 承認済みロードの進捗や実行結果を取得 |
| `run_execute`、`test_execute` | `--allow-execute` を付け、`--review-dir` を指定していないセッションでパイプライン、ワークフロー、テストを実行 |

たとえば `pipeline_preview` に `{"definition":"sales.hoppin.toml","step":"月別集計"}` を渡すと、月別集計の結果を確認できます。`--allow-execute` は不要です。一時ディレクトリを使い、パイプラインの出力先には書き込みません。入力は設定したルート内のローカルファイルに限り、パラメーターには `params` または定義の既定値を使います。

保存前の定義は、`pipeline_validate` の `source` に TOML を渡すか、`pipeline` にエディター形式の定義を渡して検証できます。`step` を指定するとローカルデータでそのステップを確認し、警告とステップごとの拒否行数を返します。必要に応じて `base_dir` と `params` も指定できます。ステップを指定しない場合は、入力ファイルを開かずに定義を検証します。

確認済みの計画でロードするには、`--root DATA --review-dir REVIEWS --allow-execute` で起動します。計画と履歴の保存先には、データルートと重ならない既存の専用ディレクトリを指定します（Unix は `chmod 700 REVIEWS`）。`load_prepare` に `kind: "database"` と `db_load_plan` の引数、または `kind: "snowflake"` と `replace_plan` の引数を渡します。担当者は端末で `hoppin mcp review REVIEWS PLAN_ID` を実行し、SQL・入力・接続先・対象期間を確認して計画 ID を入力します。その後、MCP の `load_execute` に `plan_id` を渡すと、承認した入力のコピーを使って一度だけロードします。進捗、失敗箇所、取得できた拒否行数は実行後も `load_run_status` と `load_run_history` から確認できます。従来の `replace_execute` と `db_load_execute` はこの手順に移行します。実行中にホストが停止した場合は、接続先の状態を確認してから新しい計画を作成してください。

既定は安全側です。データを変更するツールは、`--allow-execute` を付けて起動しない限り提供しません。オプションはツールごとの許可リストで確認するため、クライアントが `--execute` を足すことはできません。`convert` と `hop_import` は新しいファイルだけを書きます。`--root DIR` を指定すると、すべてのパスをそのフォルダー内に限定します。パイプライン、ワークフロー、テストの中に書かれたファイルや、そこから実行する定義も対象です（実行中にしか決まらない `${NAME}` を含むパスは拒否します）。`shell` アクションを含むワークフローと、プログラムを起動する `external-udf` ステップを含むパイプラインは実行しません。接続設定はクライアントがサーバーを起動するときの環境変数（`env` に設定する `HOPPIN_DB_URL`、`HOPPIN_SNOWFLAKE_*`）からだけ読むため、パスワードが会話に入ることはありません。
