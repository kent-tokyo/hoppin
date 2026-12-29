use super::*;

fn col(name: &str, ty: ColumnType, declared: &str, length: Option<u32>) -> ColumnDef {
    ColumnDef {
        name: name.into(),
        ty,
        declared: declared.into(),
        length,
        nullable: true,
    }
}

#[test]
fn types_across_databases() {
    let cols = [
        col("伝票番号", ColumnType::Other, "character varying", Some(20)),
        col(
            "金額",
            ColumnType::Decimal {
                precision: Some(14),
                scale: Some(2),
            },
            "numeric",
            None,
        ),
        col(
            "率",
            ColumnType::Decimal {
                precision: None,
                scale: None,
            },
            "numeric",
            None,
        ),
        col("備考", ColumnType::Other, "text", None),
        col("済", ColumnType::Other, "boolean", None),
        col(
            "日時",
            ColumnType::Timestamp { fraction: None },
            "timestamp",
            None,
        ),
    ];
    let keys = ["伝票番号".to_string()];
    let my = create_table(Dialect::MySql, "db.売上", &cols, &keys);
    assert!(my.starts_with("CREATE TABLE `db`.`売上` ("), "{my}");
    assert!(my.contains("`伝票番号` VARCHAR(20) NOT NULL"), "{my}");
    assert!(my.contains("`金額` NUMERIC(14,2)"), "{my}");
    assert!(my.contains("`率` DECIMAL(65,30)"), "{my}");
    assert!(my.contains("`備考` LONGTEXT"), "{my}");
    assert!(my.contains("`済` BOOLEAN"), "{my}");
    assert!(my.contains("`日時` DATETIME(6)"), "{my}");
    assert!(my.contains("PRIMARY KEY (`伝票番号`)"), "{my}");
    assert!(my.ends_with("CHARSET=utf8mb4 COLLATE=utf8mb4_bin"), "{my}");
    let pg = create_table(Dialect::Postgres, "売上", &cols, &[]);
    assert!(pg.contains("\"率\" NUMERIC,"), "{pg}");
    assert!(pg.contains("\"備考\" TEXT"), "{pg}");
    assert!(!pg.contains("PRIMARY KEY"), "{pg}");
    let ms = create_table(Dialect::SqlServer, "dbo.売上", &cols, &keys);
    assert!(ms.starts_with("CREATE TABLE [dbo].[売上] ("), "{ms}");
    assert!(ms.contains("[伝票番号] NVARCHAR(20) NOT NULL"), "{ms}");
    assert!(ms.contains("[金額] DECIMAL(14,2)"), "{ms}");
    assert!(ms.contains("[備考] NVARCHAR(MAX)"), "{ms}");
    assert!(ms.contains("[済] BIT"), "{ms}");
    assert!(ms.contains("[日時] DATETIME2(6)"), "{ms}");
    let ora = create_table(Dialect::Oracle, "sales.売上", &cols, &keys);
    assert!(
        ora.starts_with("CREATE TABLE \"SALES\".\"売上\" ("),
        "{ora}"
    );
    assert!(
        ora.contains("\"伝票番号\" VARCHAR2(20 CHAR) NOT NULL"),
        "{ora}"
    );
    assert!(ora.contains("\"金額\" NUMBER(14,2)"), "{ora}");
    assert!(ora.contains("\"備考\" CLOB"), "{ora}");
}
