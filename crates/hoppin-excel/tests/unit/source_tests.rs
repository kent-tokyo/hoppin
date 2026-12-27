use super::*;

#[test]
fn numbers() {
    assert_eq!(number(3.0), Value::Int(3));
    assert_eq!(number(1000.5), Value::Decimal("1000.5".into()));
    assert_eq!(number(0.1 + 0.2), Value::Decimal("0.3".into()));
    assert_eq!(number(-2.25), Value::Decimal("-2.25".into()));
}

#[test]
fn kinds_widen() {
    let d = Kind::Decimal {
        int_digits: 4,
        scale: 1,
    };
    let i = Kind::Int { int_digits: 5 };
    assert_eq!(
        i.merge(d),
        Kind::Decimal {
            int_digits: 5,
            scale: 1
        }
    );
    assert_eq!(d.merge(Kind::Int { int_digits: 2 }), d);
    assert_eq!(Kind::Date.merge(Kind::Timestamp), Kind::Timestamp);
    assert_eq!(i.merge(Kind::Text), Kind::Text);
    assert_eq!(
        d.data_type(),
        DataType::Decimal {
            precision: 5,
            scale: 1
        }
    );
}

#[test]
fn values_fit_or_not() {
    assert_eq!(
        to_value(
            &Cell::Int(5),
            DataType::Decimal {
                precision: 3,
                scale: 1
            }
        ),
        Some(Value::Decimal("5".into()))
    );
    assert_eq!(to_value(&Cell::Text("x".into()), DataType::Integer), None);
    assert_eq!(
        to_value(&Cell::Float(2.0), DataType::String),
        Some(Value::Text("2".into()))
    );
}
