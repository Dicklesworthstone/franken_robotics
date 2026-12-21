#![deny(unsafe_code)]

//! The twelve decision shortcuts of §25.4.7 as permanent fixtures (`N25a-08`).
//!
//! Each shortcut is a rule about a family of designs that sounds right and has a smallest case
//! that breaks it. `truth_nn` computes the right answer from the fixture's `case` alone;
//! `shortcut_nn` applies the tempting rule to the same case and returns the wrong answer, so it
//! is the plant that CX-270 to CX-281 name. Fixtures are in `tests/fixtures/mission/shortcuts/`.
//!
//! All arithmetic is on exact rationals (class D0). The cases are stipulated, not measured, so
//! every result is labelled synthetic. Row 10 has no evaluator until the four pad laws exist
//! (`N25c-13`, M3).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use frob_cert::rational::Rational;
use frob_core::evidence::DetClass;
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, admit};
use frob_core::testkit::registry::Control;

use crate::compendium::d6;
use crate::compendium::rat::{Rat, r, ri};
use crate::control_runner::{ControlEval, verify_synthetic_fixture};
use crate::pilots::stance::{self, StanceDesign, StanceWrench};
use crate::tiers::{self, Budget, Ctx, Entry, Measured, Milestone, Site, TableError, TierTable};

/// Workspace-relative directory of the twelve fixture files.
pub const FIXTURE_DIR: &str = "tests/fixtures/mission/shortcuts";
/// Target prefix of the plants in the counterexample catalogue.
pub const TARGET_PREFIX: &str = "frob_conformance::fixtures::shortcuts::shortcut_";
/// Why row 10 is skipped: its truth is a count over the four pad laws of `N25c-13`.
pub const ROW_10_PENDING: &str = "due: M3, N25c-13";
/// Why CX-272's control stays stale: nothing raises the refusals it expects yet.
const ROW_03_PENDING: &str =
    "FROB-REF-826 and FROB-REF-881 are raised by the pusher battery (BD-131, N25a-03), not built";

const GATE: &str = "GATE-AUGUR-01";
const FIELDS: [&str; 10] = [
    "kind",
    "id",
    "cx",
    "ka",
    "shortcut",
    "case",
    "truth",
    "replacement",
    "due",
    "mechanism",
];

/// An answer: a verdict and the exact numbers behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub verdict: String,
    pub values: BTreeMap<String, String>,
}

impl Outcome {
    fn new<const N: usize>(verdict: &str, values: [(&str, String); N]) -> Self {
        Self {
            verdict: verdict.to_owned(),
            values: values.map(|(k, v)| (k.to_owned(), v)).into(),
        }
    }

    fn from_json(v: &Json<'_>) -> Result<Self, String> {
        let members = v.as_object().ok_or("an answer must be an object")?;
        let mut verdict = None;
        let mut values = BTreeMap::new();
        for m in members {
            let value = text(&m.value)?.to_owned();
            if m.name == "verdict" {
                verdict = Some(value);
            } else {
                if !m.name.starts_with("set_") {
                    parse_rat(&value)?;
                }
                values.insert(m.name.clone(), value);
            }
        }
        Ok(Self {
            verdict: verdict.ok_or("an answer needs a verdict")?,
            values,
        })
    }

    /// The value recorded under `key`, or an empty string.
    #[must_use]
    pub fn value(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.verdict)?;
        for (i, (k, v)) in self.values.iter().enumerate() {
            write!(f, "{}{k}={v}", if i == 0 { ": " } else { ", " })?;
        }
        Ok(())
    }
}

/// A truth evaluator or a shortcut: the fixture's `case` in, an answer out.
pub type Evaluator = fn(&Json<'_>) -> Result<Outcome, String>;

/// One row of the battery.
pub struct Shortcut {
    /// File stem: two-digit row number and name.
    pub id: &'static str,
    pub cx: &'static str,
    /// Entry of the known-answer tier: the row's KA number, or CX-275 for row 6, which has none.
    pub entry: &'static str,
    /// Gate of the mechanism that must refuse the shortcut, beside `GATE-AUGUR-01`.
    pub mechanism_gate: &'static str,
    /// BLAKE3 digest of the fixture file.
    pub digest: &'static str,
    /// `(truth, shortcut)`; absent while row 10's laws do not exist.
    pub evaluators: Option<(Evaluator, Evaluator)>,
}

impl Shortcut {
    #[must_use]
    pub fn path(&self) -> String {
        format!("{FIXTURE_DIR}/{}.json", self.id)
    }

    /// The known-answer row the fixture checks; empty for row 6.
    #[must_use]
    pub fn ka(&self) -> &'static str {
        tiers::select::row_stem(self.entry)
            .strip_prefix("KA-")
            .map_or("", |_| tiers::select::row_stem(self.entry))
    }
}

macro_rules! row {
    ($id:literal, $cx:literal, $entry:literal, $gate:literal, $digest:literal, $evaluators:expr) => {
        Shortcut {
            id: $id,
            cx: $cx,
            entry: $entry,
            mechanism_gate: $gate,
            digest: $digest,
            evaluators: $evaluators,
        }
    };
}

/// The twelve rows in table order, with the digests of their fixture files.
pub static ROWS: [Shortcut; 12] = [
    row!(
        "01-midpoint",
        "CX-270",
        "ka:KA-627@host",
        "GATE-AUGUR-02",
        "6667630ea8758ae896ea347a1dad59a5b79af380395b885e5504b58974c54ef8",
        Some((truth_01, shortcut_01))
    ),
    row!(
        "02-pairwise-labels",
        "CX-271",
        "ka:KA-644@host",
        "GATE-AUGUR-19",
        "b60f746c7da02f5c8a80a81ad1346ed0cff7ab2bc072fc331663e275d285de6d",
        Some((truth_02, shortcut_02))
    ),
    row!(
        "03-shared-command",
        "CX-272",
        "ka:KA-628@host",
        "GATE-AUGUR-04",
        "19496a6e1aeda44e18e7e44eb0310d583488faaad3206489ba8d2c1215169245",
        Some((truth_03, shortcut_03))
    ),
    row!(
        "04-passive-allocation",
        "CX-273",
        "ka:KA-626@host",
        "GATE-AUGUR-02",
        "b74dcd5d9b08b52a5f20e7dbb4f14393e1ff7fd3bb5b1f5b4cd54a3728bdfb3a",
        Some((truth_04, shortcut_04))
    ),
    row!(
        "05-polygon-and-capacity",
        "CX-274",
        "ka:KA-625@host",
        "GATE-AUGUR-02",
        "c301cfc2d0527b058d396c63e2cc831cb63fe2cd59ac0c4211bb140e0054ce6a",
        Some((truth_05, shortcut_05))
    ),
    row!(
        "06-sampled-cell",
        "CX-275",
        "cx:CX-275@host",
        "GATE-AUGUR-01",
        "bed516a36b74b5261f715b3faddacf962c58a127bf95fafad09eb60d7958e4d1",
        Some((truth_06, shortcut_06))
    ),
    row!(
        "07-product-of-rates",
        "CX-276",
        "ka:KA-631@host",
        "GATE-AUGUR-01",
        "8c1f21531ab04facd56d8688c8bfb97c3596678de6b11814729e3c0ee22706bf",
        Some((truth_07, shortcut_07))
    ),
    row!(
        "08-separate-projections",
        "CX-277",
        "ka:KA-641@host",
        "GATE-AUGUR-16",
        "d5ddc4bbf7c1e1e0652ba548ffa8e8999c166ea6c699f11d1e065175cac7048e",
        Some((truth_08, shortcut_08))
    ),
    row!(
        "09-additive-peak",
        "CX-278",
        "ka:KA-643@host",
        "GATE-AUGUR-17",
        "d4a64ebe9e8cf15fa039e02df3430fbf542ae8701625a7e21ae68271a12eaa65",
        Some((truth_09, shortcut_09))
    ),
    row!(
        "10-pad-probe",
        "CX-279",
        "ka:KA-639@host",
        "GATE-AUGUR-11",
        "5dae7757c2c06e64b7f1660f4d8d480c578dab0b5894986eb4da5acfddae2278",
        None
    ),
    row!(
        "11-root-is-mechanism",
        "CX-280",
        "ka:KA-654@host",
        "GATE-AUGUR-17",
        "d88daff369d4ba5ae0529e35ec2f5d2b92762cfd6de6552ac982532a69f3cad8",
        Some((truth_11, shortcut_11))
    ),
    row!(
        "12-bracket-direction",
        "CX-281",
        "ka:KA-651@host",
        "GATE-AUGUR-20",
        "d7d02572ef6f2eab928f56285b580476fa85975579724ad36575a263b55fdcb8",
        Some((truth_12, shortcut_12))
    ),
];

// ---------------------------------------------------------------------------
// Reading a case
// ---------------------------------------------------------------------------

fn text<'a>(v: &'a Json<'_>) -> Result<&'a str, String> {
    v.as_str().ok_or_else(|| "expected a string".to_owned())
}

/// An exact rational written as `n` or as a reduced `n/d`.
fn parse_rat(s: &str) -> Result<Rat, String> {
    let int = |t: &str| t.parse::<i64>().ok();
    let value = match s.split_once('/') {
        Some((n, d)) => int(n).zip(int(d).filter(|d| *d > 0)).map(|(n, d)| r(n, d)),
        None => int(s).map(ri),
    };
    value
        .filter(|q| q.to_string() == s)
        .ok_or_else(|| format!("`{s}` is not a reduced exact rational"))
}

fn field<'a, 'j>(case: &'a Json<'j>, key: &str) -> Result<&'a Json<'j>, String> {
    case.get(key)
        .map(|v| &v.value)
        .ok_or_else(|| format!("missing `{key}`"))
}

fn rat(case: &Json<'_>, key: &str) -> Result<Rat, String> {
    parse_rat(text(field(case, key)?)?).map_err(|e| format!("{key}: {e}"))
}

fn list<'a, 'j>(case: &'a Json<'j>, key: &str) -> Result<Vec<&'a Json<'j>>, String> {
    let items = field(case, key)?
        .as_array()
        .ok_or_else(|| format!("`{key}` must be an array"))?;
    Ok(items.iter().map(|v| &v.value).collect())
}

fn rats<const N: usize>(case: &Json<'_>, key: &str) -> Result<[Rat; N], String> {
    rat_vec(case, key)?
        .try_into()
        .map_err(|_| format!("`{key}` must hold {N} values"))
}

fn rat_vec(case: &Json<'_>, key: &str) -> Result<Vec<Rat>, String> {
    list(case, key)?
        .into_iter()
        .map(|v| parse_rat(text(v)?))
        .collect()
}

fn count(case: &Json<'_>, key: &str) -> Result<usize, String> {
    text(field(case, key)?)?
        .parse()
        .map_err(|_| format!("`{key}` must be a count"))
}

fn index(n: usize) -> Rat {
    ri(i64::try_from(n).expect("small fixture index"))
}

/// The same number in the certificate crate's rational type, which the stance pilot uses.
fn cert(v: &Rat) -> Result<Rational, String> {
    Rational::parse_slash_strict(&v.to_string()).map_err(|e| e.to_string())
}

fn fail<T>(why: &str) -> Result<T, String> {
    Err(why.to_owned())
}

// ---------------------------------------------------------------------------
// Row 1: the midpoint of two feasible designs is feasible (CX-270, KA-627)
// ---------------------------------------------------------------------------

struct Midpoint {
    ends: [Rat; 2],
    e: Rat,
    w: Rat,
    pair_cap: Rat,
}

/// Feet at (±1 − e, ±1) m: the positive-x pair carries W(1 + e)/2 and the other pair the rest.
fn midpoint(case: &Json<'_>) -> Result<Midpoint, String> {
    let designs = list(case, "designs")?;
    let [a, b] = designs.as_slice() else {
        return fail("expected two designs");
    };
    let a = (rat(a, "e")?, rat(a, "w_n")?);
    let b = (rat(b, "e")?, rat(b, "w_n")?);
    let pair_cap = &ri(2) * &rat(case, "foot_cap_n")?;
    if !pair_fits(&a.0, &a.1, &pair_cap) || !pair_fits(&b.0, &b.1, &pair_cap) {
        return fail("both designs must be feasible");
    }
    let (e, w) = d6::midpoint_2d((&a.0, &a.1), (&b.0, &b.1));
    Ok(Midpoint {
        ends: [
            d6::shifted_feet_positive_pair_force(&a.0, &a.1),
            d6::shifted_feet_positive_pair_force(&b.0, &b.1),
        ],
        e,
        w,
        pair_cap,
    })
}

fn pair_fits(e: &Rat, w: &Rat, cap: &Rat) -> bool {
    let front = d6::shifted_feet_positive_pair_force(e, w);
    let rear = w - &front;
    !front.is_neg() && !rear.is_neg() && front <= *cap && rear <= *cap
}

fn midpoint_answer(m: &Midpoint, force: &Rat, fits: bool) -> Outcome {
    Outcome::new(
        if fits { "feasible" } else { "infeasible" },
        [
            ("midpoint_e", m.e.to_string()),
            ("midpoint_w_n", m.w.to_string()),
            ("positive_pair_n", force.to_string()),
            ("pair_cap_n", m.pair_cap.to_string()),
        ],
    )
}

/// Moment balance at the midpoint itself.
pub fn truth_01(case: &Json<'_>) -> Result<Outcome, String> {
    let m = midpoint(case)?;
    let force = d6::shifted_feet_positive_pair_force(&m.e, &m.w);
    Ok(midpoint_answer(
        &m,
        &force,
        pair_fits(&m.e, &m.w, &m.pair_cap),
    ))
}

/// Interpolates the two feasible designs' forces linearly.
pub fn shortcut_01(case: &Json<'_>) -> Result<Outcome, String> {
    let m = midpoint(case)?;
    let force = &(&m.ends[0] + &m.ends[1]) * &r(1, 2);
    let fits = force <= m.pair_cap;
    Ok(midpoint_answer(&m, &force, fits))
}

// ---------------------------------------------------------------------------
// Row 2: pairwise compatible variants can share a controller (CX-271, KA-644)
// ---------------------------------------------------------------------------

/// `a·x + b·y >= c`.
type HalfPlane = [Rat; 3];

/// Corners of the command square cut by `planes`. The square is bounded, so the set is empty
/// exactly when it has no corner.
fn corners(square: &[Rat; 2], planes: &[&HalfPlane]) -> Vec<[Rat; 2]> {
    let [lo, hi] = square;
    let side = |a, b, c: Rat| [ri(a), ri(b), c];
    let sides = [
        side(1, 0, lo.clone()),
        side(0, 1, lo.clone()),
        side(-1, 0, -hi),
        side(0, -1, -hi),
    ];
    let all: Vec<&HalfPlane> = sides.iter().chain(planes.iter().copied()).collect();
    let mut found = Vec::new();
    for (i, p) in all.iter().enumerate() {
        for q in &all[i + 1..] {
            let det = &(&p[0] * &q[1]) - &(&q[0] * &p[1]);
            if det.is_zero() {
                continue;
            }
            let x = &(&(&p[2] * &q[1]) - &(&q[2] * &p[1])) / &det;
            let y = &(&(&p[0] * &q[2]) - &(&q[0] * &p[2])) / &det;
            if all.iter().all(|h| &(&h[0] * &x) + &(&h[1] * &y) >= h[2]) {
                found.push([x, y]);
            }
        }
    }
    found
}

struct Variants {
    square: [Rat; 2],
    needs: Vec<HalfPlane>,
}

impl Variants {
    fn read(case: &Json<'_>) -> Result<Self, String> {
        let square = rats(case, "command_range")?;
        let needs: Vec<HalfPlane> = list(case, "variants")?
            .into_iter()
            .map(|v| rats(v, "a_b_c"))
            .collect::<Result<_, _>>()?;
        if !(2..=6).contains(&needs.len()) {
            return fail("expected two to six variants");
        }
        Ok(Self { square, needs })
    }

    fn compatible(&self, members: &[usize]) -> bool {
        let planes: Vec<&HalfPlane> = members.iter().map(|&i| &self.needs[i]).collect();
        !corners(&self.square, &planes).is_empty()
    }

    fn compatible_pairs(&self) -> (usize, usize) {
        let n = self.needs.len();
        let pairs = (0..n).flat_map(|i| (i + 1..n).map(move |j| [i, j]));
        let good = pairs.filter(|p| self.compatible(p)).count();
        (good, n * (n - 1) / 2)
    }

    /// Fewest labels such that the variants sharing a label share a command.
    fn labels_needed(&self) -> Option<usize> {
        let n = self.needs.len();
        (1..=n).find(|&k| {
            let codes = k.pow(u32::try_from(n).expect("few variants"));
            (0..codes).any(|code| {
                let label = |i: usize| code / k.pow(u32::try_from(i).expect("few variants")) % k;
                (0..k).all(|l| {
                    let members: Vec<usize> = (0..n).filter(|&i| label(i) == l).collect();
                    self.compatible(&members)
                })
            })
        })
    }
}

/// Finds the fewest labels, and what the last variant allows against what the others need.
pub fn truth_02(case: &Json<'_>) -> Result<Outcome, String> {
    let v = Variants::read(case)?;
    let labels = v.labels_needed().ok_or("a variant has no command at all")?;
    let (last, others) = v.needs.split_last().expect("at least two variants");
    let others: Vec<&HalfPlane> = others.iter().collect();
    let least = corners(&v.square, &others)
        .iter()
        .map(|[x, y]| -&(&(&last[0] * x) + &(&last[1] * y)))
        .min()
        .ok_or("the other variants conflict already")?;
    Ok(Outcome::new(
        if labels == 1 {
            "shared command exists"
        } else {
            "no shared command"
        },
        [
            ("compatible_pairs", v.compatible_pairs().0.to_string()),
            ("labels_needed", labels.to_string()),
            ("others_need_sum", least.to_string()),
            ("last_allows_sum", (-&last[2]).to_string()),
        ],
    ))
}

/// Infers a shared controller from pairwise compatibility.
pub fn shortcut_02(case: &Json<'_>) -> Result<Outcome, String> {
    let v = Variants::read(case)?;
    let (good, pairs) = v.compatible_pairs();
    let shared = good == pairs;
    Ok(Outcome::new(
        if shared {
            "shared command exists"
        } else {
            "no shared command"
        },
        [
            ("compatible_pairs", good.to_string()),
            (
                "labels_needed",
                if shared { 1 } else { v.needs.len() }.to_string(),
            ),
        ],
    ))
}

// ---------------------------------------------------------------------------
// Row 3: a command for each design is a command for the family (CX-272, KA-628)
// ---------------------------------------------------------------------------

struct Pusher {
    gain: [Rat; 2],
    command: [Rat; 2],
    /// What `g·u` must reach, and must not exceed, over every offset `d`.
    reach: [Rat; 2],
}

fn pusher(case: &Json<'_>) -> Result<Pusher, String> {
    let gain: [Rat; 2] = rats(case, "gain")?;
    let offset: [Rat; 2] = rats(case, "offset")?;
    let target: [Rat; 2] = rats(case, "target")?;
    if !gain[0].is_pos() || !target[0].is_pos() {
        return fail("gains and targets must be positive, so that max(0, g*u - d) = g*u - d");
    }
    Ok(Pusher {
        reach: [&target[0] + &offset[1], &target[1] + &offset[0]],
        gain,
        command: rats(case, "command")?,
    })
}

/// One command for every build: the weakest build sets the least, the strongest the most.
pub fn truth_03(case: &Json<'_>) -> Result<Outcome, String> {
    let p = pusher(case)?;
    let least = (&p.reach[0] / &p.gain[0]).max(p.command[0].clone());
    let most = (&p.reach[1] / &p.gain[1]).min(p.command[1].clone());
    Ok(Outcome::new(
        if least <= most {
            "shared command exists"
        } else {
            "no shared command"
        },
        [
            ("needs_at_least", least.to_string()),
            ("allows_at_most", most.to_string()),
        ],
    ))
}

/// Offers "for every build a command" as "a command for every build".
pub fn shortcut_03(case: &Json<'_>) -> Result<Outcome, String> {
    let p = pusher(case)?;
    let [from, to] = [&p.reach[0] / &p.gain[1], &p.reach[0] / &p.gain[0]];
    let each_build =
        p.reach[0] <= p.reach[1] && to <= p.command[1] && &p.reach[1] / &p.gain[1] >= p.command[0];
    Ok(Outcome::new(
        if each_build {
            "shared command exists"
        } else {
            "no shared command"
        },
        [
            ("commands_from", from.to_string()),
            ("commands_to", to.to_string()),
        ],
    ))
}

// ---------------------------------------------------------------------------
// Row 4: a feasible allocation exists, so the body is admitted (CX-273, KA-626)
// ---------------------------------------------------------------------------

fn stance_case(case: &Json<'_>) -> Result<(StanceDesign, StanceWrench), String> {
    let caps: [Rat; 4] = rats(case, "ratings_n")?;
    let [a, b, c, d] = caps.each_ref().map(cert);
    Ok((
        StanceDesign {
            u: cert(&rat(case, "u_per_m")?)?,
            v: cert(&rat(case, "v_per_m")?)?,
            capacities: [a?, b?, c?, d?],
        },
        wrench(case, false, false)?,
    ))
}

fn wrench(case: &Json<'_>, flip_x: bool, flip_y: bool) -> Result<StanceWrench, String> {
    let signed = |key, flip| -> Result<Rational, String> {
        let v = cert(&rat(case, key)?)?;
        Ok(if flip { v.negate() } else { v })
    };
    Ok(StanceWrench {
        weight: signed("weight_n", false)?,
        px: signed("px_nm", flip_x)?,
        py: signed("py_nm", flip_y)?,
    })
}

fn stance_answer(d: &StanceDesign, forces: &[Rational; 4]) -> Outcome {
    let fits = forces.iter().zip(&d.capacities).all(|(f, c)| f <= c);
    let [pp, pm, mp, mm] = forces.each_ref().map(Rational::to_slash_string);
    Outcome::new(
        if fits { "admitted" } else { "rejected" },
        [
            ("f_pp_n", pp),
            ("f_pm_n", pm),
            ("f_mp_n", mp),
            ("f_mm_n", mm),
        ],
    )
}

/// The forces that the equal-spring suspension itself produces.
pub fn truth_04(case: &Json<'_>) -> Result<Outcome, String> {
    let (d, w) = stance_case(case)?;
    Ok(stance_answer(&d, &stance::passive_spring_forces(&d, &w)))
}

/// Credits the passive body with an allocation that only an actuated one can command.
pub fn shortcut_04(case: &Json<'_>) -> Result<Outcome, String> {
    let (d, w) = stance_case(case)?;
    let forces = stance::interval_feasible_allocation(&d, &w).ok_or("no active allocation fits")?;
    Ok(stance_answer(&d, &forces))
}

// ---------------------------------------------------------------------------
// Row 5: support polygon plus total capacity (CX-274, KA-625)
// ---------------------------------------------------------------------------

/// The exact recount of the stance grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceCounts {
    pub bodies: usize,
    /// Bodies whose per-foot ratings and moment balance cover every load vertex.
    pub covered: usize,
    /// Bodies the polygon-plus-capacity screen accepts.
    pub screen_accepts: usize,
    /// Accepted by the screen and rejected by the exact model.
    pub false_accepts: Vec<StanceDesign>,
}

/// Classify every body of row 5's grid with the exact model and with the screen.
pub fn count_stance_grid(case: &Json<'_>) -> Result<StanceCounts, String> {
    let axis =
        |key| -> Result<Vec<Rational>, String> { rat_vec(case, key)?.iter().map(cert).collect() };
    let (us, vs, ratings) = (axis("u_per_m")?, axis("v_per_m")?, axis("ratings_n")?);
    let vertices = load_vertices(case)?;
    let mut counts = StanceCounts {
        bodies: 0,
        covered: 0,
        screen_accepts: 0,
        false_accepts: Vec::new(),
    };
    let k = ratings.len();
    for u in &us {
        for v in &vs {
            for code in 0..k.pow(4) {
                let foot = |place: u32| ratings[code / k.pow(place) % k].clone();
                let body = StanceDesign {
                    u: u.clone(),
                    v: v.clone(),
                    capacities: [foot(3), foot(2), foot(1), foot(0)],
                };
                counts.bodies += 1;
                let exact = stance::exact_covers_mission(&body, &vertices);
                counts.covered += usize::from(exact);
                if stance::weak_screen_covers_mission(&body, &vertices) {
                    counts.screen_accepts += 1;
                    if !exact {
                        counts.false_accepts.push(body);
                    }
                }
            }
        }
    }
    Ok(counts)
}

fn load_vertices(case: &Json<'_>) -> Result<[StanceWrench; 4], String> {
    Ok([
        wrench(case, false, false)?,
        wrench(case, false, true)?,
        wrench(case, true, false)?,
        wrench(case, true, true)?,
    ])
}

/// Per-foot ratings and moment balance together, at all four load vertices.
pub fn truth_05(case: &Json<'_>) -> Result<Outcome, String> {
    let c = count_stance_grid(case)?;
    Ok(Outcome::new(
        "exact count",
        [
            ("bodies", c.bodies.to_string()),
            ("covered", c.covered.to_string()),
            ("screen_false_accepts", c.false_accepts.len().to_string()),
        ],
    ))
}

/// Accepts a body whose polygon contains the load and whose ratings sum to the weight.
pub fn shortcut_05(case: &Json<'_>) -> Result<Outcome, String> {
    let c = count_stance_grid(case)?;
    Ok(Outcome::new(
        "screen count",
        [
            ("bodies", c.bodies.to_string()),
            ("covered", c.screen_accepts.to_string()),
        ],
    ))
}

// ---------------------------------------------------------------------------
// Row 6: failed samples exclude the cell (CX-275)
// ---------------------------------------------------------------------------

struct SampledCell {
    failing_samples: usize,
    /// A feasible end of the stance cell, which refutes its exclusion.
    feasible_end: Option<Rat>,
    docking_failures: usize,
    docking_on_boundary: usize,
}

fn sampled_cell(case: &Json<'_>) -> Result<SampledCell, String> {
    let s = field(case, "stance")?;
    let vertices = load_vertices(s)?;
    let u = cert(&rat(s, "u_per_m")?)?;
    let rating = cert(&rat(s, "rating_n")?)?;
    let feasible = |v: &Rat| -> Result<bool, String> {
        let body = StanceDesign {
            u: u.clone(),
            v: cert(v)?,
            capacities: [(); 4].map(|()| rating.clone()),
        };
        Ok(stance::exact_covers_mission(&body, &vertices))
    };
    let ends: [Rat; 2] = rats(s, "v_cell_per_m")?;
    let samples = rat_vec(s, "v_samples_per_m")?;
    let mut failing_samples = 0;
    for v in &samples {
        if *v < ends[0] || *v > ends[1] || feasible(v)? {
            return fail("every sample must lie in the cell and fail");
        }
        failing_samples += 1;
    }
    let mut feasible_end = None;
    for v in ends {
        if feasible(&v)? {
            feasible_end = Some(v);
            break;
        }
    }

    // Docking: a packet error eps is admitted iff eps < (U + 1/2)/4 (KA-501), so a grid point on
    // the boundary fails while every neighbourhood of it holds admitted points.
    let g = field(case, "docking")?;
    let (first, step) = (rat(g, "u_first")?, rat(g, "u_step")?);
    let (eps_step, mut docking_failures, mut docking_on_boundary) = (rat(g, "eps_step")?, 0, 0);
    for i in 0..count(g, "u_points")? {
        let limit = &(&(&first + &(&index(i) * &step)) + &r(1, 2)) * &r(1, 4);
        for j in 0..count(g, "eps_points")? {
            let eps = &index(j) * &eps_step;
            docking_failures += usize::from(eps >= limit);
            docking_on_boundary += usize::from(eps == limit);
        }
    }
    Ok(SampledCell {
        failing_samples,
        feasible_end,
        docking_failures,
        docking_on_boundary,
    })
}

/// Without a certificate over the whole cell the cell is unresolved; here a feasible end shows
/// that no such certificate exists.
pub fn truth_06(case: &Json<'_>) -> Result<Outcome, String> {
    let c = sampled_cell(case)?;
    let end = c.feasible_end.ok_or("the cell must hold a feasible end")?;
    Ok(Outcome::new(
        "unresolved",
        [
            ("failing_samples", c.failing_samples.to_string()),
            ("feasible_at_v_per_m", end.to_string()),
            (
                "docking_excluded",
                (c.docking_failures - c.docking_on_boundary).to_string(),
            ),
            ("docking_unresolved", c.docking_on_boundary.to_string()),
        ],
    ))
}

/// Excludes every cell whose samples failed.
pub fn shortcut_06(case: &Json<'_>) -> Result<Outcome, String> {
    let c = sampled_cell(case)?;
    Ok(Outcome::new(
        "excluded",
        [
            ("failing_samples", c.failing_samples.to_string()),
            ("docking_excluded", c.docking_failures.to_string()),
            ("docking_unresolved", "0".to_owned()),
        ],
    ))
}

// ---------------------------------------------------------------------------
// Row 7: stage rates multiply (CX-276, KA-631)
// ---------------------------------------------------------------------------

/// Worlds, failing worlds per stage, and the rate the product of marginals gives.
fn stage_rates(case: &Json<'_>) -> Result<(usize, usize, Rat), String> {
    let (worlds, failing) = (count(case, "worlds")?, count(case, "failing_per_stage")?);
    if failing == 0 || 2 * failing > worlds {
        return fail("each stage must fail in at least one and at most half of the worlds");
    }
    let marginal = &index(worlds - failing) / &index(worlds);
    Ok((worlds, failing, &marginal * &marginal))
}

/// Counts the worlds that pass both stages for every overlap of the two failing sets.
pub fn truth_07(case: &Json<'_>) -> Result<Outcome, String> {
    let (worlds, failing, independent) = stage_rates(case)?;
    let passes = |shift: usize| {
        (0..worlds)
            .filter(|w| *w >= failing && !(shift..shift + failing).contains(w))
            .count()
    };
    let rates: BTreeSet<Rat> = (0..=worlds - failing)
        .map(|shift| &index(passes(shift)) / &index(worlds))
        .collect();
    let (least, most) = (rates.first().expect("one"), rates.last().expect("one"));
    Ok(Outcome::new(
        if least == most {
            "fixed by the marginals"
        } else {
            "joint law required"
        },
        [
            ("rate_if_failures_differ", least.to_string()),
            ("rate_if_failures_coincide", most.to_string()),
            ("rate_if_independent", independent.to_string()),
        ],
    ))
}

/// Multiplies the two marginal rates.
pub fn shortcut_07(case: &Json<'_>) -> Result<Outcome, String> {
    let (_, _, independent) = stage_rates(case)?;
    Ok(Outcome::new(
        "fixed by the marginals",
        [("rate", independent.to_string())],
    ))
}

// ---------------------------------------------------------------------------
// Row 8: each projection covers its marginal outcomes (CX-277, KA-641)
// ---------------------------------------------------------------------------

type Pairs = BTreeSet<(bool, bool)>;

/// Outcomes change only at a threshold, and each piece holds its left end, so these points reach
/// every joint outcome.
fn joint_outcomes(case: &Json<'_>) -> Result<([Rat; 2], Pairs), String> {
    let at: [Rat; 2] = rats(case, "thresholds")?;
    let range: [Rat; 2] = rats(case, "z_range")?;
    let pairs = range
        .iter()
        .chain(&at)
        .filter(|z| **z >= range[0] && **z <= range[1])
        .map(|z| (*z >= at[0], *z >= at[1]))
        .collect();
    Ok((at, pairs))
}

fn outcome_answer<const N: usize>(pairs: &Pairs, extra: [(&str, String); N]) -> Outcome {
    let bit = |b: bool| if b { '1' } else { '0' };
    let set: Vec<String> = pairs
        .iter()
        .map(|&(a, b)| format!("{}{}", bit(a), bit(b)))
        .collect();
    let mut answer = Outcome::new(
        if pairs.contains(&(true, false)) {
            "(1, 0) admitted"
        } else {
            "(1, 0) unreachable"
        },
        extra,
    );
    answer.values.insert("set_a_b".to_owned(), set.join(" "));
    answer
}

/// The joint outcome set, and where only B succeeds.
pub fn truth_08(case: &Json<'_>) -> Result<Outcome, String> {
    let ([a, b], pairs) = joint_outcomes(case)?;
    Ok(outcome_answer(
        &pairs,
        [
            ("b_alone_from", b.to_string()),
            ("b_alone_below", a.to_string()),
        ],
    ))
}

/// Encloses each robot's outcomes separately and multiplies the enclosures.
pub fn shortcut_08(case: &Json<'_>) -> Result<Outcome, String> {
    let (_, pairs) = joint_outcomes(case)?;
    let boxed = pairs
        .iter()
        .flat_map(|&(a, _)| pairs.iter().map(move |&(_, b)| (a, b)))
        .collect();
    Ok(outcome_answer(&boxed, []))
}

// ---------------------------------------------------------------------------
// Row 9: local limits, and an additive peak rule (CX-278, KA-643)
// ---------------------------------------------------------------------------

struct Bus {
    fingers: usize,
    per_tick: usize,
    deadlines: [usize; 2],
}

fn bus(case: &Json<'_>) -> Result<Bus, String> {
    let ticks: Vec<usize> = list(case, "deadlines_ticks")?
        .into_iter()
        .map(|v| text(v)?.parse().map_err(|_| "bad deadline".to_owned()))
        .collect::<Result<_, String>>()?;
    let b = Bus {
        fingers: count(case, "fingers")?,
        per_tick: count(case, "fingers_powered_per_tick")?,
        deadlines: ticks.try_into().map_err(|_| "expected two deadlines")?,
    };
    if count(case, "powered_ticks_per_finger")? != 1 || !(1..=4).contains(&b.fingers) {
        return fail("expected one to four fingers that each need one powered tick");
    }
    Ok(b)
}

fn bus_answer(b: &Bus, schedules: [usize; 2]) -> Outcome {
    let feasible = b.deadlines.iter().zip(schedules).find(|(_, n)| *n > 0);
    Outcome::new(
        &feasible.map_or_else(
            || "no feasible deadline".to_owned(),
            |(t, _)| format!("feasible in {t} ticks"),
        ),
        [
            ("schedules_first_deadline", schedules[0].to_string()),
            ("schedules_second_deadline", schedules[1].to_string()),
        ],
    )
}

/// Counts the ways to give each finger its tick without exceeding the bus in any tick.
pub fn truth_09(case: &Json<'_>) -> Result<Outcome, String> {
    let b = bus(case)?;
    let schedules = b.deadlines.map(|ticks| {
        let digits = u32::try_from(b.fingers).expect("few fingers");
        (0..ticks.pow(digits))
            .filter(|code| {
                (0..ticks).all(|t| {
                    let powered = (0..digits).filter(|&f| code / ticks.pow(f) % ticks == t);
                    powered.count() <= b.per_tick
                })
            })
            .count()
    });
    Ok(bus_answer(&b, schedules))
}

/// Adds every finger's demand as if all fell in one tick.
pub fn shortcut_09(case: &Json<'_>) -> Result<Outcome, String> {
    let b = bus(case)?;
    let fits = usize::from(b.fingers <= b.per_tick);
    Ok(bus_answer(&b, [fits, fits]))
}

// ---------------------------------------------------------------------------
// Row 11: a root of the synthesis equations is a mechanism (CX-280, KA-654)
// ---------------------------------------------------------------------------

/// Checks both poses against the loop equations and returns each pose's orientation: the sign of
/// (B - A) x (O4 - A). B's height is given by its square and sign, so no root is taken.
fn assembly_signs(case: &Json<'_>) -> Result<[i64; 2], String> {
    let [ground, crank, coupler, rocker]: [Rat; 4] = rats(case, "ground_crank_coupler_rocker")?;
    // The diagonal A-O4 stays strictly inside these bounds, so B is never on the line A-O4 and
    // the orientation cannot change along one assembly circuit.
    if &ground + &crank >= &coupler + &rocker || &ground - &crank <= (&coupler - &rocker).abs() {
        return fail("the crank must turn fully without flattening the coupler and rocker");
    }
    let square = |v: &Rat| v * v;
    let mut signs = Vec::new();
    for pose in list(case, "poses")? {
        let along: Rat = rat(pose, "crank_cosine")?;
        if square(&along) != ri(1) {
            return fail("both poses have the crank on the ground line");
        }
        let a = &along * &crank;
        let (bx, by2) = (rat(pose, "b_x")?, rat(pose, "b_y_squared")?);
        let up = match text(field(pose, "b_side")?)? {
            "above" => 1,
            "below" => -1,
            other => return Err(format!("unknown side `{other}`")),
        };
        if &square(&(&bx - &a)) + &by2 != square(&coupler)
            || &square(&(&bx - &ground)) + &by2 != square(&rocker)
            || !by2.is_pos()
        {
            return fail("a pose does not satisfy the synthesis equations");
        }
        // (B - A) x (O4 - A) = -(B's height)(ground - a), and ground > crank.
        signs.push(-up);
    }
    signs
        .try_into()
        .map_err(|_| "expected two poses".to_owned())
}

/// Two roots with opposite orientation lie on different assembly circuits.
pub fn truth_11(case: &Json<'_>) -> Result<Outcome, String> {
    let [first, second] = assembly_signs(case)?;
    Ok(Outcome::new(
        if first == second {
            "one circuit"
        } else {
            "two circuits"
        },
        [
            ("orientation_first", first.to_string()),
            ("orientation_second", second.to_string()),
        ],
    ))
}

/// Accepts every root of the loop equations as a pose of one mechanism.
pub fn shortcut_11(case: &Json<'_>) -> Result<Outcome, String> {
    let roots = assembly_signs(case)?.len();
    Ok(Outcome::new(
        "one circuit",
        [("roots_accepted", roots.to_string())],
    ))
}

// ---------------------------------------------------------------------------
// Row 12: a Lie-bracket direction is reachable (CX-281, KA-651)
// ---------------------------------------------------------------------------

/// Displacement asked of `x_dot = b*u`, the range of `b*u`, and the bracket rank.
fn scalar_input(case: &Json<'_>) -> Result<(Rat, [Rat; 2], usize), String> {
    let b = rat(case, "input_field")?;
    let u: [Rat; 2] = rats(case, "input_range")?;
    let ends = [&b * &u[0], &b * &u[1]];
    let rates = [
        ends[0].clone().min(ends[1].clone()),
        ends[0].clone().max(ends[1].clone()),
    ];
    let shift = &rat(case, "to")? - &rat(case, "from")?;
    Ok((shift, rates, usize::from(!b.is_zero())))
}

/// Integrates the input: after time T the displacement lies in `T*[least, most]`.
pub fn truth_12(case: &Json<'_>) -> Result<Outcome, String> {
    let (shift, [least, most], rank) = scalar_input(case)?;
    let reachable =
        shift.is_zero() || (shift.is_pos() && most.is_pos()) || (shift.is_neg() && least.is_neg());
    Ok(Outcome::new(
        if reachable {
            "reachable"
        } else {
            "unreachable"
        },
        [
            ("bracket_rank", rank.to_string()),
            ("least_rate", least.to_string()),
        ],
    ))
}

/// Reads full bracket rank as reachability in both directions.
pub fn shortcut_12(case: &Json<'_>) -> Result<Outcome, String> {
    let (_, _, rank) = scalar_input(case)?;
    Ok(Outcome::new(
        if rank == 1 {
            "reachable"
        } else {
            "unreachable"
        },
        [("bracket_rank", rank.to_string())],
    ))
}

// ---------------------------------------------------------------------------
// The self-test, the control plants and the known-answer entries
// ---------------------------------------------------------------------------

/// What a fixture states, once the evaluators agree with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub truth: Outcome,
    pub shortcut: Outcome,
}

/// Check a fixture file: recorded digest, format, both evaluators, and that they differ.
pub fn check(row: &Shortcut, bytes: &[u8]) -> Result<Checked, String> {
    let digest = hash_blob(bytes).to_hex();
    if digest != row.digest {
        return Err(format!(
            "{}: digest {digest} is not the recorded {}",
            row.id, row.digest
        ));
    }
    self_test(row, bytes)
}

/// [`check`] without the digest: the stated numbers against the evaluators.
pub fn self_test(row: &Shortcut, bytes: &[u8]) -> Result<Checked, String> {
    let at = |e: String| format!("{}: {e}", row.id);
    let doc = admit(bytes, &Limits::default()).map_err(|e| at(e.to_string()))?;
    let root = doc.root();
    let names: Vec<&str> = root
        .as_object()
        .ok_or_else(|| at("expected an object".to_owned()))?
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    if names != FIELDS {
        return Err(at(format!("fields {names:?} are not {FIELDS:?}")));
    }
    for (key, want) in [
        ("kind", "synthetic"),
        ("id", row.id),
        ("cx", row.cx),
        ("ka", row.ka()),
    ] {
        let got = text(field(root, key).map_err(at)?).map_err(at)?;
        if got != want {
            return Err(at(format!("{key} is `{got}`, expected `{want}`")));
        }
    }
    let case = field(root, "case").map_err(at)?;
    let stated = Checked {
        truth: Outcome::from_json(field(root, "truth").map_err(at)?).map_err(at)?,
        shortcut: field(root, "shortcut")
            .and_then(|s| field(s, "answer"))
            .and_then(Outcome::from_json)
            .map_err(at)?,
    };
    if let Some((truth, shortcut)) = row.evaluators {
        for (name, got, want) in [
            ("truth", truth(case).map_err(at)?, &stated.truth),
            ("shortcut", shortcut(case).map_err(at)?, &stated.shortcut),
        ] {
            if got != *want {
                return Err(at(format!(
                    "{name} is `{got}`, the fixture states `{want}`"
                )));
            }
        }
    }
    if stated.truth == stated.shortcut {
        return Err(at("the shortcut agrees with the truth".to_owned()));
    }
    Ok(stated)
}

/// Read and check one fixture of the workspace at `root`.
pub fn load(root: &Path, row: &Shortcut) -> Result<Checked, String> {
    let path = verify_synthetic_fixture(root, &row.path())?;
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", row.path()))?;
    check(row, &bytes)
}

/// The row whose `shortcut_nn` a control plants, if its target is one of this module's.
#[must_use]
pub fn row_of_target(target: &str) -> Option<&'static Shortcut> {
    let number = target.strip_prefix(TARGET_PREFIX)?;
    ROWS.iter()
        .find(|row| row.id.split_once('-').map(|p| p.0) == Some(number))
}

/// Run a planted shortcut. The catch is the difference from the truth that the fixture states.
#[must_use]
pub fn plant(ctrl: &Control, root: &Path) -> Option<ControlEval> {
    let row = row_of_target(&ctrl.target)?;
    let stale = |detail: String| Some(ControlEval::Stale { detail });
    let c = match load(root, row) {
        Ok(checked) => checked,
        Err(why) => return stale(why),
    };
    let (t, s) = (&c.truth, &c.shortcut);
    let observed = match row.cx {
        "CX-270" => format!(
            "Midpoint requires {} N > {} N from positive-x foot pair; interpolation gives {} N",
            t.value("positive_pair_n"),
            t.value("pair_cap_n"),
            s.value("positive_pair_n")
        ),
        "CX-271" => format!(
            "Triple requires x + y >= {} > {} despite pairwise compatibility",
            t.value("others_need_sum"),
            t.value("last_allows_sum")
        ),
        "CX-272" => return stale(format!("shortcut `{s}`, truth `{t}`; {ROW_03_PENDING}")),
        "CX-273" => format!(
            "Passive suspension loads front foot to {} N, over the cap; the claimed allocation has {} N",
            t.value("f_pp_n"),
            s.value("f_pp_n")
        ),
        "CX-274" => format!(
            "Screen falsely admits {} of {} stance bodies",
            thousands(t.value("screen_false_accepts")),
            thousands(t.value("bodies"))
        ),
        "CX-275" => format!(
            "{} boundary cells of the docking grid stay unresolved; the samples alone exclude them",
            t.value("docking_unresolved")
        ),
        "CX-277" => format!(
            "Separate marginal enclosures fabricate unreachable outcome (1, 0): {} against {}",
            s.value("set_a_b"),
            t.value("set_a_b")
        ),
        "CX-278" => format!(
            "Additive peak rule falsely prunes the {} feasible two-tick finger schedules",
            t.value("schedules_second_deadline")
        ),
        "CX-280" => format!(
            "Two roots belong to disconnected assembly circuits: orientations {} and {}",
            t.value("orientation_first"),
            t.value("orientation_second")
        ),
        "CX-281" => format!(
            "Negative x is unreachable from 0: least rate {}, bracket rank {}",
            t.value("least_rate"),
            t.value("bracket_rank")
        ),
        _ => return stale(ROW_10_PENDING.to_owned()),
    };
    Some(ControlEval::Failed { observed })
}

fn thousands(digits: &str) -> String {
    match digits.len() {
        4..=6 => {
            let (head, tail) = digits.split_at(digits.len() - 3);
            format!("{head},{tail}")
        }
        _ => digits.to_owned(),
    }
}

fn run_row<const I: usize>(ctx: &mut Ctx) -> tiers::Outcome {
    let row = &ROWS[I];
    match load(&ctx.workspace_root, row) {
        Err(why) => tiers::Outcome::fail(why),
        Ok(_) if row.evaluators.is_none() => tiers::Outcome::Skipped {
            why: ROW_10_PENDING.to_owned(),
        },
        Ok(c) => tiers::Outcome::Pass {
            measured: Some(Measured::exact(
                row.id,
                c.truth.to_string(),
                "exact",
                format!("== fixture truth; shortcut answers `{}`", c.shortcut),
            )),
            determinism: Some(DetClass::D0Exact),
            synthetic: true,
        },
    }
}

/// Add the twelve fixtures to the known-answer tier under `GATE-AUGUR-01`.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let runs: [fn(&mut Ctx) -> tiers::Outcome; 12] = [
        run_row::<0>,
        run_row::<1>,
        run_row::<2>,
        run_row::<3>,
        run_row::<4>,
        run_row::<5>,
        run_row::<6>,
        run_row::<7>,
        run_row::<8>,
        run_row::<9>,
        run_row::<10>,
        run_row::<11>,
    ];
    let mut entries = base.entries().to_vec();
    entries.extend(ROWS.iter().zip(runs).map(|(row, run)| Entry {
        id: row.entry,
        tier: base.tier(),
        site: Site::Host,
        gates: &[GATE],
        controls: &[],
        milestone: if row.evaluators.is_some() {
            Milestone::M1
        } else {
            Milestone::M3
        },
        budget: Budget::DEFAULT,
        target_count: None,
        run,
    }));
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
