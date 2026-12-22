//! Fixture crate for scripts/e2e/product_suite.sh: one unit test that passes, unless the run
//! asks it to abort (PRODUCT_SUITE_ABORT) or to outlive the runner's timeout (PRODUCT_SUITE_SLEEP_S).

pub fn add(a: u32, b: u32) -> u32 {
    a + b
}

#[cfg(test)]
mod tests {
    #[test]
    fn adds() {
        if std::env::var_os("PRODUCT_SUITE_ABORT").is_some() {
            std::process::abort();
        }
        if let Some(secs) = std::env::var("PRODUCT_SUITE_SLEEP_S").ok().and_then(|s| s.parse().ok()) {
            std::thread::sleep(std::time::Duration::from_secs(secs));
        }
        assert_eq!(super::add(2, 2), 4);
    }
}
