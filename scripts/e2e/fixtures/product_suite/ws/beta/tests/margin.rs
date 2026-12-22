#[test]
fn doubles() {
    assert_eq!(beta::double(3), 6);
}

#[test]
fn margin_is_positive() {
    let m = beta::margin();
    assert!(m > 0.0, "margin {m} is not > 0");
}
