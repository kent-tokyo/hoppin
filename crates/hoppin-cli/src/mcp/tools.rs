//! The tools the server offers and the options each one takes.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Val {
    None,
    Text,
    /// A file the command writes: checked like `output`.
    NewFile,
}

pub struct Opt {
    pub(super) flag: &'static str,
    pub(super) value: Val,
}

pub(super) const fn o(flag: &'static str, value: Val) -> Opt {
    Opt { flag, value }
}

#[derive(Clone, Copy)]
pub enum Kind {
    Text,
    Object,
    Files,
    InputFile,
    OutputFile,
    Flag(&'static str),
    ListFlag(&'static str),
    /// A file read through an option (`--env-file FILE`); a list repeats it.
    InputFlag(&'static str),
    /// A new file written through an option (`-o FILE`).
    OutputFlag(&'static str),
    /// `--param NAME=VALUE` for each entry of an object (or `NAME=VALUE` list).
    Params,
    Options,
}

pub struct Param {
    pub(super) name: &'static str,
    pub(super) kind: Kind,
    pub(super) required: bool,
    pub(super) description: &'static str,
}

pub(super) const fn p(
    name: &'static str,
    kind: Kind,
    required: bool,
    description: &'static str,
) -> Param {
    Param {
        name,
        kind,
        required,
        description,
    }
}

pub struct Tool {
    pub name: &'static str,
    pub(super) title: &'static str,
    pub(super) description: &'static str,
    pub(super) command: &'static [&'static str],
    /// Arguments always added (after the options, before the files).
    pub(super) fixed: &'static [&'static str],
    pub(super) params: &'static [Param],
    pub(super) options: &'static [Opt],
    pub(super) one_of: Option<&'static [&'static str]>,
    pub(super) read_only: bool,
    /// Changes data; offered only with --allow-execute.
    pub execute: bool,
    /// Files named inside the files the tool is given, checked too.
    pub(super) deep: Deep,
}

/// What the files a tool is given refer to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Deep {
    None,
    /// Pipeline, workflow or test definitions: the files they read and
    /// write, and the definitions they run.
    Definitions,
    /// An Apache Hop file: the files `hop import` writes, and the
    /// pipelines and workflows it imports with it.
    HopImport,
}

pub(super) const INSPECT_OPTS: &[Opt] = &[
    o("--encoding", Val::Text),
    o("--lang", Val::Text),
    o("--delimiter", Val::Text),
    o("--header", Val::Text),
    o("--null", Val::Text),
    o("--decimal", Val::Text),
    o("--date-order", Val::Text),
    o("--locale", Val::Text),
    o("--empty-is-text", Val::None),
    o("--normalize-width", Val::None),
    o("--sheet", Val::Text),
    o("--header-row", Val::Text),
    o("--header-rows", Val::Text),
    o("--data-start", Val::Text),
    o("--range", Val::Text),
    o("--merged", Val::Text),
    o("--skip-hidden", Val::None),
    o("--xls-codepage", Val::Text),
    o("--max-cells", Val::Text),
    o("--max-memory", Val::Text),
    o("--password-env", Val::Text),
    o("--type", Val::Text),
    o("--allow-no-match", Val::None),
    o("--fail-on-invalid", Val::None),
];

pub(super) const CONVERT_OPTS: &[Opt] = &[
    o("--encoding", Val::Text),
    o("--lang", Val::Text),
    o("--delimiter", Val::Text),
    o("--header", Val::Text),
    o("--null", Val::Text),
    o("--empty-is-text", Val::None),
    o("--normalize-width", Val::None),
    o("--sheet", Val::Text),
    o("--header-row", Val::Text),
    o("--header-rows", Val::Text),
    o("--data-start", Val::Text),
    o("--range", Val::Text),
    o("--merged", Val::Text),
    o("--skip-hidden", Val::None),
    o("--xls-codepage", Val::Text),
    o("--max-cells", Val::Text),
    o("--max-memory", Val::Text),
    o("--password-env", Val::Text),
    o("--to", Val::Text),
    o("--out-delimiter", Val::Text),
    o("--reject", Val::NewFile),
    o("--cp932-compat", Val::None),
    o("--crlf", Val::None),
    o("--sheet-column", Val::Text),
];

pub(super) const PLAN_OPTS: &[Opt] = &[
    o("--encoding", Val::Text),
    o("--null", Val::Text),
    o("--decimal", Val::Text),
    o("--date-order", Val::Text),
    o("--locale", Val::Text),
    o("--sheet", Val::Text),
    o("--header-row", Val::Text),
    o("--header-rows", Val::Text),
    o("--data-start", Val::Text),
    o("--range", Val::Text),
    o("--merged", Val::Text),
    o("--skip-hidden", Val::None),
    o("--xls-codepage", Val::Text),
    o("--max-cells", Val::Text),
    o("--max-memory", Val::Text),
    o("--password-env", Val::Text),
    o("--sum-columns", Val::Text),
    o("--max-change", Val::Text),
    o("--skip-rows", Val::Text),
    o("--skip-total-rows", Val::None),
    o("--unpivot", Val::Text),
    o("--unpivot-to", Val::Text),
    o("--unpivot-keep-empty", Val::None),
    o("--history-table", Val::Text),
    o("--tz-offset", Val::Text),
    o("--today", Val::Text),
    o("--load-id", Val::Text),
    o("--add-column", Val::Text),
    o("--match-columns", Val::Text),
    o("--period-from-name", Val::Text),
    o("--skip-unrecognized", Val::None),
    o("--allow-delete-all", Val::None),
    o("--on-missing", Val::Text),
    o("--same-month", Val::Text),
];

pub(super) const FILES: Param = p(
    "files",
    Kind::Files,
    true,
    "Files or patterns (data/*.csv). CSV / TSV (.gz too) or Excel (.xlsx .xlsm .xlsb .xls .ods).",
);

pub(super) const OPTIONS_DOC: &str = "More command line options, e.g. [\"--encoding\", \"cp932\"]. Only the options listed in the tool description are accepted.";

pub(super) const REPLACE_PARAMS: &[Param] = &[
    FILES,
    p(
        "table",
        Kind::Flag("--table"),
        true,
        "Target table (Snowflake: DB.SCHEMA.TABLE).",
    ),
    p(
        "columns",
        Kind::ListFlag("--columns"),
        true,
        "Target columns, in file column order.",
    ),
    p(
        "period",
        Kind::Flag("--period"),
        true,
        "Months to replace: 202611, 2026-11, 2026, this-month, last-month, this-year, last-year, last-N-months; comma-separated.",
    ),
    p(
        "month_column",
        Kind::Flag("--month-column"),
        false,
        "Column holding the month (YYYYMM). Give this or date_column.",
    ),
    p(
        "date_column",
        Kind::Flag("--date-column"),
        false,
        "Date column used to select the months. Give this or month_column.",
    ),
    p("options", Kind::Options, false, OPTIONS_DOC),
];

pub(super) const DB_LOAD_PARAMS: &[Param] = &[
    FILES,
    p("table", Kind::Flag("--table"), true, "Target table."),
    p(
        "columns",
        Kind::ListFlag("--columns"),
        true,
        "Target columns, in file column order.",
    ),
    p(
        "mode",
        Kind::Flag("--mode"),
        false,
        "replace (default: delete the selected months, insert the files) or append.",
    ),
    p(
        "period",
        Kind::Flag("--period"),
        false,
        "Months to replace (replace mode): 202611, 2026, this-month, last-N-months, ...",
    ),
    p(
        "month_column",
        Kind::Flag("--month-column"),
        false,
        "Column holding the month (replace mode).",
    ),
    p(
        "date_column",
        Kind::Flag("--date-column"),
        false,
        "Date column used to select the months (replace mode).",
    ),
    p("options", Kind::Options, false, OPTIONS_DOC),
];

pub(super) const DEFINITION: Param = p(
    "definition",
    Kind::InputFile,
    true,
    "Pipeline or workflow definition (.hoppin.toml / .toml).",
);

pub(super) const RUN_PARAMS: Param = p(
    "params",
    Kind::Params,
    false,
    "Parameter values, e.g. {\"YM\": \"202611\"} (as --param NAME=VALUE).",
);

pub(super) const ENV_FILE: Param = p(
    "env_file",
    Kind::InputFlag("--env-file"),
    false,
    "A file of NAME=VALUE lines for the parameters (as --env-file).",
);

pub(super) const HOP_ENV: Param = p(
    "env",
    Kind::InputFlag("--env"),
    false,
    "Apache Hop environment files (JSON with \"variables\").",
);

pub(super) const RUN_OPTS: &[Opt] = &[o("--full", Val::None)];

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "doctor",
        title: "Hoppin environment",
        description: "Hoppin version, OS, supported encodings and connectors.",
        command: &["doctor"],
        fixed: &[],
        params: &[],
        options: &[],
        one_of: None,
        read_only: true,
        execute: false,
        deep: Deep::None,
    },
    Tool {
        name: "inspect",
        title: "Inspect files",
        description: "Show how Hoppin reads CSV / TSV / Excel files, as JSON: encoding (CP932, \
            EUC-JP, GBK, GB18030, Big5, CP949 and European Windows / ISO code pages detected), delimiter, header, row and column \
            counts, invalid rows, suspected mojibake, the period in the file name and each \
            column's inferred type. Excel: real format, sheets, header row, error cells. \
            Options: --encoding, --lang (ja, zh-Hans, zh-Hant, ko, hu, pl, de, fr, ru, ...), --delimiter, --header, \
            --null, --empty-is-text, --normalize-width, --decimal, --date-order, --locale, --type COL=TYPE, --allow-no-match, \
            --fail-on-invalid, --sheet, --header-row, --header-rows, --data-start, --range, --merged, \
            --skip-hidden, --xls-codepage, --max-cells, --max-memory, --password-env VAR.",
        command: &["inspect"],
        fixed: &["--json"],
        params: &[FILES, p("options", Kind::Options, false, OPTIONS_DOC)],
        options: INSPECT_OPTS,
        one_of: None,
        read_only: true,
        execute: false,
        deep: Deep::None,
    },
    Tool {
        name: "convert",
        title: "Convert a file",
        description: "Write a CSV / TSV or Excel file as a new CSV (any supported encoding, \
            e.g. CP932 to UTF-8) or .xlsx file. Rows that don't fit are counted and written \
            to the reject file (--reject FILE), never dropped silently. Only writes new \
            files: an existing output or reject file is refused. Options: the read options \
            of inspect, --to ENCODING, --out-delimiter, --reject FILE, --cp932-compat, \
            --crlf, --sheet NAME|N|all, --sheet-column NAME.",
        command: &["convert"],
        fixed: &[],
        params: &[
            p("input", Kind::InputFile, true, "File to read."),
            p(
                "output",
                Kind::OutputFile,
                true,
                "New file to write (.csv, .tsv or .xlsx).",
            ),
            p("options", Kind::Options, false, OPTIONS_DOC),
        ],
        options: CONVERT_OPTS,
        one_of: None,
        read_only: false,
        execute: false,
        deep: Deep::None,
    },
    Tool {
        name: "replace_plan",
        title: "Plan a period replace (dry run)",
        description: "Dry run of a Snowflake period replace load: which files feed which \
            months, months without a file, and the SQL (DELETE the selected months and \
            INSERT the rows in one transaction, with row-count and total checks and load \
            history). Changes nothing and does not connect. Options: --encoding, --null, --decimal, --date-order, --locale, \
            --sum-columns A,B, --history-table, --tz-offset, --today YYYYMM, --load-id, \
            --period-from-name, --skip-unrecognized, --allow-delete-all, --on-missing \
            skip|error|delete, --same-month all|error, and the Excel read options.",
        command: &["replace-plan"],
        fixed: &[],
        params: REPLACE_PARAMS,
        options: PLAN_OPTS,
        one_of: Some(&["month_column", "date_column"]),
        read_only: true,
        execute: false,
        deep: Deep::None,
    },
    Tool {
        name: "db_check",
        title: "Check a database",
        description: "Connect to the database in HOPPIN_DB_URL (PostgreSQL, MySQL, MariaDB, \
            SQLite) and report settings that lose or confuse Japanese, Chinese and Korean \
            text: non-UTF-8 encodings, MySQL utf8mb3 columns, loose collations, non-InnoDB \
            tables. Reads only.",
        command: &["db", "check"],
        fixed: &[],
        params: &[p(
            "table",
            Kind::Flag("--table"),
            false,
            "Also check this table's columns.",
        )],
        options: &[],
        one_of: None,
        read_only: true,
        execute: false,
        deep: Deep::None,
    },
    Tool {
        name: "db_load_plan",
        title: "Plan a database load (dry run)",
        description: "Dry run of `hoppin db load` into the database in HOPPIN_DB_URL: period \
            replace (default) or append, with the SQL, checks and load history it would \
            use. Changes nothing. Options as replace_plan.",
        command: &["db", "load"],
        fixed: &[],
        params: DB_LOAD_PARAMS,
        options: PLAN_OPTS,
        one_of: None,
        read_only: true,
        execute: false,
        deep: Deep::None,
    },
    Tool {
        name: "pipeline_check",
        title: "Check a pipeline or workflow (dry run)",
        description: "Dry run of `hoppin run --check`: reads a pipeline definition, opens its \
            inputs and checks every step's columns, then lists the columns after each step. \
            For a workflow, checks that the pipelines and workflows it runs read correctly. \
            Nothing is written or run. The files the definition names (and the definitions \
            it runs) must be inside --root too; workflows with `shell` actions are refused.",
        command: &["run", "--check"],
        fixed: &[],
        params: &[DEFINITION, RUN_PARAMS, ENV_FILE],
        options: &[],
        one_of: None,
        read_only: true,
        execute: false,
        deep: Deep::Definitions,
    },
    Tool {
        name: "pipeline_preview",
        title: "Preview a local pipeline step",
        description: "Show up to 100 sample rows per route, column types and counts for a step \
            in a pipeline using local files or inline rows. Runs only the needed steps and \
            leaves pipeline destinations untouched. Uses explicit params and definition defaults.",
        command: &[],
        fixed: &[],
        params: &[
            DEFINITION,
            p("step", Kind::Text, true, "Exact name of the pipeline step."),
            RUN_PARAMS,
        ],
        options: &[],
        one_of: None,
        read_only: true,
        execute: false,
        deep: Deep::None,
    },
    Tool {
        name: "hop_analyze",
        title: "Analyze an Apache Hop project",
        description: "Runs `hoppin hop analyze --json` on an Apache Hop project folder or a \
            .hpl / .hwf file: transform and action types with Hoppin's support (Ready, \
            Partial, Planned, Unsupported), how many files each roadmap phase covers, and \
            settings to check (undefined variables, missing connections, pipelines that are \
            run but do not exist). Reads only.",
        command: &["hop", "analyze", "--json"],
        fixed: &[],
        params: &[
            p(
                "path",
                Kind::InputFile,
                true,
                "Hop project folder, .hpl or .hwf file.",
            ),
            HOP_ENV,
        ],
        options: &[],
        one_of: None,
        read_only: true,
        execute: false,
        deep: Deep::None,
    },
    Tool {
        name: "hop_import",
        title: "Import an Apache Hop pipeline or workflow",
        description: "Runs `hoppin hop import`: converts a .hpl pipeline, a .hwf workflow (with \
            every pipeline and workflow it runs) or a Hop unit test (metadata/unit-test/*.json) \
            to Hoppin definitions, written next to each Hop file as <name>.hoppin.toml \
            (<name>.test.toml for a test), or to `output`. Only writes new files: existing \
            definitions are kept, never replaced. Settings that are not carried over are \
            listed. Then check the result with pipeline_check.",
        command: &["hop", "import"],
        fixed: &[],
        params: &[
            p(
                "file",
                Kind::InputFile,
                true,
                ".hpl, .hwf or unit test .json file.",
            ),
            p(
                "output",
                Kind::OutputFlag("-o"),
                false,
                "New file for the top definition (default: next to the Hop file).",
            ),
            HOP_ENV,
        ],
        options: &[],
        one_of: None,
        read_only: false,
        execute: false,
        deep: Deep::HopImport,
    },
    Tool {
        name: "run_execute",
        title: "Run a pipeline or workflow",
        description: "CHANGES DATA. Runs `hoppin run --json`: a pipeline writes its outputs \
            (files, database tables; all-or-nothing) and a workflow runs its actions (which \
            may copy, move or delete files and run SQL). Show the user pipeline_check first \
            and run this only when the user asks. The files the definition names must be \
            inside --root; `shell` actions are refused. Options: --full (incremental inputs \
            read every row).",
        command: &["run", "--json"],
        fixed: &[],
        params: &[
            DEFINITION,
            RUN_PARAMS,
            ENV_FILE,
            p("options", Kind::Options, false, OPTIONS_DOC),
        ],
        options: RUN_OPTS,
        one_of: None,
        read_only: false,
        execute: true,
        deep: Deep::Definitions,
    },
    Tool {
        name: "test_execute",
        title: "Run pipeline tests",
        description: "CHANGES DATA. Runs `hoppin test --json` on test files (*.test.toml) or \
            folders of them: each test runs its pipeline (its outputs are written) and \
            compares the rows of the expected steps with CSV files. Run it only when the \
            user asks. The files the tests and pipelines name must be inside --root.",
        command: &["test", "--json"],
        fixed: &[],
        params: &[
            p(
                "tests",
                Kind::Files,
                true,
                "Test files (*.test.toml) or folders of them.",
            ),
            RUN_PARAMS,
            ENV_FILE,
        ],
        options: &[],
        one_of: None,
        read_only: false,
        execute: true,
        deep: Deep::Definitions,
    },
    native(
        "pipeline_steps",
        "List definition steps and actions",
        "List pipeline and workflow step types, roles and accepted settings.",
        &[],
        true,
        false,
    ),
    native(
        "pipeline_validate",
        "Validate an unsaved definition",
        "Check inline TOML or an editor pipeline object and return the canonical TOML and diagnostics. To check an actual local pipeline step, also give step and optionally base_dir and params. Does not save or change the pipeline's destinations.",
        &[
            p(
                "source",
                Kind::Text,
                false,
                "Unsaved pipeline or workflow TOML.",
            ),
            p(
                "pipeline",
                Kind::Object,
                false,
                "Editor model with kind, name, steps, and hops. Each step has name, type and fields (key and inline TOML value).",
            ),
            p(
                "step",
                Kind::Text,
                false,
                "Exact local pipeline step to check with data.",
            ),
            p(
                "base_dir",
                Kind::Text,
                false,
                "Base directory for the step's input paths.",
            ),
            RUN_PARAMS,
        ],
        true,
        false,
    ),
    native(
        "load_prepare",
        "Prepare a database load for operator review",
        "Save a dry-run plan for terminal approval. Use the same arguments as db_load_plan (database) or replace_plan (snowflake).",
        &[
            p("kind", Kind::Text, true, "database or snowflake."),
            p(
                "arguments",
                Kind::Object,
                true,
                "Arguments for the corresponding dry-run tool.",
            ),
        ],
        false,
        false,
    ),
    native(
        "load_execute",
        "Start an approved load",
        "Start the exact saved plan approved in the operator's terminal. Returns a run ID. An approval is consumed once.",
        &[p(
            "plan_id",
            Kind::Text,
            true,
            "The approved plan ID from load_prepare.",
        )],
        false,
        true,
    ),
    native(
        "load_run_status",
        "Read the status of a reviewed load",
        "Fetch the phase, outcome, failure and available row counts for one run.",
        &[p("run_id", Kind::Text, true, "Run ID from load_execute.")],
        true,
        false,
    ),
    native(
        "load_run_history",
        "List recent reviewed loads",
        "Read the 20 most recent reviewed loads, including running and failed loads.",
        &[],
        true,
        false,
    ),
];

pub(super) const fn native(
    name: &'static str,
    title: &'static str,
    description: &'static str,
    params: &'static [Param],
    read_only: bool,
    execute: bool,
) -> Tool {
    Tool {
        name,
        title,
        description,
        params,
        read_only,
        execute,
        command: &[],
        fixed: &[],
        options: &[],
        one_of: None,
        deep: Deep::None,
    }
}

impl Tool {
    pub(super) fn check_arguments(&self, args: &Value) -> Result<(), String> {
        for key in args.as_object().into_iter().flatten().map(|(k, _)| k) {
            if !self.params.iter().any(|p| p.name == key) {
                return Err(format!("unknown argument `{key}`"));
            }
        }
        Ok(())
    }

    pub(super) fn describe(&self) -> Value {
        let mut props = serde_json::Map::new();
        let mut required = Vec::new();
        for p in self.params {
            let schema = match p.kind {
                Kind::Files | Kind::ListFlag(_) | Kind::Options | Kind::InputFlag("--env") => {
                    json!({
                        "type": "array", "items": {"type": "string"}, "description": p.description
                    })
                }
                Kind::Object => json!({"type":"object","description":p.description}),
                Kind::Params => json!({
                    "type": "object",
                    "additionalProperties": {"type": "string"},
                    "description": p.description
                }),
                _ => json!({"type": "string", "description": p.description}),
            };
            props.insert(p.name.into(), schema);
            if p.required {
                required.push(p.name);
            }
        }
        json!({
            "name": self.name,
            "title": self.title,
            "description": self.description,
            "inputSchema": {
                "type": "object",
                "properties": props,
                "required": required,
                "additionalProperties": false,
            },
            "annotations": {
                "title": self.title,
                "readOnlyHint": self.read_only,
                "destructiveHint": self.execute,
                "idempotentHint": self.read_only,
                "openWorldHint": self.execute || self.name.starts_with("db_"),
            },
        })
    }
}
