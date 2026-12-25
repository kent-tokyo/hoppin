//! What Hoppin does with each Hop transform, workflow action and database
//! type: which have a Hoppin equivalent today, which roadmap phase brings
//! the rest, and which need a rewrite.

use serde::Serialize;

/// Hoppin's support for one Hop plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Support {
    /// Hoppin has an equivalent today; `hoppin hop import` (Phase 1) maps it.
    Equivalent { hoppin: &'static str },
    /// Planned in this roadmap phase (see ROADMAP.md).
    Planned { phase: u8 },
    /// Runs user code (JavaScript, Java, shell); must be rewritten.
    Rewrite { note: &'static str },
    /// Not on the roadmap (yet).
    NotPlanned,
}

impl Support {
    /// The phase after which this is covered (`None`: never, without changes).
    pub fn ready_after(self) -> Option<u8> {
        match self {
            Support::Equivalent { .. } => Some(1),
            Support::Planned { phase } => Some(phase),
            Support::Rewrite { .. } | Support::NotPlanned => None,
        }
    }

    pub fn label(self) -> String {
        match self {
            Support::Equivalent { hoppin } => format!("equivalent: {hoppin}"),
            Support::Planned { phase } if phase <= crate::analyze::RELEASED_PHASE => {
                format!("not yet (was planned for Phase {phase})")
            }
            Support::Planned { phase } => format!("planned: Phase {phase}"),
            Support::Rewrite { note } => format!("needs a rewrite ({note})"),
            Support::NotPlanned => "not planned".to_string(),
        }
    }
}

use Support::*;

const fn eq(hoppin: &'static str) -> Support {
    Equivalent { hoppin }
}

const fn phase(phase: u8) -> Support {
    Planned { phase }
}

/// Pipeline transforms, by Hop plugin id.
pub fn transform(type_id: &str) -> Support {
    if type_id == "NumberRange" {
        return eq("calc (hop_number_range)");
    }
    match type_id {
        "CSVInput" | "CsvInput" | "TextFileInput" | "TextFileInput2" => eq("CSV / text reader"),
        "ExcelInput" => eq("Excel reader"),
        "DataSetInput" => eq("csv-input (the data set's file)"),
        "DataSetOutput" => eq("csv-output (the data set's file)"),
        "TextFileOutput" => eq("CSV writer"),
        "TypeExitExcelWriterTransform" => eq(".xlsx writer"),
        "TableInput" => eq("hoppin db export (query)"),
        "TableOutput" => eq("hoppin db load / replace (append)"),
        "PGBulkLoader" | "MySqlBulkLoader" | "MsSqlServerBulkLoader" => eq("db-output (bulk)"),
        "JsonInput" => eq("json-input"),
        "YamlInput" => eq("json-input (format yaml)"),
        "SortedMerge" => eq("sort"),
        "SimpleMapping" => eq("sub-pipeline steps placed inline"),
        "MappingInput" => eq("from-result"),
        "MappingOutput" => eq("to-result"),
        "JsonNormalizeInput" => eq("json-input"),
        "ExecSqlRow" => eq("db-query (query-column)"),
        "ParquetFileInput" => eq("parquet-input"),
        "ParquetFileOutput" => eq("parquet-output"),
        "InsertUpdate" | "Update" | "Delete" => eq("db-output upsert / update / delete"),
        "SelectValues" => eq("select, rename, cast"),
        "FilterRows" => eq("row filter"),
        "Constant" => eq("add constant"),
        "Dummy" => eq("no-op"),
        "RandomValue" => eq("calc (random(), uuid(), ...)"),
        "RepeatFields" => eq("repeat"),
        "Calculator" | "StringOperations" | "ReplaceString" | "StringCut" | "SetValueConstant"
        | "NullIf" | "RegexEval" => eq("calc (expressions)"),
        "ValueMapper" => eq("map"),
        "IfNull" => eq("if-null"),
        "Delay" => eq("delay"),
        "SortRows" => eq("sort"),
        "GroupBy" | "MemoryGroupBy" => eq("group-by"),
        "MergeJoin" => eq("join"),
        "StreamLookup" => eq("lookup"),
        "SwitchCase" => eq("switch"),
        "Append" => eq("append"),
        "Validator" => eq("validate"),
        "DBLookup" => eq("db-lookup"),
        "DBJoin" => eq("db-query"),
        "KafkaConsumer" => eq("kafka-input"),
        "KafkaProducerOutput" => eq("kafka-output"),
        "ExecSql" | "ExecSQL" => eq("db-query (execute)"),
        "Sequence" | "FieldsChangeSequence" => eq("sequence"),
        "FieldSplitter" => eq("split"),
        "SplitFieldToRows3" => eq("split-rows"),
        "Normaliser" => eq("unpivot"),
        "Denormaliser" => eq("pivot"),
        "AnalyticQuery" => eq("window"),
        "MergeRows" => eq("diff"),
        "DimensionLookup" | "CombinationLookup" => eq("dimension"),
        "Unique" | "UniqueRowsByHashSet" => eq("unique"),

        id if crate::set_value_field::supports(id) => eq("copy-field"),
        "DataGrid" | "RowGenerator" => eq("data-grid"),
        "Abort" => eq("abort"),
        "WriteToLog" => eq("log"),
        "DetectEmptyStream" => eq("detect-empty"),
        "GetVariable" => eq("data-grid / constant"),
        "SystemInfo" => eq("data-grid / calc"),
        id if crate::hop_flatten::supports(id) => eq("flatten"),
        "GetFileNames" => eq("file-list"),
        "Rest" | "Http" | "HttpPost" => eq("http"),
        "SetVariable" => eq("set-variables"),
        "getXMLData" => eq("xml-input"),
        "PipelineExecutor" | "WorkflowExecutor" => eq("run-each"),
        "SFTPPut" => eq("sftp-upload"),
        "SynchronizeAfterMerge" => eq("db-sync"),
        "BlockingTransform" | "BlockUntilTransformsFinish" => {
            eq("not needed (outputs commit at the end)")
        }

        // Phase 3: standard transforms.
        "DetectLastRow" => eq("detect-last-row"),
        "CloneRow" => eq("clone-rows"),
        "FileExists" => eq("file-exists"),
        "ConcatFields" => eq("calc"),
        "Coalesce" => eq("calc"),
        "RowsToResult" => eq("to-result"),
        "Formula" => eq("calc"),
        "RowsFromResult" | "Injector" => eq("from-result"),
        "JoinRows" => eq("join"),
        "LoadFileInput" => eq("file-list"),
        "PropertyInput" => eq("properties-input"),
        "CheckSum" => eq("calc"),
        "AdvancedXMLOutput" | "XMLOutput" => eq("xml-output"),
        "Neo4jCypherOutput" | "Neo4jCypherBuilder" | "Neo4JOutput" | "Neo4jGraphOutput" => {
            eq("neo4j-cypher")
        }
        "LDAPInput" => eq("ldap-input"),
        "LDAPOutput" => eq("ldap-output"),
        "MongoDbInput" => eq("mongodb-input"),
        "MongoDbOutput" => eq("mongodb-output"),
        "MongoDbDelete" => eq("mongodb-delete"),
        "MaskFields" => eq("mask"),
        "EnhancedJsonOutput" => eq("json-group"),
        "MultiwayMergeJoin" | "SetValueField" | "NumberRange" | "Flattener" | "SampleRows"
        | "ReservoirSampling" => phase(3),

        // Phase 4: workflows, variables, sub-pipelines.
        "FilesFromResult" | "FilesToResult" | "ProcessFiles" | "GetSubFolders"
        | "GetFilesRowsCount" => phase(4),

        // Phase 5: connectors and load strategies.
        "JsonOutput"
        | "XMLInputStream"
        | "AddXML"
        | "SnowflakeBulkLoader"
        | "OraBulkLoader"
        | "RedshiftBulkLoader"
        | "GoogleSheetsInput"
        | "GoogleSheetsOutput"
        | "SQLFileOutput"
        | "TableExists"
        | "ColumnExists"
        | "GetTableNames"
        | "TableCompare"
        | "DynamicSqlRow" => phase(5),

        // Phase 6: pipeline unit tests.
        "ExecuteTests" => phase(6),

        "ScriptValueMod" | "SuperScript" => Rewrite { note: "JavaScript" },
        "UserDefinedJavaClass" | "Janino" | "JavaFilter" => Rewrite { note: "Java" },
        "MetaInject" => Rewrite {
            note: "metadata injection",
        },
        "ExecProcess" | "SSH" => Rewrite {
            note: "external command",
        },
        "RuleExecutor" | "RuleAccumulator" => Rewrite {
            note: "rules engine",
        },

        _ => NotPlanned,
    }
}

/// Workflow actions, by Hop plugin id.
pub fn action(type_id: &str) -> Support {
    match type_id {
        "SPECIAL" => eq("start (actions no hop leads to)"),
        "DUMMY" => eq("log"),
        "PIPELINE" => eq("pipeline"),
        "WORKFLOW" => eq("workflow"),
        "SUCCESS" => eq("success"),
        "JOIN" => eq("join"),
        "ABORT" => eq("fail"),
        "SQL" => eq("sql"),
        "FILE_EXISTS" => eq("file-exists"),
        "COPY_FILES" => eq("copy-files"),
        "MOVE_FILES" => eq("move-files"),
        "DELETE_FILE" | "DELETE_FILES" => eq("delete-files"),
        "CREATE_FOLDER" => eq("create-folder"),
        "WRITE_TO_LOG" => eq("log"),
        "DELAY" => eq("wait"),
        "FILES_EXIST" => eq("file-exists"),
        "DELETE_FOLDERS" => eq("delete-folder"),
        "CREATE_FILE" => eq("create-file"),
        "WRITE_TO_FILE" => eq("write-file"),
        "SET_VARIABLES" => eq("set-variables"),
        "SIMPLE_EVAL" => eq("check"),
        "FOLDER_IS_EMPTY" => eq("folder-empty"),
        "EVAL_FILES_METRICS" => eq("file-metrics"),
        "EVAL_TABLE_CONTENT" => eq("row-count"),
        "CHECK_DB_CONNECTIONS" => eq("check-db"),
        "FILE_COMPARE" => eq("compare-files"),
        "SHELL" => eq("shell"),
        "HTTP" => eq("download"),
        "Repeat" => eq("repeat"),
        "EndRepeat" => eq("end-repeat"),
        "TABLE_EXISTS" | "COLUMNS_EXIST" | "WAIT_FOR_FILE" | "WAIT_FOR_SQL" | "ZIP_FILE"
        | "UNZIP" | "MAIL" | "TRUNCATE_TABLES" => phase(4),
        "SFTP" => eq("sftp-get"),
        "SFTPPUT" => eq("sftp-put"),
        "NEO4J_CYPHER_SCRIPT" | "NEO4J_INDEX" | "NEO4J_CONSTRAINT" => eq("sql"),
        "NEO4J_CHECK_CONNECTIONS" => eq("check-db"),
        "FTP" | "FTP_PUT" | "FTP_DELETE" | "MYSQL_BULK_LOAD" | "MYSQL_BULK_FILE"
        | "MSSQL_BULK_LOAD" => phase(5),
        "RunPipelineTests" => eq("run-tests"),
        "EVAL" => Rewrite { note: "JavaScript" },
        _ => NotPlanned,
    }
}

/// Database types (`pluginId` of a relational connection).
pub fn database(plugin_id: &str) -> Support {
    match plugin_id.to_ascii_uppercase().as_str() {
        "POSTGRESQL" | "REDSHIFT" | "GREENPLUM" => eq("postgres://"),
        "CRATEDB" => eq("postgres:// (PostgreSQL protocol)"),
        "MYSQL" => eq("mysql://"),
        "MARIADB" => eq("mariadb://"),
        "SQLITE" => eq("sqlite:"),
        "SNOWFLAKE" => eq("Snowflake"),
        "MSSQL" | "MSSQLNATIVE" => eq("sqlserver://"),
        "ORACLE" => eq("oracle://"),
        "GOOGLEBIGQUERY" => phase(5),
        _ => NotPlanned,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups() {
        assert_eq!(transform("CSVInput").ready_after(), Some(1));
        assert_eq!(transform("MultiwayMergeJoin"), Planned { phase: 3 });
        assert_eq!(transform("ScriptValueMod").ready_after(), None);
        assert_eq!(transform("SomethingNew"), NotPlanned);
        assert_eq!(action("PIPELINE"), Equivalent { hoppin: "pipeline" });
        assert_eq!(action("ZIP_FILE"), Planned { phase: 4 });
        assert_eq!(database("snowflake").ready_after(), Some(1));
        assert_eq!(database("DB2"), NotPlanned);
    }
}
