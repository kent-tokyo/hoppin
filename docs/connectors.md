# What each connector is tested against

English | [Japanese](connectors.ja.md)

How far each database and service connector has been checked, as of 0.8.40.
A test against a stand-in shows that Hoppin sends and reads what we expect. It
does not show that the real service accepts it. Before moving a production job,
try it on a copy of your own system.

## Real server, tested automatically

The [database workflow](../.github/workflows/db.yml) runs these when the
database code changes on `main` and once a week, not on every pull request.
SQLite is tested in every CI run.

| Connector | Server in the tests |
|---|---|
| PostgreSQL | PostgreSQL 17 |
| MySQL | MySQL 8.4 |
| MariaDB | MariaDB 11 |
| SQL Server | SQL Server 2022 |
| Oracle | Oracle Database Free 23 |
| SQLite | bundled library |
| Kafka | Apache Kafka 3.9 |
| MongoDB | MongoDB 8 |
| LDAP and LDAPS | OpenLDAP 1.5 |
| Neo4j | Neo4j 5 |
| SFTP | OpenSSH server |

The [query server workflow](../.github/workflows/query-servers.yml) does the
same for these:

| Connector | Server in the tests |
|---|---|
| ClickHouse | ClickHouse 25.8 |
| Elasticsearch, OpenSearch | Elasticsearch 9.2, OpenSearch 3.3 |
| Trino (input only) | Trino 484 |

## Emulator, tested automatically

| Connector | Stand-in for the service | Not checked |
|---|---|---|
| Amazon S3 | moto | a real AWS account |

## Only a stand-in written for the tests

No real server runs in CI. "Tried by hand" is a check made once during
development; it is not repeated for later releases.

| Connector | Tried by hand |
|---|---|
| FTP and FTPS | pyftpdlib and vsftpd |
| Azure Blob Storage | the Azurite emulator, not a real account |
| Google Cloud Storage | the fake-gcs-server emulator, not a real account; uploads over 16 MB could not be tried |
| pgvector (rows imported from Hop) | a PostgreSQL server with pgvector |
| CockroachDB, YugabyteDB, TiDB | basic loads; see [their limits](databases.md#compatible-databases) |
| Firebird | no record |
| Cassandra, ScyllaDB | no record |
| DynamoDB | no; never run against AWS |
| Memgraph, FalkorDB | no record |
| Apache AGE | no record |
| HTTP and REST APIs | no record |

## Never connected to the real service

| Connector | Tests |
|---|---|
| Snowflake | mocks only. [An opt-in workflow](snowflake.md) can check an account, and it has not been run |
