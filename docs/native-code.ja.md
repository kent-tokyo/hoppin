# pure Rust の範囲

[English](native-code.md)

Hoppin は pure Rust を目指しています。Rust コンパイラーが検査するコードだけで書き、C コンパイラーなしでビルドできる状態です。このページでは、現在どこまで実現できているかを示します。

## pure Rust の部分

- **Hoppin 自身のコード**: エンジン、読み書き、コネクタ、サーバー、コマンドラインはすべて Rust で、独自の C / C++ コードはありません。Web UI は TypeScript、Python パッケージは Rust のエンジンを呼ぶ薄い層です。
- **CSV と Excel の読み込み（依存ライブラリーを含む）**: ライブラリーの feature `csv` と `excel`、クレート `hoppin-csv`、`hoppin-excel`、`hoppin-encoding`、`hoppin-core` は、C コンパイラーなしでビルドでき、システムの C ライブラリーも必要ありません。
- **ほとんどのコネクタと形式**: PostgreSQL、MySQL、SQL Server、Oracle、Snowflake、Cassandra、Kafka、SFTP のクライアントと、Parquet、Avro、Arrow、Access の読み込みは Rust です。Oracle の Instant Client も不要です。暗号化通信と zstd には、次の表のライブラリーを使います。

## C・アセンブリが残っている部分

`hoppin` コマンドと、ライブラリーの feature `pipeline`、`db`、`hop` には、依存ライブラリーを通じて次のものが含まれます。すべて実行ファイルに組み込まれるため、別途インストールするものはありませんが、ソースからのビルドには C コンパイラーが必要です。

| ライブラリー | 用途 | 残っている理由 |
| --- | --- | --- |
| AWS-LC（`aws-lc-sys`） | TLS と、S3・Azure・Google Cloud の署名 | SQL Server、Oracle、Snowflake のクライアントが組み込んでいる。pure Rust の `rustls-rustcrypto` は、本番で使わないよう開発元が明記している |
| SQLite（`libsqlite3-sys`） | SQLite データベース、`sql` ステップ、サーバーの履歴 | Rust で書き直した Turso は 1.0 前で、互換性も完全ではない |
| zstd（`zstd-sys`） | Parquet、Avro、Arrow、アーカイブの zstd | Rust 移植版は実験的な先行版で、圧縮側はまだ書き直しの途中 |
| mimalloc（`libmimalloc-sys`） | コマンドと Python パッケージのメモリ割り当て | システムの割り当てに替えると、100 万行のパイプラインで 1.8〜6.6 倍の時間がかかった（Linux、4 コア、2027 年 1 月） |
| QuickJS（`rquickjs-sys`） | `javascript` ステップ（feature `javascript`） | メモリや時間を使いすぎるスクリプトを止めているが、Rust 製エンジンの Boa にはその設定がない |

[external-udf ステップ](generic-reliability.ja.md)では、利用者が用意した共有ライブラリーも読み込めます。パイプラインで指定しない限り、何も読み込みません。

## この状態を保つ仕組み

依存ライブラリーが変わるたびに `scripts/check_native.py` を実行します。表にないライブラリーがネイティブコードをビルドするとき、表のライブラリーが不要になったとき、CSV と Excel の読み込みにネイティブコードが入ったときは失敗します。
