# コンテナーイメージ

[English](README.md) | 日本語

チェックアウトしたリポジトリから Docker でビルドします。

```sh
docker build -t hoppin:local .
docker run --rm hoppin:local --version
docker run --rm -v "$PWD/data:/data:ro" hoppin:local inspect /data/input.csv
```

イメージには Hoppin の CLI と Web UI が含まれます。既定ではヘルプを表示します。イメージ名の後に Hoppin のコマンドを指定してください。UID・GID は 65532、作業ディレクトリは `/work` です。マウントする入出力ディレクトリは、この UID からアクセスできる権限にしてください。Git と OS の資格情報ストアは含まないため、必要な接続情報は環境変数やマウントしたファイルで渡します。

Web UI を手元で使う例です。

```sh
docker run --rm -p 127.0.0.1:4580:4580 \
  -v "$PWD/work:/work" hoppin:local serve --host 0.0.0.0 --no-keychain
```

サーバーが表示する `?token=…` 付きの URL を開いてください（`docker logs` で再表示できます）。毎回同じトークンを使うには `-e HOPPIN_SERVE_TOKEN=…` を指定します。

アクセス制御はこのトークンだけで、通信は暗号化されない HTTP です。ホスト側の公開先をループバックに限定しても、同じネットワーク上のほかのコンテナーからはポートに接続できる場合があります。分離したネットワークを使い、信頼できない利用者へ公開しないでください。実行履歴を保存する場合、マウント先は UID 65532 から書き込める必要があります。`--no-history` では履歴とスケジュールを永続化しません。

コンテナーの CI はイメージをビルドし、非 root の CLI、CP932 入力、組み込み Web UI を検証します。完成イメージをスキャンし、修正が公開されている重大な脆弱性を検出すると失敗します。静的リンクされた Rust の依存関係にあるすべての脆弱性を検出できる保証はありません。この Dockerfile はローカルイメージを作成するもので、レジストリへの公開は行いません。
