use super::*;

#[test]
fn follows_java_decimal_format() {
    let run = |mask: &str, value: Value| format(&value, &parse(mask).unwrap(), ".", ",").unwrap();
    let d = |s: &str| Value::Decimal(s.into());
    assert_eq!(run("0.00", d("1234.5")), "1234.50");
    assert_eq!(run("#,##0.00", d("-1234567.005")), "-1,234,567.00");
    assert_eq!(run("#,##0.00", d("999.995")), "1,000.00");
    assert_eq!(run("0.0#", d("2")), "2.0");
    assert_eq!(run("0.0#", d("2.345")), "2.34");
    assert_eq!(run("#.##", d("0.5")), "0.5");
    assert_eq!(run("#.00", d("0.5")), ".50");
    assert_eq!(run("#,###", Value::Int(1234567)), "1,234,567");
    assert_eq!(run("#", Value::Int(0)), "0");
    assert_eq!(run("#", d("-0.005")), "-0");
    assert_eq!(
        run("0.0#########", Value::Float(1234567.891)),
        "1234567.891"
    );
    assert_eq!(run("000000", Value::Int(-42)), "-000042");
    assert_eq!(run("0.00", d("-0.001")), "-0.00");
    // 2.675 is below the half in binary.
    assert_eq!(run("0.00", Value::Float(2.675)), "2.67");
    assert_eq!(run("0.################", Value::Float(0.1)), "0.1");
    for mask in ["0.00%", "#0#", "$0", "0;(0)", "0E0", "0.#0", ".00"] {
        assert_eq!(parse(mask), None, "{mask}");
    }
}
