#![deny(unsafe_code)]

//! First-session step record validator (`frob.sessionstep/1`, `N41-18`, §46).
//!
//! Every step of the first implementation session (`step-1` through `step-8`) writes a
//! structured JSON record (`docs/delivery/sessions/first/step-<n>/record.json`, schema
//! `frob.sessionstep/1`) recording commands, exact output digests, resolution receipt hash,
//! closed sibling drift classes (`on-pin`, `stale-lock`, `drift`), and an honest verdict
//! (`pass`, `fail`, or `recorded`).
//!
//! Failing observations (`verdict = "fail"`) are valid records and are preserved verbatim;
//! silent retries without a recorded change (`session-silent-retry`) and unrecorded sibling
//! mutations (`session-sibling-changed`) are refused with `N41-REF` harness reasons.
//!
//! Determinism: D0. Prints nothing (rule L-7). Zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::canon::{self, Canonical};
use frob_core::id::{Blake3, hash_blob};

use crate::e2e::json::{self, JsonValue};
use crate::reasons::HarnessReason;

/// Canonical schema identifier for first-session step records.
pub const SESSION_STEP_SCHEMA: &str = "frob.sessionstep/1";

/// Expected resolution-receipt schema identifier (`BD-001`, `N33a-04`).
pub const STACK_RECEIPT_SCHEMA: &str = "frob.stack-receipt/1";

/// Closed set of sibling drift classes admitted in `frob.stack-receipt/1` and
/// `frob.sessionstep/1` (`BD-001`, `N33a-04`, `N41-18`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DriftClass {
    OnPin,
    StaleLock,
    Drift,
}

impl DriftClass {
    pub const ALL: &'static [Self] = &[Self::OnPin, Self::StaleLock, Self::Drift];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OnPin => "on-pin",
            Self::StaleLock => "stale-lock",
            Self::Drift => "drift",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "on-pin" => Some(Self::OnPin),
            "stale-lock" => Some(Self::StaleLock),
            "drift" => Some(Self::Drift),
            _ => None,
        }
    }
}

impl fmt::Display for DriftClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Closed verdict set for a first-session step record (`N41-18`, §46).
///
/// `Fail` is an honest, first-class valid verdict and must never be rejected or hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SessionVerdict {
    Pass,
    Fail,
    Recorded,
}

impl SessionVerdict {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Recorded => "recorded",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pass" => Some(Self::Pass),
            "fail" => Some(Self::Fail),
            "recorded" => Some(Self::Recorded),
            _ => None,
        }
    }
}

impl fmt::Display for SessionVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Outcome of the step-1 `cargo check` observation (`pass` or `fail`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Pass,
    Fail,
}

impl CheckStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pass" => Some(Self::Pass),
            "fail" => Some(Self::Fail),
            _ => None,
        }
    }
}

/// One recorded command invocation inside a first-session step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCommand {
    pub name: String,
    pub cmdline: String,
    pub exit: i64,
    pub wall_ms: u64,
    pub stdout_digest: String,
    pub stderr_digest: String,
}

/// The three settings Cargo does not inherit from path dependencies (`N41-18`, §33.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepeatedSettings {
    pub patch_crates_io: String,
    pub profile_overrides: String,
    pub cargo_config_env: String,
}

/// Replay result of `BD-001`'s scratch dirty-sibling negative check (`KA-767`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScratchNegativeCheck {
    pub dirty: bool,
    pub drift_class: DriftClass,
    pub sub_reason: String,
    pub tree_hash_changed: bool,
    pub receipt_hash_changed: bool,
}

/// Read-only snapshot of one sibling repository before or after a session step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiblingSnapshot {
    pub fd: String,
    pub rev: String,
    pub tree_hash: Option<String>,
}

/// Step-1 observation block recorded inside `frob.sessionstep/1`.
#[derive(Debug, Clone, PartialEq)]
pub struct Step1Observation {
    pub cargo_check: CheckStatus,
    pub wall_seconds: f64,
    pub packages: u64,
    pub receipt_hash: String,
    pub receipt_regenerates: bool,
    pub differing_fields: Vec<String>,
    pub drift_classes: BTreeMap<String, DriftClass>,
    pub scratch_negative_check: ScratchNegativeCheck,
    pub siblings_before: Vec<SiblingSnapshot>,
    pub siblings_after: Vec<SiblingSnapshot>,
    pub no_local_compile: bool,
    pub within_default_envelope: bool,
}

/// Complete typed `frob.sessionstep/1` record.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionStepRecord {
    pub schema: String,
    pub step: u8,
    pub commit: String,
    pub host: String,
    pub date: String,
    pub toolchain: String,
    pub stack_lock_digest: String,
    pub repeated_settings: Option<RepeatedSettings>,
    pub commands: Vec<SessionCommand>,
    pub observation: Step1Observation,
    pub decides: Vec<String>,
    pub verdict: SessionVerdict,
    pub prior_failed_attempt_change: Option<String>,
}

/// Structured validation finding carrying an exact `N41-REF` harness reason on line 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionValidationError {
    pub reason: HarnessReason,
    pub field: String,
    pub message: String,
}

impl SessionValidationError {
    #[must_use]
    pub fn invalid(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            reason: HarnessReason::SessionRecordInvalid,
            field: field.into(),
            message: message.into(),
        }
    }

    #[must_use]
    pub fn sibling_changed(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            reason: HarnessReason::SessionSiblingChanged,
            field: field.into(),
            message: message.into(),
        }
    }

    #[must_use]
    pub fn silent_retry(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            reason: HarnessReason::SessionSilentRetry,
            field: field.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for SessionValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}",
            self.reason
                .format_failure_line(&format!("field={}: {}", self.field, self.message))
        )
    }
}

impl std::error::Error for SessionValidationError {}

fn is_lower_hex_len(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn require_obj<'a>(
    v: &'a JsonValue,
    field: &str,
) -> Result<&'a [(String, JsonValue)], SessionValidationError> {
    v.as_object()
        .ok_or_else(|| SessionValidationError::invalid(field, "expected JSON object"))
}

fn require_str<'a>(
    v: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a str, SessionValidationError> {
    let val = v
        .get(key)
        .ok_or_else(|| SessionValidationError::invalid(path, "missing required string field"))?;
    let s = val
        .as_str()
        .ok_or_else(|| SessionValidationError::invalid(path, "expected string"))?;
    if s.trim().is_empty() {
        return Err(SessionValidationError::invalid(
            path,
            "string must not be empty",
        ));
    }
    Ok(s)
}

fn require_bool(v: &JsonValue, key: &str, path: &str) -> Result<bool, SessionValidationError> {
    v.get(key)
        .and_then(JsonValue::as_bool)
        .ok_or_else(|| SessionValidationError::invalid(path, "missing required boolean field"))
}

fn require_i64(v: &JsonValue, key: &str, path: &str) -> Result<i64, SessionValidationError> {
    v.get(key)
        .and_then(JsonValue::as_i64)
        .ok_or_else(|| SessionValidationError::invalid(path, "missing required integer field"))
}

fn require_u64(v: &JsonValue, key: &str, path: &str) -> Result<u64, SessionValidationError> {
    v.get(key).and_then(JsonValue::as_u64).ok_or_else(|| {
        SessionValidationError::invalid(path, "missing required non-negative integer")
    })
}

fn require_nonneg_f64(v: &JsonValue, key: &str, path: &str) -> Result<f64, SessionValidationError> {
    let raw = v
        .get(key)
        .ok_or_else(|| SessionValidationError::invalid(path, "missing required number field"))?;
    let num = match raw {
        JsonValue::Number(s) => s
            .parse::<f64>()
            .map_err(|_| SessionValidationError::invalid(path, format!("invalid number `{s}`")))?,
        _ => {
            return Err(SessionValidationError::invalid(
                path,
                "expected JSON number",
            ));
        }
    };
    if !num.is_finite() || num < 0.0 {
        return Err(SessionValidationError::invalid(
            path,
            "must be finite and non-negative",
        ));
    }
    Ok(num)
}

fn require_blake3_hex(
    v: &JsonValue,
    key: &str,
    path: &str,
) -> Result<String, SessionValidationError> {
    let s = require_str(v, key, path)?;
    Blake3::from_hex(s).map_err(|_| {
        SessionValidationError::invalid(path, format!("invalid 64-hex BLAKE3 digest `{s}`"))
    })?;
    Ok(s.to_owned())
}

fn parse_sibling_snapshots(
    v: &JsonValue,
    key: &str,
    base_path: &str,
) -> Result<Vec<SiblingSnapshot>, SessionValidationError> {
    let arr = v
        .get(key)
        .and_then(JsonValue::as_array)
        .ok_or_else(|| SessionValidationError::invalid(base_path, "missing required array"))?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let p = format!("{base_path}[{idx}]");
        let _ = require_obj(item, &p)?;
        let fd = require_str(item, "fd", &format!("{p}.fd"))?.to_owned();
        let rev = require_str(item, "rev", &format!("{p}.rev"))?;
        if !is_lower_hex_len(rev, 40) {
            return Err(SessionValidationError::invalid(
                format!("{p}.rev"),
                format!("expected 40-hex commit SHA, got `{rev}`"),
            ));
        }
        let tree_hash = match item.get("tree_hash") {
            None | Some(JsonValue::Null) => None,
            Some(JsonValue::String(s)) => {
                Blake3::from_hex(s).map_err(|_| {
                    SessionValidationError::invalid(
                        format!("{p}.tree_hash"),
                        format!("expected 64-hex BLAKE3 tree hash, got `{s}`"),
                    )
                })?;
                Some(s.clone())
            }
            Some(_) => {
                return Err(SessionValidationError::invalid(
                    format!("{p}.tree_hash"),
                    "expected string or null",
                ));
            }
        };
        out.push(SiblingSnapshot {
            fd,
            rev: rev.to_owned(),
            tree_hash,
        });
    }
    Ok(out)
}

/// Strictly parse and validate a `frob.sessionstep/1` JSON document in memory.
pub fn parse_and_validate_bytes(bytes: &[u8]) -> Result<SessionStepRecord, SessionValidationError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|e| SessionValidationError::invalid("record", format!("invalid UTF-8: {e}")))?;
    let root = json::parse_strict(text)
        .map_err(|e| SessionValidationError::invalid("record", format!("invalid JSON: {e}")))?;
    let _ = require_obj(&root, "record")?;

    let schema = require_str(&root, "schema", "schema")?;
    if schema != SESSION_STEP_SCHEMA {
        return Err(SessionValidationError::invalid(
            "schema",
            format!("expected `{SESSION_STEP_SCHEMA}`, got `{schema}`"),
        ));
    }

    let step_u64 = require_u64(&root, "step", "step")?;
    if !(1..=8).contains(&step_u64) {
        return Err(SessionValidationError::invalid(
            "step",
            format!("step must be in 1..=8, got {step_u64}"),
        ));
    }
    let step = step_u64 as u8;

    let commit = require_str(&root, "commit", "commit")?;
    if !is_lower_hex_len(commit, 40) {
        return Err(SessionValidationError::invalid(
            "commit",
            format!("expected 40-hex git commit SHA, got `{commit}`"),
        ));
    }
    let host = require_str(&root, "host", "host")?.to_owned();
    let date = require_str(&root, "date", "date")?.to_owned();
    let toolchain = require_str(&root, "toolchain", "toolchain")?.to_owned();
    let stack_lock_digest = require_blake3_hex(&root, "stack_lock_digest", "stack_lock_digest")?;

    let repeated_settings = match root.get("repeated_settings") {
        Some(rs_val) if !matches!(rs_val, JsonValue::Null) => {
            let _ = require_obj(rs_val, "repeated_settings")?;
            Some(RepeatedSettings {
                patch_crates_io: require_str(
                    rs_val,
                    "patch_crates_io",
                    "repeated_settings.patch_crates_io",
                )?
                .to_owned(),
                profile_overrides: require_str(
                    rs_val,
                    "profile_overrides",
                    "repeated_settings.profile_overrides",
                )?
                .to_owned(),
                cargo_config_env: require_str(
                    rs_val,
                    "cargo_config_env",
                    "repeated_settings.cargo_config_env",
                )?
                .to_owned(),
            })
        }
        _ => None,
    };
    if step == 1 && repeated_settings.is_none() {
        return Err(SessionValidationError::invalid(
            "repeated_settings",
            "step 1 requires all three repeated settings (`patch_crates_io`, `profile_overrides`, `cargo_config_env`)",
        ));
    }

    let cmds_arr = root
        .get("commands")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| {
            SessionValidationError::invalid("commands", "missing required commands array")
        })?;
    if cmds_arr.is_empty() {
        return Err(SessionValidationError::invalid(
            "commands",
            "commands array must contain at least one executed command",
        ));
    }
    let mut commands = Vec::with_capacity(cmds_arr.len());
    for (idx, cval) in cmds_arr.iter().enumerate() {
        let p = format!("commands[{idx}]");
        let _ = require_obj(cval, &p)?;
        let name = require_str(cval, "name", &format!("{p}.name"))?.to_owned();
        let cmdline = require_str(cval, "cmdline", &format!("{p}.cmdline"))?.to_owned();
        let exit = require_i64(cval, "exit", &format!("{p}.exit"))?;
        let wall_ms = require_u64(cval, "wall_ms", &format!("{p}.wall_ms"))?;
        let stdout_digest =
            require_blake3_hex(cval, "stdout_digest", &format!("{p}.stdout_digest"))?;
        let stderr_digest =
            require_blake3_hex(cval, "stderr_digest", &format!("{p}.stderr_digest"))?;
        commands.push(SessionCommand {
            name,
            cmdline,
            exit,
            wall_ms,
            stdout_digest,
            stderr_digest,
        });
    }

    let obs_val = root.get("observation").ok_or_else(|| {
        SessionValidationError::invalid("observation", "missing observation object")
    })?;
    let _ = require_obj(obs_val, "observation")?;

    let cc_raw = require_str(obs_val, "cargo_check", "observation.cargo_check")?;
    let cargo_check = CheckStatus::parse(cc_raw).ok_or_else(|| {
        SessionValidationError::invalid(
            "observation.cargo_check",
            format!("expected `pass` or `fail`, got `{cc_raw}`"),
        )
    })?;
    let wall_seconds = require_nonneg_f64(obs_val, "wall_seconds", "observation.wall_seconds")?;
    let packages = require_u64(obs_val, "packages", "observation.packages")?;
    let receipt_hash = require_blake3_hex(obs_val, "receipt_hash", "observation.receipt_hash")?;
    let receipt_regenerates = require_bool(
        obs_val,
        "receipt_regenerates",
        "observation.receipt_regenerates",
    )?;
    let differing_fields = match obs_val.get("differing_fields") {
        None | Some(JsonValue::Null) => Vec::new(),
        Some(JsonValue::Array(arr)) => {
            let mut df = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                let s = item.as_str().ok_or_else(|| {
                    SessionValidationError::invalid(
                        format!("observation.differing_fields[{i}]"),
                        "expected string",
                    )
                })?;
                df.push(s.to_owned());
            }
            df
        }
        Some(_) => {
            return Err(SessionValidationError::invalid(
                "observation.differing_fields",
                "expected array of strings",
            ));
        }
    };

    let dc_val = obs_val.get("drift_classes").ok_or_else(|| {
        SessionValidationError::invalid(
            "observation.drift_classes",
            "missing required drift_classes map",
        )
    })?;
    let dc_pairs = require_obj(dc_val, "observation.drift_classes")?;
    if dc_pairs.is_empty() {
        return Err(SessionValidationError::invalid(
            "observation.drift_classes",
            "drift_classes must list at least one sibling",
        ));
    }
    let mut drift_classes = BTreeMap::new();
    for (fd, val) in dc_pairs {
        let raw = val.as_str().ok_or_else(|| {
            SessionValidationError::invalid(
                format!("observation.drift_classes.{fd}"),
                "expected drift class string",
            )
        })?;
        let parsed = DriftClass::parse(raw).ok_or_else(|| {
            SessionValidationError::invalid(
                format!("observation.drift_classes.{fd}"),
                format!(
                    "invalid drift class `{raw}` (admitted closed set: on-pin, stale-lock, drift)"
                ),
            )
        })?;
        drift_classes.insert(fd.clone(), parsed);
    }

    let snc_val = obs_val.get("scratch_negative_check").ok_or_else(|| {
        SessionValidationError::invalid(
            "observation.scratch_negative_check",
            "missing required scratch_negative_check object",
        )
    })?;
    let _ = require_obj(snc_val, "observation.scratch_negative_check")?;
    let snc_dirty = require_bool(snc_val, "dirty", "observation.scratch_negative_check.dirty")?;
    let snc_class_raw = require_str(
        snc_val,
        "drift_class",
        "observation.scratch_negative_check.drift_class",
    )?;
    let snc_class = DriftClass::parse(snc_class_raw).ok_or_else(|| {
        SessionValidationError::invalid(
            "observation.scratch_negative_check.drift_class",
            format!("invalid drift class `{snc_class_raw}`"),
        )
    })?;
    let snc_sub_reason = require_str(
        snc_val,
        "sub_reason",
        "observation.scratch_negative_check.sub_reason",
    )?
    .to_owned();
    let snc_tree_changed = require_bool(
        snc_val,
        "tree_hash_changed",
        "observation.scratch_negative_check.tree_hash_changed",
    )?;
    let snc_receipt_changed = require_bool(
        snc_val,
        "receipt_hash_changed",
        "observation.scratch_negative_check.receipt_hash_changed",
    )?;
    if step == 1
        && (!snc_dirty
            || snc_class != DriftClass::Drift
            || snc_sub_reason != "dirty"
            || !snc_tree_changed
            || !snc_receipt_changed)
    {
        return Err(SessionValidationError::invalid(
            "observation.scratch_negative_check",
            "step-1 scratch negative check must observe dirty=true, drift_class=drift, sub_reason=dirty, tree_hash_changed=true, receipt_hash_changed=true",
        ));
    }

    let siblings_before =
        parse_sibling_snapshots(obs_val, "siblings_before", "observation.siblings_before")?;
    let siblings_after =
        parse_sibling_snapshots(obs_val, "siblings_after", "observation.siblings_after")?;
    verify_siblings_unchanged(&siblings_before, &siblings_after)?;

    let no_local_compile =
        require_bool(obs_val, "no_local_compile", "observation.no_local_compile")?;
    let within_default_envelope = require_bool(
        obs_val,
        "within_default_envelope",
        "observation.within_default_envelope",
    )?;

    let decides_arr = root
        .get("decides")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| {
            SessionValidationError::invalid("decides", "missing required decides array")
        })?;
    if decides_arr.is_empty() {
        return Err(SessionValidationError::invalid(
            "decides",
            "decides array must not be empty",
        ));
    }
    let mut decides = Vec::with_capacity(decides_arr.len());
    for (idx, dv) in decides_arr.iter().enumerate() {
        let s = dv.as_str().ok_or_else(|| {
            SessionValidationError::invalid(format!("decides[{idx}]"), "expected string")
        })?;
        if s.trim().is_empty() {
            return Err(SessionValidationError::invalid(
                format!("decides[{idx}]"),
                "entry must not be empty",
            ));
        }
        decides.push(s.to_owned());
    }

    let verdict_raw = require_str(&root, "verdict", "verdict")?;
    let verdict = SessionVerdict::parse(verdict_raw).ok_or_else(|| {
        SessionValidationError::invalid(
            "verdict",
            format!("expected `pass`, `fail`, or `recorded`, got `{verdict_raw}`"),
        )
    })?;

    let prior_failed_attempt_change = match root.get("prior_failed_attempt_change") {
        None | Some(JsonValue::Null) => None,
        Some(JsonValue::String(s)) if !s.trim().is_empty() => Some(s.clone()),
        Some(_) => {
            return Err(SessionValidationError::invalid(
                "prior_failed_attempt_change",
                "expected non-empty string or null",
            ));
        }
    };

    Ok(SessionStepRecord {
        schema: schema.to_owned(),
        step,
        commit: commit.to_owned(),
        host,
        date,
        toolchain,
        stack_lock_digest,
        repeated_settings,
        commands,
        observation: Step1Observation {
            cargo_check,
            wall_seconds,
            packages,
            receipt_hash,
            receipt_regenerates,
            differing_fields,
            drift_classes,
            scratch_negative_check: ScratchNegativeCheck {
                dirty: snc_dirty,
                drift_class: snc_class,
                sub_reason: snc_sub_reason,
                tree_hash_changed: snc_tree_changed,
                receipt_hash_changed: snc_receipt_changed,
            },
            siblings_before,
            siblings_after,
            no_local_compile,
            within_default_envelope,
        },
        decides,
        verdict,
        prior_failed_attempt_change,
    })
}

/// Verify that no sibling repository's head commit or tree hash changed during a session step.
pub fn verify_siblings_unchanged(
    before: &[SiblingSnapshot],
    after: &[SiblingSnapshot],
) -> Result<(), SessionValidationError> {
    if before.len() != after.len() {
        return Err(SessionValidationError::sibling_changed(
            "observation.siblings_after",
            format!(
                "sibling snapshot count changed ({} before vs {} after)",
                before.len(),
                after.len()
            ),
        ));
    }
    let mut before_map: BTreeMap<&str, (&str, Option<&str>)> = BTreeMap::new();
    for s in before {
        if before_map
            .insert(s.fd.as_str(), (s.rev.as_str(), s.tree_hash.as_deref()))
            .is_some()
        {
            return Err(SessionValidationError::invalid(
                format!("observation.siblings_before.{}", s.fd),
                format!("duplicate sibling entry `{}` in pre-step snapshot", s.fd),
            ));
        }
    }
    let mut seen_after: BTreeSet<&str> = BTreeSet::new();
    for a in after {
        if !seen_after.insert(a.fd.as_str()) {
            return Err(SessionValidationError::invalid(
                format!("observation.siblings_after.{}", a.fd),
                format!("duplicate sibling entry `{}` in post-step snapshot", a.fd),
            ));
        }
        match before_map.get(a.fd.as_str()) {
            None => {
                return Err(SessionValidationError::sibling_changed(
                    format!("observation.siblings_after.{}", a.fd),
                    format!("sibling `{}` absent from pre-step snapshot", a.fd),
                ));
            }
            Some(&(b_rev, b_tree)) => {
                if b_rev != a.rev.as_str() || b_tree != a.tree_hash.as_deref() {
                    return Err(SessionValidationError::sibling_changed(
                        format!("observation.siblings_after.{}", a.fd),
                        format!(
                            "sibling `{}` changed during step (rev {} -> {}, tree_hash {:?} -> {:?})",
                            a.fd, b_rev, a.rev, b_tree, a.tree_hash
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Verify that a passing record following a prior failed attempt states what changed (`session-silent-retry`).
pub fn verify_no_silent_retry(
    prior_verdicts: &[SessionVerdict],
    current: &SessionStepRecord,
) -> Result<(), SessionValidationError> {
    if current.verdict == SessionVerdict::Pass
        && prior_verdicts.contains(&SessionVerdict::Fail)
        && current.prior_failed_attempt_change.is_none()
    {
        return Err(SessionValidationError::silent_retry(
            "prior_failed_attempt_change",
            "pass verdict after a prior failed attempt requires a recorded change description",
        ));
    }
    Ok(())
}

/// Recompute the BLAKE3 hash of `<repo_root>/receipts/<receipt_hash>.json`, verify that it matches
/// `record.observation.receipt_hash` byte-for-byte, verify the receipt parses cleanly under
/// `frob.stack-receipt/1`, and confirm every sibling drift class inside the receipt belongs to the
/// closed set `{"on-pin", "stale-lock", "drift"}` and matches `record.observation.drift_classes`.
pub fn validate_against_repo(
    record: &SessionStepRecord,
    repo_root: &Path,
) -> Result<(), SessionValidationError> {
    let receipt_path = repo_root
        .join("receipts")
        .join(format!("{}.json", record.observation.receipt_hash));
    let receipt_bytes = fs::read(&receipt_path).map_err(|e| {
        SessionValidationError::invalid(
            "observation.receipt_hash",
            format!("cannot read receipt {}: {e}", receipt_path.display()),
        )
    })?;
    let recomputed = hash_blob(&receipt_bytes).to_hex();
    if recomputed != record.observation.receipt_hash {
        return Err(SessionValidationError::invalid(
            "observation.receipt_hash",
            format!(
                "receipt BLAKE3 mismatch: recorded={} recomputed={recomputed}",
                record.observation.receipt_hash
            ),
        ));
    }

    let receipt_text = std::str::from_utf8(&receipt_bytes).map_err(|e| {
        SessionValidationError::invalid(
            "observation.receipt_hash",
            format!("receipt is not UTF-8: {e}"),
        )
    })?;
    let receipt_json = json::parse_strict(receipt_text).map_err(|e| {
        SessionValidationError::invalid(
            "observation.receipt_hash",
            format!("receipt is not strict JSON: {e}"),
        )
    })?;
    if receipt_json.get("schema").and_then(JsonValue::as_str) != Some(STACK_RECEIPT_SCHEMA) {
        return Err(SessionValidationError::invalid(
            "observation.receipt_hash",
            "referenced receipt does not declare schema `frob.stack-receipt/1`",
        ));
    }
    let siblings = receipt_json
        .get("siblings")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| {
            SessionValidationError::invalid(
                "observation.receipt_hash",
                "referenced receipt lacks `siblings` array",
            )
        })?;
    let mut receipt_drift: BTreeMap<&str, DriftClass> = BTreeMap::new();
    for (idx, sib) in siblings.iter().enumerate() {
        let fd = sib.get("fd").and_then(JsonValue::as_str).ok_or_else(|| {
            SessionValidationError::invalid(
                format!("receipt.siblings[{idx}].fd"),
                "missing sibling fd",
            )
        })?;
        let cls_raw = sib
            .get("own_lock")
            .and_then(|ol| ol.get("class"))
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                SessionValidationError::invalid(
                    format!("receipt.siblings[{idx}].own_lock.class"),
                    "missing drift class in receipt",
                )
            })?;
        let cls = DriftClass::parse(cls_raw).ok_or_else(|| {
            SessionValidationError::invalid(
                format!("receipt.siblings[{idx}].own_lock.class"),
                format!("invalid drift class `{cls_raw}` in receipt"),
            )
        })?;
        if receipt_drift.insert(fd, cls).is_some() {
            return Err(SessionValidationError::invalid(
                format!("receipt.siblings[{idx}].fd"),
                format!("duplicate sibling `{fd}` in referenced receipt"),
            ));
        }
        match record.observation.drift_classes.get(fd) {
            None => {
                return Err(SessionValidationError::invalid(
                    format!("observation.drift_classes.{fd}"),
                    format!(
                        "receipt sibling `{fd}` (class `{cls}`) is missing from record observation.drift_classes"
                    ),
                ));
            }
            Some(&recorded_cls) if recorded_cls != cls => {
                return Err(SessionValidationError::invalid(
                    format!("observation.drift_classes.{fd}"),
                    format!(
                        "drift class mismatch for `{fd}`: record has `{recorded_cls}` but receipt has `{cls}`"
                    ),
                ));
            }
            Some(_) => {}
        }
    }
    for fd in record.observation.drift_classes.keys() {
        if !receipt_drift.contains_key(fd.as_str()) {
            return Err(SessionValidationError::invalid(
                format!("observation.drift_classes.{fd}"),
                format!("record lists sibling `{fd}` that is absent from referenced receipt"),
            ));
        }
    }
    Ok(())
}

/// Load, strictly parse, and validate a `frob.sessionstep/1` record file (and optionally check
/// its referenced receipt bytes against `repo_root`).
pub fn load_and_validate_file(
    path: &Path,
    repo_root: Option<&Path>,
) -> Result<SessionStepRecord, SessionValidationError> {
    let bytes = fs::read(path).map_err(|e| {
        SessionValidationError::invalid("file", format!("failed reading {}: {e}", path.display()))
    })?;
    let record = parse_and_validate_bytes(&bytes)?;
    if let Some(root) = repo_root {
        validate_against_repo(&record, root)?;
    }
    Ok(record)
}

impl Canonical for SessionStepRecord {
    fn write(&self, w: canon::Value<'_>) -> Result<(), canon::CanonError> {
        w.object(|o| {
            o.array("commands", |a| {
                for cmd in &self.commands {
                    a.push_object(|co| {
                        co.str("cmdline", &cmd.cmdline)?;
                        co.int53("exit", cmd.exit)?;
                        co.str("name", &cmd.name)?;
                        co.str("stderr_digest", &cmd.stderr_digest)?;
                        co.str("stdout_digest", &cmd.stdout_digest)?;
                        let wall_ms_i64 = i64::try_from(cmd.wall_ms)
                            .map_err(|_| canon::CanonError::Int53OutOfRange { value: i64::MAX })?;
                        co.int53("wall_ms", wall_ms_i64)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("commit", &self.commit)?;
            o.str("date", &self.date)?;
            o.array("decides", |a| {
                for d in &self.decides {
                    a.push_str(d);
                }
                Ok(())
            })?;
            o.str("host", &self.host)?;
            o.object("observation", |ob| {
                ob.str("cargo_check", self.observation.cargo_check.as_str())?;
                ob.array("differing_fields", |a| {
                    for df in &self.observation.differing_fields {
                        a.push_str(df);
                    }
                    Ok(())
                })?;
                ob.object("drift_classes", |dc| {
                    for (fd, cls) in &self.observation.drift_classes {
                        dc.str(fd, cls.as_str())?;
                    }
                    Ok(())
                })?;
                ob.bool("no_local_compile", self.observation.no_local_compile)?;
                let packages_i64 = i64::try_from(self.observation.packages)
                    .map_err(|_| canon::CanonError::Int53OutOfRange { value: i64::MAX })?;
                ob.int53("packages", packages_i64)?;
                ob.str("receipt_hash", &self.observation.receipt_hash)?;
                ob.bool("receipt_regenerates", self.observation.receipt_regenerates)?;
                ob.object("scratch_negative_check", |sc| {
                    sc.bool("dirty", self.observation.scratch_negative_check.dirty)?;
                    sc.str(
                        "drift_class",
                        self.observation.scratch_negative_check.drift_class.as_str(),
                    )?;
                    sc.bool(
                        "receipt_hash_changed",
                        self.observation.scratch_negative_check.receipt_hash_changed,
                    )?;
                    sc.str(
                        "sub_reason",
                        &self.observation.scratch_negative_check.sub_reason,
                    )?;
                    sc.bool(
                        "tree_hash_changed",
                        self.observation.scratch_negative_check.tree_hash_changed,
                    )?;
                    Ok(())
                })?;
                ob.array("siblings_after", |a| {
                    for s in &self.observation.siblings_after {
                        a.push_object(|so| {
                            so.str("fd", &s.fd)?;
                            so.str("rev", &s.rev)?;
                            match &s.tree_hash {
                                Some(h) => so.str("tree_hash", h)?,
                                None => so.null("tree_hash")?,
                            }
                            Ok(())
                        })?;
                    }
                    Ok(())
                })?;
                ob.array("siblings_before", |a| {
                    for s in &self.observation.siblings_before {
                        a.push_object(|so| {
                            so.str("fd", &s.fd)?;
                            so.str("rev", &s.rev)?;
                            match &s.tree_hash {
                                Some(h) => so.str("tree_hash", h)?,
                                None => so.null("tree_hash")?,
                            }
                            Ok(())
                        })?;
                    }
                    Ok(())
                })?;
                ob.f64_shortest("wall_seconds", self.observation.wall_seconds)?;
                ob.bool(
                    "within_default_envelope",
                    self.observation.within_default_envelope,
                )?;
                Ok(())
            })?;
            if let Some(ref change) = self.prior_failed_attempt_change {
                o.str("prior_failed_attempt_change", change)?;
            }
            if let Some(ref rs) = self.repeated_settings {
                o.object("repeated_settings", |ro| {
                    ro.str("cargo_config_env", &rs.cargo_config_env)?;
                    ro.str("patch_crates_io", &rs.patch_crates_io)?;
                    ro.str("profile_overrides", &rs.profile_overrides)?;
                    Ok(())
                })?;
            }
            o.str("schema", &self.schema)?;
            o.str("stack_lock_digest", &self.stack_lock_digest)?;
            o.int53("step", i64::from(self.step))?;
            o.str("toolchain", &self.toolchain)?;
            o.str("verdict", self.verdict.as_str())?;
            Ok(())
        })
    }
}

/// Serialize a validated [`SessionStepRecord`] into canonical D0 JSON.
pub fn to_canonical_json(record: &SessionStepRecord) -> Result<String, canon::CanonError> {
    canon::to_canonical(record).map(|b| b.as_str().to_owned())
}
