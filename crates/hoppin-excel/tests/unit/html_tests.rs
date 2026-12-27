use super::*;

fn texts(rows: &[Vec<Cell>]) -> Vec<Vec<String>> {
    rows.iter()
        .map(|r| r.iter().map(Cell::to_text).collect())
        .collect()
}

#[test]
fn table() {
    let html = "<html><head><style>td{}</style></head><body>\
            <table><tr><td>layout</td></tr></table>\
            <table border=1>\
            <tr><th>日付</th><th colspan=\"2\">金額&amp;税</th></tr>\
            <tr><td>2026/11/01</td><td> 1,000 </td><td>&#26481;&#x4EAC;<br>本社</td></tr>\
            <tr><td>2026/11/02<td>&nbsp;<td>大阪\
            </table></body></html>";
    let t = main_table(html);
    assert_eq!(
        texts(&t),
        vec![
            vec!["日付", "金額&税", ""],
            vec!["2026/11/01", "1,000", "東京\n本社"],
            vec!["2026/11/02", "", "大阪"],
        ]
    );
}

#[test]
fn charset() {
    let sjis = b"<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=Shift_JIS\"></head><body><table><tr><td>\x93\xfa\x95t</td></tr></table></body></html>";
    let (text, enc) = decode_html(sjis, None);
    assert_eq!(enc, TextEncoding::ShiftJis);
    assert_eq!(texts(&main_table(&text)), vec![vec!["日付"]]);
}
