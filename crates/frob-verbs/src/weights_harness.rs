//! Explicit interim-harness gate for M1 `weights.eval` and `weights.promote` (`VERBS-weights`,
//! `frob-2f3tl`).
//!
//! Per `VERBS-weights`, `weights.eval` and `weights.promote` remain unavailable (`FROB-REF-724`,
//! exit 5, listed absent by `frob capabilities --json`) in ordinary production builds until their
//! owning platform stages (`BD-124`, `BD-267`, `BD-263`, `BD-259`) land in M1+.
//!
//! Tests and the `wsp_gauntlet_and_cert.sh` harness explicitly opt into the interim library and
//! verifier path either via `FROB_WSP_INTERIM_GAUNTLET=interim-v1` (process boundary) or via the
//! thread-local [`with_weights_gauntlet_env_override`] helper (safe under `#![deny(unsafe_code)]`).
//! A misspelled value is refused with `FROB-REF-802` rather than silently accepted.

use std::cell::RefCell;
use std::env;

/// Environment variable selecting the explicit interim gauntlet harness mode.
pub const INTERIM_GAUNTLET_ENV: &str = "FROB_WSP_INTERIM_GAUNTLET";

/// Exact token required to enable the explicit interim gauntlet harness.
pub const INTERIM_GAUNTLET_VALUE: &str = "interim-v1";

/// Harness-only environment variable injecting an immediate abnormal abort (`SIGABRT`, exit 134)
/// at the durable promotion publication boundary (`before-publish` or `after-publish`). Only
/// consulted when [`INTERIM_GAUNTLET_ENV`] is set to [`INTERIM_GAUNTLET_VALUE`].
pub const INTERIM_FAULT_BOUNDARY_ENV: &str = "FROB_WSP_INTERIM_FAULT_BOUNDARY";

/// Resolved execution posture for M1 `weights.eval` / `weights.promote`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WeightsGauntletMode {
    /// Default production posture: unlinked in `handler_table()`, `FROB-REF-724` (exit 5).
    Unavailable,
    /// Explicit development/test interim harness (`interim=true`, constant-false auth flags).
    InterimHarness,
    /// Misspelled or unrecognized value: refused with `FROB-REF-802` (exit 3).
    Invalid(String),
}

/// Harness-only publication-boundary interruption selector (`frob-hcz7d`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterimFaultBoundary {
    None,
    BeforePublish,
    AfterPublish,
    Invalid(String),
}

thread_local! {
    static GAUNTLET_ENV_OVERRIDE: RefCell<Option<Option<String>>> = const { RefCell::new(None) };
    static FAULT_BOUNDARY_OVERRIDE: RefCell<Option<Option<String>>> = const { RefCell::new(None) };
}

/// Run `f` with a thread-local override for [`INTERIM_FAULT_BOUNDARY_ENV`], restoring the
/// previous override even if `f` panics.
pub fn with_weights_fault_boundary_override<T>(
    override_val: Option<Option<&str>>,
    f: impl FnOnce() -> T,
) -> T {
    struct ResetGuard(Option<Option<String>>);
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            FAULT_BOUNDARY_OVERRIDE.with(|cell| {
                *cell.borrow_mut() = self.0.take();
            });
        }
    }
    let mapped = override_val.map(|inner| inner.map(str::to_owned));
    let prev = FAULT_BOUNDARY_OVERRIDE.with(|cell| {
        let old = cell.borrow_mut().take();
        *cell.borrow_mut() = mapped;
        old
    });
    let _guard = ResetGuard(prev);
    f()
}

/// Inspect the active harness-only [`InterimFaultBoundary`] from override or process env.
/// Returns [`InterimFaultBoundary::None`] whenever [`current_weights_gauntlet_mode`] is not
/// [`WeightsGauntletMode::InterimHarness`].
#[must_use]
pub fn current_interim_fault_boundary() -> InterimFaultBoundary {
    if current_weights_gauntlet_mode() != WeightsGauntletMode::InterimHarness {
        return InterimFaultBoundary::None;
    }
    let raw = FAULT_BOUNDARY_OVERRIDE.with(|cell| {
        cell.borrow()
            .clone()
            .unwrap_or_else(|| env::var(INTERIM_FAULT_BOUNDARY_ENV).ok())
    });
    match raw.as_deref() {
        None | Some("") => InterimFaultBoundary::None,
        Some("before-publish") => InterimFaultBoundary::BeforePublish,
        Some("after-publish") => InterimFaultBoundary::AfterPublish,
        Some(other) => InterimFaultBoundary::Invalid(other.to_owned()),
    }
}

/// Run `f` with a thread-local override for [`INTERIM_GAUNTLET_ENV`], restoring the previous
/// override even if `f` panics.
///
/// - `Some(None)` forces the variable to behave as unset (default production `Unavailable`).
/// - `Some(Some(val))` sets the variable to `val` for the duration of `f`.
/// - `None` clears the thread-local override (falls back to the process environment).
pub fn with_weights_gauntlet_env_override<T>(
    override_val: Option<Option<&str>>,
    f: impl FnOnce() -> T,
) -> T {
    struct ResetGuard(Option<Option<String>>);
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            GAUNTLET_ENV_OVERRIDE.with(|cell| {
                *cell.borrow_mut() = self.0.take();
            });
        }
    }
    let mapped = override_val.map(|inner| inner.map(str::to_owned));
    let prev = GAUNTLET_ENV_OVERRIDE.with(|cell| {
        let old = cell.borrow_mut().take();
        *cell.borrow_mut() = mapped;
        old
    });
    let _guard = ResetGuard(prev);
    f()
}

/// Inspect the active [`WeightsGauntletMode`] from the thread-local override or process env.
#[must_use]
pub fn current_weights_gauntlet_mode() -> WeightsGauntletMode {
    let raw = GAUNTLET_ENV_OVERRIDE.with(|cell| {
        cell.borrow()
            .clone()
            .unwrap_or_else(|| env::var(INTERIM_GAUNTLET_ENV).ok())
    });
    match raw.as_deref() {
        None | Some("") => WeightsGauntletMode::Unavailable,
        Some(INTERIM_GAUNTLET_VALUE) => WeightsGauntletMode::InterimHarness,
        Some(other) => WeightsGauntletMode::Invalid(other.to_owned()),
    }
}
