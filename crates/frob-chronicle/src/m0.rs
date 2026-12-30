//! Canonical referee run identity and transactional records (BD-024).

use std::io::{self, Read};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::canon::{CanonError, Canonical, CanonicalBytes, Value, to_canonical};
use frob_core::graph_id::TraceId;
use frob_core::id::{Blake3, hash_blob};
use frob_core::stack::{BUILT_UNDER, StackIdentity};
pub use frob_fsim::ledger::{FsqliteLedger, LedgerRefusal, TableId, Txn};
use frob_fsim::ledger::{OpenOptions, SchemaVersion};

pub const CHUNK_STEPS: i64 = 256;
pub const TICKS_PER_SECOND: i64 = 480;
pub const DEFAULT_STEPS: i64 = 2 * TICKS_PER_SECOND;
/// Kernels of runs with contact: in the surroundings of the robot file, on a level floor, and in a generated world.
pub const SCENE_KERNELS: [&str; 3] = [
    "frob-fsim/referee:scene",
    "frob-fsim/referee:scene-flat-v2",
    "frob-fsim/referee:scene-terrain",
];

pub struct Manifest<'a> {
    pub model_id: &'a str,
    pub foundation_pin: &'a str,
    pub steps: i64,
    pub seed: u64,
    pub perturbed: bool,
    pub stack: StackIdentity,
}

impl Canonical for Manifest<'_> {
    fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
        value.object(|o| {
            o.str("design", "g1")?;
            o.str("model_id", self.model_id)?;
            o.str("tier", "referee")?;
            o.array("h", |a| {
                a.push_int53(1)?;
                a.push_int53(TICKS_PER_SECOND)
            })?;
            o.int53("steps", self.steps)?;
            o.int53("chunk_steps", CHUNK_STEPS)?;
            o.u64str("seed", self.seed)?;
            o.str("foundation_pin", self.foundation_pin)?;
            o.str("kernel", "frob-fsim/referee:step_free")?;
            o.member_term("stack", &self.stack)?;
            o.str("stack_receipt", &self.stack.receipt.to_hex())?;
            o.bool("execution_authorized", false)?;
            o.bool("hardware_safety_signoff", false)?;
            o.bool("sim_to_real_certified", false)?;
            if self.perturbed {
                o.str("perturb_ulp", "q0")?;
            }
            Ok(())
        })
    }
}

impl Manifest<'_> {
    pub fn digest(&self) -> Result<Blake3, CanonError> {
        Ok(hash_blob(to_canonical(self)?.as_bytes()))
    }

    pub fn run_row(&self, run_id: &str, state: &str) -> Result<CanonicalBytes, CanonError> {
        manifest_row(self, self.stack, run_id, state)
    }
}

/// Identity of a run with contact (RC2-01). Everything that decides the motion is in it.
pub struct SceneManifest<'a> {
    /// Catalog name, or `file:<blake3>` of a robot file.
    pub design: &'a str,
    pub model_id: &'a str,
    pub foundation_pin: &'a str,
    /// Step length in seconds, as a reduced fraction.
    pub step: (i64, i64),
    pub steps: i64,
    pub seed: u64,
    pub cone: &'a str,
    /// Name and digest of the contact profile the run was solved with (RC2-12). The digest covers
    /// every setting of the contact solve, the step included.
    pub contact_profile: (&'a str, &'a str),
    /// Height in m, requested sliding friction and contact priority of an added floor.
    pub ground: Option<(f64, f64, i32)>,
    /// The recipe of the generated world that `ground` belongs to, enough to make it again (RC2-15).
    pub world: Option<&'a str>,
    /// Digest of the state at time 0.
    pub start_digest: &'a str,
    /// Name and constant value of every control input. Empty under a controller.
    pub control: &'a [(String, f64)],
    /// Identity of the controller that drives the robot, and the course that it is given (RC2-14).
    pub controller: Option<(&'a str, &'a str)>,
    /// Error at full effort and damping time of the servos that `--hold` adds.
    pub servo: Option<(f64, f64)>,
    /// Digest of the cards of its motors, if its design names any (RC2-16).
    pub motors: Option<&'a str>,
    pub stack: StackIdentity,
}

impl Canonical for SceneManifest<'_> {
    fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
        value.object(|o| {
            o.str("design", self.design)?;
            o.str("model_id", self.model_id)?;
            o.str("tier", "referee")?;
            o.array("h", |a| {
                a.push_int53(self.step.0)?;
                a.push_int53(self.step.1)
            })?;
            o.int53("steps", self.steps)?;
            o.int53("chunk_steps", CHUNK_STEPS)?;
            o.u64str("seed", self.seed)?;
            o.str("foundation_pin", self.foundation_pin)?;
            // A pre-RC2-49 floor used implicit priority zero. Never replay its answer as
            // a priority-one solve. Scenes with their own surroundings retain their identity.
            let [own, flat, terrain] = SCENE_KERNELS;
            let kernel = match (self.world, self.ground) {
                (Some(_), _) => terrain,
                (None, Some(_)) => flat,
                (None, None) => own,
            };
            o.str("kernel", kernel)?;
            o.str("cone", self.cone)?;
            o.object("contact_profile", |p| {
                p.str("name", self.contact_profile.0)?;
                p.str("digest", self.contact_profile.1)
            })?;
            if let Some((height, friction, priority)) = self.ground {
                o.object("ground", |g| {
                    g.f64_shortest("height_m", height)?;
                    g.f64_shortest("friction", friction)?;
                    g.int53("priority", i64::from(priority))
                })?;
            }
            if let Some(recipe) = self.world {
                o.str("world", recipe)?;
            }
            o.str("start_digest", self.start_digest)?;
            o.array("control", |a| {
                for (name, value) in self.control {
                    a.push_array(|pair| {
                        pair.push_str(name);
                        pair.push_f64_shortest(*value)
                    })?;
                }
                Ok(())
            })?;
            if let Some((id, course)) = self.controller {
                o.object("controller", |c| {
                    c.str("id", id)?;
                    c.str("course", course)
                })?;
            }
            if let Some((full_effort_at, damping_time)) = self.servo {
                o.object("servo", |s| {
                    s.f64_shortest("full_effort_at", full_effort_at)?;
                    s.f64_shortest("damping_time_s", damping_time)
                })?;
            }
            if let Some(digest) = self.motors {
                o.str("motors", digest)?;
            }
            o.member_term("stack", &self.stack)?;
            o.str("stack_receipt", &self.stack.receipt.to_hex())?;
            o.bool("execution_authorized", false)?;
            o.bool("hardware_safety_signoff", false)?;
            o.bool("sim_to_real_certified", false)
        })
    }
}

impl SceneManifest<'_> {
    pub fn digest(&self) -> Result<Blake3, CanonError> {
        Ok(hash_blob(to_canonical(self)?.as_bytes()))
    }

    pub fn run_row(&self, run_id: &str, state: &str) -> Result<CanonicalBytes, CanonError> {
        manifest_row(self, self.stack, run_id, state)
    }
}

fn manifest_row(
    manifest: &impl Canonical,
    stack: StackIdentity,
    run_id: &str,
    state: &str,
) -> Result<CanonicalBytes, CanonError> {
    let digest = hash_blob(to_canonical(manifest)?.as_bytes());
    canonical(|v| {
        v.object(|o| {
            o.str("run_id", run_id)?;
            o.str("manifest_hash", &digest.to_hex())?;
            o.member_term("manifest", manifest)?;
            o.member_term("stack", &stack)?;
            o.str("state", state)
        })
    })
}

pub fn open(path: &Path) -> Result<FsqliteLedger, LedgerRefusal> {
    FsqliteLedger::open(path, SchemaVersion::new(1), OpenOptions::default())
}

/// Exports must not initialize a missing or empty store. A regular but empty
/// file passes an existence check and the ledger otherwise treats it as new.
pub fn open_existing(path: &Path) -> Result<FsqliteLedger, LedgerRefusal> {
    let file = path
        .metadata()
        .map_err(|e| LedgerRefusal::io("open", e.to_string()))?;
    if !file.is_file() || file.len() == 0 {
        return Err(LedgerRefusal::invalid_input(
            "open",
            "expected an initialized ledger",
        ));
    }
    FsqliteLedger::open(
        path,
        SchemaVersion::new(1),
        OpenOptions::default().with_create_if_missing(false),
    )
}

pub fn episode_key(run_id: &str) -> String {
    format!("{run_id}/0/0")
}

pub fn request_key(principal: &str, key: &str) -> Result<String, CanonError> {
    let bytes = canonical(|v| {
        v.array(|a| {
            a.push_str(principal);
            a.push_str("sim.run");
            a.push_str(key);
            Ok(())
        })
    })?;
    Ok(format!("sim.run/key/{}", hash_blob(bytes.as_bytes())))
}

pub fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn new_trace(start_ms: u64) -> io::Result<TraceId> {
    let mut random = [0; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
    Ok(TraceId::from_parts(start_ms, u128::from_be_bytes(random)))
}

pub fn execution_row(
    run_id: &str,
    trace: TraceId,
    end_ms: u64,
) -> Result<CanonicalBytes, CanonError> {
    execution_row_with_stack(run_id, trace, end_ms, BUILT_UNDER)
}

pub fn execution_row_with_stack(
    run_id: &str,
    trace: TraceId,
    end_ms: u64,
    stack: StackIdentity,
) -> Result<CanonicalBytes, CanonError> {
    canonical(|v| {
        v.object(|o| {
            o.str("run_id", run_id)?;
            o.member_term("stack", &stack)?;
            o.str("trace", &trace.to_string())?;
            o.u64str("start_ms", trace.timestamp_ms())?;
            o.u64str("end_ms", end_ms.max(trace.timestamp_ms()))
        })
    })
}

fn canonical(
    f: impl Fn(Value<'_>) -> Result<(), CanonError>,
) -> Result<CanonicalBytes, CanonError> {
    struct Term<F>(F);
    impl<F: Fn(Value<'_>) -> Result<(), CanonError>> Canonical for Term<F> {
        fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
            (self.0)(value)
        }
    }
    to_canonical(&Term(f))
}
