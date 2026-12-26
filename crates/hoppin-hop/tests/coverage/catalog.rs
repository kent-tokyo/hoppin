//! The catalogue of what Hoppin does with each Hop plugin.

use hoppin_hop::catalog::{Support, action, database, transform};

/// The status each listed id has, so a plugin cannot silently change it.
#[track_caller]
fn check(f: fn(&str) -> Support, equivalent: &[&str], planned: &[&str], rewrite: &[&str]) {
    for id in equivalent {
        let s = f(id);
        assert!(matches!(s, Support::Equivalent { .. }), "{id}: {s:?}");
        assert!(s.label().starts_with("equivalent: "), "{id}");
        assert_eq!(s.ready_after(), Some(1), "{id}");
    }
    for id in planned {
        let s = f(id);
        let Support::Planned { phase } = s else {
            panic!("{id}: {s:?}");
        };
        assert_eq!(s.ready_after(), Some(phase), "{id}");
        assert!(s.label().contains(&format!("Phase {phase}")), "{id}");
    }
    for id in rewrite {
        let s = f(id);
        assert!(s.label().starts_with("needs a rewrite"), "{id}: {s:?}");
        assert_eq!(s.ready_after(), None, "{id}");
    }
    let unknown = f("NoSuchPlugin");
    assert_eq!(unknown, Support::NotPlanned);
    assert_eq!(
        (unknown.label().as_str(), unknown.ready_after()),
        ("not planned", None)
    );
}

#[test]
fn transforms() {
    check(
        transform,
        &[
            "NumberRange",
            "XMLOutput",
            "CombinationLookup",
            "NumberRange",
            "CSVInput",
            "CsvInput",
            "TextFileInput",
            "TextFileInput2",
            "ExcelInput",
            "DataSetInput",
            "DataSetOutput",
            "TextFileOutput",
            "TypeExitExcelWriterTransform",
            "TableInput",
            "TableOutput",
            "PGBulkLoader",
            "MySqlBulkLoader",
            "MsSqlServerBulkLoader",
            "SnowflakeBulkLoader",
            "JsonInput",
            "YamlInput",
            "SortedMerge",
            "SimpleMapping",
            "MappingInput",
            "MappingOutput",
            "JsonNormalizeInput",
            "ExecSqlRow",
            "ParquetFileInput",
            "ParquetFileOutput",
            "InsertUpdate",
            "Update",
            "Delete",
            "SelectValues",
            "FilterRows",
            "Constant",
            "Dummy",
            "RandomValue",
            "RepeatFields",
            "Calculator",
            "StringOperations",
            "ReplaceString",
            "StringCut",
            "SetValueConstant",
            "NullIf",
            "RegexEval",
            "ValueMapper",
            "IfNull",
            "Delay",
            "SortRows",
            "GroupBy",
            "MemoryGroupBy",
            "MergeJoin",
            "StreamLookup",
            "SwitchCase",
            "Append",
            "Validator",
            "DBLookup",
            "DBJoin",
            "KafkaConsumer",
            "KafkaProducerOutput",
            "ExecSql",
            "ExecSQL",
            "Sequence",
            "FieldsChangeSequence",
            "FieldSplitter",
            "SplitFieldToRows3",
            "Normaliser",
            "Denormaliser",
            "AnalyticQuery",
            "MergeRows",
            "DimensionLookup",
            "Unique",
            "UniqueRowsByHashSet",
            "DataGrid",
            "RowGenerator",
            "Abort",
            "WriteToLog",
            "DetectEmptyStream",
            "GetVariable",
            "SystemInfo",
            "GetFileNames",
            "Rest",
            "Http",
            "HttpPost",
            "SetVariable",
            "getXMLData",
            "PipelineExecutor",
            "WorkflowExecutor",
            "SFTPPut",
            "SynchronizeAfterMerge",
            "BlockingTransform",
            "BlockUntilTransformsFinish",
            "CloneRow",
            "FileExists",
            "ConcatFields",
            "Coalesce",
            "RowsToResult",
            "Formula",
            "RowsFromResult",
            "Injector",
            "JoinRows",
            "LoadFileInput",
            "PropertyInput",
            "CheckSum",
            "AdvancedXMLOutput",
            "MaskFields",
            "EnhancedJsonOutput",
        ],
        &[
            "MultiwayMergeJoin",
            "SampleRows",
            "ReservoirSampling",
            "FilesFromResult",
            "FilesToResult",
            "ProcessFiles",
            "GetSubFolders",
            "GetFilesRowsCount",
            "JsonOutput",
            "XMLInputStream",
            "AddXML",
            "OraBulkLoader",
            "RedshiftBulkLoader",
            "GoogleSheetsInput",
            "GoogleSheetsOutput",
            "SQLFileOutput",
            "TableExists",
            "ColumnExists",
            "GetTableNames",
            "TableCompare",
            "DynamicSqlRow",
            "ExecuteTests",
        ],
        &[
            "ScriptValueMod",
            "SuperScript",
            "UserDefinedJavaClass",
            "Janino",
            "JavaFilter",
            "MetaInject",
            "ExecProcess",
            "SSH",
            "RuleExecutor",
            "RuleAccumulator",
        ],
    );
}

#[test]
fn actions() {
    check(
        action,
        &[
            "SPECIAL",
            "DUMMY",
            "PIPELINE",
            "WORKFLOW",
            "SUCCESS",
            "JOIN",
            "ABORT",
            "SQL",
            "FILE_EXISTS",
            "COPY_FILES",
            "MOVE_FILES",
            "DELETE_FILE",
            "DELETE_FILES",
            "CREATE_FOLDER",
            "WRITE_TO_LOG",
            "DELAY",
            "FILES_EXIST",
            "DELETE_FOLDERS",
            "CREATE_FILE",
            "WRITE_TO_FILE",
            "SET_VARIABLES",
            "SIMPLE_EVAL",
            "FOLDER_IS_EMPTY",
            "EVAL_FILES_METRICS",
            "EVAL_TABLE_CONTENT",
            "CHECK_DB_CONNECTIONS",
            "FILE_COMPARE",
            "SHELL",
            "HTTP",
            "Repeat",
            "EndRepeat",
            "SFTP",
            "SFTPPUT",
            "RunPipelineTests",
        ],
        &[
            "TABLE_EXISTS",
            "COLUMNS_EXIST",
            "WAIT_FOR_FILE",
            "WAIT_FOR_SQL",
            "ZIP_FILE",
            "UNZIP",
            "MAIL",
            "TRUNCATE_TABLES",
            "FTP",
            "FTP_PUT",
            "FTP_DELETE",
            "MYSQL_BULK_LOAD",
            "MYSQL_BULK_FILE",
            "MSSQL_BULK_LOAD",
        ],
        &["EVAL"],
    );
}

#[test]
fn databases() {
    check(
        database,
        &[
            "POSTGRESQL",
            "REDSHIFT",
            "GREENPLUM",
            "CRATEDB",
            "MYSQL",
            "MARIADB",
            "SQLITE",
            "SNOWFLAKE",
            "MSSQL",
            "MSSQLNATIVE",
            "ORACLE",
        ],
        &["GOOGLEBIGQUERY"],
        &[],
    );
}
