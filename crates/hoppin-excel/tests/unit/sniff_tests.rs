use super::*;

#[test]
fn text_formats() {
    assert_eq!(
        sniff_bytes(b"<html><body><table><tr><td>1</td></tr></table></body></html>"),
        FileFormat::Html
    );
    assert_eq!(
        sniff_bytes(b"\r\n\r\n<table border=1><tr><td>a</td></tr></table>"),
        FileFormat::Html
    );
    assert_eq!(
            sniff_bytes(
                b"<?xml version=\"1.0\"?>\n<?mso-application progid=\"Excel.Sheet\"?>\n<Workbook xmlns=\"urn:schemas-microsoft-com:office:spreadsheet\">"
            ),
            FileFormat::SpreadsheetMl2003
        );
    assert_eq!(
        sniff_bytes("日付,金額\r\n2026/11/01,1000\r\n".as_bytes()),
        FileFormat::Text
    );
    assert_eq!(
        sniff_bytes(b"\x93\xfa\x95t,\x8b\xe0\x8az\r\n"),
        FileFormat::Text
    );
    assert_eq!(
        sniff_bytes(&[0x09, 0x04, 0x06, 0x00, 0, 0, 0x10, 0]),
        FileFormat::OldBiff
    );
    assert_eq!(sniff_bytes(&[0u8; 64]), FileFormat::Unknown);
}

#[test]
fn disguise() {
    assert_eq!(
        FileFormat::Html.disguised_as(Path::new("a.xls")),
        Some("xls".to_string())
    );
    assert_eq!(FileFormat::Xls.disguised_as(Path::new("a.XLS")), None);
    assert_eq!(FileFormat::Html.disguised_as(Path::new("a.html")), None);
}
