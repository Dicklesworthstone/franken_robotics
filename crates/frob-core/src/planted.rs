//! Runtime selection of planted negative-control defects (`RC2-43`).
//!
//! Kept outside `testkit` so every workspace crate can read it without enabling
//! `test-support`. When a crate is compiled without `--features planted`,
//! [`crate::planted!`] expands to the compile-time constant `false` and omits the
//! defect identifier from the compiled artifact entirely.
//!
//! When compiled with `--features planted`, [`is_active`] reads `FROB_PLANTED`
//! at most once per process (`<crate>/<id>`):
//! - Unset or empty -> inactive (`false`).
//! - Naming another crate -> ignored (`false`), because one test binary links
//!   several crates.
//! - Naming an unknown id of the calling crate, or malformed syntax -> writes a
//!   short diagnostic to stderr and exits with [`INVALID_EXIT_CODE`] (`97`), so a
//!   typo can never masquerade as a passing test or a missed control.

use std::env;
use std::io::{self, Write as _};
use std::process;
use std::sync::OnceLock;

/// Environment variable selecting one planted defect (`<crate>/<id>`).
pub const ENV_VAR: &str = "FROB_PLANTED";

/// Distinct process exit code on a malformed `FROB_PLANTED` value or an unknown
/// defect identifier for the calling crate. Never overlaps with `0`, `1`, `2`,
/// `3`, `5`, `7`, `8`, `77`, `101`, or `103`.
pub const INVALID_EXIT_CODE: i32 = 97;

/// Planted negative-control defect catalog owned by `frob-core` (`RC2-43`).
/// `nc-torque-alias-first-moment` stays a compile-time Cargo feature because it changes a type.
#[cfg(feature = "planted")]
pub const CATALOG: Catalog = Catalog::new(
    "frob-core",
    &[
        "dup-first-wins",
        "dup-last-wins",
        "skip-escape-decode",
        "writer-no-key-sort",
        "identity-on-raw-bytes",
        "utf16-sort",
        "escape-all-non-ascii",
        "nc-allow-empty-support",
        "nc-stack-compare-lock",
        "units-without-decimation",
        "nc-ordering-compare-raw",
        "combine-takes-maximum-class",
    ],
    &[],
);

/// Static defect list and alias table owned by one crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Catalog {
    pub crate_name: &'static str,
    pub ids: &'static [&'static str],
    pub aliases: &'static [(&'static str, &'static str)],
}

impl Catalog {
    /// Construct a crate defect catalog.
    #[must_use]
    pub const fn new(
        crate_name: &'static str,
        ids: &'static [&'static str],
        aliases: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            crate_name,
            ids,
            aliases,
        }
    }

    /// Resolve a canonical defect id or alias to its canonical id in `self.ids`.
    #[must_use]
    pub fn resolve(&self, id: &str) -> Option<&'static str> {
        for &known in self.ids {
            if known == id {
                return Some(known);
            }
        }
        for &(alias, target) in self.aliases {
            if alias == id {
                for &known in self.ids {
                    if known == target {
                        return Some(known);
                    }
                }
            }
        }
        None
    }

    /// True if `id` is either a canonical defect id or a declared alias of this crate.
    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.resolve(id).is_some()
    }
}

/// Pure result of checking one defect query against a raw `FROB_PLANTED` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckOutcome {
    /// No defect selected, foreign crate selected, or another valid defect of this crate selected.
    Inactive,
    /// Selected defect matches the queried defect (directly or through an alias).
    Active,
    /// Selection syntax is malformed, the selected id is unknown to the calling crate,
    /// or the queried id is absent from the calling crate's catalog.
    InvalidSelection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedEnv {
    Unset,
    Valid { raw: String, sep: usize },
    Malformed(String),
}

impl ParsedEnv {
    fn from_raw(raw: Option<&str>) -> Self {
        let Some(s) = raw else {
            return Self::Unset;
        };
        if s.is_empty() {
            return Self::Unset;
        }
        match parse_selection(s) {
            Ok((crate_name, _)) => Self::Valid {
                raw: s.to_owned(),
                sep: crate_name.len(),
            },
            Err(()) => Self::Malformed(s.to_owned()),
        }
    }

    fn as_spec(&self) -> Option<&str> {
        match self {
            Self::Unset => None,
            Self::Valid { raw, .. } | Self::Malformed(raw) => Some(raw.as_str()),
        }
    }
}

static PROCESS_SELECTION: OnceLock<ParsedEnv> = OnceLock::new();

fn read_process_selection() -> &'static ParsedEnv {
    PROCESS_SELECTION.get_or_init(|| match env::var(ENV_VAR) {
        Ok(val) => ParsedEnv::from_raw(Some(&val)),
        Err(env::VarError::NotPresent) => ParsedEnv::Unset,
        Err(env::VarError::NotUnicode(_)) => ParsedEnv::Malformed("<non-utf8>".to_owned()),
    })
}

/// Parse `<crate>/<id>` strictly: one slash, non-empty parts, no whitespace or control bytes.
pub fn parse_selection(raw: &str) -> Result<(&str, &str), ()> {
    let Some((crate_name, id)) = raw.split_once('/') else {
        return Err(());
    };
    if crate_name.is_empty() || id.is_empty() || id.contains('/') {
        return Err(());
    }
    let valid_part = |part: &str| {
        part.bytes()
            .all(|b| b.is_ascii_graphic() && b != b'/' && !b.is_ascii_whitespace())
    };
    if !valid_part(crate_name) || !valid_part(id) {
        return Err(());
    }
    Ok((crate_name, id))
}

/// Pure, side-effect-free evaluation of `raw` against `catalog` and `query_id`.
#[must_use]
pub fn evaluate_raw(raw: Option<&str>, catalog: &Catalog, query_id: &str) -> CheckOutcome {
    evaluate_parsed(&ParsedEnv::from_raw(raw), catalog, query_id)
}

fn evaluate_parsed(parsed: &ParsedEnv, catalog: &Catalog, query_id: &str) -> CheckOutcome {
    match parsed {
        ParsedEnv::Unset => CheckOutcome::Inactive,
        ParsedEnv::Malformed(_) => CheckOutcome::InvalidSelection,
        ParsedEnv::Valid { raw, sep } => {
            let sel_crate = &raw[..*sep];
            let sel_id = &raw[*sep + 1..];
            if sel_crate != catalog.crate_name {
                return CheckOutcome::Inactive;
            }
            let Some(sel_canon) = catalog.resolve(sel_id) else {
                return CheckOutcome::InvalidSelection;
            };
            let Some(query_canon) = catalog.resolve(query_id) else {
                return CheckOutcome::InvalidSelection;
            };
            if sel_canon == query_canon {
                CheckOutcome::Active
            } else {
                CheckOutcome::Inactive
            }
        }
    }
}

/// Return the raw `FROB_PLANTED` specification active in this process, if any.
///
/// Reads the environment variable at most once per process. Used by evidence
/// writers so records produced while a defect is active are unmistakably tagged.
#[must_use]
pub fn active_spec() -> Option<&'static str> {
    read_process_selection().as_spec()
}

/// Validate `FROB_PLANTED` for `catalog` once, aborting with [`INVALID_EXIT_CODE`]
/// on a malformed selection or an id of `catalog.crate_name` that is not declared.
pub fn validate_process(catalog: &Catalog) {
    let parsed = read_process_selection();
    match parsed {
        ParsedEnv::Unset => {}
        ParsedEnv::Malformed(raw) => abort_invalid(catalog.crate_name, raw, "malformed syntax"),
        ParsedEnv::Valid { raw, sep } => {
            let sel_crate = &raw[..*sep];
            let sel_id = &raw[*sep + 1..];
            if sel_crate == catalog.crate_name && !catalog.contains(sel_id) {
                abort_invalid(catalog.crate_name, raw, "unknown defect id");
            }
        }
    }
}

/// Check whether `query_id` in `catalog` is active for this process.
///
/// Aborts the process with [`INVALID_EXIT_CODE`] if `FROB_PLANTED` is malformed,
/// names an unknown defect of `catalog.crate_name`, or `query_id` is absent from
/// `catalog`.
#[must_use]
pub fn is_active(catalog: &Catalog, query_id: &str) -> bool {
    let parsed = read_process_selection();
    match evaluate_parsed(parsed, catalog, query_id) {
        CheckOutcome::Active => true,
        CheckOutcome::Inactive => false,
        CheckOutcome::InvalidSelection => {
            let raw = parsed.as_spec().unwrap_or("<unset>");
            let reason = if catalog.contains(query_id) {
                "unknown or malformed selection"
            } else {
                "query id absent from crate catalog"
            };
            abort_invalid(catalog.crate_name, raw, reason)
        }
    }
}

fn abort_invalid(crate_name: &str, raw: &str, reason: &str) -> ! {
    let msg = format!(
        "frob-planted: {reason}: {ENV_VAR}={raw} (crate `{crate_name}`; exit {INVALID_EXIT_CODE})\n"
    );
    let _ = io::stderr().write_all(msg.as_bytes());
    let _ = io::stderr().flush();
    process::exit(INVALID_EXIT_CODE)
}

/// Check whether planted defect `$id` is active in the calling crate (`RC2-43`).
///
/// Expands to the compile-time constant `false` whenever the calling crate is
/// compiled without `--features planted`, ensuring no defect identifier string
/// ever enters a product binary.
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

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: Catalog = Catalog::new(
        "frob-lie",
        &["ad-inverse", "twist-swap", "nc-0464"],
        &[("nc-0454", "ad-inverse"), ("nc-0460", "twist-swap")],
    );

    #[test]
    fn unset_and_empty_are_inactive() {
        assert_eq!(
            evaluate_raw(None, &SAMPLE, "ad-inverse"),
            CheckOutcome::Inactive
        );
        assert_eq!(
            evaluate_raw(Some(""), &SAMPLE, "ad-inverse"),
            CheckOutcome::Inactive
        );
    }

    #[test]
    fn direct_and_alias_selection_match() {
        assert_eq!(
            evaluate_raw(Some("frob-lie/ad-inverse"), &SAMPLE, "ad-inverse"),
            CheckOutcome::Active
        );
        assert_eq!(
            evaluate_raw(Some("frob-lie/nc-0454"), &SAMPLE, "ad-inverse"),
            CheckOutcome::Active
        );
        assert_eq!(
            evaluate_raw(Some("frob-lie/ad-inverse"), &SAMPLE, "nc-0454"),
            CheckOutcome::Active
        );
        assert_eq!(
            evaluate_raw(Some("frob-lie/nc-0454"), &SAMPLE, "twist-swap"),
            CheckOutcome::Inactive
        );
    }

    #[test]
    fn foreign_crate_is_ignored() {
        assert_eq!(
            evaluate_raw(Some("frob-algebra/ka-043"), &SAMPLE, "ad-inverse"),
            CheckOutcome::Inactive
        );
        assert_eq!(
            evaluate_raw(Some("frob-algebra/does-not-exist"), &SAMPLE, "ad-inverse"),
            CheckOutcome::Inactive
        );
    }

    #[test]
    fn unknown_id_and_malformed_selection_are_invalid() {
        assert_eq!(
            evaluate_raw(Some("frob-lie/nc-9999"), &SAMPLE, "ad-inverse"),
            CheckOutcome::InvalidSelection
        );
        assert_eq!(
            evaluate_raw(Some("nc-0464"), &SAMPLE, "nc-0464"),
            CheckOutcome::InvalidSelection
        );
        assert_eq!(
            evaluate_raw(Some("frob-lie/"), &SAMPLE, "nc-0464"),
            CheckOutcome::InvalidSelection
        );
        assert_eq!(
            evaluate_raw(Some("/nc-0464"), &SAMPLE, "nc-0464"),
            CheckOutcome::InvalidSelection
        );
        assert_eq!(
            evaluate_raw(Some("frob-lie/a/b"), &SAMPLE, "nc-0464"),
            CheckOutcome::InvalidSelection
        );
        assert_eq!(
            evaluate_raw(Some("frob-lie/ad-inverse"), &SAMPLE, "unlisted-query"),
            CheckOutcome::InvalidSelection
        );
    }
}
