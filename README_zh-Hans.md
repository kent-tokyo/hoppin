# Hoppin

[![Latest release](https://img.shields.io/github/v/release/kent-tokyo/hoppin?label=release)](https://github.com/kent-tokyo/hoppin/releases/latest)
[![crates.io version](https://img.shields.io/crates/v/hoppin)](https://crates.io/crates/hoppin)
[![PyPI version](https://img.shields.io/pypi/v/hoppin)](https://pypi.org/project/hoppin/)
[![CI](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/kent-tokyo/hoppin/graph/badge.svg)](https://codecov.io/gh/kent-tokyo/hoppin)
[![Ask DeepWiki](docs/assets/ask-deepwiki.svg)](https://deepwiki.com/kent-tokyo/hoppin)

[English](README.md) | [日本語](README_ja.md) | 简体中文

**单一可执行文件、轻量高速的 ETL 工具。** Hoppin 是一款用 Rust 编写的 ETL 工具，可作为 Apache Hop 的迁移目标：它把 CSV、Excel、JSON、Parquet、数据库和 REST API 的数据加载到 Snowflake、PostgreSQL、MySQL、SQL Server、Oracle 等，运行从 Hop 导入的管道和工作流，并安全地重新加载指定期间的数据。它能读取任何编码的业务文件，对中文、日文和韩文数据的支持尤其完善。

![运行后的管道编辑器：筛选销售明细 CSV，按分店汇总并写入 CSV 文件；每个步骤下方显示行数，底部预览汇总结果](docs/images/pipeline-editor.zh-Hans.png)

> Hoppin 仍在开发中（0.x，当前版本为 0.8.16）。除标注为预览版的功能外，以下内容现在均可使用。后续计划请参阅 [ROADMAP.md](ROADMAP.md)，各版本的变更请参阅 [CHANGELOG.md](CHANGELOG.md)（均为英文）。

## 为什么选择 Hoppin

- **轻量、高速**：单一可执行文件，无需 JVM；在我们的[基准测试](benchmarks/README.md)中，六个未经修改直接导入的 Apache Hop 管道在 100 万行（Excel 为 10 万行）时快 3.6–22 倍，1000 万行时快 1.7–3.6 倍；10 GB 的 CSV 只需 42 秒、14 MiB 内存即可完成转换。
- **Apache Hop 的迁移目标**：`hoppin hop analyze` 报告迁移 Hop 项目所需的工作，`hoppin hop import` 把 `.hpl` / `.hwf` 转换为 Hoppin 的管道和工作流，`hoppin hop compare` 检查输出是否一致。
- **从文件到数据库和数据仓库**：从 CSV、Excel（包括 Apache POI 无法打开的文件）、JSON、Parquet、REST API、S3 和 SFTP 加载到 Snowflake、PostgreSQL、MySQL / MariaDB、SQL Server、Oracle 和 SQLite，支持批量加载、upsert 和增量读取。
- **安全的重新加载**：先检查新数据，再在一个事务中只替换指定的月份（或日期），并保留加载历史和 Webhook 通知。
- **管道、工作流和 Web 编辑器**：连接、查找、聚合、透视、缓慢变化维度、重试和定时运行，可写在 TOML 文件中，也可在可视化画布上编辑。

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

`hoppin inspect` 和 `hoppin convert` 也能读取 Excel 文件（`.xlsx`、`.xlsm`、`.xlsb`、`.xls`、`.ods`），包括 Apache POI 无法打开的文件：Strict OOXML、指定代码页的 Excel 95 `.xls`、实际内容是 HTML 或 CSV 的 `.xls`、带密码的工作簿，以及日本年号日期格式。`hoppin convert old.xls out.xlsx` 会写出带日期单元格、冻结表头和 CJK 字体的 `.xlsx`。详见 [Excel 兼容性](docs/excel-compat.md)（英文）。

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

- **步骤**：CSV、Excel 和数据库的输入与输出；`select`、`rename`、`cast`、`filter`、`calc`（精确十进制运算和 50 多个函数）、`map`、`if-null`；`sort`、`group-by`、`unique`；`join`、`lookup`、`db-lookup`；`switch`、`append`；`validate`；`sequence`、`split`、`split-rows`、`json-explode`；`pivot`、`unpivot`；`window`（`lag` / `lead`）；`diff`（相同 / 变更 / 新增 / 删除）；`dimension`（缓慢变化维度，类型 2）。需要缓存行的步骤控制在 `memory`（默认 256 MB）以内，超出部分写入临时文件。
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

写入转换文件前，先用 `hoppin hop import --dry-run --json ./hop-project` 检查整个项目。参见[项目批量导入](docs/hop-project-compatibility.ja.md)和 [Snowflake 迁移指南](docs/hop-snowflake-migration-safety.ja.md)（日文）。

迁移生产作业时，请先检查[导入策略](docs/hop-project-compatibility.ja.md)（日文）。转换后可比较 [CSV 输出](docs/compare-csv.md)及[已保存的执行记录](docs/compare-runs.md)（英文）。批量替换和失败后的核对步骤见 [Snowflake 迁移指南](docs/hop-snowflake-migration-safety.ja.md)（日文）。

## Web 界面（预览版）

在「恢复」页面中，可以编辑已保存运行中的拒绝行，验证修正值并预览输出，再重新写入。参见[恢复指南](docs/recoverable-runs.md#replay-rejected-rows-in-the-web-ui)（英文）。

```sh
hoppin serve --open        # http://localhost:4580/
```

![在 Web 界面中打开的 CSV 文件：识别为 GB18030，共 1,200 行 5 列，显示各列类型和前几行](docs/images/check-file.zh-Hans.png)

拖入 CSV / TSV 文件，即可查看 Hoppin 的读取结果：检测到的编码及其可信度、分隔符、列类型、被剔除的行、疑似乱码以及前 200 行。编码和分隔符可以在页面上修改。Excel 文件（`.xlsx`、`.xlsm`、`.xlsb`、`.xls`、`.ods`）会带行号和列标显示工作表本身：用标签切换工作表，点击行号选择标题行，拖动选择单元格则只读取该区域（`B3:F200`），旁边同时显示 Hoppin 的读取结果。

“管道”页面是可视化编辑器：从列表添加步骤，拖动摆放并连接（每条连线可选择发送的行：所有行、符合条件的行、不符合条件的行、出错的行），再填写每个步骤的设置。可以打开 Hoppin 管道文件和 Apache Hop 的 `.hpl`（按 Hop 中的位置绘制），每次修改都用 Hoppin 自身的解析器检查，并可下载供 `hoppin run` 运行的 `.hoppin.toml`。步骤的“预览行”只运行该步骤及其之前的步骤，并按每条连线显示前几行（不写入任何内容）；“运行”会运行整个管道，并在运行过程中于画布上实时显示通过每个步骤的行数；过去的运行列在“历史”中，可打开、再次运行或导出为 CSV 或 JSON；历史保存在启动 `hoppin serve` 的文件夹中的 `.hoppin/history.sqlite`，保留 90 天，不保存密码（可用 `--history FILE`、`--keep-days N`、`--no-history` 更改）。失败的运行会说明是已回滚还是部分写入（哪些输出已有数据，以及如何通过再次运行恢复）。“停止”请求中断运行；已提交的输出和外部操作请查看运行历史。失败的工作流可从失败的动作继续，被拒绝的行可全部下载为 CSV。“定时运行”可在 `hoppin serve` 运行期间，按固定的分钟或小时间隔、每天、指定星期、每月（可指定多个日期或第几个星期几）或按 `0 9 * * 1-5` 这样的 cron 表达式运行当前打开的管道或工作流（每天等方式可指定多个时刻，或在开始与结束时间之间重复）（停止期间错过的运行可在恢复后补运行一次或跳过，按各定时设置选择，并显示错过的次数）；定时运行不保存密码，请通过 `hoppin serve` 的环境变量提供，或保存在凭据存储中。数据库连接可保存以供其他管道使用，密码可保存在本机的凭据存储中（macOS 钥匙串、Windows 凭据管理器、Linux Secret Service；`--no-keychain` 可关闭）。通过“新建”→“工作流”，可在同一画布上编辑和运行工作流；“新建”中还可选择模板，“查找”可搜索并打开文件夹中的管道；“测试”列出并运行文件夹中的管道测试（`*.test.toml`），显示不同的行和列。选择列、删除列、重命名列和类型转换步骤会列出输入的列，可在表格中选择、重命名或指定类型；运行失败时会突出显示停止的步骤；修改可以撤销和重做（Ctrl+Z / Ctrl+Shift+Z），也可以自动排列步骤。数据库连接（PostgreSQL、MySQL、MariaDB、SQLite）也可在界面中设置并测试连接，密码只保留在页面中，不会写入文件。相对路径从启动 `hoppin serve` 的文件夹读取。数据中的文字会按其语言的字形显示（日文、简体中文、繁体中文、韩文），界面支持 ja / en / zh-Hans / zh-Hant / ko。服务器默认监听 `127.0.0.1`，可通过 `--host` 更改。当监听地址可从本机之外访问时，需要访问令牌：启动时会打印带随机令牌的 URL；可用 `HOPPIN_SERVE_TOKEN` 设置固定令牌（16 个以上的字母、数字、`-` 或 `_`；设置后回环地址也需要令牌）；`--no-auth` 可关闭检查。程序请发送 `Authorization: Bearer <令牌>`。连接是未加密的 HTTP，在不受信任的网络中请在前面放置 TLS 代理。管道步骤可能按配置访问外部服务。

若要在无人启动时也运行定时任务，`hoppin service install --folder DIR` 会让 `hoppin serve` 随计算机以你的账户启动：Linux 为 systemd 用户单元，macOS 为 launchd 代理，Windows 为开机时的任务计划程序任务（`--dry-run` 显示将要设置的内容，`hoppin service uninstall` 删除）。`hoppin serve --folder DIR` 在 DIR 而不是当前文件夹中工作。

多人共用一个 `hoppin serve` 时，可用 `hoppin users add NAME --admin` 启用用户名和密码登录。然后通过角色按管道、工作流或文件夹分别设置查看、运行和编辑权限。请参阅[用户和角色](docs/users.md)（英文）。

界面开发方法见 [web/README.md](web/README.md)（英文）。

[列表](docs/library.md)（文档为英文）页面列出文件夹中的所有流程和工作流：可以搜索，按文件夹、标签或上次运行结果筛选，排序，添加标签以及移动文件。

流程页面还提供 [AI 对话](docs/ai-chat.md)（文档为英文）：由 Claude 或 OpenAI 解释当前流程并提出修改，查看差异后再应用。API 密钥在 **设置** 页面登记。

## AI 客户端（MCP）

`hoppin mcp` 是一个通过标准输入 / 输出运行的 [Model Context Protocol](https://modelcontextprotocol.io/) 服务器，Claude 等 AI 客户端可以借助 Hoppin 检查文件、转换文件、规划导入、检查和运行管道与工作流，以及分析和导入 Apache Hop 项目。Claude Desktop 配置（`claude_desktop_config.json`）：

```json
{
  "mcpServers": {
    "hoppin": { "command": "hoppin", "args": ["mcp", "--root", "/Users/me/data"] }
  }
}
```

Claude Code：`claude mcp add hoppin -- hoppin mcp --root ~/data`

| 工具 | 作用 |
| --- | --- |
| `doctor` | 版本、编码、连接器 |
| `inspect` | CSV / TSV / Excel 文件的读取结果（JSON） |
| `convert` | 写出新的 CSV / .xlsx 文件（绝不覆盖） |
| `replace_plan` | Snowflake 按期间替换的试运行 |
| `db_check` | 检查会丢失 CJK 文字的数据库设置 |
| `db_load_plan` | 数据库导入的试运行 |
| `pipeline_check` | 不运行而检查管道或工作流（`hoppin run --check`） |
| `hop_analyze` | Apache Hop 项目或文件迁移到 Hoppin 的评估（JSON） |
| `hop_import` | 把 Hop 管道、工作流或单元测试转换为 Hoppin 定义（只写新文件） |
| `pipeline_steps`、`pipeline_validate` | 查看步骤设置并验证尚未保存的定义 |
| `load_prepare`、`load_execute` | 准备导入计划并执行已在终端批准的计划 |
| `load_run_status`、`load_run_history` | 查询已批准导入的进度和历史 |
| `run_execute`、`test_execute` | 运行管道或工作流，或运行管道测试（仅在使用 `--allow-execute` 启动时提供） |

使用 `--root DATA --review-dir REVIEWS --allow-execute` 启动经审核的导入模式。审核目录必须位于数据根目录之外，并且仅当前用户可访问。调用 `load_prepare` 准备计划，通过 `hoppin mcp review REVIEWS PLAN_ID` 在终端审核批准，然后使用 `load_execute` 执行。该模式下提供经审核的导入工具。

默认偏向安全：除非以 `--allow-execute` 启动，否则不提供会修改数据的工具；每个选项都按工具的允许列表检查（客户端无法自行加上 `--execute`）；`convert` 和 `hop_import` 只写新文件；`--root DIR` 把所有路径限制在指定文件夹内，包括管道、工作流和测试中写到的文件以及它们运行的定义（含有只在运行时才确定的 `${NAME}` 的路径会被拒绝）；含 `shell` 动作的工作流不会运行。连接设置只来自客户端启动服务器时的环境变量（在 `env` 中设置 `HOPPIN_DB_URL`、`HOPPIN_SNOWFLAKE_*`），因此密码不会进入对话。

## 文档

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
