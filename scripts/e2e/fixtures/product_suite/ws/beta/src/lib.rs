//! Fixture crate for scripts/e2e/product_suite.sh. `margin` is zero, so the integration test
//! `margin_is_positive` fails until the e2e's `fixed-margin` control edits this line in its copy.

pub fn double(x: i64) -> i64 {
    2 * x
}

pub fn margin() -> f64 {
    0.0
}
