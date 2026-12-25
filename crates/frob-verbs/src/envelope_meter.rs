//! Shared admission for M0 CPU runs and out-of-process arms. Each mutation
//! takes the Ledger writer lock. Process lifetime is outside the transaction
//! so a launcher and its child can both inspect the same reservation.
use crate::envelope::Tree;
use frob_chronicle::m0::{self, LedgerRefusal, TableId, Txn};
use frob_core::envelope::{
    Admission, Admitted, Demand, Permit, Settlement, US_PER_SECOND, admit, utc,
};
use frob_core::refusal::Refusal;
use frob_core::registries::ComputeRegistries;
use std::collections::BTreeMap;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(feature = "handlers")]
pub(crate) mod local;
mod run;
mod state;
#[cfg(test)]
mod tests;

pub use run::{AdmittedRun, FitCheck, RunInputs, admit_run, fit_first};
use state::State;
pub use state::Total;
#[cfg(feature = "referee")]
pub(crate) use state::stepped;

#[derive(Debug)]
pub enum Error {
    Refused(Box<Refusal>),
    State(String),
}

impl Error {
    fn state(e: impl ToString) -> Self {
        Self::State(e.to_string())
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(r) => write!(f, "{} {}", r.code.as_str(), r.message),
            Self::State(msg) => write!(f, "envelope meter: {msg}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<LedgerRefusal> for Error {
    fn from(r: LedgerRefusal) -> Self {
        Self::state(r)
    }
}

#[must_use]
pub fn now_us() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros(),
    )
    .unwrap_or(u64::MAX)
}

#[must_use]
pub fn machine() -> String {
    static MACHINE: OnceLock<String> = OnceLock::new();
    MACHINE
        .get_or_init(|| {
            std::process::Command::new("uname")
                .arg("-n")
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH))
        })
        .clone()
}

/// Ownership state of a [`Permit`] relative to a specific meter ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ownership {
    /// Pending on this ledger with declared wall time remaining.
    Live,
    /// Pending on this ledger, not yet past abandonment grace, with declared wall time at zero.
    Expired,
    /// Not pending on this ledger (unissued, wrong ledger, already settled, or swept).
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct LedgerFileId {
    canonical_path: PathBuf,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

fn ledger_file_id(path: &Path) -> Option<LedgerFileId> {
    let canonical_path = std::fs::canonicalize(path).ok()?;
    #[cfg(unix)]
    let meta = std::fs::metadata(&canonical_path).ok()?;
    Some(LedgerFileId {
        canonical_path,
        #[cfg(unix)]
        dev: meta.dev(),
        #[cfg(unix)]
        ino: meta.ino(),
    })
}

fn local_pending() -> &'static Mutex<BTreeMap<(LedgerFileId, String), Permit>> {
    static PENDING: OnceLock<Mutex<BTreeMap<(LedgerFileId, String), Permit>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn remember_pending_at(path: &Path, permit: &Permit) {
    let Some(fid) = ledger_file_id(path) else {
        return;
    };
    let now = now_us();
    let mut map = local_pending()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.retain(|_, existing| existing.abandoned(now).is_none());
    map.insert((fid, permit.id.clone()), permit.clone());
}

fn forget_pending_id(token_id: &str) {
    let mut map = local_pending()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.retain(|(_, id), _| id != token_id);
}

#[must_use]
pub fn registries(root: Option<&Path>) -> ComputeRegistries {
    // An unreadable override is an empty scratch policy, never the record's
    // authority. ComputeRegistries falls back to E0 on parse failure.
    let file =
        root.map(|p| std::fs::read_to_string(p.join("compute_envelope.toml")).unwrap_or_default());
    ComputeRegistries::new(file.as_deref())
}

#[derive(Debug, Clone)]
pub struct Meter {
    path: PathBuf,
}

impl Meter {
    #[must_use]
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    #[must_use]
    pub fn for_process() -> Self {
        let path = std::env::var_os("FROB_STORE")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("FROB_STATE").map(|r| PathBuf::from(r).join("ledger.db")))
            .unwrap_or_else(|| PathBuf::from("chronicle/ledger.db"));
        Self::at(path)
    }

    /// All arms and controls of an approved pilot use one meter. No override
    /// of the working directory or a scratch FROB_STATE can reset it.
    pub fn for_pilot() -> Result<Self, Error> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| Error::state("missing absolute home directory"))?;
        Ok(Self::at(home.join(".frob/franken_robotics/envelope.db")))
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn open_db(&self) -> Result<m0::FsqliteLedger, Error> {
        let mut attempts = 0u32;
        loop {
            match m0::open(self.path()) {
                Ok(db) => return Ok(db),
                Err(refusal) if refusal.is_busy() && attempts < 8 => {
                    attempts += 1;
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(refusal) => return Err(refusal.into()),
            }
        }
    }

    pub(super) fn remember_pending(&self, permit: &Permit) {
        remember_pending_at(self.path(), permit);
    }

    /// The snapshot is reread under the lock, even after a sweep, so a
    /// concurrent admission can never reserve an already promised second.
    fn transaction_with<T>(
        &self,
        at: Option<u64>,
        op: impl FnOnce(&mut State, &mut Txn<'_>, u64) -> Result<(T, bool), Error>,
    ) -> Result<T, Error> {
        let mut db = self.open_db()?;
        let sweep_at = at.unwrap_or_else(now_us);
        let mut txn = db.begin()?;
        let mut state = State::read(&txn)?;
        let swept = state.sweep(&mut txn, sweep_at)?;
        if !swept.is_empty() {
            state.write(&mut txn)?;
            txn.commit()?;
            for id in &swept {
                forget_pending_id(id);
            }
            txn = db.begin()?;
            state = State::read(&txn)?;
        }
        let op_now = at.unwrap_or_else(now_us);
        let (value, changed) = op(&mut state, &mut txn, op_now)?;
        if changed {
            state.write(&mut txn)?;
            txn.commit()?;
        }
        Ok(value)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn transaction<T>(
        &self,
        at: u64,
        op: impl FnOnce(&mut State, &mut Txn<'_>) -> Result<(T, bool), Error>,
    ) -> Result<T, Error> {
        self.transaction_with(Some(at), |s, t, _| op(s, t))
    }

    fn transaction_now<T>(
        &self,
        op: impl FnOnce(&mut State, &mut Txn<'_>, u64) -> Result<(T, bool), Error>,
    ) -> Result<T, Error> {
        self.transaction_with(None, op)
    }

    pub fn total(&self, scope: &str) -> Result<Total, Error> {
        self.transaction_now(|state, _, _| {
            Ok((state.spent.get(scope).copied().unwrap_or_default(), false))
        })
    }

    pub fn snapshot(&self) -> Result<Tree, Error> {
        if !self.path.try_exists().map_err(Error::state)? {
            return Ok(state::obj([
                ("worlds_stepped", state::num(0)),
                ("totals", state::obj([])),
            ]));
        }
        self.transaction_now(|s, t, _| {
            Ok((
                state::obj([
                    ("worlds_stepped", state::num(state::worlds(t)?)),
                    ("totals", s.totals()),
                ]),
                false,
            ))
        })
    }

    /// Classify whether `p` is live, expired (declared wall budget elapsed
    /// before abandonment grace), or missing/settled on this ledger. Permits
    /// committed by this process on the same ledger file avoid a redundant
    /// ledger reopen before spawning the supervised child.
    pub fn ownership(&self, p: &Permit) -> Result<Ownership, Error> {
        let now = now_us();
        if p.abandoned(now).is_none()
            && let Some(fid) = ledger_file_id(self.path())
        {
            let cached = local_pending()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&(fid, p.id.clone()))
                .is_some_and(|stored| stored == p);
            if cached {
                return Ok(if p.declared_left_us(now) > 0 {
                    Ownership::Live
                } else {
                    Ownership::Expired
                });
            }
        }
        if !self.path.try_exists().map_err(Error::state)? {
            return Ok(Ownership::Missing);
        }
        self.transaction_now(|s, _, now| {
            if !s.pending.contains(p) {
                return Ok((Ownership::Missing, false));
            }
            Ok((
                if p.declared_left_us(now) > 0 {
                    Ownership::Live
                } else {
                    Ownership::Expired
                },
                false,
            ))
        })
    }

    /// Refuse launch if a caller supplies a regular scope with a pilot-only
    /// request, an unissued token, a replayed token, or a second ledger.
    pub fn owns(&self, p: &Permit) -> Result<bool, Error> {
        Ok(self.ownership(p)? == Ownership::Live)
    }

    fn issue(
        &self,
        state: &State,
        d: Demand,
        job: &str,
        regs: &ComputeRegistries,
        request: Option<&str>,
        started_us: u64,
    ) -> Result<Admitted, Error> {
        let id = m0::new_trace(started_us / 1000)
            .map_err(Error::state)?
            .to_string();
        let a = Admission {
            registries: regs,
            consumed_us: state.reserved(&d.scope),
            started_us,
            id,
            job: job.to_owned(),
            request,
        };
        let token = admit(d, a).map_err(Error::Refused)?;
        let permit = token.permit();
        if let Some(pilot) = permit.metered_pilot.as_ref() {
            if self.path != Self::for_pilot()?.path {
                return Err(Error::state("the pilot requires its canonical ledger"));
            }
            if state
                .pending
                .iter()
                .any(|p| p.metered_pilot.as_ref() == Some(pilot))
            {
                return Err(Error::Refused(frob_core::envelope::refused(
                    &permit.demand,
                    "devices",
                    "one sequential arm on device 0".to_owned(),
                    Some(permit.class),
                    regs.record()
                        .requests
                        .iter()
                        .find(|r| r.metered_pilot.as_ref() == Some(pilot)),
                    permit.class_wall_s,
                )));
            }
        }
        Ok(token)
    }

    pub fn launch(
        &self,
        d: Demand,
        job: &str,
        regs: &ComputeRegistries,
        request: Option<&str>,
    ) -> Result<Admitted, Error> {
        let token = self.transaction_now(|s, _, start| {
            let token = self.issue(s, d, job, regs, request, start)?;
            s.pending.push(token.permit().clone());
            Ok((token, true))
        })?;
        self.remember_pending(token.permit());
        Ok(token)
    }

    pub fn append(&self, row: &Settlement) -> Result<Tree, Error> {
        let receipt = self.transaction_now(|s, t, _| Ok((s.append(t, row)?, true)))?;
        forget_pending_id(&row.permit.id);
        Ok(receipt)
    }

    pub fn row(&self, id: &str) -> Result<Option<Tree>, Error> {
        self.transaction_now(|_, t, _| {
            let bytes = t.get(TableId::EnvelopeMeter, id.as_bytes())?;
            let receipt = bytes
                .map(|b| Tree::parse(&b).map_err(|_| Error::state("invalid settlement")))
                .transpose()?;
            Ok((receipt, false))
        })
    }
}
