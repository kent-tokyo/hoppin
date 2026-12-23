//! A warning for amounts that Hop keeps as `Number`, a binary floating
//! point type: 2.675 rounds to 2.67 and 9007199254740993 loses its last digit.

use crate::model::Step;
use crate::xml::Element;

/// The note for a step whose `Number` fields are named like amounts.
pub(super) fn note(step: &Step) -> Option<String> {
    let mut fields = Vec::new();
    find(&step.element, &mut fields);
    if fields.is_empty() {
        return None;
    }
    let listed: Vec<String> = fields.iter().map(|f| format!("`{f}`")).collect();
    Some(format!(
        "{}: {} is a Hop Number (floating point) and stays float; for exact amounts use decimal (BigNumber in Hop)",
        step.name,
        listed.join(", ")
    ))
}

fn find(element: &Element, fields: &mut Vec<String>) {
    let text = |a: &str, b: &str| element.text_of(a).or_else(|| element.text_of(b));
    if text("type", "value_type").map(str::trim) == Some("Number")
        && let Some(name) = text("name", "field_name").map(str::trim)
        && is_amount(name)
        && !fields.iter().any(|f| f == name)
    {
        fields.push(name.to_string());
    }
    for child in &element.children {
        find(child, fields);
    }
}

fn is_amount(name: &str) -> bool {
    // Words of `unit_price`, `unitPrice` and `UNIT PRICE`.
    let mut spaced = String::new();
    let mut lower = false;
    for c in name.chars() {
        if lower && c.is_uppercase() {
            spaced.push(' ');
        }
        lower = c.is_lowercase();
        spaced.extend(c.to_lowercase());
    }
    ["金額", "価格", "単価", "料金", "税", "売上"]
        .iter()
        .any(|w| name.contains(w))
        || spaced.split(|c: char| !c.is_alphanumeric()).any(|word| {
            matches!(
                word.trim_end_matches('s'),
                "price"
                    | "amount"
                    | "cost"
                    | "total"
                    | "fee"
                    | "tax"
                    | "salary"
                    | "balance"
                    | "payment"
                    | "revenue"
            )
        })
}

#[cfg(test)]
mod tests {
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
}
