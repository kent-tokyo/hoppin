use super::FormatKind::*;
use super::*;

#[test]
fn formats() {
    for (code, want) in [
        ("General", General),
        ("", General),
        ("0", Number),
        ("#,##0.00", Number),
        ("0.00E+00", Number),
        ("0%", Number),
        ("@", Text),
        ("yyyy/m/d", Date),
        ("yyyy-mm-dd", Date),
        ("m/d/yy", Date),
        ("d-mmm-yy", Date),
        ("mmm-yy", Date),
        ("yyyy/m/d h:mm", DateTime),
        ("yyyy\\-mm\\-dd\\ h:mm:ss", DateTime),
        ("h:mm", Time),
        ("h:mm AM/PM", Time),
        ("mm:ss", Time),
        ("[h]:mm:ss", Duration),
        ("[mm]:ss", Duration),
        // Japanese
        ("ggge\"年\"m\"月\"d\"日\"", Date),
        ("[$-411]ggge\"年\"m\"月\"d\"日\"", Date),
        ("[$-1030411]ggge\\年m\\月d\\日", Date),
        ("[$-ja-JP-x-gannen]ggge\"年\"m\"月\"d\"日\";@", Date),
        ("[DBNum1][$-411]yyyy\"年\"m\"月\"d\"日\"", Date),
        ("[$-411]ge.m.d", Date),
        ("yyyy\"年\"m\"月\"", Date),
        ("m\"月\"d\"日\"", Date),
        ("h\"時\"mm\"分\"", Time),
        ("yyyy\"年\"m\"月\"d\"日\" h\"時\"mm\"分\"", DateTime),
        // Chinese / Korean
        ("[$-804]yyyy\"年\"m\"月\"d\"日\"", Date),
        ("[$-404]e/m/d", Date),
        ("yyyy\"년\" m\"월\" d\"일\"", Date),
        // Quoted letters are not tokens.
        ("0\"days\"", Number),
        ("#,##0\"円\"", Number),
        ("[Red]#,##0;[Blue]-#,##0", Number),
    ] {
        assert_eq!(classify(code), want, "{code}");
    }
}

#[test]
fn builtin_ids() {
    assert_eq!(builtin_kind(14), Some(Date));
    assert_eq!(builtin_kind(22), Some(DateTime));
    assert_eq!(builtin_kind(20), Some(Time));
    assert_eq!(builtin_kind(46), Some(Duration));
    assert_eq!(builtin_kind(57), Some(Date));
    assert_eq!(builtin_kind(32), Some(Time));
    assert_eq!(builtin_kind(4), Some(Number));
    assert_eq!(builtin_kind(49), Some(Text));
    assert_eq!(builtin_kind(200), None);
}
