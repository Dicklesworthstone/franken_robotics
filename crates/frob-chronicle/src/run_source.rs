#![forbid(unsafe_code)]

//! Chronicle ledger adapter implementing [`frob_arena::runner::RunSource`] (`RC2-06`).
//!
//! `frob-chronicle` (Layer 6) sits above `frob-arena` (Layer 4), so implementing
//! `frob_arena::runner::RunSource` here preserves strict L-1 downward layering without
//! requiring an L-10 inversion.
//!
//! It says what the ledger holds, and cannot tell whether anything ran: anybody can write a row. A claim that rests on
//! these rows alone is at most `Estimated`.
//!
//! Reads committed `TableId::Run` and `TableId::Episode` canonical JSON rows through
//! `frob_core::json::admit` (zero `serde`, zero `unsafe`, zero stdout/stderr per L-5/L-7).

use frob_arena::VerdictKind;
use frob_arena::metrics::EpisodeOutcome;
use frob_arena::registry::SplitPartition;
use frob_arena::runner::{
    RecordedEpisode, RecordedScorecard, RunExecutionClass, RunId, RunSource, RunSourceError,
    RunStatus, StoredEpisodeRecord, StoredRunRecord, WorldAddress,
};
use frob_core::id::Blake3;
use frob_core::json::{self, Json, Limits};
use frob_fsim::ledger::{FsqliteLedger, TableId};

/// Read-only view of an [`FsqliteLedger`] implementing [`RunSource`] for `frob-arena`'s
/// `Tested`-claim doorway (`RC2-06`).
pub struct ChronicleRunSource<'a> {
    ledger: &'a FsqliteLedger,
}

impl<'a> ChronicleRunSource<'a> {
    /// Wrap an open [`FsqliteLedger`] as a read-only [`RunSource`].
    #[must_use]
    pub const fn new(ledger: &'a FsqliteLedger) -> Self {
        Self { ledger }
    }

    /// Access the underlying ledger reference.
    #[must_use]
    pub const fn ledger(&self) -> &'a FsqliteLedger {
        self.ledger
    }
}

fn req_obj<'r, 'a>(val: &'r Json<'a>, label: &str) -> Result<&'r Json<'a>, RunSourceError> {
    if val.as_object().is_some() {
        Ok(val)
    } else {
        Err(RunSourceError::new(format!(
            "{label}: expected JSON object"
        )))
    }
}

fn req_str<'r>(obj: &'r Json<'_>, field: &str, ctx: &str) -> Result<&'r str, RunSourceError> {
    obj.get(field)
        .and_then(|v| v.as_str())
        .ok_or_else(|| RunSourceError::new(format!("{ctx}: missing or non-string `{field}`")))
}

fn opt_str<'r>(
    obj: &'r Json<'_>,
    field: &str,
    ctx: &str,
) -> Result<Option<&'r str>, RunSourceError> {
    match obj.get(field) {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .map(Some)
            .ok_or_else(|| RunSourceError::new(format!("{ctx}: `{field}` is not a string"))),
    }
}

fn req_u32(obj: &Json<'_>, field: &str, ctx: &str) -> Result<u32, RunSourceError> {
    let raw = obj
        .get(field)
        .ok_or_else(|| RunSourceError::new(format!("{ctx}: missing `{field}`")))?
        .as_int53()
        .map_err(|e| RunSourceError::new(format!("{ctx}: invalid `{field}`: {e}")))?;
    u32::try_from(raw)
        .map_err(|_| RunSourceError::new(format!("{ctx}: `{field}`={raw} outside u32 range")))
}

fn opt_u32(obj: &Json<'_>, field: &str, default: u32, ctx: &str) -> Result<u32, RunSourceError> {
    match obj.get(field) {
        None => Ok(default),
        Some(v) => {
            let raw = v
                .as_int53()
                .map_err(|e| RunSourceError::new(format!("{ctx}: invalid `{field}`: {e}")))?;
            u32::try_from(raw).map_err(|_| {
                RunSourceError::new(format!("{ctx}: `{field}`={raw} outside u32 range"))
            })
        }
    }
}

fn req_u64_str_or_int(obj: &Json<'_>, field: &str, ctx: &str) -> Result<u64, RunSourceError> {
    let v = obj
        .get(field)
        .ok_or_else(|| RunSourceError::new(format!("{ctx}: missing `{field}`")))?;
    if v.as_str().is_some() {
        v.as_u64str()
            .map_err(|e| RunSourceError::new(format!("{ctx}: invalid `{field}`: {e}")))
    } else {
        let n = v
            .as_int53()
            .map_err(|e| RunSourceError::new(format!("{ctx}: invalid `{field}`: {e}")))?;
        u64::try_from(n)
            .map_err(|_| RunSourceError::new(format!("{ctx}: `{field}`={n} must be non-negative")))
    }
}

fn parse_verdict_kind(raw: &str, ctx: &str) -> Result<VerdictKind, RunSourceError> {
    match raw {
        "satisfied" | "pass" => Ok(VerdictKind::Pass),
        "violated" | "fail" => Ok(VerdictKind::Fail),
        "infeasible" | "infeasible-for-candidate" | "infeasible-for-class" => {
            Ok(VerdictKind::Infeasible)
        }
        other => Err(RunSourceError::new(format!(
            "{ctx}: unrecognized stored verdict outcome `{other}`"
        ))),
    }
}

fn classify_execution(manifest: &Json<'_>, ctx: &str) -> Result<RunExecutionClass, RunSourceError> {
    let standing = opt_str(manifest, "standing", ctx)?;
    let schema = opt_str(manifest, "schema", ctx)?;
    let tier = opt_str(manifest, "tier", ctx)?;

    match standing {
        Some("synthetic") => Ok(RunExecutionClass::Synthetic),
        Some("fixture") => Ok(RunExecutionClass::Fixture),
        Some("referee") | Some("recorded") | None => {
            if schema == Some("frob.fixture.run/1") {
                Ok(RunExecutionClass::Fixture)
            } else if tier == Some("referee") {
                Ok(RunExecutionClass::Referee)
            } else {
                // Fail closed: non-referee or unspecified tier cannot claim `Tested`.
                Ok(RunExecutionClass::Synthetic)
            }
        }
        Some(other) => Err(RunSourceError::new(format!(
            "{ctx}: unrecognized manifest standing `{other}`"
        ))),
    }
}

/// Canonical Chronicle `TableId::Episode` key (`<run_id>/<world>/<episode>`).
#[must_use]
pub fn episode_row_key(run: &RunId, world: WorldAddress) -> String {
    format!("{}/{}/{}", run.as_str(), world.world, world.episode)
}

impl RunSource for ChronicleRunSource<'_> {
    fn lookup_run(&self, run: &RunId) -> Result<Option<StoredRunRecord>, RunSourceError> {
        let Some(bytes) = self
            .ledger
            .get_committed(TableId::Run, run.as_str().as_bytes())
            .map_err(|e| RunSourceError::new(format!("read run `{run}`: {e}")))?
        else {
            return Ok(None);
        };
        let ctx = format!("run `{run}`");
        let admitted = json::admit(&bytes, &Limits::default())
            .map_err(|e| RunSourceError::new(format!("{ctx}: malformed JSON: {e}")))?;
        let root = req_obj(admitted.value(), &ctx)?;

        if let Some(stored_id) = opt_str(root, "run_id", &ctx)?
            && stored_id != run.as_str()
        {
            return Err(RunSourceError::new(format!(
                "{ctx}: stored run_id `{stored_id}` disagrees with key `{run}`"
            )));
        }

        let state = req_str(root, "state", &ctx)?;
        let status = if state == "completed" {
            RunStatus::Completed
        } else {
            RunStatus::Unfinished(state.to_owned())
        };

        let manifest_val = root
            .get("manifest")
            .ok_or_else(|| RunSourceError::new(format!("{ctx}: missing `manifest`")))?;
        let manifest = req_obj(manifest_val, &format!("{ctx}.manifest"))?;
        let design_id = req_str(manifest, "design", &format!("{ctx}.manifest"))?.to_owned();
        let controller_id =
            req_str(manifest, "controller_id", &format!("{ctx}.manifest"))?.to_owned();
        let task = req_str(manifest, "task", &format!("{ctx}.manifest"))?.to_owned();
        let execution_class = classify_execution(manifest, &format!("{ctx}.manifest"))?;

        Ok(Some(StoredRunRecord {
            run: run.clone(),
            status,
            design_id,
            controller_id,
            task,
            execution_class,
        }))
    }

    fn lookup_episode(
        &self,
        run: &RunId,
        world: WorldAddress,
    ) -> Result<Option<StoredEpisodeRecord>, RunSourceError> {
        let key = episode_row_key(run, world);
        let Some(bytes) = self
            .ledger
            .get_committed(TableId::Episode, key.as_bytes())
            .map_err(|e| RunSourceError::new(format!("read episode `{key}`: {e}")))?
        else {
            return Ok(None);
        };
        let ctx = format!("episode `{key}`");
        let admitted = json::admit(&bytes, &Limits::default())
            .map_err(|e| RunSourceError::new(format!("{ctx}: malformed JSON: {e}")))?;
        let root = req_obj(admitted.value(), &ctx)?;

        if let Some(stored_id) = opt_str(root, "run_id", &ctx)?
            && stored_id != run.as_str()
        {
            return Err(RunSourceError::new(format!(
                "{ctx}: stored run_id `{stored_id}` disagrees with key `{run}`"
            )));
        }

        let trace_val = root
            .get("trace")
            .ok_or_else(|| RunSourceError::new(format!("{ctx}: missing `trace`")))?;
        let trace = req_obj(trace_val, &format!("{ctx}.trace"))?;
        let stored_world = WorldAddress {
            run_seed: req_u64_str_or_int(trace, "run_seed", &format!("{ctx}.trace"))?,
            namespace: opt_u32(trace, "namespace", 0, &format!("{ctx}.trace"))?,
            world: req_u32(trace, "world", &format!("{ctx}.trace"))?,
            episode: opt_u32(trace, "episode", 0, &format!("{ctx}.trace"))?,
            fork: opt_u32(trace, "fork", 0, &format!("{ctx}.trace"))?,
        };

        let verdict_val = root
            .get("verdict")
            .ok_or_else(|| RunSourceError::new(format!("{ctx}: missing `verdict`")))?;
        let verdict_obj = req_obj(verdict_val, &format!("{ctx}.verdict"))?;
        if let Some(vw) = verdict_obj.get("world") {
            let vw_i = vw
                .as_int53()
                .map_err(|e| RunSourceError::new(format!("{ctx}.verdict: invalid `world`: {e}")))?;
            if vw_i != i64::from(stored_world.world) {
                return Err(RunSourceError::new(format!(
                    "{ctx}.verdict: world {vw_i} disagrees with trace world {}",
                    stored_world.world
                )));
            }
        }
        if let Some(ve) = verdict_obj.get("episode") {
            let ve_i = ve.as_int53().map_err(|e| {
                RunSourceError::new(format!("{ctx}.verdict: invalid `episode`: {e}"))
            })?;
            if ve_i != i64::from(stored_world.episode) {
                return Err(RunSourceError::new(format!(
                    "{ctx}.verdict: episode {ve_i} disagrees with trace episode {}",
                    stored_world.episode
                )));
            }
        }
        let outcome_str = req_str(verdict_obj, "outcome", &format!("{ctx}.verdict"))?;
        let verdict = parse_verdict_kind(outcome_str, &format!("{ctx}.verdict"))?;
        let digest_hex = req_str(verdict_obj, "trace_digest", &format!("{ctx}.verdict"))?;
        let trace_digest = Blake3::from_hex(digest_hex).map_err(|e| {
            RunSourceError::new(format!("{ctx}.verdict: invalid trace_digest: {e}"))
        })?;

        Ok(Some(StoredEpisodeRecord {
            world: stored_world,
            trace_digest,
            verdict,
        }))
    }
}

/// Build a [`RecordedScorecard`] directly from committed `TableId::Run` and `TableId::Episode`
/// rows stored in `ledger` for `run_id`.
pub fn load_recorded_scorecard(
    ledger: &FsqliteLedger,
    battery_name: &str,
    run_id: &RunId,
    split: SplitPartition,
    tier_sensitive: bool,
) -> Result<RecordedScorecard, RunSourceError> {
    let Some(bytes) = ledger
        .get_committed(TableId::Run, run_id.as_str().as_bytes())
        .map_err(|e| RunSourceError::new(format!("read run `{run_id}`: {e}")))?
    else {
        return Err(RunSourceError::new(format!(
            "run `{run_id}` not found in ledger"
        )));
    };
    let ctx = format!("run `{run_id}`");
    let admitted = json::admit(&bytes, &Limits::default())
        .map_err(|e| RunSourceError::new(format!("{ctx}: malformed JSON: {e}")))?;
    let root = req_obj(admitted.value(), &ctx)?;
    let manifest_val = root
        .get("manifest")
        .ok_or_else(|| RunSourceError::new(format!("{ctx}: missing `manifest`")))?;
    let manifest = req_obj(manifest_val, &format!("{ctx}.manifest"))?;

    let design_id = req_str(manifest, "design", &format!("{ctx}.manifest"))?.to_owned();
    let controller_id = req_str(manifest, "controller_id", &format!("{ctx}.manifest"))?.to_owned();
    let task_name = req_str(manifest, "task", &format!("{ctx}.manifest"))?.to_owned();
    let run_seed = req_u64_str_or_int(manifest, "run_seed", &format!("{ctx}.manifest"))?;
    let worlds = req_u32(manifest, "worlds", &format!("{ctx}.manifest"))?;

    let source = ChronicleRunSource::new(ledger);
    let mut episodes = Vec::with_capacity(worlds as usize);
    for world_idx in 0..worlds {
        let addr = WorldAddress::recorded(run_seed, world_idx, 0);
        let stored = source.lookup_episode(run_id, addr)?.ok_or_else(|| {
            RunSourceError::new(format!(
                "missing episode row `{}/{world_idx}/0` while loading scorecard",
                run_id.as_str()
            ))
        })?;
        let margin = match stored.verdict {
            VerdictKind::Pass => Some(1.0),
            VerdictKind::Fail => Some(-1.0),
            VerdictKind::Infeasible => None,
        };
        episodes.push(RecordedEpisode {
            run: run_id.clone(),
            world: stored.world,
            trace_digest: stored.trace_digest,
            outcome: EpisodeOutcome {
                verdict: stored.verdict,
                margin,
                time_to_verdict_s: 1.0,
                censored: false,
            },
        });
    }

    Ok(RecordedScorecard::build(
        battery_name,
        design_id,
        controller_id,
        &[(task_name.as_str(), split, &episodes)],
        tier_sensitive,
    ))
}
