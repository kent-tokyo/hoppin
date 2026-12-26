use super::is_amount;

#[test]
fn amounts_are_told_by_whole_words() {
    for name in [
        "price",
        "unitPrice",
        "TOTAL_AMOUNT",
        "sales tax",
        "fees",
        "金額",
    ] {
        assert!(is_amount(name), "{name}");
    }
    for name in ["taxi", "coffee", "latitude", "count", "ratio"] {
        assert!(!is_amount(name), "{name}");
    }
}
