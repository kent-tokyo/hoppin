use super::{fixed_char_compatible, integer_bounds, strict_input_compatible};
use hoppin_core::data::Value;
use hoppin_core::date::Date;
use hoppin_core::sql::{ColumnType, Dialect};

#[test]
fn atomic_fixed_char_requires_exact_width_without_trailing_space() {
    assert!(fixed_char_compatible(&Value::Null, 2));
    assert!(fixed_char_compatible(&Value::Text("東京".into()), 2));
    assert!(!fixed_char_compatible(&Value::Text("東".into()), 2));
    assert!(!fixed_char_compatible(&Value::Text("東 ".into()), 2));
    assert!(!fixed_char_compatible(&Value::Text("東京都".into()), 2));
    assert!(!fixed_char_compatible(&Value::Int(12), 2));
}

#[test]
fn atomic_typed_values_require_compatible_families() {
    let date = Value::Date(Date::new(2026, 12, 20).unwrap());
    for numeric in [
        ColumnType::Integer,
        ColumnType::Decimal {
            precision: None,
            scale: None,
        },
        ColumnType::Float,
    ] {
        assert!(!strict_input_compatible(numeric, &date));
        assert!(!strict_input_compatible(numeric, &Value::Bool(true)));
        assert!(strict_input_compatible(numeric, &Value::Int(1)));
        assert!(strict_input_compatible(numeric, &Value::Text("1".into())));
        assert!(strict_input_compatible(numeric, &Value::Null));
    }
    for temporal in [ColumnType::Date, ColumnType::Timestamp { fraction: None }] {
        assert!(!strict_input_compatible(temporal, &Value::Int(20261220)));
        assert!(!strict_input_compatible(temporal, &Value::Bool(true)));
        assert!(strict_input_compatible(temporal, &date));
        assert!(strict_input_compatible(
            temporal,
            &Value::Text("2026-12-20".into())
        ));
        assert!(strict_input_compatible(temporal, &Value::Null));
    }
}

#[test]
fn atomic_integer_bounds_cover_signed_unsigned_and_sqlite_affinity() {
    assert_eq!(
        integer_bounds(Dialect::Postgres, "smallint"),
        Some((-32768, 32767))
    );
    assert_eq!(
        integer_bounds(Dialect::Postgres, "integer"),
        Some((i32::MIN as i128, i32::MAX as i128))
    );
    assert_eq!(
        integer_bounds(Dialect::Postgres, "bigint"),
        Some((i64::MIN as i128, i64::MAX as i128))
    );
    assert_eq!(
        integer_bounds(Dialect::MySql, "tinyint unsigned"),
        Some((0, 255))
    );
    assert_eq!(
        integer_bounds(Dialect::MySql, "mediumint(8) unsigned"),
        Some((0, 16_777_215))
    );
    assert_eq!(
        integer_bounds(Dialect::MySql, "int unsigned"),
        Some((0, u32::MAX as i128))
    );
    assert_eq!(
        integer_bounds(Dialect::MySql, "bigint unsigned"),
        Some((0, u64::MAX as i128))
    );
    assert_eq!(
        integer_bounds(Dialect::Sqlite, "SMALLINT"),
        Some((i64::MIN as i128, i64::MAX as i128))
    );
    assert_eq!(integer_bounds(Dialect::MySql, "unknown"), None);
}
