# pure Rust の範囲

[English](native-code.md)

Hoppin は pure Rust を目指しています。Rust コンパイラーが検査するコードだけで書き、C コンパイラーなしでビルドできる状態です。このページでは、現在どこまで実現できているかを示します。

## pure Rust の部分

- **Hoppin 自身のコード**: エンジン、読み書き、コネクタ、サーバー、コマンドラインはすべて Rust で、独自の C / C++ コードはありません。Web UI は TypeScript、Python パッケージは Rust のエンジンを呼ぶ薄い層です。
- **CSV と Excel の読み込み（依存ライブラリーを含む）**: ライブラリーの feature `csv` と `excel`、クレート `hoppin-csv`、`hoppin-excel`、`hoppin-encoding`、`hoppin-core` は、C コンパイラーなしでビルドでき、システムの C ライブラリーも必要ありません。
- **ほとんどのコネクタと形式**: PostgreSQL、MySQL、SQL Server、Oracle、Snowflake、Cassandra、Kafka、SFTP のクライアントと、Parquet、Avro、Arrow、Access の読み込みは Rust です。Oracle の Instant Client も不要です。暗号化通信と zstd には、次の表のライブラリーを使います。
- **`javascript` ステップとメモリ割り当て**: ステップは `unsafe` コードのない [quickjs-oxide](https://crates.io/crates/quickjs-oxide) で動きます。コマンドと Python パッケージのメモリ割り当てには [stoolap-jemalloc](https://crates.io/crates/stoolap-jemalloc) を使います。どちらも 2026 年 10 月に初めて公開されたライブラリーです。

## C・アセンブリが残っている部分

`hoppin` コマンドと、ライブラリーの feature `pipeline`、`db`、`hop` には、依存ライブラリーを通じて次のものが含まれます。すべて実行ファイルに組み込まれるため、別途インストールするものはありませんが、ソースからのビルドには C コンパイラーが必要です。

| ライブラリー | 用途 | 残っている理由 |
| --- | --- | --- |
| AWS-LC（`aws-lc-sys`） | TLS と、S3・Azure・Google Cloud の署名 | SQL Server、Oracle、Snowflake のクライアントが組み込んでいる。pure Rust の `rustls-rustcrypto` は、本番で使わないよう開発元が明記している |
| SQLite（`libsqlite3-sys`） | SQLite データベース、`sql` ステップ、サーバーの履歴 | Rust で書き直した Turso は 1.0 前で、互換性も完全ではない |
| zstd（`zstd-sys`） | Parquet、Avro、Arrow、アーカイブの zstd | Rust 移植版は実験的な先行版で、圧縮側はまだ書き直しの途中 |

[external-udf ステップ](generic-reliability.ja.md)では、利用者が用意した共有ライブラリーも読み込めます。パイプラインで指定しない限り、何も読み込みません。

## zstd の Rust 移植版を試す

`cargo install hoppin --features rust-zstd` でインストールすると、すべての形式の zstd を、C ライブラリーの代わりに Rust 移植版（libzstd-rs-sys）で読み書きします。開発元が実験的としているため、配布バイナリでは使っていません。x86-64 の Linux と macOS では、アセンブリ 1 ファイルのビルドに C コンパイラーが必要です。

## この状態を保つ仕組み

依存ライブラリーが変わるたびに `scripts/check_native.py` を実行します。表にないライブラリーがネイティブコードをビルドするとき、表のライブラリーが不要になったとき、CSV と Excel の読み込みにネイティブコードが入ったときは失敗します。
