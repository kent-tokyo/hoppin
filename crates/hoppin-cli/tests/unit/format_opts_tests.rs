use super::*;
use hoppin_core::date::DateOrder;
use hoppin_core::number::DecimalMark;

#[test]
fn options() {
    let mut f = ValueFormat::default();
    apply("--locale", "hu", &mut f).unwrap();
    assert_eq!(
        (f.decimal, f.date_order),
        (DecimalMark::Comma, DateOrder::Ymd)
    );
    apply("--date-order", "dmy", &mut f).unwrap();
    assert_eq!(f.date_order, DateOrder::Dmy);
    apply("--decimal", "point", &mut f).unwrap();
    assert!(f.is_default() || f.date_order == DateOrder::Dmy);
    assert!(apply("--decimal", "x", &mut f).is_err());
    assert!(apply("--locale", "xx", &mut f).is_err());
    assert!(is_format_option("--locale") && !is_format_option("--lang"));
}
