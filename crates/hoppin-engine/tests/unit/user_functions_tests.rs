use super::*;

fn defs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn functions(list: &[(&str, &str)]) -> Functions {
    Functions::new(&defs(list)).unwrap()
}

fn error(list: &[(&str, &str)]) -> String {
    Functions::new(&defs(list)).unwrap_err()
}

#[test]
fn calls_are_written_out() {
    let f = functions(&[("税込(金額)", "round(金額 * 1.1)"), ("pi()", "3.14")]);
    assert_eq!(
        f.expand("税込(単価 + 1) - 2").unwrap(),
        "(round((単価 + 1) * 1.1)) - 2"
    );
    assert_eq!(f.expand("pi() * r").unwrap(), "(3.14) * r");
    assert_eq!(f.expand("税込").unwrap(), "税込");
    assert_eq!(f.expand("'税込(1)' = x").unwrap(), "'税込(1)' = x");
    assert_eq!(
        f.expand("if(a = 1, 税込(税込(b)), 0)").unwrap(),
        "if(a = 1, (round(((round((b) * 1.1))) * 1.1)), 0)"
    );
}

#[test]
fn functions_call_each_other_in_any_order() {
    let f = functions(&[("a(x)", "b(x) + 1"), ("b(y)", "y * 2")]);
    assert_eq!(f.expand("a(z)").unwrap(), "((((z)) * 2) + 1)");
    assert!(error(&[("a(x)", "b(x)"), ("b(x)", "a(x)")]).contains("calls itself"));
}

#[test]
fn bad_definitions() {
    assert!(error(&[("a(x)", "x + y")]).contains("`y` is not one of its parameters"));
    assert!(error(&[("a(x)", "1"), ("A(y)", "2")]).contains("defined twice"));
    assert!(error(&[("round(x)", "x")]).contains("built-in"));
    assert!(error(&[("sum(x)", "x")]).contains("built-in"));
    assert!(error(&[("a", "1")]).contains("parameters in brackets"));
    assert!(error(&[("a(x, x)", "1")]).contains("two parameters"));
    assert!(error(&[("a(x,)", "x")]).contains("commas"));
    assert!(error(&[("a(x)", "x +")]).contains("function `a`"));
}

#[test]
fn wrong_calls() {
    let f = functions(&[("税込(金額)", "金額 * 1.1")]);
    assert!(f.expand("税込()").unwrap_err().contains("takes 1 value"));
    assert!(
        f.expand("税込み(1)")
            .unwrap_err()
            .contains("did you mean `税込`")
    );
}

#[test]
fn growth_is_limited() {
    let mut list = vec![("f0(x)".to_string(), "x + x".to_string())];
    for i in 1..40 {
        list.push((format!("f{i}(x)"), format!("f{}(x) + f{}(x)", i - 1, i - 1)));
    }
    let e = Functions::new(&list).unwrap_err();
    assert!(e.contains("more than 500"), "{e}");
}
