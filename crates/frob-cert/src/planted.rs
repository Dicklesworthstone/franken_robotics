//! Standalone planted-defect selector for `frob-cert` (`RC2-43`, zero deps).
pub const INVALID_EXIT_CODE: i32 = 97;
#[cfg(feature = "planted")]
pub const CATALOG: Catalog = Catalog {
    crate_name: "frob-cert",
    ids: &[
        "nc-skip-key-order",
        "nc-blake3-fixed-counter",
        "nc-interval-mul-nearest",
        "nc-dup-key-first-wins",
        "shortcut-accept-on-hashes",
        "nc-omit-policy-class",
    ],
    aliases: &[],
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Catalog {
    pub crate_name: &'static str,
    pub ids: &'static [&'static str],
    pub aliases: &'static [(&'static str, &'static str)],
}
impl Catalog {
    pub fn resolve(&self, id: &str) -> Option<&'static str> {
        let t = self.aliases.iter().find(|p| p.0 == id).map_or(id, |p| p.1);
        self.ids.iter().copied().find(|&k| k == t)
    }
}
pub fn evaluate_raw(raw: Option<&str>, catalog: &Catalog, query_id: &str) -> Result<bool, ()> {
    let Some(s) = raw.filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    let ok = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_graphic() && b != b'/');
    let (c, id) = s
        .split_once('/')
        .filter(|&(c, i)| ok(c) && ok(i))
        .ok_or(())?;
    if c != catalog.crate_name {
        return Ok(false);
    }
    match (catalog.resolve(id), catalog.resolve(query_id)) {
        (Some(a), Some(b)) => Ok(a == b),
        _ => Err(()),
    }
}
#[cfg(feature = "planted")]
pub fn is_active(catalog: &Catalog, query_id: &str) -> bool {
    static SEL: std::sync::OnceLock<Option<Option<String>>> = std::sync::OnceLock::new();
    let sel = SEL.get_or_init(|| std::env::var_os("FROB_PLANTED").map(|v| v.into_string().ok()));
    match sel {
        None => false,
        Some(Some(s)) => evaluate_raw(Some(s), catalog, query_id)
            .unwrap_or_else(|()| std::process::exit(INVALID_EXIT_CODE)),
        Some(None) => std::process::exit(INVALID_EXIT_CODE),
    }
}
#[macro_export]
macro_rules! planted {
    ($catalog:expr, $id:expr) => {{
        #[cfg(feature = "planted")]
        {
            $crate::planted::is_active(&$catalog, $id)
        }
        #[cfg(not(feature = "planted"))]
        {
            false
        }
    }};
}
