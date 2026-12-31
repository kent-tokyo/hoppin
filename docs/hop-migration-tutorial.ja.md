# Apache Hop から Hoppin へ移行するチュートリアル

[English](hop-migration-tutorial.md) | 日本語

Apache Hop の売上パイプライン（`.hpl`）を Hoppin の TOML に変換し、同じ入力で結果を確かめます。サンプルは CSV を読み、金額と区分で行を絞り、列名を変更して月次ファイルに書き出します。

Hoppin 0.8.5 以降と、`git`、`mktemp`、`cat` が使えるシェルを用意してください。Windows では Git Bash でも手順を進められます。手順 1〜4 は Hoppin だけで試せます。手順 5 では Apache Hop を実行して実際の出力を比べます。

## 1. サンプルと入力 CSV を用意する

```sh
cargo install hoppin --locked
hoppin --version

workdir=$(mktemp -d)
cd "$workdir"
git clone --depth 1 https://github.com/kent-tokyo/hoppin.git source
cp "source/fixtures/hop/convert/売上変換.hpl" .

cat > "売上_202612.csv" <<'CSV'
伝票番号,区分,金額,備考
S-0001,通常,12000,
S-0002,返品,-500,Negative amount
S-0003,サンプル,0,Excluded category
S-0004,通常,1980,
CSV
```

すでに Hoppin が入っていれば、インストールは省略できます。以降のコマンドは作業フォルダーで実行します。パイプラインは `YM=202612` を受け取ると、定義ファイルと同じフォルダーにある `売上_202612.csv` を読みます。

## 2. 診断結果から変換の可否を確認する

```sh
hoppin hop analyze "売上変換.hpl"
```

レポートの `Files:` に、このサンプルは `Ready with warnings` と表示されます。CSV の NULL の表し方、重複したヘッダー、不正な行、言語・地域による値の解釈に差が出る可能性があるためです。診断はファイルを変換できるかの判定なので、出力は手順 4 と 5 で確認します。

## 3. TOML に変換して列と入出力先を調べる

```sh
hoppin hop import "売上変換.hpl"
hoppin run --check --param YM=202612 "売上変換.hoppin.toml"
```

インポートすると、元の `.hpl` の隣に `売上変換.hoppin.toml` ができます。TOML を開き、入力が `売上_${YM}.csv`、出力が `out/売上_${YM}.csv` になっていることを確認します。各ステップの列と型は `run --check` の結果で確認できます。`--check` は出力 CSV を作りません。相対パスを保つため、この例では TOML を元の `.hpl` と同じ場所に置きます。

## 4. Hoppin で実行して期待した 2 行が出るか確かめる

```sh
hoppin run --param YM=202612 "売上変換.hoppin.toml"
cat "out/売上_202612.csv"
```

4 行を読み、金額が負の行と対象外の区分を 1 行ずつ除きます。エラーによる除外は 0 行です。出力は次の 2 行です。

```csv
SALES_NO,AMOUNT,区分,取込区分
S-0001,12000,通常,月次
S-0004,1980,通常,月次
```

## 5. 同じ入力で Apache Hop を実行して出力を比べる

[Apache Hop をインストール](https://hop.apache.org/download/)します。次の例では、Apache Hop 2.20.0 の配布物に含まれる `default` プロジェクトの `local` 実行構成を使います。サンプルにデータベース接続はありません。コマンドは macOS・Linux 用です。Windows では `hop-run.bat` を使えます。実行構成や環境の指定方法は [Hop Run の公式マニュアル](https://hop.apache.org/manual/latest/hop-run/index.html)を参照してください。

Hop も同じ相対パスへ出力するので、先に Hoppin のファイルを別名で保存します。`HOP_HOME` には `hop-run.sh` があるフォルダーを指定してください。

```sh
cp "out/売上_202612.csv" hoppin-output.csv
HOP_HOME=/path/to/apache-hop
"$HOP_HOME/hop-run.sh" --file="$PWD/売上変換.hpl" \
  --project=default --runconfig=local --parameters=YM=202612
hoppin compare-csv "out/売上_202612.csv" hoppin-output.csv
```

`compare-csv` はヘッダーと各行のフィールドを順番に照合します。一致すると `Equal: 2 rows compared.` と表示されます。終了コードは一致が `0`、差分ありは `2`、読み込みなどのエラーは `1` です。差分があれば、行と列を手がかりに入力値、型、書式、フィルター条件を調べます。

`hop compare` は元の `.hpl` をその場で変換し、一時ファイルに書いた結果を Hop の出力と比べます。手順 3 で作った TOML を編集した場合は、`run` と `compare-csv` で編集後の結果を確認します。

```sh
hoppin hop compare --param YM=202612 \
  --hop-output "out/売上_202612.csv" "売上変換.hpl"
```

## 自分の Hop プロジェクトに適用する

1. プロジェクトを検証用にコピーします。`project-config.json`、`metadata/`、参照先の `.hpl` と `.hwf` を含めます。環境ファイルが別の場所にある場合は、診断と変換に `--env PATH` で検証用の Hop 環境 JSON を指定します。
2. `hoppin hop analyze ./hop-project` で全体を診断し、副作用の少ないパイプラインから試します。変数、接続先、相対パス、変換時の警告を確認します。複数の出力がある場合は、出力ごとに確かめます。
3. Hop と Hoppin を同じ入力・パラメーターで実行し、出力先を検証用に切り替えます。行数や合計のほか、NULL、日付、桁数、エラー行も比較します。DB 出力は検証用テーブルへ書き、キーで突き合わせます。
4. `.hwf` は子パイプラインの結果を確認してから移します。ワークフロー全体で実行順序、失敗時の分岐、再実行の結果を確認します。

## 取り込めないものがあるとき

`hop analyze` は各ファイルを 5 つの結果に分けます。`Ready` か `Ready with warnings` から始めます。

| 結果 | すること |
| --- | --- |
| `Ready` | 取り込んで実行し、比べる。 |
| `Ready with warnings` | 取り込んで、注意を 1 件ずつ自分のデータで確認する。 |
| `Partial` | 手で直す箇所か、動きが違う箇所が注意に出る。Hop か取り込んだ定義を直すか、そのパイプラインは Hop に残す。 |
| `Planned` / `Unsupported` | Hop に残すか、[Hoppin のステップ](pipelines.ja.md)で書き直す。 |

`hoppin hop import --dry-run --json ./hop-project` は、ファイルを書かずにプロジェクト全体を確認します。足りない機能ごとに止まるパイプラインの数を数えると、どの書き直しから効くかがわかります。

コマンドの詳細や対応する Transform・アクションは [Apache Hop からの移行リファレンス](hop-migration.ja.md)を参照してください。変換後の定義は [パイプライン](pipelines.ja.md) と [ワークフロー](workflows.ja.md) の形式で編集できます。
