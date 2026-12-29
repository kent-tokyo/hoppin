use super::*;

#[test]
fn zero_padded_whole_numbers() {
    assert_eq!(without_leading_zeros("000042"), "42");
    assert_eq!(without_leading_zeros("-007"), "-7");
    assert_eq!(without_leading_zeros("000"), "0");
    assert_eq!(without_leading_zeros(""), "");
    assert_eq!(without_leading_zeros("A01"), "A01");
}

fn el(xml: &str) -> Element {
    crate::xml::parse(xml.as_bytes()).unwrap()
}

#[test]
fn string_operations_xml_and_invalid_padding() {
    let field = |extra: &str| {
        el(&format!(
            "<field><in_stream_name>x</in_stream_name>{extra}</field>"
        ))
    };
    assert_eq!(
        string_operation(&field(
            "<mask_xml>escapexml</mask_xml><digits>remove_digits</digits>"
        ))
        .unwrap()
        .1,
        r"regex_replace(hop_escape_xml10(x), '\p{Nd}', '')"
    );
    assert_eq!(
        string_operation(&field("<mask_xml>cdata</mask_xml>"))
            .unwrap()
            .1,
        "hop_xml_cdata(x)"
    );
    assert!(
        string_operation(&field("<mask_xml>escapehtml</mask_xml>"))
            .unwrap_err()
            .contains("escapehtml")
    );
    assert_eq!(
        string_operation(&field(
            "<padding_type>right</padding_type><pad_len>-</pad_len><pad_char>20</pad_char>"
        ))
        .unwrap()
        .1,
        "x"
    );
    assert!(
        string_operation(&field(
            "<padding_type>right</padding_type><pad_len>${LEN}</pad_len>"
        ))
        .is_err()
    );
}

#[test]
fn replace_in_string() {
    let f = el(
        "<field><in_stream_name>電話</in_stream_name><use_regex>no</use_regex>\
            <replace_string>(03)</replace_string><replace_by_string>$1</replace_by_string>\
            <case_sensitive>no</case_sensitive></field>",
    );
    assert_eq!(
        replace_string(&f).unwrap(),
        (
            "電話".into(),
            r#"regex_replace(電話, "(?i)\(03\)", "$1", true)"#.into()
        )
    );
    let f = el(
        "<field><in_stream_name>a b</in_stream_name><out_stream_name>c</out_stream_name>\
            <use_regex>Y</use_regex><replace_string>(\\d+)-(\\d+)</replace_string>\
            <replace_by_string>$2$1x</replace_by_string><case_sensitive>Y</case_sensitive>\
            <whole_word>Y</whole_word></field>",
    );
    assert_eq!(
        replace_string(&f).unwrap().1,
        r#"regex_replace(`a b`, "(?-u:\b)(?:(\d+)-(\d+))(?-u:\b)", "${2}${1}x")"#
    );
}

#[test]
fn calculations() {
    let c = |x: &str| {
        calculation(
            &el(&format!("<calculation>{x}</calculation>")),
            &Default::default(),
        )
    };
    let e = |x: &str| c(x).unwrap().unwrap().1;
    assert_eq!(
        e(
            "<field_name>n</field_name><calc_type>YEAR_OF_DATE_ISO8601</calc_type><field_a>日</field_a><value_type>Integer</value_type>"
        ),
        "iso_week_year(日)"
    );
    assert_eq!(
        e(
            "<field_name>n</field_name><calc_type>WEEK_OF_YEAR</calc_type><field_a>日</field_a><value_type>Integer</value_type>"
        ),
        "hop_week_of_year(日, ${HOPPIN_HOP_WEEK_FIRST_DAY:-7}, ${HOPPIN_HOP_WEEK_MIN_DAYS:-1})"
    );
    assert!(c("<field_name>n</field_name><calc_type>WEEK_OF_YEAR</calc_type><field_a>日</field_a><value_type>String</value_type>").unwrap_err().contains("output type"));
    assert_eq!(
        e(
            "<field_name>n</field_name><calc_type>DATE_TO_JDE_JULIAN</calc_type><field_a>日</field_a><value_type>Integer</value_type>"
        ),
        "date_to_jde_julian(日)"
    );
    assert_eq!(
        e(
            "<field_name>n</field_name><calc_type>JDE_JULIAN_TO_DATE</calc_type><field_a>n</field_a><value_type>Date</value_type>"
        ),
        "jde_julian_to_date(n)"
    );
    assert!(c("<field_name>n</field_name><calc_type>JDE_JULIAN_TO_DATE</calc_type><field_a>n</field_a><value_type>String</value_type>").unwrap_err().contains("output type"));
    assert_eq!(
        e(
            "<field_name>n</field_name><calc_type>JDE_JULIAN_TO_DATE</calc_type><field_a>n</field_a>"
        ),
        "jde_julian_to_date(n)"
    );
    assert_eq!(
        e(
            "<field_name>n</field_name><calc_type>DATE_WORKING_DIFF</calc_type><field_a>to</field_a><field_b>from</field_b>"
        ),
        "hop_working_diff(to, from)"
    );
    assert_eq!(
        e("<field_name>n</field_name><calc_type>BASE64_ENCODE</calc_type><field_a>x</field_a>"),
        "regex_replace(base64_encode(x), '=+$', '')"
    );
    assert_eq!(
        c("<field_name>曜日</field_name><calc_type>DAY_OF_WEEK</calc_type><field_a>日</field_a>")
            .unwrap()
            .unwrap()
            .1,
        "day_of_week(日) % 7 + 1"
    );
    assert_eq!(
            c("<field_name>差</field_name><calc_type>DATE_DIFF</calc_type><field_a>a</field_a><field_b>b</field_b>")
                .unwrap()
                .unwrap()
                .1,
            "hop_date_diff(a, b, 'd')"
        );
    assert!(
        c("<field_name>x</field_name><calc_type>SOUNDEX</calc_type><field_a>a</field_a>")
            .unwrap_err()
            .contains("SOUNDEX is not supported yet")
    );
    assert!(
        c("<field_name>x</field_name><calc_type>ADD</calc_type><field_a>a</field_a>")
            .unwrap_err()
            .contains("needs field_b")
    );
}

#[test]
fn string_cut() {
    let f = el(
        "<field><in_stream_name>コード</in_stream_name><cut_from>2</cut_from><cut_to>5</cut_to></field>",
    );
    assert_eq!(
        super::string_cut(&f).unwrap().1,
        "hop_string_cut(コード, 2, 5)"
    );
    let f = el("<field><in_stream_name>x</in_stream_name><cut_from>-1</cut_from></field>");
    assert_eq!(super::string_cut(&f).unwrap().1, "hop_string_cut(x, -1, 0)");
    let f = el("<field><in_stream_name>x</in_stream_name></field>");
    assert_eq!(super::string_cut(&f).unwrap().1, "hop_string_cut(x, 0, 0)");
    let f = el("<field><in_stream_name>x</in_stream_name><cut_to>2147483648</cut_to></field>");
    assert!(super::string_cut(&f).unwrap_err().contains("32-bit"));
}
