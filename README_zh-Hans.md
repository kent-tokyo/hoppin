# Hoppin

[![Latest release](https://img.shields.io/github/v/release/kent-tokyo/hoppin?label=release)](https://github.com/kent-tokyo/hoppin/releases/latest)
[![crates.io version](https://img.shields.io/crates/v/hoppin)](https://crates.io/crates/hoppin)
[![PyPI version](https://img.shields.io/pypi/v/hoppin)](https://pypi.org/project/hoppin/)
[![CI](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/kent-tokyo/hoppin/graph/badge.svg)](https://codecov.io/gh/kent-tokyo/hoppin)
[![Ask DeepWiki](docs/assets/ask-deepwiki.svg)](https://deepwiki.com/kent-tokyo/hoppin)

[English](README.md) | [日本語](README_ja.md) | 简体中文

官方网站：[hoppin-data.com](https://hoppin-data.com/zh-cn/)

**用 Rust 编写、单一可执行文件、轻量高速的 ETL 工具。** Hoppin 也可作为 Apache Hop 的迁移目标：它把 CSV、Excel、JSON、Parquet、数据库和 REST API 的数据加载到 Snowflake、PostgreSQL、MySQL、SQL Server、Oracle 等，运行从 Hop 导入的管道和工作流，并安全地重新加载指定期间的数据。它以防止数据丢失和重复为设计目标，关键处理逻辑经[形式化方法](docs/data-integrity.md)（TLA+ 与 Lean 4）验证。它能读取任何编码的业务文件，对中文、日文和韩文数据的支持尤其完善。

![运行后的管道编辑器：筛选销售明细 CSV，按分店汇总后写入 Excel，退货写入 CSV；每个步骤下方显示行数，底部预览汇总结果](docs/images/pipeline-editor.zh-Hans.png)

> Hoppin 仍在开发中（0.x，当前版本为 0.8.44）。除标注为预览版的功能外，以下内容现在均可使用。后续计划请参阅 [ROADMAP.md](ROADMAP.md)，各版本的变更请参阅 [CHANGELOG.md](CHANGELOG.md)（均为英文）。

## 从其他工具迁移

运行 `hoppin migrate ./project` 即可查看哪些文件可以转换（不会写入任何文件）。参见[从其他 ETL 工具迁移](docs/migration.md)。

| 当前使用的工具 | 首先运行 |
|---|---|
| Apache Hop | `hoppin hop analyze`（[指南](docs/hop-migration.md)） |
| Pentaho Data Integration | `hoppin kettle analyze`（[指南](docs/pentaho.md)） |
| Talend Studio | `hoppin talend analyze`（[指南](docs/talend.md)） |
| KNIME | `hoppin knime analyze`（[指南](docs/knime.md)） |

Hop 的覆盖范围最广；Talend 和 KNIME 仅支持基本的文件与数据库作业。

## 为什么选择 Hoppin

在 Apache Hop 2.20 自带的集成测试中，`hop import` 能导入 <!-- hop-import-rate -->70.6 %<!-- /hop-import-rate --> 的管道和工作流（[兼容性报告](docs/hop-compat-report.md)）。

- **轻量、高速**：单一可执行文件，无需 JVM；在我们的[基准测试](benchmarks/README.md)中，六个未经修改直接导入的 Apache Hop 管道在 100 万行（Excel 为 10 万行）时快 6.4–25 倍，1000 万行时快 3.6–7.0 倍；10 GB 的 CSV 只需 42 秒、13 MiB 内存即可完成转换。
- **以纯 Rust 为设计目标**：Hoppin 自身的代码全部用 Rust 编写；CSV 和 Excel 读取功能连同其依赖，无需 C 编译器即可构建。完整的命令行工具仍通过依赖包含 SQLite、AWS-LC 等五个 C 库，[详情与原因](docs/native-code.md)（英语）。
- **Apache Hop 的迁移目标**：`hoppin hop analyze` 报告迁移 Hop 项目所需的工作，`hoppin hop import` 把 `.hpl` / `.hwf` 转换为 Hoppin 的管道和工作流，`hoppin hop compare` 检查输出是否一致。
- **从文件到数据库和数据仓库**：从 CSV、Excel（包括 Apache POI 无法打开的文件）、JSON、Parquet、Avro、定长文本、DBF、Access、Arrow、SAS、SPSS、Stata、Shapefile、GeoJSON、GeoPackage、LTSV、大型机 (EBCDIC) 文件（支持 COBOL copybook）、日志文件、zip / 7z / tar / LZH 压缩包、Elasticsearch / OpenSearch、Trino、REST API、S3、Azure Blob、Google Cloud Storage、SFTP 和 FTP(S) 加载到 Snowflake、PostgreSQL、MySQL / MariaDB、SQL Server、Oracle、SQLite、ClickHouse、Firebird、Cassandra / ScyllaDB 和 DynamoDB，支持批量加载、upsert 和增量读取。
- **安全的重新加载**：先检查新数据，再在一个事务中只替换指定的月份（或日期），并保留加载历史和 Webhook 通知。
- **针对丢失与重复的验证**：关键步骤的中断、重试和并发运行用 TLA+ 做模型检查；期间选择、替换和舍入用 Lean 4 证明并与程序结果对照。参见[验证范围与局限](docs/data-integrity.md)（英语）。
- **管道、工作流和 Web 编辑器**：连接、查找、聚合、透视、缓慢变化维度、重试和定时运行，可写在 TOML 文件中，也可在可视化画布上编辑。

## 适合与不适合的场景

适合：

- 读取 CSV、Excel、JSON、Parquet 或数据库，再载入数据库或数据仓库的批处理任务
- 安全地重新载入每月文件，只替换指定期间
- 处理使用旧编码的中文、日文、韩文或欧洲业务数据
- 想把 Apache Hop 项目迁移到无需 JVM 的单个可执行文件

请考虑其他工具：

- 需要实时流处理或跨多台机器执行
- 用代码中的 DataFrame 做分析（在[基准测试](benchmarks/README.md)中，100 万行时 Polars 和 DuckDB 更快）
- 需要稳定的 1.0 产品（Hoppin 仍是 0.x），或依赖 Hoppin 无法导入的 Apache Hop 转换

Hoppin（两个 p）与线上活动公司 Hopin 无关。

## 多语言与 CJK 数据

- **识别并转换传统编码**：支持 GBK / GB18030、Big5、Shift_JIS / CP932、EUC-JP、EUC-KR / CP949、欧洲代码页（匈牙利语、波兰语、捷克语的 Windows-1250，Windows-1252 / Latin-1，ISO-8859-2，西里尔文、希腊语、土耳其语、波罗的语）、UTF-16 以及带或不带 BOM 的 UTF-8。以流式方式读取，内存占用与文件大小无关（0.1.0）。
- **不产生乱码，不悄悄丢数据**：非法字节以及目标编码无法表示的字符都会连同行号一起报告，绝不会被丢弃或替换成 `?`；疑似乱码的值（例如把 UTF-8 日文按 CP932 读出的 `縺ゅ≠`）也会被标记（0.1.0）。
- **Snowflake 中的 CJK 标识符**：中文、日文、韩文的表名和列名会加引号原样保留（`hoppin replace --execute`）。
- **全角 / 半角规范化**：可选将 `ＡＢＣ１２３` 转为 `ABC123`、`ｶﾞｲﾄﾞ` 转为 `ガイド`；输出 CP932 时处理“波浪线”问题（`〜` 与 `～`）（0.1.0）。
- **日本年号日期**：`令和8年11月4日`、`令和元年5月1日`、`R8.11.4` 可被识别为日期（0.1.0）。
- **界面支持日文、英文、简体中文、繁体中文和韩文**（Web 界面预览版）。

## 在 Windows 上启动 Web 界面

1. 从[最新版本](https://github.com/kent-tokyo/hoppin/releases/latest)下载 `hoppin-<version>-windows-x64.zip`。
2. 解压 ZIP，双击与 `hoppin.exe` 同目录的 `start-hoppin.bat`。默认浏览器会打开 `http://localhost:4580/`。ZIP 包含可执行文件和 Web 界面。
3. 关闭控制台窗口即可停止 Hoppin。如需使用 4581 端口，请在终端运行 `start-hoppin.bat 4581`。

使用 Docker 请参阅[容器指南（英语）](packaging/container/README.md)。恢复数据库导入或重放被拒绝的行，请参阅[运行恢复指南（英语）](docs/recoverable-runs.md)。

## 快速上手：CSV 文件（0.1.0）

```sh
cargo install hoppin

# 查看文件内容：编码、分隔符、行数、非法行、列类型
hoppin inspect 销售明细_202611.csv
```

如需更快的二进制文件，可在克隆的仓库中进行基于性能分析的优化（PGO）构建（需要 Python 3 和 `rustup component add llvm-tools`）：`python3 scripts/pgo_build.py build` 会生成 `target/release/hoppin`。

```text
File           销售明细_202611.csv (63.0 MB)
Encoding       gb18030 (confidence medium: character statistics)
Delimiter      comma (,)
Header         yes
Rows           1,000,000
Columns        8
Invalid rows   0
Mojibake rows  0
Period         202611

Columns:
  name      type            nulls  max chars
  单据编号  string              0         10
  销售日期  date                0         10
  数量      integer             0          2
  ...
```

```sh
# 为 Snowflake 将 GB18030 转为 UTF-8；无法转换的行写入 rejects.csv
hoppin convert 销售明细_202611.csv out.csv --to utf-8 --reject rejects.csv

# 为 Windows 版 Excel（简体中文）将 UTF-8 转为 GBK
hoppin convert data.csv for_excel.csv --to gbk --crlf
```

可以直接读取 gzip 压缩文件（`.csv.gz`）。`'data/*.csv'` 这样的通配符在所有操作系统上都由 Hoppin 自行展开，没有匹配到任何文件时会报错。`hoppin doctor` 会输出版本、操作系统和支持的编码，便于提交问题报告。

选项：`--encoding`（默认自动检测）、`--lang ja|zh-Hans|zh-Hant|ko|hu|de|...`（帮助区分传统编码）、`--locale hu|de|en-US|...` 或 `--decimal comma` / `--date-order dmy`（`1.234,56`、`16.12.2026` 等欧洲格式的数字和日期；匈牙利式 `2026.12.16.` 始终可以读取）、`--delimiter`、`--header auto|yes|no`、`--null`、`--normalize-width`、`--json`、`--fail-on-invalid`。详见 `hoppin inspect --help` 和 `hoppin convert --help`。

带前导零的代码（`007`、`0120…`）保持为文本，邮政编码和商品编码不会被转成数字。`1,234`、`(1,234)`、`▲1,234`、`△1,234`、`¥1,234` 这类金额写法会被识别为精确小数（不使用浮点数）。`--type 金额=decimal` 可指定列的类型，并统计不符合该类型的值；`--empty-is-text` 会把空字段当作空字符串而不是 NULL。

## Excel 文件

`hoppin inspect` 和 `hoppin convert` 也能读取 Excel 文件（`.xlsx`、`.xlsm`、`.xlsb`、`.xls`、`.ods`），包括 Apache POI 无法打开的文件：Strict OOXML、指定代码页的 Excel 95 `.xls`、实际内容是 HTML 或 CSV 的 `.xls`、以及日本年号日期格式。带密码的工作簿也可以打开。`hoppin convert old.xls out.xlsx` 会写出带日期单元格、冻结表头和 CJK 字体的 `.xlsx`。详见 [Excel 兼容性](docs/excel-compat.md)（英文）。

## 导入 Snowflake 和数据库

只安全地重新导入月度文件中指定的月份：先把文件导入临时表并检查（期间外的行、空月份、精确合计），再在一个事务中删除并写入这些月份，同时记录导入历史并发送 Webhook 通知。

```sh
# 试运行：显示 SQL
hoppin replace-plan --table SALES.PUBLIC.销售明细 --month-column 所属月份 \
  --columns 所属月份,销售日期,金额 --sum-columns 金额 \
  --period this-month,last-month 'data/销售明细_*.xlsx'

# 在 Snowflake 上执行（连接设置来自 HOPPIN_SNOWFLAKE_* 环境变量）
hoppin replace --execute …相同选项… --skip-unchanged --notify-failure https://hooks.slack.com/…

# PostgreSQL / MySQL / MariaDB / SQLite（URL 放在 HOPPIN_DB_URL 中）
hoppin db load --mode replace …相同选项…
```

详见 [按期间替换](docs/period-replace.md)、[Snowflake](docs/snowflake.md)、[数据库](docs/databases.md)、[通知](docs/notifications.md)（均为英文）。

## 管道与工作流

管道是一个列出各个步骤（输入、转换、输出）的 TOML 文件，以图的方式运行，支持分支、合并和错误路径。工作流按顺序运行管道、子工作流、SQL 和文件操作。

```toml
format = 1
name = "销售明细导入"

[parameters]
YM = "202611"

[[steps]]
name = "销售明细"
type = "excel-input"
file = "data/销售明细表_${YM}.xlsx"

[[steps]]
name = "有效行"
type = "filter"
condition = "金额 >= 0"

[[steps]]
name = "输出"
type = "csv-output"
file = "out/销售_${YM}.csv"
```

```sh
hoppin run sales.toml --param YM=202612     # 运行管道或工作流
hoppin run --check sales.toml               # 检查每个步骤的列，不写入任何内容
hoppin run --json --env-file prod.env monthly.toml
hoppin vars --env-file prod.env monthly.toml  # 列出运行时使用的每个值及其来源
```

- **步骤**：CSV、Excel 和数据库的输入与输出；`select`、`rename`、`cast`、`filter`、`calc`（精确十进制运算和 50 多个函数）、`map`、`if-null`；`sort`、`group-by`、`unique`；`sql`（对行执行 `SELECT`）；`join`、`lookup`、`db-lookup`；`switch`、`append`；`validate`；`sequence`、`split`、`split-rows`、`json-explode`；`pivot`、`unpivot`；`window`（`lag` / `lead`）；`diff`（相同 / 变更 / 新增 / 删除）；`dimension`（缓慢变化维度，类型 2）。需要缓存行的步骤控制在 `memory`（默认 256 MB）以内，超出部分写入临时文件。
- **输出检查**：文件和数据库输出会在最终提交前准备和检查。多个输出依次提交，提交途中失败时，先前的输出可能已经写入。工作流动作或外部 API 调用也可能在后续失败前生效；再次运行前请检查运行历史和目标位置。
- **工作流**：运行管道或子工作流、SQL、检查 / 复制 / 移动 / 删除文件、检查网站（状态、证书到期）、创建文件夹、日志、等待、Webhook 通知、成功、失败；成功、失败或始终执行的跳转；`retries`、`retry-wait` 重试以及 `parallel = true` 并行分支。
- **变量**：优先级依次为 `--param`、环境变量、`--env-file`、文件中的默认值；`${NAME:-默认值}` 可指定备用值。`hoppin vars` 会隐藏密码等敏感值。
- **结果**：退出码 0（成功）、2（有被拒绝的行）、1（错误）；`--json` 以 JSON 输出结果，便于调度器和脚本处理。

详见 [管道定义](docs/pipelines.md)、[工作流](docs/workflows.md) 和 [管道测试](docs/tests.md)（`hoppin test`：将步骤的行与期望的 CSV 比较）（均为英文）。`hoppin run --check` 和网页编辑器还会提示可能的设计错误，例如被结果掩盖的失败或重复写入的行，见 [设计检查](docs/design-check.md)（英文）。

## Python

```python
import hoppin

hoppin.run("sales.toml", params={"YM": "202611"})        # 运行管道或工作流
hoppin.import_hop("sales.hpl").run(params={"YM": "202611"})  # 导入 Apache Hop 文件并运行
df = hoppin.read_excel("销售.xlsx", sheet="明细").to_pandas()
(hoppin.scan_csv("orders.csv", encoding="gbk")           # 逐步构建管道
    .cast(金额="decimal(12,0)")
    .group_by(["分店"], 合计="sum(金额)")
    .write_db("postgres://app:${PG_PASSWORD}@db/sales", "分店销售", mode="upsert"))
```

在需要之前，数据行一直留在 Hoppin 引擎中；表可以转换为 pandas、Polars 或 Arrow。详见 [Python](docs/python.md)。

Rust 项目可以通过 `hoppin` crate 运行相同的定义。详见[在 Rust 中使用 Hoppin](docs/rust.md)（英文）。

## 从 Apache Hop 迁移

查看 [Apache Hop 迁移教程](docs/hop-migration-tutorial.md)（英文），动手导入示例管道并比较 Hop 和 Hoppin 的 CSV 输出。

```sh
hoppin hop analyze ./hop-project            # 也可以是单个 .hpl / .hwf 文件
hoppin hop analyze --json --env dev-env.json ./hop-project
hoppin hop import sales.hpl                 # -> sales.hoppin.toml
hoppin hop import monthly.hwf               # 工作流及其运行的所有管道
hoppin run sales.hoppin.toml                # 运行转换后的管道
hoppin hop compare --hop ~/tools/hop sales.hpl  # 比较 Hop 与 Hoppin 的输出
```

结合项目设置（`project-config.json`、环境文件、`metadata/rdbms` 中的连接）读取所有管道和工作流，报告迁移到 Hoppin 需要做什么：每个管道和工作流在当前版本下的迁移状态（Ready / Ready with warnings / Partial / Planned / Unsupported）、每种 Transform 和动作类型在 Hoppin 中的支持情况、路线图各阶段能覆盖多少管道和工作流，以及需要检查的设置（未定义的变量、未定义的连接、被调用但不存在的管道）。不会修改或运行任何文件。`hoppin hop import` 把管道转换为[管道定义](docs/pipelines.md)，把工作流转换为[工作流](docs/workflows.md)（连同其运行的所有管道和工作流；均为英文），之后可用 `hoppin run` 执行。`hoppin hop compare` 分别用 Hop 和 Hoppin 运行并比较输出。详见 [从 Apache Hop 迁移](docs/hop-migration.md)（英文）。Hoppin 目前能接手多少 Hop 自带的示例项目，见 [兼容性报告](docs/hop-compat-report.md)（英文）。

写入转换文件前，先用 `hoppin hop import --dry-run --json ./hop-project` 检查整个项目。参见[项目批量导入](docs/hop-project-compatibility.md)和 [Snowflake 迁移指南](docs/hop-snowflake-migration-safety.md)（英文）。

迁移生产作业时，请先检查[导入策略](docs/hop-project-compatibility.md)（英文）。转换后可比较 [CSV 输出](docs/compare-csv.md)及[已保存的执行记录](docs/compare-runs.md)（英文）。批量替换和失败后的核对步骤见 [Snowflake 迁移指南](docs/hop-snowflake-migration-safety.md)（英文）。

## Web 界面（预览版）

```sh
hoppin serve --open        # http://localhost:4580/
```

![在 Web 界面中打开的 CSV 文件：识别为 GB18030，共 1,200 行 5 列，显示各列类型和前几行](docs/images/check-file.zh-Hans.png)

可以查看 CSV / TSV / Excel 文件的读取结果，在画布上创建和运行管道与工作流，预览行，查看运行历史，设置定时运行，修正并重新写入被拒绝的行，以及管理用户和角色。界面支持 ja / en / zh-Hans / zh-Hant / ko，服务器默认监听 `127.0.0.1`。详见 [Web 界面指南](docs/web-ui.md)（英文）。

## AI 客户端（MCP）

`hoppin mcp` 是一个 [Model Context Protocol](https://modelcontextprotocol.io/) 服务器，Claude 等 AI 客户端可以借助它检查文件、规划导入、检查和运行管道，以及导入 Apache Hop 项目。只有使用 `--allow-execute` 启动时，才提供会修改数据的工具。详见 [AI 客户端（MCP）](docs/mcp.md)（英文）。

```sh
claude mcp add hoppin -- hoppin mcp --root ~/data
```

该服务器已登记在 [MCP Registry](https://registry.modelcontextprotocol.io/)，名称为 `io.github.kent-tokyo/hoppin`。在 Claude Desktop 等支持 MCPB 的客户端中，从[最新版本](https://github.com/kent-tokyo/hoppin/releases/latest)下载 `hoppin-<版本>.mcpb` 并打开即可，无需安装 Rust。

![检查从 Excel 导入 MySQL 的 MCP 工具调用](docs/images/mcp-excel-to-mysql.gif)

## 示例

附带输入文件和预期结果的[示例项目](examples/README.md)（英文）：[Excel 到 MySQL](examples/excel-to-mysql/README.md)、[从 Apache Hop 迁移](examples/hop-migration/README.md)、[数据质量检查](examples/data-quality/README.md)、[从 Pentaho 迁移](examples/pentaho-migration/README.md)、[CP932 日文业务数据](examples/japanese-cp932/README.md)。

## 文档

全部文档见[文档目录](docs/README.md)（英文）。从 Pentaho（Kettle）导入见 [Pentaho 导入](docs/pentaho.md)（英文）。

安装方法、命令示例和 Rust API 入口见 [Hoppin CLI 指南（英语）](https://github.com/kent-tokyo/hoppin/blob/main/crates/hoppin-cli/README.md)。Hoppin 发布在 [crates.io](https://crates.io/crates/hoppin)。

## 仓库结构

| 路径 | 作用 |
|---|---|
| `crates/hoppin-core` | 公共数据模型 |
| `crates/hoppin-engine` | 执行引擎 |
| `crates/hoppin-hop` | Apache Hop（`.hpl` / `.hwf`）兼容 |
| `crates/hoppin-excel` | Excel 读取与 `.xlsx` 输出 |
| `crates/hoppin-csv` | CSV / 文本文件 |
| `crates/hoppin-encoding` | 多语言文本与编码 |
| `crates/hoppin-snowflake` | Snowflake 连接 |
| `crates/hoppin-db` | PostgreSQL / MySQL / MariaDB / SQLite 连接 |
| `crates/hoppin-server` | Web 界面服务器与 API（Axum，内嵌界面） |
| `crates/hoppin-cli` | 命令行工具（包名和可执行文件名均为 `hoppin`） |
| `crates/hoppin-python` | Python 绑定（PyO3） |
| `web/` | Web 界面（Svelte 5 + TypeScript） |
| `packaging/windows/` | `start-hoppin.bat` 及 Windows 版 zip 说明 |
| `benchmarks/` | [基准测试](benchmarks/README.md)（结果、目标、脚本） |
| `fixtures/` | 按编码分类的 CJK 测试文件、Hop 兼容性测试文件 |
| `docs/` | 规格与设计说明 |
| `ROADMAP.md` | [路线图](ROADMAP.md)（英文） |
| `CHANGELOG.md` | [更新日志](CHANGELOG.md)（英文） |
| `context.md` | 开发状态、设计决策、待解决问题 |

## 构建

```sh
cargo build --workspace
cargo test --workspace
cargo run -p hoppin -- --version
```

## 许可证

Apache License 2.0。详见 [LICENSE](LICENSE)。
