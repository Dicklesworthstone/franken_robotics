#![deny(unsafe_code)]

//! Exact thesis ceiling calculators (`N00-17`, §2.1–§2.4, §0.7, `GATE-TENFOLD-09`).
//!
//! - [`calc`]: audited, exact-rational implementations of all nine ten-fold thesis ceilings,
//!   restricted mean time (RMT), ordered lever composition, and machine-scale helpers.
//!   Imports strictly `std` and `frob_cert` so the ten-fold replication scorer (`N39a-37`,
//!   `N39b-19`) can compile it with a bare `rustc`. Zero floating point, determinism class D0.
//! - [`report`]: flat phase-ledger loader, wall-clock phase-sum check, canonical JSON report
//!   (`frob.thesis.ceilings.report/1`), and side-by-side `published` vs `measured` comparison.

pub mod calc;
pub mod report;

pub use calc::{
    CODE_ARITHMETIC, CODE_CLAIM_EXCEEDS_CEILING, CODE_COMPOSE_REMOVED_WORK, CODE_DISQUALIFIED,
    CODE_DOMAIN, CODE_UNDECLARED_ESTIMATOR, GeneralBoundResult, Lever, MissionTime, Q, Rmt,
    RmtOutcome, Speedup, ThesisRefusal, check_speed_claim, completion_cap, compose,
    compute_per_decision, cycle_ratio, format_decimal_rounded, format_percent_rounded,
    general_bound, max_trained_fraction, max_trained_fraction_note, paired_gain, pruning_cap,
    q_int, q_ratio, q_ratio_u64, q_u64, referee_coverage, residual_ceiling, restricted_mean,
    restricted_mean_ratio, step_share_ceiling, turn_cap, validate_ratio_estimator,
    world_state_share,
};
pub use report::{
    CEILINGS_REPORT_SCHEMA, CeilingEntry, LEDGER_SCHEMA, LedgerLabel, PhaseEntry, PhaseLedger,
    PhaseRole, ReportError, SideBySideReport, ThesisCeilingsReport, ceilings, ceilings_from_path,
    ceilings_side_by_side,
};
