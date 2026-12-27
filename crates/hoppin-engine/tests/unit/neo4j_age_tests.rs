use super::*;

#[test]
fn columns_follow_the_order_of_return() {
    let names = returned_names(
        "MATCH (n) WITH n RETURN count(n.`a, b`) AS first, n.x as `second one`, n.y ORDER BY n.y LIMIT 3",
    );
    assert_eq!(names.unwrap(), ["first", "second one", "n.y"]);
}
