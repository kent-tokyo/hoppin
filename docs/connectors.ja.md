# コネクタごとの検証状況

[English](connectors.md) | 日本語

データベースや外部サービスのコネクタを、何に対して確認したかの一覧（0.8.40 時点）。代役サーバーでのテストは、Hoppin の送受信が想定どおりであることを示すもので、実際のサービスが受け付けることは示さない。本番の処理を移す前に、自分の環境のコピーで試すこと。

## 実際のサーバーで自動テストしている

[データベース用のワークフロー](../.github/workflows/db.yml) が、`main` のデータベース関係のコードが変わったときと週 1 回実行する（プルリクエストごとではない）。SQLite はすべての CI でテストする。

| コネクタ | テストに使うサーバー |
|---|---|
| PostgreSQL | PostgreSQL 17 |
| MySQL | MySQL 8.4 |
| MariaDB | MariaDB 11 |
| SQL Server | SQL Server 2022 |
| Oracle | Oracle Database Free 23 |
| SQLite | 同梱ライブラリ |
| Kafka | Apache Kafka 3.9 |
| MongoDB | MongoDB 8 |
| LDAP・LDAPS | OpenLDAP 1.5 |
| Neo4j | Neo4j 5 |
| SFTP | OpenSSH サーバー |

次は[クエリサーバー用のワークフロー](../.github/workflows/query-servers.yml)が同じように実行します。

| コネクタ | テストで使うサーバー |
|---|---|
| ClickHouse | ClickHouse 25.8 |
| Elasticsearch、OpenSearch | Elasticsearch 9.2、OpenSearch 3.3 |
| Trino（入力のみ） | Trino 484 |

## エミュレーターで自動テストしている

| コネクタ | サービスの代わり | 未確認 |
|---|---|---|
| Amazon S3 | moto | 実際の AWS アカウント |

## テスト用に書いた代役サーバーだけ

CI では実際のサーバーを動かしていない。「手作業の確認」は開発中に一度行ったもので、その後のリリースでは繰り返していない。

| コネクタ | 手作業の確認 |
|---|---|
| FTP・FTPS | pyftpdlib と vsftpd |
| Azure Blob Storage | Azurite エミュレーター（実アカウントではない） |
| Google Cloud Storage | fake-gcs-server エミュレーター（実アカウントではない）。16 MB を超えるアップロードは試せていない |
| pgvector（Hop から取り込んだ行） | pgvector を入れた PostgreSQL サーバー |
| CockroachDB、YugabyteDB、TiDB | 基本的な投入。[制限事項](databases.ja.md)を参照 |
| Firebird | 記録なし |
| Cassandra、ScyllaDB | 記録なし |
| DynamoDB | なし。AWS では一度も実行していない |
| Memgraph、FalkorDB | 記録なし |
| Apache AGE | 記録なし |
| HTTP・REST API | 記録なし |

## 実際のサービスに一度も接続していない

| コネクタ | テスト |
|---|---|
| Snowflake | モックのみ。[アカウントを確認する任意実行のワークフロー](snowflake.ja.md)はあるが、実行したことはない |
