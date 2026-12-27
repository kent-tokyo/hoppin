use super::*;
fn contract() -> SavedContract {
    SavedContract {
        schema: InputSchema {
            version: 1,
            source: "sales.csv".into(),
            format: "csv".into(),
            sheet: None,
            sheets: vec![],
            header_row: Some(1),
            header_rows: 1,
            columns: vec![InputColumn {
                name: "id".into(),
                data_type: "string".into(),
                max_chars: 3,
                precision: 0,
                scale: 0,
            }],
        },
        optional: vec![],
        allow_extra: true,
        max_length: Default::default(),
        cast: true,
    }
}
#[tokio::test]
async fn versions_are_immutable_and_stale_saves_conflict_after_restart() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("history.db");
    let s = Store::open(&path, 1).await.unwrap();
    let save = |n, contract| Save {
        name: "Sales".into(),
        expected_revision: n,
        contract,
    };
    assert_eq!(
        s.schema_save(save(0, contract()), "author")
            .await
            .unwrap()
            .unwrap()
            .revision,
        1
    );
    assert!(
        s.schema_save(save(0, contract()), "other")
            .await
            .unwrap()
            .is_none()
    );
    let mut changed = contract();
    changed.schema.header_row = Some(4);
    assert_eq!(
        s.schema_save(save(1, changed), "author")
            .await
            .unwrap()
            .unwrap()
            .revision,
        2
    );
    assert_eq!(
        s.schema_get("Sales", Some(1))
            .await
            .unwrap()
            .unwrap()
            .contract
            .schema
            .header_row,
        Some(1)
    );
    assert_eq!(s.schema_list().await.unwrap().len(), 1);
    s.pool.close().await;
    drop(s);
    let s = Store::open(&path, 1).await.unwrap();
    assert_eq!(
        s.schema_get("Sales", None).await.unwrap().unwrap().revision,
        2
    );
    let mut bad = save(2, contract());
    bad.contract
        .schema
        .columns
        .push(bad.contract.schema.columns[0].clone());
    assert!(s.schema_save(bad, "author").await.is_err());
}
#[test]
fn inferred_decimal_contract_accepts_both_integral_and_fractional_extremes() {
    use hoppin_core::data::{DataType, Field, Row, Schema, Value};
    use hoppin_engine::{
        reliability::{self, Definition},
        transform::Outcome,
    };
    // Accumulate through actual file inspection to include formatted numeric inference.
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sales.csv");
    std::fs::write(&p, "amount\n1000\n0.0001\n").unwrap();
    let preview = crate::data_api::preview_file(
        &p,
        hoppin_csv::CsvOptions {
            header: hoppin_csv::HeaderMode::Yes,
            ..Default::default()
        },
        "sales.csv",
    )
    .unwrap();
    let mut saved = contract();
    saved.schema = preview.schema;
    saved.optional.clear();
    let mut step =
        reliability::build(&Definition::SchemaContract(saved.runtime().unwrap())).unwrap();
    step.output_schema(&Schema::new(vec![Field::new("amount", DataType::String)]))
        .unwrap();
    for v in ["1000", "0.0001"] {
        assert!(matches!(
            step.apply(Row {
                row: 1,
                values: vec![Value::Text(v.into())]
            })
            .unwrap(),
            Outcome::Keep(_)
        ));
    }
}
#[tokio::test]
async fn non_admin_cannot_access_contract_endpoints() {
    use crate::users::User;
    let who = Who(Some(User {
        name: "viewer".into(),
        admin: false,
        roles: vec![],
        must_change: false,
    }));
    assert_eq!(
        list(Extension(who.clone())).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(
            Extension(who.clone()),
            Path("Sales".into()),
            Query(Revision::default())
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        save(
            Extension(who.clone()),
            Json(Save {
                name: "Sales".into(),
                expected_revision: 0,
                contract: contract()
            })
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        check(
            Extension(who),
            Path("Sales".into()),
            Json(Check {
                revision: None,
                current: contract().schema,
                grid: vec![]
            })
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
}
