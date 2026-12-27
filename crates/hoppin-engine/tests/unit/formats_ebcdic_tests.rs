use super::*;

#[test]
fn numbers_keep_every_digit_and_their_sign() {
    assert_eq!(packed(&[0x12, 0x34, 0x5D], 2).unwrap(), "-123.45");
    assert_eq!(packed(&[0x00, 0x00, 0x0D], 2).unwrap(), "0.00");
    assert_eq!(packed(&[0x00, 0x5C], 4).unwrap(), "0.0005");
    assert_eq!(packed(&[0x1A, 0x5C], 0), None);
    assert_eq!(packed(&[0x12, 0x34], 0), None);
    assert_eq!(
        zoned(&[0xF1, 0xF2, 0xD3], true, 1),
        Some(Some("-12.3".into()))
    );
    assert_eq!(zoned(b"12L", false, 0), Some(Some("-123".into())));
    assert_eq!(zoned(&[0x40, 0x40], true, 0), Some(None));
    assert_eq!(zoned(&[0x40, 0xF1], true, 0), None);
    assert_eq!(binary(&[0xFF, 0xFE], true, 0).unwrap(), "-2");
    assert_eq!(binary(&[0xFF, 0xFE], false, 2).unwrap(), "655.34");
    assert_eq!(
        binary(&[0x80, 0, 0, 0, 0, 0, 0, 0], true, 0).unwrap(),
        i64::MIN.to_string()
    );
}

#[test]
fn japanese_text_needs_both_shift_codes() {
    let page = page("IBM-939").unwrap();
    // ｱ, then 日本 between shift codes.
    let bytes = [0x81, 0x0E, 0x45, 0x62, 0x45, 0x66, 0x0F, 0xF1];
    assert_eq!(page.decode(&bytes).unwrap(), "a日本1");
    assert_eq!(page.decode(&bytes[..6]), None);
    assert_eq!(page.decode_dbcs(&bytes[2..6]).unwrap(), "日本");
}
