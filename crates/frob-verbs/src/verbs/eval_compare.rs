//! `frob eval compare` on the sill task (RC2-02): two cart designs over the same worlds on the
//! referee, paired by world address, with an anytime-valid verdict and a map of where each wins.
//!
//! This is the first real instance of the paired comparison of §28.6. It has one task
//! (`sill-crossing`, from `frob_fsim::referee::sill`), one binary metric (crossed or not, so the
//! paired difference is bounded by construction) and the study type `anytime`. Task files, the
//! `fixed-n` study and the pairing classes of `pairing::admit` stay with BD-124 and BD-262.
//!
//! A world is drawn from `(run_seed, world)` alone, so both designs meet the same world and a
//! world re-run alone gives the same digest. A crossing depends on the lip laws of the
//! engine-truth battery ([`sill::LAWS`]), so the comparison runs under the first contact profile of
//! the registry's order that passes all of them, and its answer names that profile with its failing
//! laws and open defects (RC2-12, step 4). `--contact-profile` names one instead; a profile that
//! fails one of those laws is refused with the law and a profile that passes it. Every world runs
//! at that profile's step and at half of it; a world whose outcome differs between them is
//! `unresolved`, and a run the engine refuses is `unknown`. Neither counts as a pass or a fail.

// Handlers return frob-core's public `Refusal` envelope unboxed, as the other verbs do.
#![allow(clippy::result_large_err)]

use std::fmt::Write as _;
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use frob_arena::study::eprocess_mlmc::OnsBettingEProcess;
use frob_core::evidence::{ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, Scope, TierMeet};
use frob_core::fork::WorldAddr;
use frob_core::id::{Blake3, hash_blob};
use frob_core::refusal::{Repair, RetryPolicy};
use frob_fsim::referee::Rational;
use frob_fsim::referee::profile::{ContactProfiles, NoProfile, ProfileRow};
use frob_fsim::referee::sill::{self, Cart, SillOutcome, SillWorld};

use super::design;
use super::sim_run::scene::motors;
use super::sim_run::stack_guard::{num, object, text, unmapped};
use crate::dispatch::in_process::{CheckedHandler, EstimatingHandler};
use crate::dispatch::{DispatchCx, HandlerContext, HandlerTable, Preflight, ResolvedRequest};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree};
use crate::operator::argument_fields;

pub(super) fn register(table: &mut HandlerTable) {
    let handler = EstimatingHandler(CheckedHandler(prepare), on_cells);
    table.register("eval.compare", Arc::new(handler));
}

fn on_cells(req: &ResolvedRequest) -> bool {
    ["design", "mission"]
        .iter()
        .any(|name| req.args.get(name).is_some())
}

pub(super) const TASK: &str = "sill-crossing";
/// Against the sill, or half a metre before it.
pub(super) const STARTS: [&str; 2] = ["rest", "run-up"];
/// Two-sided level; each direction's e-process runs at half of it.
pub(super) const ALPHA: f64 = 0.05;
/// The world grid. Every factor is drawn independently for each address.
pub(super) const LIPS_MM: [u32; 9] = [6, 8, 10, 12, 14, 16, 18, 20, 22];
const FRICTIONS: [f64; 5] = [0.4, 0.55, 0.7, 0.85, 1.0];
const PAYLOADS_KG: [f64; 5] = [2.0, 6.0, 10.0, 14.0, 18.0];
const PAYLOAD_X_M: [f64; 3] = [-0.04, 0.0, 0.04];
/// Edge radius of every sill (RC2-02: a sharp edge gives the wheel the box's top-face normal).
const EDGE_M: f64 = 0.002;
/// Start gap: against the sill, or half a metre back.
const REST_GAP_M: f64 = 0.001;
const RUN_UP_GAP_M: f64 = 0.5;
/// At most this many worker threads.
const MAX_THREADS: usize = 8;

fn refused(code: &str, fields: RefusalFields) -> HandlerFault {
    HandlerFault::Refused {
        code: code.into(),
        fields,
    }
}

/// A list of strings as an answer field.
fn strings<S: AsRef<str>>(items: &[S]) -> Tree {
    Tree::Arr(items.iter().map(|s| text(s.as_ref())).collect())
}

fn bad_input(field: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(field, required);
    fields.observed = observed.into();
    fields.required = required.into();
    refused("FROB-REF-802", fields)
}

/// `--contact-profile` named a profile that fails a law the runs need, or one the registry does not
/// have (RC2-12, acceptance 5). The refusal names the law and a profile that passes it.
fn profile_refused(name: &str, laws: &[&str], why: &NoProfile) -> HandlerFault {
    let mut fields = argument_fields("contact_profile", &why.to_string());
    fields.observed = name.into();
    fields.repairs = vec![Repair::new(
        "Leave out --contact-profile to run under the profile the registry's order gives.",
    )];
    match why {
        NoProfile::FailsLaw { law, passing, .. } => {
            fields.required = format!("a contact profile that passes {law}");
            fields.detail = Some("contact-profile-fails-law".into());
            if let Some(passing) = passing {
                fields.repairs.insert(
                    0,
                    Repair::with_detail(
                        format!("--contact-profile {passing}"),
                        format!("passes {}", laws.join(", ")),
                    ),
                );
            }
        }
        _ => fields.required = "a contact profile of registries/contact_profiles.toml".into(),
    }
    refused("FROB-REF-802", fields)
}

pub(super) fn unavailable(field: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(field, "not implemented in this build");
    fields.observed = observed.into();
    fields.required = required.into();
    fields.retry = RetryPolicy::Never;
    fields.repairs = vec![Repair::new(
        "frob eval compare fixtures/flagship/cart-60.xml fixtures/flagship/cart-75.xml --task sill-crossing --worlds 256 --run-seed 1 --tier referee",
    )];
    refused("FROB-REF-724", fields)
}

/// One design, read and checked.
struct Arm {
    path: String,
    model_id: String,
    document: Tree,
    cart: Cart,
}

struct Checked {
    baseline: Arm,
    candidate: Arm,
    /// The profile `--contact-profile` named, else the first of the registry's order that passes
    /// [`sill::LAWS`] (RC2-12, step 4).
    profile: &'static ProfileRow,
    steps: [Rational; 2],
    start: &'static str,
    seed: u64,
    worlds: u64,
    only: Option<u64>,
}

/// The cart that a design makes for the sill task, and the file that it was made from.
pub(super) fn cart(opened: &design::Opened, field: &str) -> Result<(String, Cart), HandlerFault> {
    if motors::read(&opened.design, &opened.cards)?.is_some() {
        let required = "ideal drives, which the sill task has; the mission cross-lip runs a robot with its motors";
        return Err(bad_input(field, "a design with motor cards", required));
    }
    let file = if let Some(external) = &opened.external {
        // SillWorld inserts the same payload into each arm at the named
        // site. Never guess a mount or silently invent rate actuators.
        if external.source.format != "mjcf" {
            return Err(bad_input(
                field,
                "URDF without an MJCF payload site and wheel-rate actuators",
                "a four-wheel sill cart with a payload site and one rate control per wheel",
            ));
        }
        external.source.xml(true).to_owned()
    } else {
        opened
            .design
            .compile(false)
            .map_err(design::refuse)?
            .mjcf()
            .map_err(|e| bad_input(field, &e, "a physical cart"))?
    };
    let cart = Cart::from_mjcf(&file).map_err(|r| {
        bad_input(
            field,
            &r.reason,
            "a sill-task cart (frob_fsim::referee::sill)",
        )
    })?;
    Ok((file, cart))
}

fn arm(req: &ResolvedRequest, field: &str, root: &Path) -> Result<Arm, HandlerFault> {
    let path = req
        .args
        .get(field)
        .and_then(Tree::as_str)
        .unwrap_or_default();
    if !super::sim_run::is_robot_file(path) {
        return Err(unavailable(
            field,
            path,
            "a relative path to a .fbot, MJCF or URDF cart",
        ));
    }
    let opened = design::open(root, path, field)?;
    let document = design::metadata(&opened)?;
    let (file, cart) = cart(&opened, field)?;
    let model = object([
        ("file", text(hash_blob(file.as_bytes()))),
        ("format", text("mjcf")),
        (
            "design_id",
            text(opened.design.id().map_err(design::refuse)?),
        ),
    ]);
    let model_id = format!(
        "m:{}",
        hash_blob(model.to_canonical().map_err(unmapped)?.as_bytes())
    );
    Ok(Arm {
        path: path.to_owned(),
        model_id,
        document,
        cart,
    })
}

/// The profile that runs depending on these laws are solved with: the one that is named, else the first of the registry's
/// order that passes them all, at the step of a run that allows none longer than `longest_s`.
pub(super) fn profile_for(
    named: Option<&str>,
    laws: &[&str],
    longest_s: f64,
) -> Result<&'static ProfileRow, HandlerFault> {
    ContactProfiles::builtin()
        .resolve_within(named, laws, longest_s)
        .map_err(|e| match (named, e) {
            (Some(name), e @ (NoProfile::FailsLaw { .. } | NoProfile::UnknownProfile(_))) => {
                profile_refused(name, laws, &e)
            }
            (_, e) => unmapped(format!("no contact profile for these runs: {e}")),
        })
}

/// The profile that runs with steps of `step` were solved with, and what it is known to get wrong at that step.
pub(super) fn profile_tree(row: &ProfileRow, step: Rational, laws: &[&str]) -> Tree {
    let (failing_laws, defects) = row.known_at(step);
    object([
        ("name", text(&row.profile.name)),
        ("digest", text(row.profile.digest())),
        ("needs", strings(laws)),
        ("failing_laws", strings(failing_laws)),
        ("defects", strings(&defects)),
    ])
}

/// Two positional designs make the comparison of RC2-02. A list of designs makes one on cells (RC2-11), and so does a mission.
fn prepare(req: &ResolvedRequest, ctx: &HandlerContext<'_>) -> Result<Preflight, HandlerFault> {
    if on_cells(req) {
        return super::cells::compare::prepare(req, ctx);
    }
    let checked = check(req, Path::new("."))?;
    Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
        finish(cx, req, &checked)
    })))
}

fn check(req: &ResolvedRequest, root: &Path) -> Result<Checked, HandlerFault> {
    let string = |name| req.args.get(name).and_then(Tree::as_str);
    let tier = string("tier").unwrap_or("referee");
    if tier != "referee" {
        return Err(unavailable("tier", tier, "referee"));
    }
    let task = string("task").unwrap_or_default();
    if task != TASK {
        return Err(unavailable("task", task, TASK));
    }
    if req.common.estimate_only {
        return Err(unavailable("estimate_only", "true", "false"));
    }
    frob_fsim::require(&[frob_fsim::Group::Referee])
        .map_err(|r| refused("FROB-REF-790", RefusalFields::of(&r)))?;
    let start = string("start").unwrap_or(STARTS[0]);
    let start = STARTS
        .into_iter()
        .find(|s| *s == start)
        .ok_or_else(|| bad_input("start", start, "rest or run-up"))?;
    let seed_text = string("run_seed").unwrap_or("0");
    let seed = seed_text
        .parse()
        .map_err(|_| bad_input("run_seed", seed_text, "a decimal u64 string"))?;
    let int = |name| req.args.get(name).and_then(Tree::as_int53);
    let worlds = int("worlds").unwrap_or(1);
    let worlds = u64::try_from(worlds)
        .ok()
        .filter(|&w| w >= 1)
        .ok_or_else(|| bad_input("worlds", &worlds.to_string(), "at least 1"))?;
    let only = match int("world") {
        None => None,
        Some(w) => Some(
            u64::try_from(w)
                .ok()
                .filter(|&w| w < worlds)
                .ok_or_else(|| bad_input("world", &w.to_string(), "an address below --worlds"))?,
        ),
    };
    let baseline = arm(req, "baseline", root)?;
    let candidate = arm(req, "candidate", root)?;
    let profile = profile_for(string("contact_profile"), &sill::LAWS, f64::INFINITY)?;
    let half = Rational::new(profile.profile.step.num(), 2 * profile.profile.step.den())
        .ok_or_else(|| unmapped("the contact profile's step has no half"))?;
    Ok(Checked {
        baseline,
        candidate,
        steps: [profile.profile.step, half],
        profile,
        start,
        seed,
        worlds,
        only,
    })
}

/// The world at `(seed, index)`: each factor from its own eight bytes of one hash.
pub(super) fn world_at(seed: u64, index: u64, start: &str) -> (SillWorld, u32) {
    let mut bytes = b"frob.eval.compare/sill-crossing/1".to_vec();
    bytes.extend_from_slice(&WorldAddr::new(seed, index, 0).canonical_bytes());
    let hash = hash_blob(&bytes);
    let draw = |k: usize, n: usize| {
        let chunk: [u8; 8] = hash.as_bytes()[8 * k..8 * k + 8]
            .try_into()
            .unwrap_or([0; 8]);
        (u64::from_le_bytes(chunk) % n as u64) as usize
    };
    let lip_mm = LIPS_MM[draw(0, LIPS_MM.len())];
    let world = SillWorld {
        lip_m: f64::from(lip_mm) / 1000.0,
        edge_m: EDGE_M,
        mu: FRICTIONS[draw(1, FRICTIONS.len())],
        payload_kg: PAYLOADS_KG[draw(2, PAYLOADS_KG.len())],
        payload_x_m: PAYLOAD_X_M[draw(3, PAYLOAD_X_M.len())],
        gap_m: if start == "rest" {
            REST_GAP_M
        } else {
            RUN_UP_GAP_M
        },
    };
    (world, lip_mm)
}

/// One design's result in one world, over both step lengths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Crossed,
    Stuck,
    Tipped,
    /// The two step lengths disagree.
    Unresolved,
    /// The engine refused a run.
    Unknown,
}

impl Status {
    const ALL: [Self; 5] = [
        Self::Crossed,
        Self::Stuck,
        Self::Tipped,
        Self::Unresolved,
        Self::Unknown,
    ];

    const fn as_str(self) -> &'static str {
        match self {
            Self::Crossed => "crossed",
            Self::Stuck => "stuck",
            Self::Tipped => "tipped",
            Self::Unresolved => "unresolved",
            Self::Unknown => "unknown",
        }
    }

    fn of(outcome: SillOutcome) -> Self {
        match outcome {
            SillOutcome::Crossed { .. } => Self::Crossed,
            SillOutcome::Stuck => Self::Stuck,
            SillOutcome::Tipped { .. } => Self::Tipped,
        }
    }
}

struct ArmResult {
    status: Status,
    /// What the engine said, when it refused.
    refusal: Option<String>,
}

struct Row {
    index: u64,
    world: SillWorld,
    lip_mm: u32,
    baseline: ArmResult,
    candidate: ArmResult,
    digest: Blake3,
}

fn run_arm(arm: &Arm, w: &SillWorld, c: &Checked, log: &mut String) -> ArmResult {
    let mut statuses = Vec::with_capacity(2);
    let mut refusal = None;
    for h in c.steps {
        match arm.cart.run(w, &c.profile.profile, h) {
            Ok(run) => {
                let _ = write!(log, "|{}/{}:", h.num(), h.den());
                match run.outcome {
                    Ok(outcome) => {
                        let _ = write!(
                            log,
                            "{}:{}:{}",
                            outcome.as_str(),
                            run.steps,
                            run.state_digest
                        );
                        statuses.push(Status::of(outcome));
                    }
                    Err(r) => {
                        let _ = write!(log, "refused:{}", run.steps);
                        refusal.get_or_insert(r.reason);
                        statuses.push(Status::Unknown);
                    }
                }
            }
            Err(r) => {
                let _ = write!(log, "|refused-at-load");
                refusal.get_or_insert(r.reason);
                statuses.push(Status::Unknown);
            }
        }
    }
    let status = if statuses.contains(&Status::Unknown) {
        Status::Unknown
    } else if statuses.windows(2).all(|p| p[0] == p[1]) {
        statuses[0]
    } else {
        Status::Unresolved
    };
    ArmResult { status, refusal }
}

fn run_world(c: &Checked, index: u64) -> Row {
    let (world, lip_mm) = world_at(c.seed, index, c.start);
    let mut log = format!(
        "frob.eval.compare/1|{TASK}|{}|{}|{index}|{lip_mm}|{}|{}|{}|{}",
        c.start,
        c.seed,
        world.mu,
        world.payload_kg,
        world.payload_x_m,
        c.profile.profile.digest()
    );
    let _ = write!(log, "|baseline:{}", c.baseline.model_id);
    let baseline = run_arm(&c.baseline, &world, c, &mut log);
    let _ = write!(log, "|candidate:{}", c.candidate.model_id);
    let candidate = run_arm(&c.candidate, &world, c, &mut log);
    Row {
        index,
        world,
        lip_mm,
        baseline,
        candidate,
        digest: hash_blob(log.as_bytes()),
    }
}

/// Run the worlds on up to [`MAX_THREADS`] threads; rows come back in address order.
fn run_worlds(cx: &DispatchCx, c: &Checked, indices: &[u64]) -> (Vec<Row>, bool) {
    let threads = std::thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .min(MAX_THREADS)
        .min(indices.len())
        .max(1);
    let next = AtomicUsize::new(0);
    let mut rows: Vec<Row> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        if cx.is_cancelled() {
                            break;
                        }
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&index) = indices.get(i) else { break };
                        mine.push(run_world(c, index));
                    }
                    mine
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_default())
            .collect()
    });
    rows.sort_by_key(|r| r.index);
    let cancelled = rows.len() < indices.len();
    (rows, cancelled)
}

/// Counts of the four pair classes and the pairs left out.
#[derive(Default, Clone, Copy)]
struct Pairs {
    both: u64,
    baseline_only: u64,
    candidate_only: u64,
    neither: u64,
    excluded: u64,
}

impl Pairs {
    fn add(&mut self, row: &Row) {
        let decided = |s: Status| !matches!(s, Status::Unresolved | Status::Unknown);
        if !(decided(row.baseline.status) && decided(row.candidate.status)) {
            self.excluded += 1;
            return;
        }
        match (
            row.baseline.status == Status::Crossed,
            row.candidate.status == Status::Crossed,
        ) {
            (true, true) => self.both += 1,
            (true, false) => self.baseline_only += 1,
            (false, true) => self.candidate_only += 1,
            (false, false) => self.neither += 1,
        }
    }

    fn tree(self) -> Vec<(String, Tree)> {
        vec![
            ("both".into(), num(self.both)),
            ("baseline_only".into(), num(self.baseline_only)),
            ("candidate_only".into(), num(self.candidate_only)),
            ("neither".into(), num(self.neither)),
            ("excluded".into(), num(self.excluded)),
        ]
    }
}

fn with(mut head: Vec<(String, Tree)>, tail: Vec<(String, Tree)>) -> Tree {
    head.extend(tail);
    Tree::Obj(head)
}

/// Two one-sided betting e-processes on the paired win, fed in address order: one for the
/// candidate crossing where the baseline does not, one for the reverse, each at `ALPHA / 2`.
/// A pair both cross or both fail is fed as 0.5, which leaves the wealth unchanged.
fn verdict(rows: &[Row]) -> Result<Tree, HandlerFault> {
    let fresh = || {
        OnsBettingEProcess::new(ALPHA / 2.0, 0.5).ok_or_else(|| unmapped("e-process parameters"))
    };
    let (mut for_candidate, mut for_baseline) = (fresh()?, fresh()?);
    let mut used = 0u64;
    for row in rows {
        let mut one = Pairs::default();
        one.add(row);
        let x = if one.candidate_only == 1 {
            1.0
        } else if one.baseline_only == 1 {
            0.0
        } else if one.excluded == 1 {
            continue;
        } else {
            0.5
        };
        used += 1;
        for_candidate.update(x);
        for_baseline.update(1.0 - x);
    }
    let threshold = 2.0 / ALPHA;
    let (c, b) = (for_candidate.max_wealth(), for_baseline.max_wealth());
    let answer = match (c >= threshold, b >= threshold) {
        (true, false) => "candidate",
        (false, true) => "baseline",
        _ => "inconclusive",
    };
    Ok(object([
        ("answer", text(answer)),
        ("alpha", num(ALPHA)),
        ("pairs_used", num(used)),
        ("e_candidate", num(c)),
        ("e_baseline", num(b)),
        ("threshold", num(threshold)),
        (
            "statistic",
            text("ONS betting e-process on the paired crossing, two-sided, alpha/2 each way"),
        ),
    ]))
}

fn arm_tree(arm: &Arm, rows: &[Row], pick: impl Fn(&Row) -> &ArmResult) -> Tree {
    let counts = Status::ALL
        .iter()
        .map(|s| {
            let n = rows.iter().filter(|r| pick(r).status == *s).count();
            (s.as_str().to_owned(), num(n))
        })
        .collect();
    object([
        ("design", text(&arm.path)),
        ("model_id", text(&arm.model_id)),
        ("design_document", arm.document.clone()),
        ("front_radius_m", num(arm.cart.front_radius_m)),
        ("mass_kg", num(arm.cart.mass_kg)),
        ("counts", Tree::Obj(counts)),
    ])
}

fn finish(cx: &DispatchCx, req: &ResolvedRequest, c: &Checked) -> Result<Envelope, HandlerFault> {
    let indices: Vec<u64> = match c.only {
        Some(w) => vec![w],
        None => (0..c.worlds).collect(),
    };
    let clock = std::time::Instant::now();
    let (rows, cancelled) = run_worlds(cx, c, &indices);
    let wall_s = clock.elapsed().as_secs_f64();

    let mut total = Pairs::default();
    let mut by_lip: Vec<(u32, Pairs)> = LIPS_MM.iter().map(|&l| (l, Pairs::default())).collect();
    let mut by_cell: Vec<((f64, f64), Pairs)> = PAYLOADS_KG
        .iter()
        .flat_map(|&p| FRICTIONS.iter().map(move |&m| ((p, m), Pairs::default())))
        .collect();
    for row in &rows {
        total.add(row);
        if let Some((_, p)) = by_lip.iter_mut().find(|(l, _)| *l == row.lip_mm) {
            p.add(row);
        }
        let key = (row.world.payload_kg, row.world.mu);
        if let Some((_, p)) = by_cell.iter_mut().find(|(k, _)| *k == key) {
            p.add(row);
        }
    }
    let wins = |pick: fn(&Pairs) -> u64| {
        Tree::Arr(
            by_lip
                .iter()
                .filter(|(_, p)| pick(p) > 0)
                .map(|(l, _)| num(l))
                .collect(),
        )
    };
    let at_12 = by_lip
        .iter()
        .find(|(l, _)| *l == 12)
        .map_or_else(Pairs::default, |(_, p)| *p);
    let answer = object([
        ("baseline_wins", num(total.baseline_only)),
        ("candidate_wins", num(total.candidate_only)),
        ("baseline_wins_at_lips_mm", wins(|p| p.baseline_only)),
        ("candidate_wins_at_lips_mm", wins(|p| p.candidate_only)),
        ("at_12_mm", Tree::Obj(at_12.tree())),
    ]);

    let mut digest_text = format!(
        "frob.eval.compare/1|{}|{}|{}",
        c.baseline.model_id, c.candidate.model_id, c.seed
    );
    let row_trees = rows
        .iter()
        .map(|r| {
            let _ = write!(digest_text, "|{}:{}", r.index, r.digest);
            object([
                ("world", num(r.index)),
                ("lip_mm", num(r.lip_mm)),
                ("mu", num(r.world.mu)),
                ("payload_kg", num(r.world.payload_kg)),
                ("payload_x_m", num(r.world.payload_x_m)),
                ("baseline", text(r.baseline.status.as_str())),
                ("candidate", text(r.candidate.status.as_str())),
                ("digest", text(r.digest)),
            ])
        })
        .collect();
    let digest = hash_blob(digest_text.as_bytes());
    let refusals = rows
        .iter()
        .flat_map(|r| {
            [("baseline", &r.baseline), ("candidate", &r.candidate)]
                .into_iter()
                .filter_map(move |(arm, a)| {
                    a.refusal.as_ref().map(|reason| {
                        object([
                            ("world", num(r.index)),
                            ("arm", text(arm)),
                            ("reason", text(reason)),
                        ])
                    })
                })
        })
        .collect();
    let lip_rows = by_lip
        .iter()
        .map(|(l, p)| with(vec![("lip_mm".into(), num(l))], p.tree()))
        .collect();
    let cell_rows = by_cell
        .iter()
        .map(|((kg, mu), p)| {
            with(
                vec![("payload_kg".into(), num(kg)), ("mu".into(), num(mu))],
                p.tree(),
            )
        })
        .collect();
    let steps = c
        .steps
        .iter()
        .map(|h| text(format!("{}/{}", h.num(), h.den())))
        .collect();
    let result = object([
        ("task", text(TASK)),
        ("tier", text("referee")),
        ("start", text(c.start)),
        ("run_seed", text(c.seed)),
        ("worlds", num(c.worlds)),
        ("worlds_run", num(rows.len())),
        (
            "outcome",
            text(if cancelled { "cancelled" } else { "completed" }),
        ),
        (
            "contact_profile",
            profile_tree(c.profile, c.profile.profile.step, &sill::LAWS),
        ),
        ("steps", Tree::Arr(steps)),
        ("horizon_s", num(frob_fsim::referee::sill::HORIZON_S)),
        ("baseline", arm_tree(&c.baseline, &rows, |r| &r.baseline)),
        ("candidate", arm_tree(&c.candidate, &rows, |r| &r.candidate)),
        ("pairs", Tree::Obj(total.tree())),
        ("verdict", verdict(&rows)?),
        ("answer", answer),
        ("by_lip", Tree::Arr(lip_rows)),
        ("by_payload_friction", Tree::Arr(cell_rows)),
        ("rows", Tree::Arr(row_trees)),
        ("refusals", Tree::Arr(refusals)),
        ("digest", text(digest)),
        ("wall_s", num(wall_s)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    let claims = ClaimProduct::synthetic_leaf(
        ClaimKind::DesignComparison,
        InputRef::new(digest, "/result"),
        Scope::default(),
        TierMeet::Referee,
        DetClass::D2PerBackend,
        FlagSet::new(),
    );
    let model_id = format!(
        "m:{}",
        hash_blob(format!("{}|{}", c.baseline.model_id, c.candidate.model_id).as_bytes())
    );
    let evidence = EvidenceBlock::from_claim_product(&claims, &model_id)
        .map_err(unmapped)?
        .with_seed(c.seed);
    let body = JsonBody::from_term(&result).map_err(unmapped)?;
    Envelope::completed(&req.verb, body, evidence, Cost::ZERO).map_err(unmapped)
}

/// The answer to a comparison of two designs whose files are in `root`.
#[cfg(test)]
pub(super) fn answer_at(req: &ResolvedRequest, root: &Path) -> Result<Tree, HandlerFault> {
    let envelope = finish(&DispatchCx::new(), req, &check(req, root)?)?;
    match envelope.outcome() {
        crate::envelope::Outcome::Completed { result, .. } => Ok(result.tree().clone()),
        other => Err(unmapped(format!("{other:?}"))),
    }
}

#[cfg(test)]
#[path = "eval_compare_tests.rs"]
mod tests;
