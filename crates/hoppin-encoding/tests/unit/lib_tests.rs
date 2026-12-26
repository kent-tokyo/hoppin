use super::*;

#[test]
fn names_round_trip() {
    for e in TextEncoding::ALL {
        assert_eq!(e.name().parse::<TextEncoding>().unwrap(), e);
    }
}

#[test]
fn aliases() {
    for (alias, want) in [
        ("Shift_JIS", TextEncoding::ShiftJis),
        ("SJIS", TextEncoding::ShiftJis),
        ("MS932", TextEncoding::ShiftJis),
        ("Windows-31J", TextEncoding::ShiftJis),
        ("EUC-JP", TextEncoding::EucJp),
        ("CP936", TextEncoding::Gbk),
        ("GB2312", TextEncoding::Gbk),
        ("GB18030", TextEncoding::Gb18030),
        ("CP950", TextEncoding::Big5),
        ("Big5-HKSCS", TextEncoding::Big5),
        ("EUC-KR", TextEncoding::EucKr),
        ("UHC", TextEncoding::EucKr),
        ("utf-8-sig", TextEncoding::Utf8Bom),
        ("UTF8", TextEncoding::Utf8),
        ("CP1250", TextEncoding::Windows1250),
        ("windows-1250", TextEncoding::Windows1250),
        ("ISO-8859-2", TextEncoding::Iso8859_2),
        ("latin2", TextEncoding::Iso8859_2),
        ("ISO-8859-1", TextEncoding::Windows1252),
        ("latin1", TextEncoding::Windows1252),
        ("cp1252", TextEncoding::Windows1252),
        ("ISO-8859-15", TextEncoding::Iso8859_15),
        ("cp1251", TextEncoding::Windows1251),
        ("cp1257", TextEncoding::Windows1257),
    ] {
        assert_eq!(alias.parse::<TextEncoding>().unwrap(), want, "{alias}");
    }
    assert!("koi8-r".parse::<TextEncoding>().is_err());
}

#[test]
fn codec_mapping() {
    for e in TextEncoding::ALL {
        let back = TextEncoding::from_codec(e.codec()).unwrap();
        if e == TextEncoding::Utf8Bom {
            assert_eq!(back, TextEncoding::Utf8);
        } else {
            assert_eq!(back, e);
        }
    }
}
