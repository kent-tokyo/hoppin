use super::*;
use crate::encode_strict;

fn enc(text: &str, e: TextEncoding) -> Vec<u8> {
    encode_strict(text, e).unwrap()
}

#[test]
fn bom_and_ascii_and_utf8() {
    assert_eq!(
        detect(b"\xEF\xBB\xBFa,b", true, None).encoding,
        TextEncoding::Utf8Bom
    );
    assert_eq!(
        detect(b"a,b\n1,2\n", true, None).reason,
        DetectionReason::Ascii
    );
    let d = detect("売上,金額\n".as_bytes(), true, None);
    assert_eq!(
        (d.encoding, d.reason),
        (TextEncoding::Utf8, DetectionReason::Utf8)
    );
}

#[test]
fn utf8_cut_at_sample_end() {
    let mut s = "売上,金額\n".repeat(3).into_bytes();
    s.extend_from_slice(&"売".as_bytes()[..2]);
    assert_eq!(detect(&s, false, None).encoding, TextEncoding::Utf8);
    assert_ne!(detect(&s, true, None).encoding, TextEncoding::Utf8);
}

#[test]
fn utf16_without_bom() {
    let le: Vec<u8> = "date,amount\n2026-11-01,100\n"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    assert_eq!(detect(&le, true, None).encoding, TextEncoding::Utf16Le);
    let be: Vec<u8> = "date,amount\n"
        .encode_utf16()
        .flat_map(|u| u.to_be_bytes())
        .collect();
    assert_eq!(detect(&be, true, None).encoding, TextEncoding::Utf16Be);
}

#[test]
fn hint_parsing() {
    assert_eq!("ja".parse::<LangHint>().unwrap(), LangHint::Ja);
    assert_eq!("zh-TW".parse::<LangHint>().unwrap(), LangHint::ZhHant);
    assert_eq!("zh_Hans".parse::<LangHint>().unwrap(), LangHint::ZhHans);
    assert_eq!("ko".parse::<LangHint>().unwrap(), LangHint::Ko);
    assert_eq!("hu".parse::<LangHint>().unwrap(), LangHint::CentralEu);
    assert_eq!("hu-HU".parse::<LangHint>().unwrap(), LangHint::CentralEu);
    assert_eq!("pl".parse::<LangHint>().unwrap(), LangHint::CentralEu);
    assert_eq!("de_AT".parse::<LangHint>().unwrap(), LangHint::WesternEu);
    assert_eq!("fr".parse::<LangHint>().unwrap(), LangHint::WesternEu);
    assert_eq!("uk".parse::<LangHint>().unwrap(), LangHint::Cyrillic);
    assert_eq!("el".parse::<LangHint>().unwrap(), LangHint::Greek);
    assert_eq!("tr".parse::<LangHint>().unwrap(), LangHint::Turkish);
    assert_eq!("lt".parse::<LangHint>().unwrap(), LangHint::Baltic);
    assert_eq!(
        "central-eu".parse::<LangHint>().unwrap(),
        LangHint::CentralEu
    );
    assert!("xx".parse::<LangHint>().is_err());
    assert!("zh-xx".parse::<LangHint>().is_err());
}

#[test]
fn hint_resolves_short_kanji() {
    // A few Kanji can be valid in several legacy encodings.
    let bytes = enc("日本", TextEncoding::ShiftJis);
    let d = detect(&bytes, true, Some(LangHint::Ja));
    assert_eq!(d.encoding, TextEncoding::ShiftJis);
}

#[test]
fn damaged_file_is_best_effort() {
    let mut bytes = enc("売上明細表,金額\n東京店,1200\n", TextEncoding::ShiftJis);
    bytes.extend_from_slice(b"\x82\n");
    let d = detect(&bytes, true, Some(LangHint::Ja));
    assert_eq!(d.encoding, TextEncoding::ShiftJis);
    assert!(d.is_ambiguous());
    assert_eq!(d.confidence(), Confidence::Low);
}

/// Business-file-like samples in European code pages.
const HU: &str = "Vevő,Település,Összeg,Dátum\nKovács Árpád Kft.,Győr,\"1 234,56\",2026.12.16.\nSzőke Ügynökség Zrt.,Székesfehérvár,\"98 765,00\",2026.12.01.\nTűzoltó Bt.,Hódmezővásárhely,\"12,50\",2026.11.30.\n";
const PL: &str = "Klient,Miasto,Kwota\nŁukasz Żółć,Łódź,\"1 234,56\"\nŚwiętokrzyska spółka,Gdańsk,\"2,50\"\nZakład Źródło,Kraków,10\n";
const DE: &str = "Kunde;Straße;Betrag\nMüller GmbH;Königstraße 5;1.234,56 €\nBäckerei Schäfer;Hauptstraße 12;99,00 €\nGrüße aus Köln;Ölmühle;12,50 €\n";
const RU: &str =
    "Клиент,Город,Сумма\nООО Ромашка,Москва,\"1 234,56\"\nИванов Пётр,Санкт-Петербург,\"99,00\"\n";
const EL: &str =
    "Πελάτης,Πόλη,Ποσό\nΠαπαδόπουλος Α.Ε.,Αθήνα,\"1.234,56\"\nΓεωργίου,Θεσσαλονίκη,\"99,00\"\n";
const TR: &str = "Müşteri,Şehir,Tutar\nYılmaz Ticaret,İstanbul,\"1.234,56\"\nÇağlar Gıda,İzmir,\"99,00\"\nĞüneş Şirketi,Muğla,5\n";
const LT: &str = "Klientas,Miestas,Suma\nUAB Žalgiris,Kaunas,\"1 234,56\"\nŠiaulių prekyba,Šiauliai,\"99,00\"\nĮmonė Ąžuolas,Klaipėda,5\n";

#[test]
fn european_code_pages_without_hint() {
    for (text, e) in [
        (HU, TextEncoding::Windows1250),
        (PL, TextEncoding::Windows1250),
        (DE, TextEncoding::Windows1252),
        (RU, TextEncoding::Windows1251),
        (EL, TextEncoding::Windows1253),
        (TR, TextEncoding::Windows1254),
        (LT, TextEncoding::Windows1257),
    ] {
        let bytes = enc(text, e);
        let d = detect(&bytes, true, None);
        assert_eq!(d.encoding, e, "{text}");
        assert_eq!(crate::decode_strict(&bytes, d.encoding).unwrap(), text);
    }
    // Short Hungarian samples: ő / ű decide.
    for text in [
        "Győr",
        "Név,Város\nSzőlő Kft.,Pécs\nTűzoltó Bt.,Győr\n",
        "Árvíztűrő tükörfúrógép",
    ] {
        let bytes = enc(text, TextEncoding::Windows1250);
        assert_eq!(
            detect(&bytes, true, None).encoding,
            TextEncoding::Windows1250,
            "{text}"
        );
    }
    // Portuguese õ comes with ã / ç and stays Western.
    let pt = "Informações,São Paulo,Situação,Observações\n".repeat(4);
    let bytes = enc(&pt, TextEncoding::Windows1252);
    assert_eq!(
        detect(&bytes, true, None).encoding,
        TextEncoding::Windows1252
    );
    // A tiny sample that no CJK encoding decodes stays a best-effort CJK
    // guess (it could be a damaged CJK file): --lang hu settles it.
    let bytes = enc("Szőlő Kft.,Pécs,\"1 000,00\"\n", TextEncoding::Windows1250);
    assert!(detect(&bytes, true, None).is_ambiguous());
    assert_eq!(
        detect(&bytes, true, Some(LangHint::CentralEu)).encoding,
        TextEncoding::Windows1250
    );
    // Polish in Latin-2 differs from Windows-1250 in ą ś ź.
    let bytes = enc(PL, TextEncoding::Iso8859_2);
    assert_eq!(detect(&bytes, true, None).encoding, TextEncoding::Iso8859_2);
}

#[test]
fn european_hint() {
    let bytes = enc(HU, TextEncoding::Windows1250);
    let d = detect(&bytes, true, Some(LangHint::CentralEu));
    assert_eq!(d.encoding, TextEncoding::Windows1250);
    assert_eq!(d.confidence(), Confidence::Medium);
    // Hungarian ő / ű do not exist in Windows-1252: the hint keeps a
    // short sample in the right code page.
    let bytes = enc("Győr,Tűz", TextEncoding::Windows1250);
    let d = detect(&bytes, true, Some(LangHint::CentralEu));
    assert_eq!(d.encoding, TextEncoding::Windows1250);
    // A European hint never picks a CJK encoding.
    let bytes = enc(DE, TextEncoding::Windows1252);
    let d = detect(&bytes, true, Some(LangHint::WesternEu));
    assert_eq!(d.encoding, TextEncoding::Windows1252);
    // UTF-8 stays UTF-8 whatever the hint.
    let d = detect(HU.as_bytes(), true, Some(LangHint::CentralEu));
    assert_eq!(d.encoding, TextEncoding::Utf8);
}

#[test]
fn european_round_trip() {
    for (text, e) in [
        ("Győr ő ű Ő Ű", TextEncoding::Windows1250),
        ("Győr ő ű Ő Ű", TextEncoding::Iso8859_2),
        ("€ Š Ž Œ é", TextEncoding::Iso8859_15),
        ("€ „Straße“ é", TextEncoding::Windows1252),
    ] {
        let b = enc(text, e);
        assert_eq!(crate::decode_strict(&b, e).unwrap(), text, "{e}");
    }
    // ő is not in Windows-1252: reported, not replaced.
    let err = encode_strict("Győr", TextEncoding::Windows1252).unwrap_err();
    assert_eq!(err.ch, 'ő');
    // Byte values: ő is F5 and ű is FB in both Central European pages.
    assert_eq!(enc("őű", TextEncoding::Windows1250), b"\xF5\xFB");
    assert_eq!(enc("őű", TextEncoding::Iso8859_2), b"\xF5\xFB");
}
