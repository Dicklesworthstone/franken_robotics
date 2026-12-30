//! Step 2 of the first session: FrankenSim consumed once by path from outside its tree (`N41-19`).
//!
//! A value the run could not take is `null`, which only a record with the verdict `fail` may hold, so
//! a failing step keeps every observation it did make. The build figures are not copied by hand: they
//! must equal the ones in the `INT-FSIM-01` admission record that the step record cites by hash.

use std::fs;
use std::path::Path;

use frob_core::canon;
use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Table, Value};

use super::{
    SessionStepRecord, SessionValidationError, SessionVerdict, SiblingSnapshot, is_lower_hex_len,
    parse_sibling_snapshots, require_blake3_hex, require_bool, require_nonneg_f64, require_str,
    require_u64, verify_siblings_unchanged, write_sibling_snapshots,
};
use crate::e2e::json::{self, JsonValue};

/// The oracle fixture that FrankenSim's own tree produced (`BD-007`).
pub const G1_FIXTURE_REL: &str = "tests/fixtures/oracle/fsim/g1_fd_digest.toml";
/// Where the admission records of `INT-FSIM-01` live, each named by its BLAKE3 digest.
pub const ADMISSION_DIR: &str = "receipts/admissions/INT-FSIM-01";
/// Two seconds at 1/480 s.
pub const ROLLOUT_STEPS: u64 = 960;
/// The machine envelope of one run.
pub const ENVELOPE_SECONDS: f64 = 3600.0;
pub const ENVELOPE_GIB: f64 = 16.0;

const GIB: f64 = (1_u64 << 30) as f64;

/// Step-2 observation block recorded inside `frob.sessionstep/1`.
#[derive(Debug, Clone, PartialEq)]
pub struct Step2Observation {
    pub digest_frankensim: Option<String>,
    pub digest_here: Option<String>,
    pub digests_equal: bool,
    /// Link index and quantity of the first intermediate that differs, when the digests do.
    pub first_difference: Option<String>,
    pub perturbed_digest_differs: Option<bool>,
    pub cold_check_seconds: Option<f64>,
    pub warm_check_seconds: Option<f64>,
    /// Peak resident memory of the whole cargo process tree.
    pub peak_memory_gib: Option<f64>,
    /// Peak resident memory of the largest single process.
    pub peak_process_gib: Option<f64>,
    pub packages: Option<u64>,
    pub fail_closed_without_setting: Option<bool>,
    pub rollout_digest: Option<String>,
    pub rollout_steps: Option<u64>,
    pub rollout_repeat_equal: Option<bool>,
    pub rollout_digest_frankensim: Option<String>,
    pub rollout_matches_frankensim: bool,
    /// BLAKE3 digest of the admission record this run produced.
    pub admission_record: Option<String>,
    pub siblings_before: Vec<SiblingSnapshot>,
    pub siblings_after: Vec<SiblingSnapshot>,
}

fn invalid(key: &str, message: impl Into<String>) -> SessionValidationError {
    SessionValidationError::invalid(format!("observation.{key}"), message)
}

/// A key that must be there and may be `null`.
fn nullable<T>(
    obs: &JsonValue,
    key: &str,
    read: impl Fn(&JsonValue, &str, &str) -> Result<T, SessionValidationError>,
) -> Result<Option<T>, SessionValidationError> {
    match obs.get(key) {
        None => Err(invalid(key, "missing; a value that was not taken is null")),
        Some(JsonValue::Null) => Ok(None),
        Some(_) => read(obs, key, &format!("observation.{key}")).map(Some),
    }
}

fn words(obs: &JsonValue, key: &str, path: &str) -> Result<String, SessionValidationError> {
    require_str(obs, key, path).map(str::to_owned)
}

/// Whether two digests are both there and the same; the recorded flag must say exactly that.
fn equality(
    obs: &JsonValue,
    flag: &str,
    a: Option<&str>,
    b: Option<&str>,
) -> Result<bool, SessionValidationError> {
    let said = require_bool(obs, flag, &format!("observation.{flag}"))?;
    let (Some(a), Some(b)) = (a, b) else {
        return if said {
            Err(invalid(flag, "true needs both digests"))
        } else {
            Ok(false)
        };
    };
    if said == (a == b) {
        Ok(said)
    } else {
        Err(invalid(
            flag,
            format!("{said}, but the digests are {a} and {b}"),
        ))
    }
}

impl Step2Observation {
    pub(super) fn parse(
        obs: &JsonValue,
        verdict: SessionVerdict,
    ) -> Result<Self, SessionValidationError> {
        let digest = |key| nullable(obs, key, require_blake3_hex);
        let flag = |key| nullable(obs, key, require_bool);
        let figure = |key| nullable(obs, key, require_nonneg_f64);
        let (digest_frankensim, digest_here) =
            (digest("digest_frankensim")?, digest("digest_here")?);
        let rollout_digest = digest("rollout_digest")?;
        let rollout_digest_frankensim = digest("rollout_digest_frankensim")?;
        let out = Self {
            digests_equal: equality(
                obs,
                "digests_equal",
                digest_frankensim.as_deref(),
                digest_here.as_deref(),
            )?,
            rollout_matches_frankensim: equality(
                obs,
                "rollout_matches_frankensim",
                rollout_digest_frankensim.as_deref(),
                rollout_digest.as_deref(),
            )?,
            first_difference: nullable(obs, "first_difference", words)?,
            perturbed_digest_differs: flag("perturbed_digest_differs")?,
            cold_check_seconds: figure("cold_check_seconds")?,
            warm_check_seconds: figure("warm_check_seconds")?,
            peak_memory_gib: figure("peak_memory_gib")?,
            peak_process_gib: figure("peak_process_gib")?,
            packages: nullable(obs, "packages", require_u64)?,
            fail_closed_without_setting: flag("fail_closed_without_setting")?,
            rollout_steps: nullable(obs, "rollout_steps", require_u64)?,
            rollout_repeat_equal: flag("rollout_repeat_equal")?,
            admission_record: digest("admission_record")?,
            siblings_before: parse_sibling_snapshots(
                obs,
                "siblings_before",
                "observation.siblings_before",
            )?,
            siblings_after: parse_sibling_snapshots(
                obs,
                "siblings_after",
                "observation.siblings_after",
            )?,
            digest_frankensim,
            digest_here,
            rollout_digest,
            rollout_digest_frankensim,
        };
        verify_siblings_unchanged(&out.siblings_before, &out.siblings_after)?;
        let both = out.digest_frankensim.is_some() && out.digest_here.is_some();
        if both && !out.digests_equal && out.first_difference.is_none() {
            let message = "the digests differ, so the first differing intermediate is recorded";
            return Err(invalid("first_difference", message));
        }
        if verdict == SessionVerdict::Pass
            && let Some(key) = out.first_failing()
        {
            return Err(invalid(key, "the verdict is pass, and this does not hold"));
        }
        Ok(out)
    }

    /// The first observation that keeps the step from passing. The comparison of the rollout with
    /// FrankenSim's own is recorded either way and is not one of them.
    #[must_use]
    pub fn first_failing(&self) -> Option<&'static str> {
        let within = |value: Option<f64>, limit| value.is_some_and(|v| v <= limit);
        let holds = [
            ("digests_equal", self.digests_equal),
            (
                "perturbed_digest_differs",
                self.perturbed_digest_differs == Some(true),
            ),
            (
                "cold_check_seconds",
                within(self.cold_check_seconds, ENVELOPE_SECONDS),
            ),
            (
                "warm_check_seconds",
                within(self.warm_check_seconds, ENVELOPE_SECONDS),
            ),
            (
                "peak_memory_gib",
                within(self.peak_memory_gib, ENVELOPE_GIB),
            ),
            ("peak_process_gib", self.peak_process_gib.is_some()),
            ("packages", self.packages.is_some()),
            (
                "fail_closed_without_setting",
                self.fail_closed_without_setting == Some(true),
            ),
            ("rollout_digest", self.rollout_digest.is_some()),
            ("rollout_steps", self.rollout_steps == Some(ROLLOUT_STEPS)),
            (
                "rollout_repeat_equal",
                self.rollout_repeat_equal == Some(true),
            ),
            (
                "rollout_digest_frankensim",
                self.rollout_digest_frankensim.is_some(),
            ),
            ("admission_record", self.admission_record.is_some()),
        ];
        holds.iter().find(|(_, ok)| !ok).map(|(key, _)| *key)
    }

    /// Compare the record with the oracle fixture and with the admission record it cites.
    pub(super) fn validate_against_repo(
        &self,
        record: &SessionStepRecord,
        root: &Path,
    ) -> Result<(), SessionValidationError> {
        let fixture = read(root, G1_FIXTURE_REL, "digest_frankensim")?;
        let fixture = toml::parse(&fixture)
            .map_err(|e| invalid("digest_frankensim", format!("{G1_FIXTURE_REL}: {e}")))?;
        for (key, name, recorded) in [
            ("digest_frankensim", "fd_digest", &self.digest_frankensim),
            (
                "rollout_digest_frankensim",
                "rollout_2s_digest",
                &self.rollout_digest_frankensim,
            ),
        ] {
            let owned = payload_str(&fixture, name);
            if recorded.is_some() && recorded.as_deref() != owned {
                let message = format!("not the `{name}` of {G1_FIXTURE_REL}: {owned:?}");
                return Err(invalid(key, message));
            }
        }

        let Some(hash) = &self.admission_record else {
            return Ok(());
        };
        let rel = format!("{ADMISSION_DIR}/{hash}.json");
        let bytes = read(root, &rel, "admission_record")?;
        let actual = hash_blob(&bytes).to_hex();
        if actual != *hash {
            let message = format!("{rel} has the digest {actual}");
            return Err(invalid("admission_record", message));
        }
        let text = String::from_utf8_lossy(&bytes);
        let cited = json::parse_strict(&text)
            .map_err(|e| invalid("admission_record", format!("{rel}: {e}")))?;
        let field = |key: &str| cited.get(key).and_then(JsonValue::as_str);
        for (key, want) in [
            ("schema", "frob.admission/1"),
            ("gate", "INT-FSIM-01"),
            ("repo_rev", record.commit.as_str()),
        ] {
            if field(key) != Some(want) {
                let message = format!("{rel}: `{key}` is {:?}, not {want}", field(key));
                return Err(invalid("admission_record", message));
            }
        }
        for (key, name, recorded) in [
            (
                "cold_check_seconds",
                "cold_check_s",
                self.cold_check_seconds,
            ),
            (
                "warm_check_seconds",
                "warm_check_s",
                self.warm_check_seconds,
            ),
            (
                "peak_memory_gib",
                "peak_rss_bytes",
                self.peak_memory_gib.map(|v| v * GIB),
            ),
            (
                "peak_process_gib",
                "max_single_process_rss_bytes",
                self.peak_process_gib.map(|v| v * GIB),
            ),
            (
                "packages",
                "lockfile_packages_total",
                self.packages.map(|v| v as f64),
            ),
        ] {
            let measured = measured(&cited, name);
            if recorded.is_none() || recorded != measured {
                let message = format!("{recorded:?}, and `{name}` of {rel} is {measured:?}");
                return Err(invalid(key, message));
            }
        }
        Ok(())
    }

    pub(super) fn write(&self, ob: &mut canon::Object<'_>) -> Result<(), canon::CanonError> {
        let text = |ob: &mut canon::Object<'_>, key: &str, v: &Option<String>| match v {
            Some(v) => ob.str(key, v),
            None => ob.null(key),
        };
        let flag = |ob: &mut canon::Object<'_>, key: &str, v: Option<bool>| match v {
            Some(v) => ob.bool(key, v),
            None => ob.null(key),
        };
        let figure = |ob: &mut canon::Object<'_>, key: &str, v: Option<f64>| match v {
            Some(v) => ob.f64_shortest(key, v),
            None => ob.null(key),
        };
        let count = |ob: &mut canon::Object<'_>, key: &str, v: Option<u64>| match v {
            Some(v) => {
                let v = i64::try_from(v)
                    .map_err(|_| canon::CanonError::Int53OutOfRange { value: i64::MAX })?;
                ob.int53(key, v)
            }
            None => ob.null(key),
        };
        text(ob, "admission_record", &self.admission_record)?;
        figure(ob, "cold_check_seconds", self.cold_check_seconds)?;
        text(ob, "digest_frankensim", &self.digest_frankensim)?;
        text(ob, "digest_here", &self.digest_here)?;
        ob.bool("digests_equal", self.digests_equal)?;
        flag(
            ob,
            "fail_closed_without_setting",
            self.fail_closed_without_setting,
        )?;
        text(ob, "first_difference", &self.first_difference)?;
        count(ob, "packages", self.packages)?;
        figure(ob, "peak_memory_gib", self.peak_memory_gib)?;
        figure(ob, "peak_process_gib", self.peak_process_gib)?;
        flag(
            ob,
            "perturbed_digest_differs",
            self.perturbed_digest_differs,
        )?;
        text(ob, "rollout_digest", &self.rollout_digest)?;
        text(
            ob,
            "rollout_digest_frankensim",
            &self.rollout_digest_frankensim,
        )?;
        ob.bool(
            "rollout_matches_frankensim",
            self.rollout_matches_frankensim,
        )?;
        flag(ob, "rollout_repeat_equal", self.rollout_repeat_equal)?;
        count(ob, "rollout_steps", self.rollout_steps)?;
        write_sibling_snapshots(ob, "siblings_after", &self.siblings_after)?;
        write_sibling_snapshots(ob, "siblings_before", &self.siblings_before)?;
        figure(ob, "warm_check_seconds", self.warm_check_seconds)
    }
}

fn read(root: &Path, rel: &str, key: &str) -> Result<Vec<u8>, SessionValidationError> {
    fs::read(root.join(rel)).map_err(|e| invalid(key, format!("{rel}: {e}")))
}

fn payload_str<'a>(fixture: &'a Table, name: &str) -> Option<&'a str> {
    let Some(Value::Table(payload)) = fixture.get("payload") else {
        return None;
    };
    payload
        .get(name)
        .and_then(Value::as_str)
        .filter(|s| is_lower_hex_len(s, 64))
}

/// One value of the admission record's `measured` list.
fn measured(cited: &JsonValue, name: &str) -> Option<f64> {
    let rows = cited.get("measured").and_then(JsonValue::as_array)?;
    let row = rows
        .iter()
        .find(|r| r.get("name").and_then(JsonValue::as_str) == Some(name))?;
    row.get("value")
        .and_then(JsonValue::as_num_str)?
        .parse()
        .ok()
}
