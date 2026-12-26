# Apache Hop parity plan

English | [Japanese](hop-parity.ja.md)

Why the [roadmap](../../ROADMAP.md) puts catching up with Apache Hop first, and how. Based on a review of Hoppin 0.1.3 (source, roadmap, open pull requests) against the Apache Hop user manual on 2026-12-16. This is a static review of features, not a measurement. The table below is the state at 0.1.3; since then 0.3.1–0.5.0 added several inputs and outputs, branches and merges, the standard transforms (calculations, joins, lookups, aggregation, sorting, pivots, validation), workflows, variables and environments, and `.hpl` / `.hwf` import (see the [changelog](../../CHANGELOG.md)).

## Where Hoppin stands

◎ complete, ○ basic, △ partial, × not found in the code.

| Feature | Apache Hop | Hoppin | Priority |
|---|---|---|---|
| CSV input / output | ◎ | ◎ | Keep |
| Excel input / output | ◎ | ◎ | Keep |
| Japanese / Chinese / Korean data | ○ | ◎ | Keep |
| Database input / output | ◎ | ○ | High |
| Snowflake | ◎ | ○ | High |
| Monthly / yearly period replace | ○ | ◎ | Keep |
| Basic column transforms | ◎ | △ | Top |
| Calculations and string functions | ◎ | △ | Top |
| Conditional routing | ◎ | △ | Top |
| Several inputs and outputs | ◎ | × | Top |
| Joins and master-data lookups | ◎ | × | Top |
| Aggregation and grouping | ◎ | × | Top |
| Sorting and deduplication | ◎ | × | Top |
| Pivot / unpivot | ◎ | × | High |
| Data quality checks | ◎ | △ | High |
| Upsert and incremental updates | ◎ | △ | High |
| JSON, XML | ◎ | × | High |
| REST APIs | ◎ | × | High |
| SFTP and cloud storage | ◎ | × | High |
| Pipeline editing | ◎ | × | Top |
| Workflows | ◎ | × | Top |
| Variables and environments | ◎ | △ | Top |
| Visual development (GUI) | ◎ | △ | Top |
| Preview at any step | ◎ | × | High |
| Pipeline unit tests | ◎ | × | High |
| Run monitoring and recovery | ◎ | △ | High |
| `.hpl` / `.hwf` compatibility | ◎ | × | Top |
| Distributed execution | ◎ | × | Later |

## Root causes found in the code

1. **The engine is a straight line.** `hoppin-engine` runs one input → a chain of row transforms → one output. Typical jobs read several sources, look up master data, split valid and invalid rows and write several outputs. A graph engine is the most important design change.

   ```mermaid
   flowchart TD
       A[Sales Excel] --> C[Cast and clean]
       B[Product master DB] --> D[Master lookup]
       C --> D
       D --> E{Validate}
       E -->|valid| F[Monthly totals]
       E -->|invalid| G[Error CSV]
       F --> H[Snowflake]
       F --> I[Review Excel]
   ```

2. **Few transforms.** `transform.rs` has six: Select, Rename, AddConstant, Filter, NormalizeWidth, Cast. Hop has joins, aggregation, lookups, sorting, pivoting and many more.

3. **No Hop compatibility yet.** `hoppin-hop` is an empty crate, and the old roadmap planned it for 0.5.0+. Reading Hop files first lets real migration projects show which features are missing, so it moves to Phase 0.

4. **No workflows.** Hop separates pipelines (data) from workflows (order, success and failure). Hoppin needs both so that a scheduled job runs end to end in Hoppin:

   ```mermaid
   flowchart TD
       A[Start] --> B{File exists?}
       B -->|yes| C[Load pipeline]
       B -->|no| G[Failure notice]
       C -->|success| D[Run summary SQL]
       C -->|failure| G
       D -->|success| E[Move processed file]
       D -->|failure| G
       E --> F[Success notice]
       G --> H[Abort]
   ```

## Target architecture

Pipelines imported from Hop, built in the Web GUI, written for the CLI or created from Python all go through one definition and run on the same Rust engine, so a feature is implemented once.

```mermaid
flowchart TD
    A[Apache Hop HPL / HWF] --> E[Shared definition]
    B[Web GUI] --> E
    C[CLI] --> E
    D[Python API] --> E
    E --> F[Validation and execution plan]
    F --> G[Workflow engine]
    G --> H[Pipeline engine]
    H --> I[Streaming transforms]
    H --> J[Joins, aggregation, sorting]
    H --> K[Data quality checks]
    I --> L[Shared connectors]
    J --> L
    K --> L
    L --> M[CSV, Excel, JSON]
    L --> N[Snowflake, databases]
    L --> O[REST, S3, SFTP]
```

## Migration diagnosis

`hoppin hop analyze` reports before a migration, for example (illustrative numbers):

| Item | Example |
|---|---|
| Pipelines | 50 |
| Workflows | 12 |
| Transforms used | 320 |
| Transforms supported | 285 |
| Support rate | 89.1% |
| Pipelines that run unchanged | 38 |
| Pipelines that need changes | 12 |

## Phases, transforms and criteria

The phases, the transform list by priority, the connector list, the GUI scope, the parity criteria and what is deferred are kept in one place: [ROADMAP.md](../../ROADMAP.md). Japanese business work especially needs master lookups, aggregation, unpivot and deduplication.
