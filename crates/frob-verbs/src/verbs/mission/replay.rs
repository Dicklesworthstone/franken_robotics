//! Bind an independently audited query to the request that is being replayed.
//!
//! Proof validity alone does not say which half-width, gain or load the user
//! asked about. Reconstruct the statement from the original mission and the
//! selected region, without repeating a search or solving a linear program.

use super::{
    ExactMissionDoc, MissionBody, RatInterval, Tree, VerifiedArtifact, arr, format_ratio,
    interval_tree, text,
};
use frob_cert::kinds::finite_game::{
    CHART as DOCKING_FIXED_CHART, COMMAND_BOUND_INTERVAL_CHART as DOCKING_U_INTERVAL_CHART,
    READING_ERROR_INTERVAL_CHART as DOCKING_EPS_INTERVAL_CHART,
};
use frob_core::id::Blake3;
use frob_core::proof::Ratio;
use frob_mission::doc::{DockingSpec, MissionTemplate, ParamRange, QuantifierOrder, StanceSpec};
use frob_mission::docking::{
    exact_command_bound_threshold, feasible_probe_interval_for_gain, replay_three_ticks,
    rest_terminal_error_lb_pair, rest_terminal_error_lb_single,
    uniform_separation_margin_inf_for_cell, uniform_winning_probe_set_for_cell,
};
use frob_mission::rat::{
    parse_ratio, rat_abs, rat_add, rat_div, rat_inv, rat_mul, rat_neg, rat_sub,
};
use frob_mission::stance::normalized_rect_matrix;

const PER_LOAD_INCLUDED_ID: &str = "stance-per-load-included";
const PER_LOAD_EXCLUDED_ID: &str = "stance-per-load-excluded";
const PER_LOAD_UNDECIDED_ID: &str = "stance-per-load-undecided";
const PER_LOAD_BUDGET_REASON: &str = "step budget exhausted during exact rational LP simplex";
const PER_LOAD_SIMPLEX_LIMIT_REASON: &str = "exact rational LP simplex iteration limit reached";
const JOINT_STANCE_REGION_LIMIT_REASON: &str = "parametric region limit reached";
const PER_LOAD_CORNER_COUNT: usize = 4;
const PER_LOAD_SIMPLEX_ITER_CAP: usize = 512;
const PER_LOAD_MAX_STEPS: usize = PER_LOAD_CORNER_COUNT * PER_LOAD_SIMPLEX_ITER_CAP;
const JOINT_STANCE_REGION_LIMIT: usize = 64;

const PER_WORLD_DOCKING_BUDGET_REASON: &str =
    "step budget exhausted during per-world backward reachability";
const DOCKING_BUDGET_REASON_PREFIX: &str = "step budget exhausted";
const DOCKING_MERGED_OBS_SUMMARY: &str = "MERGED observations: velocity reading channel collapses all worlds into a single uninformative symbol.";
const PER_WORLD_DOCKING_MAX_GAINS: usize = 64;
const PER_WORLD_DOCKING_CELL_KEYS: usize = 10;
const PER_WORLD_DOCKING_TRAJ_KEYS: usize = 5;
const PER_WORLD_DOCKING_REFUT_KEYS: usize = 10;
const JOINT_DOCKING_POINT_POLICY_KEYS: usize = 9;
const JOINT_DOCKING_RANGE_POLICY_KEYS: usize = 11;
const JOINT_DOCKING_RANGE_REFUT_KEYS: usize = 11;
const DOCKING_BRANCH_KEYS: usize = 2;
const DOCKING_ERROR_VERTEX_KEYS: usize = 7;

const STORED_ANSWER_KEYS: [&str; 20] = [
    "schema",
    "answer_id",
    "answer_path",
    "template",
    "family",
    "model",
    "mission_digest",
    "quantifiers",
    "quantifier_echo",
    "observation_summary",
    "exact_boundary_m",
    "boundary_included",
    "included",
    "excluded",
    "undecided",
    "certificates",
    "all_certificates_verified",
    "steps_used",
    "budget_exhausted",
    "authorization",
];

const CERT_RECORD_KEYS: [&str; 11] = [
    "cell_id",
    "kind",
    "claim_kind",
    "verdict",
    "claim_class",
    "bundle_path",
    "query_path",
    "bundle_digest",
    "query_digest",
    "merkle_root",
    "recomputed",
];

pub(super) struct Subject<'a> {
    pub doc: &'a ExactMissionDoc,
    pub cell: &'a Tree,
    pub index: usize,
}

fn ratio(value: &Tree) -> Option<Ratio> {
    let raw = value.as_str()?;
    let parsed = parse_ratio(raw).ok()?;
    (raw == format_ratio(parsed)).then_some(parsed)
}

fn ratios<const N: usize>(value: &Tree) -> Option<[Ratio; N]> {
    let items = value.as_array()?;
    if items.len() != N {
        return None;
    }
    let mut out = [Ratio::zero(); N];
    for (slot, item) in out.iter_mut().zip(items) {
        *slot = ratio(item)?;
    }
    Some(out)
}

fn stance_axis_and_range(spec: &StanceSpec) -> (&'static str, ParamRange) {
    if spec.center_shift_x_m.is_point() {
        ("half_width_m", spec.half_width_m)
    } else {
        ("center_shift_x_m", spec.center_shift_x_m)
    }
}

fn stance_feet(
    half_length_m: Ratio,
    half_width_m: Ratio,
    center_shift_x_m: Ratio,
) -> Option<[[Ratio; 2]; 4]> {
    let front = rat_add(center_shift_x_m, half_length_m).ok()?;
    let back = rat_sub(center_shift_x_m, half_length_m).ok()?;
    let neg_b = rat_neg(half_width_m).ok()?;
    Some([
        [front, half_width_m],
        [front, neg_b],
        [back, half_width_m],
        [back, neg_b],
    ])
}

fn stance_mx(spec: &StanceSpec, px: Ratio, dx: Ratio) -> Option<Ratio> {
    rat_div(
        rat_sub(px, rat_mul(spec.weight_newton, dx).ok()?).ok()?,
        spec.half_length_m,
    )
    .ok()
}

fn dot3(a: [Ratio; 3], b: [Ratio; 3]) -> Option<Ratio> {
    rat_add(
        rat_add(rat_mul(a[0], b[0]).ok()?, rat_mul(a[1], b[1]).ok()?).ok()?,
        rat_mul(a[2], b[2]).ok()?,
    )
    .ok()
}

fn inverse_interval(iv: RatInterval) -> Option<RatInterval> {
    RatInterval::new(
        rat_inv(iv.hi).ok()?,
        rat_inv(iv.lo).ok()?,
        iv.hi_closed,
        iv.lo_closed,
    )
}

fn stance_box_support(spec: &StanceSpec, multipliers: [Ratio; 3]) -> Option<Ratio> {
    let a_mat = normalized_rect_matrix();
    let zero = Ratio::zero();
    let mut beta = zero;
    for (j, (&floor, &cap)) in spec
        .force_floors_newton
        .iter()
        .zip(&spec.capacities_newton)
        .enumerate()
    {
        let zj = dot3(multipliers, [a_mat[0][j], a_mat[1][j], a_mat[2][j]])?;
        let bound = if zj >= zero { cap } else { floor };
        beta = rat_add(beta, rat_mul(zj, bound).ok()?).ok()?;
    }
    Some(beta)
}

fn is_clean_undecided_cell(cell: &Tree, is_docking: bool) -> bool {
    let expected_keys = if is_docking {
        PER_WORLD_DOCKING_CELL_KEYS
    } else {
        4
    };
    let cert_ok = if is_docking {
        matches!(cell.get("certificate_id"), Some(Tree::Null))
    } else {
        cell.get("certificate_id").is_none()
    };
    cell.as_object()
        .is_some_and(|members| members.len() == expected_keys)
        && cell.get("certificate_ids").is_none()
        && cert_ok
        && cell
            .get("reason")
            .and_then(Tree::as_str)
            .is_some_and(|reason| !reason.is_empty())
        && cell.get("policy").is_none()
        && cell.get("refutation").is_none()
        && cell.get("per_load_witnesses").is_none()
        && cell.get("vertices").is_none()
        && cell.get("multipliers").is_none()
        && cell.get("gap").is_none()
        && (!is_docking || cell.get("status").and_then(Tree::as_str) == Some("undecided"))
}

fn numbers(values: &[Ratio]) -> Tree {
    arr(values.iter().map(|&r| text(format_ratio(r))))
}

fn pair(value: Ratio) -> Tree {
    arr([text(value.numer()), text(value.denom())])
}

fn interval(value: &Tree) -> Option<RatInterval> {
    let iv = RatInterval::new(
        ratio(value.get("lo")?)?,
        ratio(value.get("hi")?)?,
        value.get("lo_closed")?.as_bool()?,
        value.get("hi_closed")?.as_bool()?,
    )?;
    value.same_value(&interval_tree(iv)).then_some(iv)
}

fn check_partition_pieces(
    axis: &str,
    range_bounds: Option<ParamRange>,
    stored: &Tree,
    mut pieces: Vec<(RatInterval, &str)>,
) -> Option<()> {
    if pieces.is_empty() {
        return None;
    }
    pieces.sort_unstable_by_key(|(iv, _)| (iv.lo, iv.hi));
    let (range_lo, range_hi) = match range_bounds {
        Some(range) => (range.lo, range.hi),
        None => (pieces[0].0.lo, pieces.last()?.0.hi),
    };
    let mut boundary = None;
    for &(iv, group) in &pieces {
        // Width exclusion ends just below the reported critical width.
        // A cut at the very end of the requested range is not interior.
        if axis == "half_width_m" && group == "excluded" && !iv.hi_closed && iv.hi < range_hi {
            boundary = Some(iv.hi);
        }
    }
    let mut next = (range_lo, true);
    let mut boundary_included = Tree::Null;
    for (iv, group) in pieces {
        if (iv.lo, iv.lo_closed) != next {
            return None;
        }
        if group == "included" && boundary == Some(iv.lo) {
            boundary_included = Tree::Bool(true);
        }
        next = (iv.hi, !iv.hi_closed);
    }
    (next == (range_hi, false)
        && *stored.get("exact_boundary_m")?
            == boundary.map_or(Tree::Null, |b| text(format_ratio(b)))
        && *stored.get("boundary_included")? == boundary_included)
        .then_some(())
}

/// Joint answers partition one requested parameter, including any unproved
/// remainder. A missing cell, duplicated range or changed boundary closure
/// invalidates that partition even if every remaining proof checks out.
pub(super) fn check_partition(doc: &ExactMissionDoc, stored: &Tree) -> Option<()> {
    let (axis, range) = match &doc.body {
        MissionBody::Docking(d) if d.command_bound.is_point() => ("reading_error", d.reading_error),
        MissionBody::Docking(d) => ("command_bound", d.command_bound),
        MissionBody::Stance(s) => stance_axis_and_range(s),
    };
    let mut ids = std::collections::BTreeSet::new();
    let mut pieces = Vec::new();
    for group in ["included", "excluded", "undecided"] {
        for cell in stored.get(group)?.as_array()? {
            let name = cell.get("id")?.as_str()?;
            if name.is_empty() || !ids.insert(name) || cell.get("parameter")?.as_str()? != axis {
                return None;
            }
            if group == "undecided"
                && !is_clean_undecided_cell(cell, matches!(doc.body, MissionBody::Docking(_)))
            {
                return None;
            }
            pieces.push((interval(cell.get("interval")?)?, group));
        }
    }
    match &doc.body {
        MissionBody::Stance(_) => {
            check_joint_stance_budget_and_steps(
                axis,
                stored,
                stored.get("included")?.as_array()?,
                stored.get("excluded")?.as_array()?,
                stored.get("undecided")?.as_array()?,
                Some(doc.budget_steps),
            )?;
        }
        MissionBody::Docking(spec) => {
            let mut gains = spec.gains.clone();
            gains.sort();
            gains.dedup();
            let support = numbers(&gains);
            let varying_u = !spec.command_bound.is_point();
            let half = Ratio::new(1, 2).ok()?;
            let one = Ratio::one();
            let zero = Ratio::zero();
            let undecided = stored.get("undecided")?.as_array()?;
            for cell in undecided {
                let iv = interval(cell.get("interval")?)?;
                let rep_u = ratio(cell.get("representative_u")?)?;
                let rep_eps = ratio(cell.get("representative_eps")?)?;
                if cell.get("gains")? != &support
                    || ratio(cell.get("packet_arrival_time")?)? != spec.packet_arrival_time
                    || !(half..=one).contains(&rep_u)
                    || rep_eps < zero
                {
                    return None;
                }
                if varying_u {
                    if rep_eps != spec.reading_error.lo || !(iv.lo..=iv.hi).contains(&rep_u) {
                        return None;
                    }
                } else if rep_u != spec.command_bound.lo || !(iv.lo..=iv.hi).contains(&rep_eps) {
                    return None;
                }
            }
            check_joint_docking_budget_and_steps(
                stored,
                stored.get("included")?.as_array()?,
                stored.get("excluded")?.as_array()?,
                undecided,
                gains.len(),
                Some(doc.budget_steps),
            )?;
        }
    }
    check_partition_pieces(axis, Some(range), stored, pieces)
}

fn check_joint_docking_budget_and_steps(
    stored: &Tree,
    included: &[Tree],
    excluded: &[Tree],
    undecided: &[Tree],
    world_count: usize,
    known_budget: Option<Option<usize>>,
) -> Option<()> {
    let steps = usize::try_from(stored.get("steps_used")?.as_int53()?).ok()?;
    if *stored.get("steps_used")? != Tree::Num(steps.to_string()) {
        return None;
    }
    let exhausted = stored.get("budget_exhausted")?.as_bool()?;
    if exhausted && undecided.is_empty() {
        return None;
    }
    if let Some(Some(limit)) = known_budget
        && steps > limit
    {
        return None;
    }
    let min_steps = (included.len() + excluded.len()).checked_mul(world_count)?;
    if steps < min_steps {
        return None;
    }
    let has_budget_undecided = undecided.iter().any(|cell| {
        cell.get("reason")
            .and_then(Tree::as_str)
            .is_some_and(|r| r.starts_with(DOCKING_BUDGET_REASON_PREFIX))
    });
    if has_budget_undecided {
        if !exhausted {
            return None;
        }
        if let Some(budget_steps) = known_budget
            && budget_steps != Some(steps)
        {
            return None;
        }
    }
    Some(())
}

fn check_joint_stance_budget_and_steps(
    axis: &str,
    stored: &Tree,
    included: &[Tree],
    excluded: &[Tree],
    undecided: &[Tree],
    known_budget: Option<Option<usize>>,
) -> Option<()> {
    let steps = usize::try_from(stored.get("steps_used")?.as_int53()?).ok()?;
    if *stored.get("steps_used")? != Tree::Num(steps.to_string()) {
        return None;
    }
    let exhausted = stored.get("budget_exhausted")?.as_bool()?;
    if exhausted != !undecided.is_empty() || undecided.len() > 1 {
        return None;
    }
    if let Some(Some(limit)) = known_budget
        && steps > limit
    {
        return None;
    }
    let mut min_steps = excluded.len();
    for cell in included {
        let iv = interval(cell.get("interval")?)?;
        min_steps = min_steps.checked_add(if iv.is_point() { 4 } else { 8 })?;
    }
    if steps < min_steps {
        return None;
    }
    if let [cell] = undecided {
        match cell.get("reason")?.as_str()? {
            PER_LOAD_BUDGET_REASON => match known_budget {
                Some(budget_steps) => (budget_steps == Some(steps)).then_some(()),
                None => Some(()),
            },
            PER_LOAD_SIMPLEX_LIMIT_REASON => {
                (steps >= min_steps.checked_add(PER_LOAD_SIMPLEX_ITER_CAP)?).then_some(())
            }
            JOINT_STANCE_REGION_LIMIT_REASON => (axis == "half_width_m"
                && included.is_empty()
                && excluded.len() == JOINT_STANCE_REGION_LIMIT
                && steps >= JOINT_STANCE_REGION_LIMIT)
                .then_some(()),
            _ => None,
        }
    } else {
        Some(())
    }
}

/// Enforce the exact outer object shape of a persisted `frob.mission.answer/1`
/// document before replay or stored-answer readers forward it to closed output
/// envelopes. Rejects missing fields, invalid digests or quantifier/echo pairs,
/// unbacked verification flags, non-canonical `steps_used`, and any stray outer
/// or authorization properties (e.g. injected `evidence` or `replayed_idempotent`).
pub(super) fn check_stored_answer_shape(
    stored: &Tree,
) -> Option<(MissionTemplate, QuantifierOrder)> {
    let members = stored.as_object()?;
    if members.len() != STORED_ANSWER_KEYS.len()
        || !STORED_ANSWER_KEYS
            .iter()
            .all(|key| stored.get(key).is_some())
    {
        return None;
    }
    if stored.get("authorization")?.as_object()?.len() != 3 {
        return None;
    }
    for key in [
        "answer_id",
        "answer_path",
        "family",
        "model",
        "observation_summary",
    ] {
        if stored.get(key)?.as_str()?.is_empty() {
            return None;
        }
    }
    if Blake3::from_hex(stored.get("mission_digest")?.as_str()?).is_err() {
        return None;
    }
    let template_raw = stored.get("template")?.as_str()?;
    let template = MissionTemplate::parse(template_raw).ok()?;
    if template_raw != template.as_str() {
        return None;
    }
    let quant_raw = stored.get("quantifiers")?.as_str()?;
    let quantifiers = QuantifierOrder::parse(quant_raw).ok()?;
    if quant_raw != quantifiers.code(template)
        || stored.get("quantifier_echo")?.as_str()? != quantifiers.plain_english(template)
    {
        return None;
    }
    let steps = usize::try_from(stored.get("steps_used")?.as_int53()?).ok()?;
    if *stored.get("steps_used")? != Tree::Num(steps.to_string()) {
        return None;
    }
    stored.get("budget_exhausted")?.as_bool()?;
    let all_certs = stored.get("all_certificates_verified")?.as_bool()?;
    let exact_boundary = stored.get("exact_boundary_m")?;
    let boundary_included = stored.get("boundary_included")?;
    if *exact_boundary != Tree::Null && ratio(exact_boundary).is_none() {
        return None;
    }
    if !matches!(boundary_included, Tree::Null | Tree::Bool(_))
        || (*exact_boundary == Tree::Null && *boundary_included != Tree::Null)
    {
        return None;
    }
    for key in ["included", "excluded", "undecided"] {
        stored.get(key)?.as_array()?;
    }
    let certs = stored.get("certificates")?.as_array()?;
    if (all_certs && certs.is_empty())
        || (quantifiers == QuantifierOrder::PerWorldExists && (!certs.is_empty() || all_certs))
    {
        return None;
    }
    Some((template, quantifiers))
}

struct PerWorldEnvelope<'a> {
    included: &'a [Tree],
    excluded: &'a [Tree],
    undecided: &'a [Tree],
    steps: usize,
}

struct ParsedCorner {
    px: Ratio,
    py: Ratio,
    forces: [Ratio; 4],
    weight: Ratio,
}

struct ParsedPerLoadWitness {
    corner: ParsedCorner,
    b: Ratio,
    dx: Ratio,
}

fn check_per_world_envelope(stored: &Tree) -> Option<PerWorldEnvelope<'_>> {
    if *stored.get("exact_boundary_m")? != Tree::Null
        || *stored.get("boundary_included")? != Tree::Null
        || !stored.get("certificates")?.as_array()?.is_empty()
        || stored.get("all_certificates_verified")?.as_bool()?
    {
        return None;
    }
    let included = stored.get("included")?.as_array()?;
    let excluded = stored.get("excluded")?.as_array()?;
    let undecided = stored.get("undecided")?.as_array()?;
    if included.len() + excluded.len() + undecided.len() != 1 {
        return None;
    }
    if stored.get("budget_exhausted")?.as_bool()? != !undecided.is_empty() {
        return None;
    }
    let steps = usize::try_from(stored.get("steps_used")?.as_int53()?).ok()?;
    if *stored.get("steps_used")? != Tree::Num(steps.to_string()) {
        return None;
    }
    Some(PerWorldEnvelope {
        included,
        excluded,
        undecided,
        steps,
    })
}

fn check_stance_cell_header(cell: &Tree, expected_keys: usize) -> Option<(&str, RatInterval)> {
    if cell.as_object()?.len() != expected_keys || cell.get("id")?.as_str()?.is_empty() {
        return None;
    }
    let axis = cell.get("parameter")?.as_str()?;
    if !matches!(axis, "half_width_m" | "center_shift_x_m") {
        return None;
    }
    let iv = interval(cell.get("interval")?)?;
    if axis == "half_width_m" && iv.lo <= Ratio::zero() {
        return None;
    }
    Some((axis, iv))
}

fn check_per_world_cell_header<'a>(
    cell: &'a Tree,
    expected_id: &str,
    expected_keys: usize,
) -> Option<(&'a str, RatInterval)> {
    let (axis, iv) = check_stance_cell_header(cell, expected_keys)?;
    if cell.get("id")?.as_str()? != expected_id || !iv.lo_closed || !iv.hi_closed {
        return None;
    }
    Some((axis, iv))
}

fn parse_stance_corner(entry: &Tree, expected_keys: usize, b: Ratio) -> Option<ParsedCorner> {
    if entry.as_object()?.len() != expected_keys {
        return None;
    }
    let zero = Ratio::zero();
    if b <= zero {
        return None;
    }
    let [px, py] = ratios::<2>(entry.get("first_moment")?)?;
    let [tx, ty, tz] = ratios::<3>(entry.get("support_torque")?)?;
    if tx != py || ty != rat_neg(px).ok()? || !tz.is_zero() {
        return None;
    }
    let forces = ratios::<4>(entry.get("forces_newton")?)?;
    let mut weight = zero;
    for &fj in &forces {
        if fj < zero {
            return None;
        }
        weight = rat_add(weight, fj).ok()?;
    }
    if weight <= zero {
        return None;
    }
    // Lateral moment balance does not depend on half_length_m:
    // b * ((f0 + f2) - (f1 + f3)) == P_y.
    let my_diff = rat_sub(
        rat_add(forces[0], forces[2]).ok()?,
        rat_add(forces[1], forces[3]).ok()?,
    )
    .ok()?;
    if rat_mul(b, my_diff).ok()? != py {
        return None;
    }
    Some(ParsedCorner {
        px,
        py,
        forces,
        weight,
    })
}

fn parse_per_load_witness(witness: &Tree) -> Option<ParsedPerLoadWitness> {
    let b = ratio(witness.get("chosen_half_width_m")?)?;
    let dx = ratio(witness.get("chosen_center_shift_x_m")?)?;
    let corner = parse_stance_corner(witness, 5, b)?;
    Some(ParsedPerLoadWitness { corner, b, dx })
}

struct StanceCornerBox {
    px: [Ratio; 2],
    py: [Ratio; 2],
    weight: Ratio,
    half_length: Option<Ratio>,
}

/// Verify spec-independent physical self-consistency across 4 stance load-box
/// corners: distinct 2x2 axis-aligned load box, identical total weight `W > 0`,
/// lateral balance (checked in `parse_stance_corner`), and one shared implied
/// `half_length_m > 0` across every corner with non-zero longitudinal moment
/// difference `(f0 + f1) - (f2 + f3)`.
fn check_stance_corner_box(corners: &[(ParsedCorner, Ratio)]) -> Option<StanceCornerBox> {
    if corners.len() != PER_LOAD_CORNER_COUNT {
        return None;
    }
    let zero = Ratio::zero();
    let expected_weight = corners[0].0.weight;
    let mut seen = std::collections::BTreeSet::new();
    let mut xs = std::collections::BTreeSet::new();
    let mut ys = std::collections::BTreeSet::new();
    let mut inferred_a: Option<Ratio> = None;

    for (corner, dx) in corners {
        if corner.weight != expected_weight || !seen.insert([corner.px, corner.py]) {
            return None;
        }
        xs.insert(corner.px);
        ys.insert(corner.py);
        // Longitudinal balance: a * ((f0 + f1) - (f2 + f3)) == P_x - W * dx.
        let lhs_x = rat_sub(corner.px, rat_mul(expected_weight, *dx).ok()?).ok()?;
        let mx_diff = rat_sub(
            rat_add(corner.forces[0], corner.forces[1]).ok()?,
            rat_add(corner.forces[2], corner.forces[3]).ok()?,
        )
        .ok()?;
        if mx_diff.is_zero() {
            if !lhs_x.is_zero() {
                return None;
            }
        } else {
            let a = rat_div(lhs_x, mx_diff).ok()?;
            if a <= zero {
                return None;
            }
            if *inferred_a.get_or_insert(a) != a {
                return None;
            }
        }
    }
    if seen.len() != PER_LOAD_CORNER_COUNT || xs.len() != 2 || ys.len() != 2 {
        return None;
    }
    let mut x_iter = xs.into_iter();
    let mut y_iter = ys.into_iter();
    Some(StanceCornerBox {
        px: [x_iter.next()?, x_iter.next()?],
        py: [y_iter.next()?, y_iter.next()?],
        weight: expected_weight,
        half_length: inferred_a,
    })
}

fn check_stance_excluded_cell(cell: &Tree, per_world: bool) -> Option<([Ratio; 2], RatInterval)> {
    let (axis, iv) = if per_world {
        check_per_world_cell_header(cell, PER_LOAD_EXCLUDED_ID, 10)?
    } else {
        check_stance_cell_header(cell, 10)?
    };
    if cell.get("explanation")?.as_str()?.is_empty() {
        return None;
    }
    let [px, py] = ratios::<2>(cell.get("failing_load_corner")?)?;
    let multipliers = ratios::<3>(cell.get("multipliers")?)?;
    if multipliers.into_iter().all(Ratio::is_zero) {
        return None;
    }
    let zero = Ratio::zero();
    let mode = cell.get("farkas_mode")?.as_str()?;
    if per_world {
        if *cell.get("certificate_id")? != Tree::Null {
            return None;
        }
    } else {
        let id = cell.get("id")?.as_str()?;
        let suffix = if mode == "affine-rhs-interval" {
            "lp-farkas-affine"
        } else {
            "lp-farkas"
        };
        if cell.get("certificate_id")?.as_str()? != format!("{id}-{suffix}") {
            return None;
        }
    }
    match mode {
        "affine-rhs-interval" if axis == "half_width_m" && !iv.is_point() => {
            let v_iv = inverse_interval(iv)?;
            if interval(cell.get("v_interval")?)? != v_iv {
                return None;
            }
            let gap = cell.get("gap")?;
            if gap.as_object()?.len() != 2 {
                return None;
            }
            let g_lo = ratio(gap.get("at_lower_v")?)?;
            let g_hi = ratio(gap.get("at_upper_v")?)?;
            let lo_ok = g_lo > zero || (!per_world && !v_iv.lo_closed && g_lo.is_zero());
            let hi_ok = g_hi > zero || (!per_world && !v_iv.hi_closed && g_hi.is_zero());
            // Match frob-cert lp_farkas_interval: nonnegative at both ends, positive at every
            // closed end, strictly positive at least at one end, and exact affine identity
            // gap(v_hi) - gap(v_lo) == y2 * P_y * (v_hi - v_lo).
            let expected_diff = rat_mul(
                rat_mul(multipliers[2], py).ok()?,
                rat_sub(v_iv.hi, v_iv.lo).ok()?,
            )
            .ok()?;
            (lo_ok
                && hi_ok
                && (g_lo > zero || g_hi > zero)
                && rat_sub(g_hi, g_lo).ok()? == expected_diff)
                .then_some(([px, py], iv))
        }
        "fixed" if axis == "center_shift_x_m" || iv.is_point() => {
            if *cell.get("v_interval")? != Tree::Null {
                return None;
            }
            (ratio(cell.get("gap")?)? > zero).then_some(([px, py], iv))
        }
        _ => None,
    }
}

fn check_cert_record<'a>(
    record: &'a Tree,
    expected_cell_id: &str,
    expected_kind: &str,
    expected_claim_kind: &str,
) -> Option<&'a Tree> {
    let members = record.as_object()?;
    if members.len() != CERT_RECORD_KEYS.len()
        || !CERT_RECORD_KEYS.iter().all(|key| record.get(key).is_some())
    {
        return None;
    }
    if record.get("cell_id")?.as_str()? != expected_cell_id
        || record.get("kind")?.as_str()? != expected_kind
        || record.get("claim_kind")?.as_str()? != expected_claim_kind
        || record.get("verdict")?.as_str()? != "accept"
        || record.get("claim_class")?.as_str()? != "Certified"
        || record.get("bundle_path")?.as_str()?.is_empty()
        || record.get("query_path")?.as_str()?.is_empty()
    {
        return None;
    }
    for digest_key in ["bundle_digest", "query_digest", "merkle_root"] {
        if Blake3::from_hex(record.get(digest_key)?.as_str()?).is_err() {
            return None;
        }
    }
    record.get("recomputed")
}

fn check_lp_primal_recomputed(recomputed: &Tree, corner_box: &StanceCornerBox) -> Option<()> {
    if recomputed.as_object()?.len() != 1 {
        return None;
    }
    let verts = recomputed.get("vertices")?.as_array()?;
    if verts.len() != PER_LOAD_CORNER_COUNT {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    for v in verts {
        if v.as_object()?.len() != 4 {
            return None;
        }
        let w = ratio(v.get("sum_force_newton")?)?;
        let px = ratio(v.get("first_moment_x_newton_meter")?)?;
        let py = ratio(v.get("first_moment_y_newton_meter")?)?;
        let [tx, ty, tz] = ratios::<3>(v.get("support_torque_newton_meter")?)?;
        if w != corner_box.weight
            || !corner_box.px.contains(&px)
            || !corner_box.py.contains(&py)
            || !seen.insert([px, py])
            || tx != py
            || ty != rat_neg(px).ok()?
            || !tz.is_zero()
        {
            return None;
        }
    }
    (seen.len() == PER_LOAD_CORNER_COUNT).then_some(())
}

fn check_lp_farkas_recomputed(recomputed: &Tree, cell: &Tree, iv: RatInterval) -> Option<()> {
    match cell.get("farkas_mode")?.as_str()? {
        "fixed" => {
            if recomputed.as_object()?.len() != 4 {
                return None;
            }
            let _ = ratios::<4>(recomputed.get("z")?)?;
            let _ = ratio(recomputed.get("beta")?)?;
            let _ = ratio(recomputed.get("y_tw")?)?;
            (ratio(recomputed.get("gap")?)? == ratio(cell.get("gap")?)?).then_some(())
        }
        "affine-rhs-interval" => {
            if recomputed.as_object()?.len() != 3 {
                return None;
            }
            let _ = ratios::<4>(recomputed.get("z")?)?;
            let _ = ratio(recomputed.get("beta")?)?;
            let v_iv = inverse_interval(iv)?;
            let [lo, hi] = recomputed.get("endpoints")?.as_array()? else {
                return None;
            };
            if lo.as_object()?.len() != 4 || hi.as_object()?.len() != 4 {
                return None;
            }
            let _ = ratio(lo.get("y_tw")?)?;
            let _ = ratio(hi.get("y_tw")?)?;
            let gap = cell.get("gap")?;
            (ratio(lo.get("parameter")?)? == v_iv.lo
                && ratio(hi.get("parameter")?)? == v_iv.hi
                && lo.get("closed")?.as_bool()? == v_iv.lo_closed
                && hi.get("closed")?.as_bool()? == v_iv.hi_closed
                && ratio(lo.get("gap")?)? == ratio(gap.get("at_lower_v")?)?
                && ratio(hi.get("gap")?)? == ratio(gap.get("at_upper_v")?)?)
            .then_some(())
        }
        _ => None,
    }
}

fn check_per_world_undecided_reason(
    cell: &Tree,
    steps: usize,
    known_budget: Option<Option<usize>>,
) -> Option<()> {
    match cell.get("reason")?.as_str()? {
        PER_LOAD_BUDGET_REASON => {
            let budget_ok = match known_budget {
                Some(budget_steps) => budget_steps == Some(steps),
                None => true,
            };
            (budget_ok && steps < PER_LOAD_MAX_STEPS).then_some(())
        }
        PER_LOAD_SIMPLEX_LIMIT_REASON => (PER_LOAD_SIMPLEX_ITER_CAP..=PER_LOAD_MAX_STEPS)
            .contains(&steps)
            .then_some(()),
        _ => None,
    }
}

fn check_joint_stance_for_reader(stored: &Tree) -> Option<()> {
    let included = stored.get("included")?.as_array()?;
    let excluded = stored.get("excluded")?.as_array()?;
    let undecided = stored.get("undecided")?.as_array()?;
    if included.is_empty() && excluded.is_empty() && undecided.is_empty() {
        return None;
    }
    let certs = stored.get("certificates")?.as_array()?;
    let all_certs = stored.get("all_certificates_verified")?.as_bool()?;
    let mut records = certs.iter();
    let mut ids = std::collections::BTreeSet::new();
    let mut pieces = Vec::with_capacity(included.len() + excluded.len() + undecided.len());
    let mut expected_axis: Option<&str> = None;
    let mut shared_box: Option<StanceCornerBox> = None;
    let mut shared_fixed: Option<Ratio> = None;

    for cell in included {
        let (axis, iv) = check_stance_cell_header(cell, 7)?;
        let id = cell.get("id")?.as_str()?;
        if !ids.insert(id) || expected_axis.is_some_and(|prev| prev != axis) {
            return None;
        }
        expected_axis = Some(axis);
        let b = ratio(cell.get("witness_half_width_m")?)?;
        let dx = ratio(cell.get("witness_center_shift_x_m")?)?;
        if b <= Ratio::zero() {
            return None;
        }
        let fixed_coord = match axis {
            "half_width_m" => {
                if b != iv.lo {
                    return None;
                }
                dx
            }
            "center_shift_x_m" => {
                if dx != iv.lo {
                    return None;
                }
                b
            }
            _ => return None,
        };
        if *shared_fixed.get_or_insert(fixed_coord) != fixed_coord {
            return None;
        }
        let vertices = cell.get("vertices")?.as_array()?;
        if vertices.len() != PER_LOAD_CORNER_COUNT {
            return None;
        }
        let mut corners = Vec::with_capacity(PER_LOAD_CORNER_COUNT);
        for vertex in vertices {
            corners.push((parse_stance_corner(vertex, 3, b)?, dx));
        }
        let corner_box = check_stance_corner_box(&corners)?;
        if let Some(prev) = &mut shared_box {
            if prev.px != corner_box.px
                || prev.py != corner_box.py
                || prev.weight != corner_box.weight
            {
                return None;
            }
            if let Some(a) = corner_box.half_length
                && *prev.half_length.get_or_insert(a) != a
            {
                return None;
            }
        } else {
            shared_box = Some(corner_box);
        }
        let box_ref = shared_box.as_ref()?;
        let cert_ids = cell.get("certificate_ids")?.as_array()?;
        let want_certs = if iv.is_point() { 1 } else { 2 };
        if cert_ids.len() != want_certs {
            return None;
        }
        for (idx, cid) in cert_ids.iter().enumerate() {
            let suffix = if idx == 0 {
                "lp-primal-lo"
            } else {
                "lp-primal-hi"
            };
            let expected_cid = format!("{id}-{suffix}");
            if cid.as_str()? != expected_cid {
                return None;
            }
            let recomputed = check_cert_record(
                records.next()?,
                &expected_cid,
                "lp-primal",
                "family-inclusion",
            )?;
            check_lp_primal_recomputed(recomputed, box_ref)?;
        }
        pieces.push((iv, "included"));
    }

    for cell in excluded {
        let ([px, py], iv) = check_stance_excluded_cell(cell, false)?;
        let id = cell.get("id")?.as_str()?;
        let axis = cell.get("parameter")?.as_str()?;
        if !ids.insert(id) || expected_axis.is_some_and(|prev| prev != axis) {
            return None;
        }
        expected_axis = Some(axis);
        if let Some(box_ref) = &shared_box
            && (!box_ref.px.contains(&px) || !box_ref.py.contains(&py))
        {
            return None;
        }
        let cid = cell.get("certificate_id")?.as_str()?;
        let recomputed = check_cert_record(records.next()?, cid, "lp-farkas", "family-exclusion")?;
        check_lp_farkas_recomputed(recomputed, cell, iv)?;
        pieces.push((iv, "excluded"));
    }

    for cell in undecided {
        let (axis, iv) = check_stance_cell_header(cell, 4)?;
        let id = cell.get("id")?.as_str()?;
        if !ids.insert(id)
            || expected_axis.is_some_and(|prev| prev != axis)
            || !is_clean_undecided_cell(cell, false)
        {
            return None;
        }
        expected_axis = Some(axis);
        pieces.push((iv, "undecided"));
    }

    if records.next().is_some() || all_certs != !certs.is_empty() {
        return None;
    }
    let axis = expected_axis?;
    check_joint_stance_budget_and_steps(axis, stored, included, excluded, undecided, None)?;
    check_partition_pieces(axis, None, stored, pieces)
}

fn check_per_world_stance_for_reader(stored: &Tree) -> Option<()> {
    let env = check_per_world_envelope(stored)?;

    if let [cell] = env.included {
        if !(PER_LOAD_CORNER_COUNT..=PER_LOAD_MAX_STEPS).contains(&env.steps) {
            return None;
        }
        let (axis, iv) = check_per_world_cell_header(cell, PER_LOAD_INCLUDED_ID, 5)?;
        if !cell.get("certificate_ids")?.as_array()?.is_empty() {
            return None;
        }
        let witnesses = cell.get("per_load_witnesses")?.as_array()?;
        if witnesses.len() != PER_LOAD_CORNER_COUNT {
            return None;
        }
        let mut parsed = Vec::with_capacity(PER_LOAD_CORNER_COUNT);
        for witness in witnesses {
            parsed.push(parse_per_load_witness(witness)?);
        }
        let fixed_b = parsed[0].b;
        let fixed_dx = parsed[0].dx;
        let mut corners = Vec::with_capacity(PER_LOAD_CORNER_COUNT);
        for w in parsed {
            match axis {
                "half_width_m" => {
                    if w.b < iv.lo || w.b > iv.hi || w.dx != fixed_dx {
                        return None;
                    }
                }
                "center_shift_x_m" => {
                    if w.dx < iv.lo || w.dx > iv.hi || w.b != fixed_b {
                        return None;
                    }
                }
                _ => return None,
            }
            corners.push((w.corner, w.dx));
        }
        return check_stance_corner_box(&corners).map(|_| ());
    }

    if let [cell] = env.excluded {
        if !(1..=PER_LOAD_MAX_STEPS).contains(&env.steps) {
            return None;
        }
        return check_stance_excluded_cell(cell, true).map(|_| ());
    }

    if let [cell] = env.undecided {
        check_per_world_cell_header(cell, PER_LOAD_UNDECIDED_ID, 4)?;
        return check_per_world_undecided_reason(cell, env.steps, None);
    }

    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PerWorldDockingGroup {
    Included,
    Excluded,
    Undecided,
}

struct ParsedPerWorldDockingCell<'a> {
    group: PerWorldDockingGroup,
    cell: &'a Tree,
    id: &'a str,
    parameter: &'a str,
    interval: RatInterval,
    rep_u: Ratio,
    rep_eps: Ratio,
    arrival: Ratio,
    gains: Vec<Ratio>,
}

fn parse_sorted_positive_gains(value: &Tree) -> Option<Vec<Ratio>> {
    let items = value.as_array()?;
    if items.is_empty() || items.len() > PER_WORLD_DOCKING_MAX_GAINS {
        return None;
    }
    let zero = Ratio::zero();
    let mut gains = Vec::with_capacity(items.len());
    let mut prev: Option<Ratio> = None;
    for item in items {
        let g = ratio(item)?;
        if g <= zero || prev.is_some_and(|p| g <= p) {
            return None;
        }
        prev = Some(g);
        gains.push(g);
    }
    Some(gains)
}

fn parse_per_world_docking_cell(
    cell: &Tree,
    group: PerWorldDockingGroup,
) -> Option<ParsedPerWorldDockingCell<'_>> {
    if cell.as_object()?.len() != PER_WORLD_DOCKING_CELL_KEYS {
        return None;
    }
    if *cell.get("certificate_id")? != Tree::Null {
        return None;
    }
    let id = cell.get("id")?.as_str()?;
    if id.is_empty() {
        return None;
    }
    let parameter = cell.get("parameter")?.as_str()?;
    if !matches!(parameter, "reading_error" | "command_bound") {
        return None;
    }
    let iv = interval(cell.get("interval")?)?;
    let half = Ratio::new(1, 2).ok()?;
    let one = Ratio::one();
    let zero = Ratio::zero();
    let rep_u = ratio(cell.get("representative_u")?)?;
    let rep_eps = ratio(cell.get("representative_eps")?)?;
    let arrival = ratio(cell.get("packet_arrival_time")?)?;
    if !(half..=one).contains(&rep_u) || rep_eps < zero || arrival < one {
        return None;
    }
    let gains = parse_sorted_positive_gains(cell.get("gains")?)?;
    Some(ParsedPerWorldDockingCell {
        group,
        cell,
        id,
        parameter,
        interval: iv,
        rep_u,
        rep_eps,
        arrival,
        gains,
    })
}

fn check_per_world_docking_verdict(parsed: &ParsedPerWorldDockingCell<'_>) -> Option<()> {
    let zero = Ratio::zero();
    let one = Ratio::one();
    match parsed.group {
        PerWorldDockingGroup::Included => {
            if parsed.cell.get("status")?.as_str()? != "included-per-world" {
                return None;
            }
            let trajs = parsed.cell.get("per_world_trajectories")?.as_array()?;
            if trajs.len() != parsed.gains.len() {
                return None;
            }
            for (traj, &expected_gain) in trajs.iter().zip(&parsed.gains) {
                if traj.as_object()?.len() != PER_WORLD_DOCKING_TRAJ_KEYS {
                    return None;
                }
                if ratio(traj.get("gain")?)? != expected_gain {
                    return None;
                }
                let cmds = ratios::<3>(traj.get("commands")?)?;
                for &u in &cmds {
                    if rat_abs(u).ok()? > parsed.rep_u {
                        return None;
                    }
                }
                let (x3, v3) = replay_three_ticks(expected_gain, &cmds).ok()?;
                if x3 != one
                    || v3 != zero
                    || ratio(traj.get("terminal_position")?)? != one
                    || ratio(traj.get("terminal_velocity")?)? != zero
                {
                    return None;
                }
                let v1 = rat_mul(expected_gain, cmds[0]).ok()?;
                let expected_reading = [
                    rat_sub(v1, parsed.rep_eps).ok()?,
                    rat_add(v1, parsed.rep_eps).ok()?,
                ];
                if ratios::<2>(traj.get("reading_interval")?)? != expected_reading {
                    return None;
                }
            }
            Some(())
        }
        PerWorldDockingGroup::Excluded => {
            if parsed.cell.get("status")?.as_str()? != "excluded" {
                return None;
            }
            let refut = parsed.cell.get("refutation")?;
            if refut.as_object()?.len() != PER_WORLD_DOCKING_REFUT_KEYS {
                return None;
            }
            if refut.get("reason")?.as_str()? != "empty-probe-intersection" {
                return None;
            }
            let g0 = parsed.gains[0];
            let expected_lb = rest_terminal_error_lb_single(g0, parsed.rep_u).ok()?;
            let explanation = refut.get("explanation")?.as_str()?;
            if explanation.is_empty()
                || (!parsed.interval.is_point()
                    && !explanation.contains("representative point only"))
            {
                return None;
            }
            (ratio(refut.get("gain_a")?)? == g0
                && ratio(refut.get("gain_b")?)? == g0
                && ratio(refut.get("witness_probe")?)?.is_zero()
                && ratio(refut.get("shared_reading")?)?.is_zero()
                && ratios::<2>(refut.get("reading_interval_a")?)? == [zero, zero]
                && ratios::<2>(refut.get("reading_interval_b")?)? == [zero, zero]
                && ratio(refut.get("separation_residual")?)?.is_zero()
                && expected_lb > zero
                && ratio(refut.get("worst_case_position_error_lb_m")?)? == expected_lb)
                .then_some(())
        }
        PerWorldDockingGroup::Undecided => (parsed.cell.get("status")?.as_str()? == "undecided"
            && parsed.cell.get("reason")?.as_str()? == PER_WORLD_DOCKING_BUDGET_REASON)
            .then_some(()),
    }
}

fn check_per_world_docking_u_partition(
    cells: &mut [ParsedPerWorldDockingCell<'_>],
    spec: Option<&DockingSpec>,
    u_star: Ratio,
) -> Option<()> {
    cells.sort_unstable_by_key(|c| (c.interval.lo, c.interval.hi));
    let half = Ratio::new(1, 2).ok()?;
    let one = Ratio::one();
    let range_lo = cells[0].interval.lo;
    let range_hi = cells.last()?.interval.hi;
    if !(half..=one).contains(&range_lo)
        || !(half..=one).contains(&range_hi)
        || range_lo >= range_hi
    {
        return None;
    }
    if let Some(spec) = spec
        && (range_lo != spec.command_bound.lo || range_hi != spec.command_bound.hi)
    {
        return None;
    }
    let full_range = RatInterval::closed(range_lo, range_hi)?;
    let expected_exc = if u_star <= range_lo {
        None
    } else if u_star > range_hi {
        Some(full_range)
    } else {
        RatInterval::new(range_lo, u_star, true, false)?.intersect(full_range)
    };
    let expected_inc = if u_star > range_hi {
        None
    } else if u_star < range_lo {
        Some(full_range)
    } else {
        RatInterval::new(u_star, range_hi, true, true)?.intersect(full_range)
    };

    let mut expected_slots: Vec<(&'static str, RatInterval, bool)> = Vec::with_capacity(2);
    if let Some(iv) = expected_exc {
        expected_slots.push(("dock-u-excluded", iv, false));
    }
    if let Some(iv) = expected_inc {
        expected_slots.push(("dock-u-included", iv, true));
    }
    if cells.len() != expected_slots.len() {
        return None;
    }

    let mut saw_undecided = false;
    for (cell, (expected_id, expected_iv, is_inc_side)) in cells.iter().zip(expected_slots) {
        if cell.id != expected_id
            || cell.interval != expected_iv
            || cell.rep_u != expected_iv.pick_point(is_inc_side).ok()?
        {
            return None;
        }
        if is_inc_side {
            if cell.group == PerWorldDockingGroup::Excluded {
                return None;
            }
        } else if cell.group == PerWorldDockingGroup::Included {
            return None;
        }
        if saw_undecided && cell.group != PerWorldDockingGroup::Undecided {
            return None;
        }
        if cell.group == PerWorldDockingGroup::Undecided {
            saw_undecided = true;
        }
        check_per_world_docking_verdict(cell)?;
    }
    Some(())
}

fn check_per_world_docking_cells(
    stored: &Tree,
    spec: Option<&DockingSpec>,
    known_budget: Option<Option<usize>>,
) -> Option<()> {
    if *stored.get("exact_boundary_m")? != Tree::Null
        || *stored.get("boundary_included")? != Tree::Null
        || !stored.get("certificates")?.as_array()?.is_empty()
        || stored.get("all_certificates_verified")?.as_bool()?
    {
        return None;
    }
    let included = stored.get("included")?.as_array()?;
    let excluded = stored.get("excluded")?.as_array()?;
    let undecided = stored.get("undecided")?.as_array()?;
    let total_cells = included.len() + excluded.len() + undecided.len();
    if total_cells == 0 || total_cells > 2 || included.len() > 1 || excluded.len() > 1 {
        return None;
    }
    if stored.get("budget_exhausted")?.as_bool()? != !undecided.is_empty() {
        return None;
    }
    let steps = usize::try_from(stored.get("steps_used")?.as_int53()?).ok()?;
    if *stored.get("steps_used")? != Tree::Num(steps.to_string()) {
        return None;
    }

    let mut cells = Vec::with_capacity(total_cells);
    let mut ids = std::collections::BTreeSet::new();
    for (group, raw_cells) in [
        (PerWorldDockingGroup::Included, included),
        (PerWorldDockingGroup::Excluded, excluded),
        (PerWorldDockingGroup::Undecided, undecided),
    ] {
        for cell in raw_cells {
            let parsed = parse_per_world_docking_cell(cell, group)?;
            if !ids.insert(parsed.id) {
                return None;
            }
            cells.push(parsed);
        }
    }

    // When both cells of a command_bound split exhaust budget, the solver
    // always emits the excluded-side interval before the included-side one.
    if undecided.len() == 2 {
        let u0 = cells
            .iter()
            .find(|c| c.group == PerWorldDockingGroup::Undecided)?;
        let u1 = cells
            .iter()
            .rfind(|c| c.group == PerWorldDockingGroup::Undecided)?;
        if u0.interval.lo >= u1.interval.lo {
            return None;
        }
    }

    let axis = cells[0].parameter;
    let gains = cells[0].gains.clone();
    let arrival = cells[0].arrival;
    let first_eps = cells[0].rep_eps;
    for cell in &cells[1..] {
        if cell.parameter != axis
            || cell.gains != gains
            || cell.arrival != arrival
            || cell.rep_eps != first_eps
        {
            return None;
        }
    }

    if let Some(spec) = spec {
        let mut expected_gains = spec.gains.clone();
        expected_gains.sort();
        expected_gains.dedup();
        let expected_axis = if spec.command_bound.is_point() {
            "reading_error"
        } else {
            "command_bound"
        };
        if axis != expected_axis || gains != expected_gains || arrival != spec.packet_arrival_time {
            return None;
        }
        if expected_axis == "reading_error" {
            if cells[0].rep_u != spec.command_bound.lo {
                return None;
            }
        } else if first_eps != spec.reading_error.lo {
            return None;
        }
    }

    let obs = stored.get("observation_summary")?.as_str()?;
    let eps_summary = if axis == "reading_error" && !cells[0].interval.is_point() {
        format!(
            "{}..{}",
            format_ratio(cells[0].interval.lo),
            format_ratio(cells[0].interval.hi)
        )
    } else {
        format_ratio(first_eps)
    };
    let expected_unmerged = format!(
        "One velocity sample at t=1 (reading = v[1] + error with |error| <= {eps_summary}), arriving at t={}.",
        format_ratio(arrival)
    );
    let obs_ok = match spec {
        Some(s) if s.merge_observations => obs == DOCKING_MERGED_OBS_SUMMARY,
        Some(_) => obs == expected_unmerged,
        None => obs == expected_unmerged || obs == DOCKING_MERGED_OBS_SUMMARY,
    };
    if !obs_ok {
        return None;
    }

    let (u_star, exc_closed) =
        exact_command_bound_threshold(&gains, Ratio::zero(), QuantifierOrder::PerWorldExists)
            .ok()?;
    if exc_closed {
        return None;
    }

    if axis == "reading_error" {
        if cells.len() != 1 {
            return None;
        }
        let cell = &cells[0];
        if !cell.interval.lo_closed
            || !cell.interval.hi_closed
            || cell.interval.lo < Ratio::zero()
            || cell.rep_eps != cell.interval.hi
        {
            return None;
        }
        if let Some(spec) = spec
            && cell.interval != spec.reading_error.as_closed_interval()
        {
            return None;
        }
        let expected_id = if cell.interval.is_point() {
            "dock-0"
        } else {
            "dock-eps-0"
        };
        if cell.id != expected_id {
            return None;
        }
        match cell.group {
            PerWorldDockingGroup::Included if cell.rep_u < u_star => return None,
            PerWorldDockingGroup::Excluded if cell.rep_u >= u_star => return None,
            _ => {}
        }
        check_per_world_docking_verdict(cell)?;
    } else {
        check_per_world_docking_u_partition(&mut cells, spec, u_star)?;
    }

    let decided = included.len() + excluded.len();
    let world_count = gains.len();
    let decided_steps = decided.checked_mul(world_count)?;
    if undecided.is_empty() {
        if steps != decided_steps {
            return None;
        }
        if let Some(Some(limit)) = known_budget
            && steps > limit
        {
            return None;
        }
    } else {
        let next_steps = (decided + 1).checked_mul(world_count)?;
        if !(decided_steps..next_steps).contains(&steps) {
            return None;
        }
        if let Some(budget_steps) = known_budget
            && budget_steps != Some(steps)
        {
            return None;
        }
    }

    Some(())
}

fn check_per_world_docking_for_reader(stored: &Tree) -> Option<()> {
    check_per_world_docking_cells(stored, None, None)
}

/// Reversed-quantifier (`forall worlds exists policy`) docking answers are
/// `Estimated` with zero proof bundles, so replay verifies the recorded
/// partition, trajectories, representative exclusions, and budget/step counts
/// directly against `spec` in O(|G|) exact rational arithmetic without
/// re-running the solver.
pub(super) fn check_per_world_docking(
    spec: &DockingSpec,
    budget_steps: Option<usize>,
    stored: &Tree,
) -> Option<()> {
    check_per_world_docking_cells(stored, Some(spec), Some(budget_steps))
}

fn check_docking_domain_binding(
    axis: &str,
    iv: RatInterval,
    query_domain: Option<&Tree>,
    audited: &Tree,
    inclusion: bool,
) -> Option<()> {
    let expected_audited_keys = match (inclusion, iv.is_point()) {
        (true, true) => 3,
        (true, false) => 9,
        (false, true) => 7,
        (false, false) => 12,
    };
    if audited.as_object()?.len() != expected_audited_keys {
        return None;
    }
    if iv.is_point() {
        if let Some(domain) = query_domain {
            let cell = domain.get("cell")?;
            if domain.as_object()?.len() != 2
                || domain.get("chart")?.as_str()? != DOCKING_FIXED_CHART
                || cell.as_object()?.len() != 3
                || *cell.get("lo")? != pair(Ratio::zero())
                || *cell.get("hi")? != pair(Ratio::zero())
                || *cell.get("closed")? != arr([Tree::Bool(true), Tree::Bool(true)])
            {
                return None;
            }
        }
        if audited.get("domain_parameter").is_some() {
            return None;
        }
        return Some(());
    }
    let expected_chart = match axis {
        "command_bound" => DOCKING_U_INTERVAL_CHART,
        "reading_error" => DOCKING_EPS_INTERVAL_CHART,
        _ => return None,
    };
    if let Some(domain) = query_domain {
        let cell = domain.get("cell")?;
        if domain.as_object()?.len() != 2
            || domain.get("chart")?.as_str()? != expected_chart
            || cell.as_object()?.len() != 3
            || *cell.get("lo")? != pair(iv.lo)
            || *cell.get("hi")? != pair(iv.hi)
            || *cell.get("closed")? != arr([Tree::Bool(iv.lo_closed), Tree::Bool(iv.hi_closed)])
        {
            return None;
        }
    }
    if audited.get("domain_parameter")?.as_str()? != axis
        || ratio(audited.get("domain_lo")?)? != iv.lo
        || ratio(audited.get("domain_hi")?)? != iv.hi
        || *audited.get("domain_closed")?
            != arr([Tree::Bool(iv.lo_closed), Tree::Bool(iv.hi_closed)])
    {
        return None;
    }
    Some(())
}

fn check_docking_uniform_policy_fields(
    policy: &Tree,
    audited: &Tree,
    gains: &[Ratio],
    u_iv: RatInterval,
    eps_iv: RatInterval,
    is_range: bool,
) -> Option<()> {
    let expected_keys = if is_range {
        JOINT_DOCKING_RANGE_POLICY_KEYS
    } else {
        JOINT_DOCKING_POINT_POLICY_KEYS
    };
    if policy.as_object()?.len() != expected_keys {
        return None;
    }
    if !is_range {
        return (policy.get("uniform_separation_margin_inf").is_none()
            && policy.get("uniform_winning_probe_intervals").is_none())
        .then_some(());
    }
    let max_cmd = ratio(audited.get("max_policy_command")?)?;
    if max_cmd < Ratio::zero() || max_cmd > u_iv.lo {
        return None;
    }
    let probe = ratio(policy.get("probe")?)?;
    let uniform_margin = uniform_separation_margin_inf_for_cell(gains, probe, eps_iv.hi).ok()?;
    let policy_margin = policy.get("uniform_separation_margin_inf")?;
    let audited_margin = audited.get("uniform_separation_margin_inf")?;
    if policy_margin != audited_margin {
        return None;
    }
    match uniform_margin {
        None => {
            if *policy_margin != Tree::Null {
                return None;
            }
        }
        Some(expected) => {
            let m = ratio(policy_margin)?;
            let zero = Ratio::zero();
            let strict_ok = if eps_iv.hi_closed {
                m > zero
            } else {
                m >= zero
            };
            if m != expected || !strict_ok {
                return None;
            }
        }
    }
    let uniform_set = uniform_winning_probe_set_for_cell(gains, u_iv, eps_iv).ok()?;
    (uniform_set.contains(probe)
        && policy
            .get("uniform_winning_probe_intervals")?
            .same_value(&arr(uniform_set.pieces.into_iter().map(interval_tree))))
    .then_some(())
}

fn check_docking_refutation_fields(
    reason: &Tree,
    audited: &Tree,
    witness: Option<&Tree>,
    eps: Ratio,
    is_range: bool,
) -> Option<()> {
    let expected_keys = if is_range {
        JOINT_DOCKING_RANGE_REFUT_KEYS
    } else {
        PER_WORLD_DOCKING_REFUT_KEYS
    };
    if reason.as_object()?.len() != expected_keys {
        return None;
    }
    let explanation = reason.get("explanation")?.as_str()?;
    if explanation.is_empty() || (is_range && !explanation.contains("representative point only")) {
        return None;
    }
    let kind = audited.get("reason")?.as_str()?;
    let readings = |gain: &str| {
        let endpoints = match kind {
            "empty-probe-intersection" | "merged-observations" => {
                [ratio(audited.get("shared_reading")?)?; 2]
            }
            "late-packet" | "observation-overlap" => {
                let center =
                    rat_mul(ratio(audited.get(gain)?)?, ratio(audited.get("probe")?)?).ok()?;
                [rat_sub(center, eps).ok()?, rat_add(center, eps).ok()?]
            }
            _ => return None,
        };
        Some(numbers(&endpoints))
    };
    if *reason.get("reading_interval_a")? != readings("gain_a")?
        || *reason.get("reading_interval_b")? != readings("gain_b")?
        || !same(
            reason,
            audited,
            &[
                "gain_a",
                "gain_b",
                "reason",
                "shared_reading",
                "separation_residual",
            ],
        )
        || reason.get("witness_probe")? != audited.get("probe")?
        || reason.get("worst_case_position_error_lb_m")?
            != audited.get("worst_case_position_error_lb")?
    {
        return None;
    }
    if let Some(wit) = witness
        && (!same(
            reason,
            wit,
            &["gain_a", "gain_b", "reason", "shared_reading"],
        ) || reason.get("witness_probe")? != wit.get("probe")?)
    {
        return None;
    }
    if is_range {
        let cell_lb_tree = reason.get("cell_worst_case_position_error_lb_m")?;
        if cell_lb_tree != audited.get("cell_worst_case_position_error_lb")? {
            return None;
        }
        let cell_lb = ratio(cell_lb_tree)?;
        let rep_lb = ratio(reason.get("worst_case_position_error_lb_m")?)?;
        if cell_lb < Ratio::zero() || cell_lb > rep_lb {
            return None;
        }
    } else if reason.get("cell_worst_case_position_error_lb_m").is_some() {
        return None;
    }
    Some(())
}

struct JointDockingCellCtx<'a> {
    gains: &'a [Ratio],
    u_iv: RatInterval,
    eps_iv: RatInterval,
    rep_u: Ratio,
    rep_eps: Ratio,
    arrival: Ratio,
    merged: bool,
    is_range: bool,
}

fn check_joint_docking_included_physics(
    policy: &Tree,
    audited: &Tree,
    ctx: &JointDockingCellCtx<'_>,
) -> Option<()> {
    let probe = ratio(policy.get("probe")?)?;
    let threshold = ratio(policy.get("threshold")?)?;
    let without_packet = ratios::<2>(policy.get("without_packet")?)?;
    let reading_le = ratios::<2>(policy.get("reading_le")?)?;
    let reading_gt = ratios::<2>(policy.get("reading_gt")?)?;

    let mut max_cmd = rat_abs(probe).ok()?;
    for pair in [without_packet, reading_le, reading_gt] {
        for u in pair {
            let mag = rat_abs(u).ok()?;
            if mag > max_cmd {
                max_cmd = mag;
            }
        }
    }
    if max_cmd > ctx.u_iv.lo {
        return None;
    }
    if ctx.is_range && ratio(audited.get("max_policy_command")?)? != max_cmd {
        return None;
    }

    let one = Ratio::one();
    let zero = Ratio::zero();
    let arrived_t1 = ctx.arrival <= one;
    let arrived_t2 = ctx.arrival <= Ratio::from_int(2);
    let cmds_for = |lower: bool| -> [Ratio; 3] {
        let obs = if lower { reading_le } else { reading_gt };
        [
            probe,
            if arrived_t1 {
                obs[0]
            } else {
                without_packet[0]
            },
            if arrived_t2 {
                obs[1]
            } else {
                without_packet[1]
            },
        ]
    };

    let open_upper = !ctx.eps_iv.hi_closed;
    let trajectories = policy.get("trajectories")?.as_array()?;
    let vertices = audited.get("error_vertices")?.as_array()?;
    if trajectories.len() != ctx.gains.len() || vertices.len() != 2 * ctx.gains.len() {
        return None;
    }
    let neg_rep_eps = rat_neg(ctx.rep_eps).ok()?;
    let mut reachable_branches = 0usize;
    for (world_idx, ((traj, &g), ends)) in trajectories
        .iter()
        .zip(ctx.gains)
        .zip(vertices.as_chunks::<2>().0)
        .enumerate()
    {
        if ratio(traj.get("gain")?)? != g {
            return None;
        }
        let expected_world = Tree::Num(world_idx.to_string());
        if *ends[0].get("world")? != expected_world
            || *ends[1].get("world")? != expected_world
            || ratio(ends[0].get("error")?)? != neg_rep_eps
            || ratio(ends[1].get("error")?)? != ctx.rep_eps
        {
            return None;
        }
        let cmds = ratios::<3>(traj.get("commands")?)?;
        let v1 = rat_mul(g, probe).ok()?;
        let rep_lo = rat_sub(v1, ctx.rep_eps).ok()?;
        let rep_hi = rat_add(v1, ctx.rep_eps).ok()?;
        if ratios::<2>(traj.get("reading_interval")?)? != [rep_lo, rep_hi] {
            return None;
        }
        for r in [rep_lo, rep_hi] {
            if cmds_for(r <= threshold) != cmds {
                return None;
            }
        }
        let (x3, v3) = replay_three_ticks(g, &cmds).ok()?;
        if x3 != one || v3 != zero {
            return None;
        }
        let cell_lo = rat_sub(v1, ctx.eps_iv.hi).ok()?;
        let cell_hi = rat_add(v1, ctx.eps_iv.hi).ok()?;
        let le_reachable = if open_upper {
            cell_lo < threshold
        } else {
            cell_lo <= threshold
        };
        let gt_reachable = cell_hi > threshold;
        for (lower, reachable) in [(true, le_reachable), (false, gt_reachable)] {
            if reachable {
                let branch_cmds = cmds_for(lower);
                let (bx3, bv3) = replay_three_ticks(g, &branch_cmds).ok()?;
                if bx3 != one || bv3 != zero {
                    return None;
                }
                reachable_branches += 1;
            }
        }
    }
    (*audited.get("reachable_branches")? == Tree::Num(reachable_branches.to_string())).then_some(())
}

fn check_joint_docking_excluded_proof(reason: &Tree, ctx: &JointDockingCellCtx<'_>) -> Option<()> {
    let zero = Ratio::zero();
    let one = Ratio::one();
    let ga = ratio(reason.get("gain_a")?)?;
    let gb = ratio(reason.get("gain_b")?)?;
    if ga >= gb || !ctx.gains.contains(&ga) || !ctx.gains.contains(&gb) {
        return None;
    }
    let probe = ratio(reason.get("witness_probe")?)?;
    let shared = ratio(reason.get("shared_reading")?)?;
    let residual = ratio(reason.get("separation_residual")?)?;
    let hard_u = ctx.u_iv.hi;
    let hard_eps = ctx.eps_iv.lo;
    let pair_joint = feasible_probe_interval_for_gain(ga, hard_u)
        .ok()?
        .zip(feasible_probe_interval_for_gain(gb, hard_u).ok()?)
        .map(|(ia, ib)| (ia.lo.max(ib.lo), ia.hi.min(ib.hi)));

    match reason.get("reason")?.as_str()? {
        "empty-probe-intersection" => {
            if !probe.is_zero() || !shared.is_zero() || !residual.is_zero() {
                return None;
            }
            let empty_ok = match pair_joint {
                None => true,
                Some((lo, hi)) => lo > hi || (!ctx.u_iv.hi_closed && lo == hi),
            };
            if !empty_ok {
                return None;
            }
        }
        kind @ ("late-packet" | "merged-observations") => {
            if kind == "late-packet" {
                if ctx.arrival <= one || ctx.merged {
                    return None;
                }
            } else if !ctx.merged {
                return None;
            }
            if !residual.is_zero() || rat_abs(probe).ok()? > hard_u {
                return None;
            }
            if let Some((lo, hi)) = pair_joint
                && lo <= hi
                && !(lo..=hi).contains(&probe)
            {
                return None;
            }
            let mid = rat_div(
                rat_add(rat_mul(ga, probe).ok()?, rat_mul(gb, probe).ok()?).ok()?,
                Ratio::from_int(2),
            )
            .ok()?;
            if shared != mid {
                return None;
            }
        }
        "observation-overlap" => {
            if ctx.merged || ctx.arrival > one {
                return None;
            }
            let mut full_joint: Option<RatInterval> = None;
            for &g in ctx.gains {
                let iv_g = feasible_probe_interval_for_gain(g, hard_u).ok()??;
                full_joint = Some(match full_joint {
                    None => iv_g,
                    Some(cur) => cur.intersect(iv_g)?,
                });
            }
            let joint = full_joint?;
            let max_p = rat_abs(joint.lo).ok()?.max(rat_abs(joint.hi).ok()?);
            if !joint.contains(probe) || rat_abs(probe).ok()? != max_p {
                return None;
            }
            let dg = rat_sub(gb, ga).ok()?;
            let two_hard_eps = rat_add(hard_eps, hard_eps).ok()?;
            let expected_res = rat_sub(rat_mul(dg, max_p).ok()?, two_hard_eps).ok()?;
            if expected_res > zero || residual != expected_res {
                return None;
            }
            let da = rat_abs(rat_sub(shared, rat_mul(ga, probe).ok()?).ok()?).ok()?;
            let db = rat_abs(rat_sub(shared, rat_mul(gb, probe).ok()?).ok()?).ok()?;
            if da > hard_eps || db > hard_eps {
                return None;
            }
        }
        _ => return None,
    }

    let expected_rep_lb =
        rest_terminal_error_lb_pair(ga, gb, ctx.rep_u, ctx.rep_eps, ctx.arrival, ctx.merged)
            .ok()?;
    if ratio(reason.get("worst_case_position_error_lb_m")?)? != expected_rep_lb {
        return None;
    }
    if ctx.is_range {
        let expected_cell_lb =
            rest_terminal_error_lb_pair(ga, gb, hard_u, hard_eps, ctx.arrival, ctx.merged).ok()?;
        if ratio(reason.get("cell_worst_case_position_error_lb_m")?)? != expected_cell_lb {
            return None;
        }
    }
    Some(())
}

fn check_joint_docking_for_reader(stored: &Tree) -> Option<()> {
    if *stored.get("exact_boundary_m")? != Tree::Null
        || *stored.get("boundary_included")? != Tree::Null
    {
        return None;
    }
    let included = stored.get("included")?.as_array()?;
    let excluded = stored.get("excluded")?.as_array()?;
    let undecided = stored.get("undecided")?.as_array()?;
    let total_cells = included.len() + excluded.len() + undecided.len();
    if total_cells == 0 {
        return None;
    }
    let certs = stored.get("certificates")?.as_array()?;
    let all_certs = stored.get("all_certificates_verified")?.as_bool()?;
    if all_certs != !certs.is_empty() {
        return None;
    }

    let half = Ratio::new(1, 2).ok()?;
    let one = Ratio::one();
    let zero = Ratio::zero();
    let mut ids = std::collections::BTreeSet::new();
    let mut pieces = Vec::with_capacity(total_cells);
    let mut parsed_cells: Vec<(PerWorldDockingGroup, &Tree, &str, RatInterval, Ratio, Ratio)> =
        Vec::with_capacity(total_cells);
    let mut shared_axis: Option<&str> = None;
    let mut shared_gains: Option<Vec<Ratio>> = None;
    let mut shared_arrival: Option<Ratio> = None;
    let mut shared_fixed: Option<Ratio> = None;

    for (group, group_name, raw_cells) in [
        (PerWorldDockingGroup::Included, "included", included),
        (PerWorldDockingGroup::Excluded, "excluded", excluded),
        (PerWorldDockingGroup::Undecided, "undecided", undecided),
    ] {
        for cell in raw_cells {
            if cell.as_object()?.len() != PER_WORLD_DOCKING_CELL_KEYS {
                return None;
            }
            let id = cell.get("id")?.as_str()?;
            if id.is_empty() || !ids.insert(id) {
                return None;
            }
            let axis = cell.get("parameter")?.as_str()?;
            if !matches!(axis, "reading_error" | "command_bound")
                || shared_axis.is_some_and(|prev| prev != axis)
            {
                return None;
            }
            shared_axis = Some(axis);
            let iv = interval(cell.get("interval")?)?;
            let rep_u = ratio(cell.get("representative_u")?)?;
            let rep_eps = ratio(cell.get("representative_eps")?)?;
            let arrival = ratio(cell.get("packet_arrival_time")?)?;
            if !(half..=one).contains(&rep_u) || rep_eps < zero || arrival < one {
                return None;
            }
            if axis == "command_bound" {
                if !(half..=one).contains(&iv.lo) || !(half..=one).contains(&iv.hi) {
                    return None;
                }
            } else if iv.lo < zero {
                return None;
            }
            let gains = parse_sorted_positive_gains(cell.get("gains")?)?;
            if let Some(prev) = &shared_gains {
                if prev != &gains {
                    return None;
                }
            } else {
                shared_gains = Some(gains);
            }
            if *shared_arrival.get_or_insert(arrival) != arrival {
                return None;
            }
            let fixed = if axis == "command_bound" {
                rep_eps
            } else {
                rep_u
            };
            if *shared_fixed.get_or_insert(fixed) != fixed {
                return None;
            }
            pieces.push((iv, group_name));
            parsed_cells.push((group, cell, id, iv, rep_u, rep_eps));
        }
    }

    let axis = shared_axis?;
    let gains = shared_gains?;
    let arrival = shared_arrival?;
    let varying_u = axis == "command_bound";
    let range_lo = pieces.iter().map(|(iv, _)| iv.lo).min()?;
    let range_hi = pieces.iter().map(|(iv, _)| iv.hi).max()?;
    if varying_u && range_lo >= range_hi {
        return None;
    }

    check_partition_pieces(axis, None, stored, pieces)?;
    check_joint_docking_budget_and_steps(stored, included, excluded, undecided, gains.len(), None)?;

    let eps_summary = if !varying_u && range_lo != range_hi {
        format!("{}..{}", format_ratio(range_lo), format_ratio(range_hi))
    } else {
        format_ratio(if varying_u { shared_fixed? } else { range_lo })
    };
    let expected_unmerged = format!(
        "One velocity sample at t=1 (reading = v[1] + error with |error| <= {eps_summary}), arriving at t={}.",
        format_ratio(arrival)
    );
    let obs = stored.get("observation_summary")?.as_str()?;
    let merged = if obs == DOCKING_MERGED_OBS_SUMMARY {
        true
    } else if obs == expected_unmerged {
        false
    } else {
        return None;
    };

    let mut records = certs.iter();
    for (group, cell, id, iv, rep_u, rep_eps) in parsed_cells {
        let is_range = !iv.is_point();
        let (u_iv, eps_iv) = if varying_u {
            (iv, RatInterval::point(rep_eps))
        } else {
            (RatInterval::point(rep_u), iv)
        };
        let ctx = JointDockingCellCtx {
            gains: &gains,
            u_iv,
            eps_iv,
            rep_u,
            rep_eps,
            arrival,
            merged,
            is_range,
        };
        match group {
            PerWorldDockingGroup::Included => {
                if cell.get("status")?.as_str()? != "included"
                    || gains.len() > 2
                    || (merged && gains.len() != 1)
                {
                    return None;
                }
                if varying_u {
                    if !iv.lo_closed || rep_u != iv.pick_point(true).ok()? {
                        return None;
                    }
                } else if rep_eps != iv.pick_point(false).ok()? {
                    return None;
                }
                let expected_cid = format!("{id}-finite-game");
                if cell.get("certificate_id")?.as_str()? != expected_cid {
                    return None;
                }
                let recomputed = check_cert_record(
                    records.next()?,
                    &expected_cid,
                    "finite-game",
                    "family-inclusion",
                )?;
                check_docking_domain_binding(axis, iv, None, recomputed, true)?;
                let policy = cell.get("policy")?;
                check_docking_uniform_policy_fields(
                    policy, recomputed, &gains, u_iv, eps_iv, is_range,
                )?;
                if !winning_probes_match(policy, &gains, rep_u, rep_eps)?
                    || !policy_matches(
                        policy,
                        recomputed,
                        gains.len(),
                        eps_iv.hi,
                        !varying_u && !iv.hi_closed,
                    )?
                {
                    return None;
                }
                check_joint_docking_included_physics(policy, recomputed, &ctx)?;
            }
            PerWorldDockingGroup::Excluded => {
                if cell.get("status")?.as_str()? != "excluded" || gains.len() < 2 {
                    return None;
                }
                if varying_u {
                    if rep_u != iv.pick_point(false).ok()? {
                        return None;
                    }
                } else if !iv.lo_closed || rep_eps != iv.pick_point(true).ok()? {
                    return None;
                }
                let expected_cid = format!("{id}-alias-pair");
                if cell.get("certificate_id")?.as_str()? != expected_cid {
                    return None;
                }
                let recomputed = check_cert_record(
                    records.next()?,
                    &expected_cid,
                    "alias-pair",
                    "family-exclusion",
                )?;
                check_docking_domain_binding(axis, iv, None, recomputed, false)?;
                let reason = cell.get("refutation")?;
                check_docking_refutation_fields(reason, recomputed, None, rep_eps, is_range)?;
                check_joint_docking_excluded_proof(reason, &ctx)?;
            }
            PerWorldDockingGroup::Undecided => {
                let rep_in_cell = if varying_u {
                    (iv.lo..=iv.hi).contains(&rep_u)
                } else {
                    (iv.lo..=iv.hi).contains(&rep_eps)
                };
                if !is_clean_undecided_cell(cell, true) || !rep_in_cell {
                    return None;
                }
            }
        }
    }

    records.next().is_none().then_some(())
}

/// Spec-free self-consistency check for stored-answer readers (`mission.show`,
/// `mission.separate`, `mission.refute`) that do not receive the original `.fmission` file.
///
/// Validates exact outer answer shape, quantifier/echo consistency, and
/// spec-independent joint and per-world invariants for both docking and stance
/// without demanding unavailable mission bounds.
pub(super) fn check_stored_answer_for_reader(stored: &Tree) -> Option<()> {
    match check_stored_answer_shape(stored)? {
        (MissionTemplate::Docking, QuantifierOrder::JointForAllWorlds) => {
            check_joint_docking_for_reader(stored)
        }
        (MissionTemplate::Docking, QuantifierOrder::PerWorldExists) => {
            check_per_world_docking_for_reader(stored)
        }
        (MissionTemplate::Stance, QuantifierOrder::JointForAllWorlds) => {
            check_joint_stance_for_reader(stored)
        }
        (MissionTemplate::Stance, QuantifierOrder::PerWorldExists) => {
            check_per_world_stance_for_reader(stored)
        }
    }
}

/// Reversed-quantifier (`forall loads exists stance`) answers are `Estimated`
/// with zero proof bundles, so replay verifies the recorded witness, Farkas
/// dual, or budget-undecided cell directly against `spec` in O(1) exact
/// rational arithmetic without solving an LP.
pub(super) fn check_per_world_stance(
    spec: &StanceSpec,
    budget_steps: Option<usize>,
    stored: &Tree,
) -> Option<()> {
    let env = check_per_world_envelope(stored)?;
    if budget_steps.is_some_and(|limit| env.steps > limit) {
        return None;
    }

    let (expected_axis, range) = stance_axis_and_range(spec);
    let expected_iv = range.as_closed_interval();
    let check_header = |cell: &Tree, expected_id: &str, expected_keys: usize| -> Option<()> {
        let (axis, iv) = check_per_world_cell_header(cell, expected_id, expected_keys)?;
        (axis == expected_axis && iv == expected_iv).then_some(())
    };

    if let [cell] = env.included {
        if !(PER_LOAD_CORNER_COUNT..=PER_LOAD_MAX_STEPS).contains(&env.steps) {
            return None;
        }
        check_header(cell, PER_LOAD_INCLUDED_ID, 5)?;
        if !cell.get("certificate_ids")?.as_array()?.is_empty() {
            return None;
        }
        let witnesses = cell.get("per_load_witnesses")?.as_array()?;
        if witnesses.len() != PER_LOAD_CORNER_COUNT {
            return None;
        }
        let [px0, px1] = spec.load_px;
        let [py0, py1] = spec.load_py;
        let corners = [[px1, py1], [px1, py0], [px0, py1], [px0, py0]];
        let mut seen = std::collections::BTreeSet::new();
        let zero = Ratio::zero();
        for witness in witnesses {
            let parsed = parse_per_load_witness(witness)?;
            let [px, py] = [parsed.corner.px, parsed.corner.py];
            if !corners.contains(&[px, py])
                || !seen.insert([px, py])
                || parsed.corner.weight != spec.weight_newton
                || parsed.b < spec.half_width_m.lo
                || parsed.b > spec.half_width_m.hi
                || parsed.dx < spec.center_shift_x_m.lo
                || parsed.dx > spec.center_shift_x_m.hi
            {
                return None;
            }
            let feet = stance_feet(spec.half_length_m, parsed.b, parsed.dx)?;
            let mut sum_px = zero;
            let mut sum_py = zero;
            for ((&fj, foot), (&floor, &cap)) in parsed
                .corner
                .forces
                .iter()
                .zip(&feet)
                .zip(spec.force_floors_newton.iter().zip(&spec.capacities_newton))
            {
                if fj < floor || fj > cap {
                    return None;
                }
                sum_px = rat_add(sum_px, rat_mul(foot[0], fj).ok()?).ok()?;
                sum_py = rat_add(sum_py, rat_mul(foot[1], fj).ok()?).ok()?;
            }
            if sum_px != px || sum_py != py {
                return None;
            }
        }
        return (seen.len() == PER_LOAD_CORNER_COUNT).then_some(());
    }

    if let [cell] = env.excluded {
        if !(1..=PER_LOAD_MAX_STEPS).contains(&env.steps) {
            return None;
        }
        check_header(cell, PER_LOAD_EXCLUDED_ID, 10)?;
        check_stance_excluded_cell(cell, true)?;
        let [px, py] = ratios::<2>(cell.get("failing_load_corner")?)?;
        if !spec.load_px.contains(&px) || !spec.load_py.contains(&py) {
            return None;
        }
        let multipliers = ratios::<3>(cell.get("multipliers")?)?;
        let beta = stance_box_support(spec, multipliers)?;
        let gap_at = |dx: Ratio, v: Ratio| -> Option<Ratio> {
            let rhs = [
                spec.weight_newton,
                stance_mx(spec, px, dx)?,
                rat_mul(py, v).ok()?,
            ];
            rat_sub(dot3(multipliers, rhs)?, beta).ok()
        };
        let shift = !spec.center_shift_x_m.is_point();
        let zero = Ratio::zero();
        return match cell.get("farkas_mode")?.as_str()? {
            "affine-rhs-interval" if !shift && !spec.half_width_m.is_point() => {
                let v_iv = inverse_interval(expected_iv)?;
                let dx = spec.center_shift_x_m.lo;
                let g_lo = gap_at(dx, v_iv.lo)?;
                let g_hi = gap_at(dx, v_iv.hi)?;
                let gap = cell.get("gap")?;
                if gap.as_object()?.len() != 2 {
                    return Some(false);
                }
                (g_lo > zero
                    && g_hi > zero
                    && ratio(gap.get("at_lower_v")?)? == g_lo
                    && ratio(gap.get("at_upper_v")?)? == g_hi)
                    .then_some(())
            }
            "fixed" if shift || spec.half_width_m.is_point() => {
                let v = rat_inv(spec.half_width_m.lo).ok()?;
                let g_lo = gap_at(spec.center_shift_x_m.lo, v)?;
                let g_hi = if shift {
                    gap_at(spec.center_shift_x_m.hi, v)?
                } else {
                    g_lo
                };
                (g_lo > zero && g_hi > zero && ratio(cell.get("gap")?)? == g_lo.min(g_hi))
                    .then_some(())
            }
            _ => None,
        };
    }

    if let [cell] = env.undecided {
        check_header(cell, PER_LOAD_UNDECIDED_ID, 4)?;
        return check_per_world_undecided_reason(cell, env.steps, Some(budget_steps));
    }
    None
}

fn same(a: &Tree, b: &Tree, fields: &[&str]) -> bool {
    fields.iter().all(|field| {
        a.get(field)
            .zip(b.get(field))
            .is_some_and(|(left, right)| left.same_value(right))
    })
}

impl Subject<'_> {
    pub(super) fn check(&self, query: &Tree, art: &VerifiedArtifact) -> Result<(), &'static str> {
        let bundle =
            Tree::parse(&art.written.bundle_bytes).map_err(|_| "invalid audited bundle")?;
        let payload = bundle
            .get("proof")
            .and_then(|proof| proof.get("payload"))
            .ok_or("missing audited payload")?;
        let statement = query.get("statement").ok_or("missing audited statement")?;
        let iv = self
            .cell
            .get("interval")
            .and_then(interval)
            .ok_or("invalid recorded interval")?;
        let valid = match &self.doc.body {
            MissionBody::Docking(spec) => self.docking(spec, iv, statement, payload, query, art),
            MissionBody::Stance(spec) => self.stance(spec, iv, statement, payload, query, art),
        };
        if valid == Some(true) {
            Ok(())
        } else {
            Err("audited proof does not cover the recorded mission cell")
        }
    }

    fn docking(
        &self,
        spec: &DockingSpec,
        iv: RatInterval,
        statement: &Tree,
        payload: &Tree,
        query: &Tree,
        art: &VerifiedArtifact,
    ) -> Option<bool> {
        let cell = self.cell;
        if cell.as_object()?.len() != PER_WORLD_DOCKING_CELL_KEYS {
            return Some(false);
        }
        let inclusion = art.kind == "finite-game";
        let audited = art.recomputed.as_ref()?;
        let mut gains = spec.gains.clone();
        gains.sort();
        gains.dedup();
        let support = numbers(&gains);
        let game = statement.get("game")?;
        let varying_u = !spec.command_bound.is_point();
        let axis = if varying_u {
            "command_bound"
        } else {
            "reading_error"
        };
        let is_range = !iv.is_point();
        // Use the same representative as the family partition. Error and
        // command authority have opposite monotonicity.
        let (u, eps) = if varying_u {
            (iv.pick_point(inclusion).ok()?, spec.reading_error.lo)
        } else {
            (spec.command_bound.lo, iv.pick_point(!inclusion).ok()?)
        };
        // Uniform winning policies start at a closed command bound, and
        // reading_error exclusions start at a closed lower error threshold.
        if (inclusion == varying_u) && !iv.lo_closed {
            return Some(false);
        }
        // Bind the offered query domain and independently audited domain
        // metadata directly to `iv` (no trust in any producer threshold):
        // point cells require Fixed [0, 0], while non-point cells require an
        // interval certificate covering the exact cell endpoints and closure.
        if check_docking_domain_binding(axis, iv, Some(query.get("domain")?), audited, inclusion)
            .is_none()
        {
            return Some(false);
        }
        // The alias proof names a merged channel. A singleton finite game
        // can still win with identical commands for every observation.
        let channel = (spec.merge_observations && !inclusion).then(|| text("merged"));
        if cell.get("gains")? != &support
            || game.get("gain_support")? != &support
            || ratio(game.get("command_bound")?)? != u
            || ratio(cell.get("representative_u")?)? != u
            || ratio(game.get("reading_error")?)? != eps
            || ratio(cell.get("representative_eps")?)? != eps
            || ratio(game.get("packet_arrival_time")?)? != spec.packet_arrival_time
            || !same(cell, game, &["packet_arrival_time"])
            || game.get("observation_channel") != channel.as_ref()
        {
            return Some(false);
        }
        if inclusion {
            let policy = cell.get("policy")?;
            if spec.merge_observations && gains.len() != 1 {
                return Some(false);
            }
            let (u_iv, eps_iv) = if varying_u {
                (iv, RatInterval::point(eps))
            } else {
                (RatInterval::point(u), iv)
            };
            Some(
                cell.get("status")?.as_str()? == "included"
                    && check_docking_uniform_policy_fields(
                        policy, audited, &gains, u_iv, eps_iv, is_range,
                    )
                    .is_some()
                    && winning_probes_match(policy, &gains, u, eps)?
                    && policy_matches(
                        policy,
                        audited,
                        gains.len(),
                        eps_iv.hi,
                        !varying_u && !iv.hi_closed,
                    )?
                    && same(
                        policy,
                        payload.get("policy")?,
                        &[
                            "probe",
                            "threshold",
                            "without_packet",
                            "reading_le",
                            "reading_gt",
                        ],
                    ),
            )
        } else {
            let reason = cell.get("refutation")?;
            let witness = payload.get("witness")?;
            Some(
                cell.get("status")?.as_str()? == "excluded"
                    && check_docking_refutation_fields(
                        reason,
                        audited,
                        Some(witness),
                        eps,
                        is_range,
                    )
                    .is_some(),
            )
        }
    }

    fn stance(
        &self,
        spec: &StanceSpec,
        iv: RatInterval,
        statement: &Tree,
        payload: &Tree,
        query: &Tree,
        art: &VerifiedArtifact,
    ) -> Option<bool> {
        let cell = self.cell;
        let shift = !spec.center_shift_x_m.is_point();
        if *statement.get("ports_ordered")? != arr(spec.ports.iter().map(text))
            || *statement.get("capacities_newton")? != numbers(&spec.capacities_newton)
            || *statement.get("force_floors_newton")? != numbers(&spec.force_floors_newton)
        {
            return Some(false);
        }
        if art.kind != "lp-primal" {
            return self.exclusion(
                spec,
                iv,
                statement,
                payload,
                query,
                art.recomputed.as_ref()?,
            );
        }
        if cell.as_object()?.len() != 7 {
            return Some(false);
        }

        let design = |point| {
            if shift {
                (spec.half_width_m.lo, point)
            } else {
                (point, spec.center_shift_x_m.lo)
            }
        };
        let (b, dx) = design(if self.index == 0 { iv.lo } else { iv.hi });
        let feet = stance_feet(spec.half_length_m, b, dx)?;
        let loads = statement.get("load_box")?;
        if *statement.get("coordinates_m")? != arr(feet.iter().map(|foot| numbers(foot)))
            || ratio(statement.get("weight_newton")?)? != spec.weight_newton
            || *loads.get("P_x")? != numbers(&spec.load_px)
            || *loads.get("P_y")? != numbers(&spec.load_py)
        {
            return Some(false);
        }
        // Only the lower endpoint's witness is repeated in the answer. The
        // auditor checks all four corners at the upper endpoint independently.
        if self.index == 0 {
            let vertices = cell.get("vertices")?.as_array()?;
            let proved = payload.get("vertices")?.as_array()?;
            if ratio(cell.get("witness_half_width_m")?)? != b
                || ratio(cell.get("witness_center_shift_x_m")?)? != dx
                || vertices.len() != 4
                || proved.len() != 4
            {
                return Some(false);
            }
            for (a, p) in vertices.iter().zip(proved) {
                if a.as_object()?.len() != 3
                    || a.get("first_moment")? != p.get("first_moment")?.get("value")?
                    || a.get("support_torque")? != p.get("torque")?.get("value")?
                    || a.get("forces_newton")? != p.get("forces_newton")?
                {
                    return Some(false);
                }
            }
        }
        Some(true)
    }

    fn exclusion(
        &self,
        spec: &StanceSpec,
        iv: RatInterval,
        statement: &Tree,
        payload: &Tree,
        query: &Tree,
        audited: &Tree,
    ) -> Option<bool> {
        let cell = self.cell;
        if cell.as_object()?.len() != 10 {
            return Some(false);
        }
        let [px, py] = ratios::<2>(cell.get("failing_load_corner")?)?;
        if !spec.load_px.contains(&px)
            || !spec.load_py.contains(&py)
            || !same(cell, payload, &["multipliers"])
            || *statement.get("matrix")? != arr(normalized_rect_matrix().iter().map(|r| numbers(r)))
        {
            return Some(false);
        }
        let w = spec.weight_newton;
        let mx = |dx| stance_mx(spec, px, dx);
        let shift = !spec.center_shift_x_m.is_point();
        let zero = Ratio::zero();
        match cell.get("farkas_mode")?.as_str()? {
            "fixed" if shift || iv.is_point() => {
                let width = if shift { spec.half_width_m.lo } else { iv.lo };
                let my = rat_div(py, width).ok()?;
                let [_, scale, _] = payload.get("multipliers")?.as_array()? else {
                    return None;
                };
                let rhs = statement.get("rhs_newton")?;
                if !shift {
                    return Some(
                        *rhs == numbers(&[w, mx(spec.center_shift_x_m.lo)?, my])
                            && cell.get("gap")? == audited.get("gap")?
                            && cell.get("v_interval")? == &Tree::Null,
                    );
                }
                // The solver can first discover an exclusion at either end.
                // Check the actual representative, then extend the audited gap
                // by its exact linear change across the entire shift interval.
                let [weight, x, y] = rhs.as_array()? else {
                    return None;
                };
                let x = ratio(x)?;
                if ratio(weight)? != w
                    || ratio(y)? != my
                    || (x != mx(iv.pick_point(true).ok()?)?
                        && x != mx(iv.pick_point(false).ok()?)?)
                {
                    return Some(false);
                }
                let scale = ratio(scale)?;
                let gap = ratio(audited.get("gap")?)?;
                let covers = |dx, closed: bool| {
                    let change = rat_mul(scale, rat_sub(mx(dx)?, x).ok()?).ok()?;
                    let value = rat_add(gap, change).ok()?;
                    Some(value > zero || (!closed && value.is_zero()))
                };
                Some(
                    covers(iv.lo, iv.lo_closed)?
                        && covers(iv.hi, iv.hi_closed)?
                        && cell.get("gap")? == audited.get("gap")?
                        && cell.get("v_interval")? == &Tree::Null,
                )
            }
            "affine-rhs-interval" if !shift => {
                let v = inverse_interval(iv)?;
                let domain = query.get("domain")?.get("cell")?;
                let rhs = statement.get("rhs_affine")?;
                let parameter = statement.get("parameter")?;
                let gap = cell.get("gap")?;
                if gap.as_object()?.len() != 2 {
                    return Some(false);
                }
                let [lo, hi] = audited.get("endpoints")?.as_array()? else {
                    return None;
                };
                Some(
                    interval(cell.get("v_interval")?)? == v
                        && *domain.get("lo")? == pair(v.lo)
                        && *domain.get("hi")? == pair(v.hi)
                        && *domain.get("closed")?
                            == arr([Tree::Bool(v.lo_closed), Tree::Bool(v.hi_closed)])
                        && parameter.get("name")?.as_str()? == "v"
                        && parameter.get("unit")?.as_str()? == "1/m"
                        && *rhs.get("offset")?
                            == numbers(&[w, mx(spec.center_shift_x_m.lo)?, zero])
                        && *rhs.get("slope")? == numbers(&[zero, zero, py])
                        && gap.get("at_lower_v")? == lo.get("gap")?
                        && gap.get("at_upper_v")? == hi.get("gap")?,
                )
            }
            _ => None,
        }
    }
}

/// The auditor checks the chosen probe. The answer also advertises *all*
/// winning probes at the representative error. For two gains the closed
/// interval where the sensor readings can coincide must be removed, even
/// when only one endpoint touches. These are interval operations, no search.
fn winning_probes_match(policy: &Tree, gains: &[Ratio], u: Ratio, eps: Ratio) -> Option<bool> {
    let feasible = |g| feasible_probe_interval_for_gain(g, u).ok().flatten();
    let pieces = match gains {
        [only] => vec![feasible(*only)?],
        [a, b] => {
            let joint = feasible(*a)?.intersect(feasible(*b)?)?;
            let cutoff = rat_div(rat_add(eps, eps).ok()?, rat_sub(*b, *a).ok()?).ok()?;
            joint.subtract(RatInterval::closed(rat_neg(cutoff).ok()?, cutoff)?)
        }
        _ => return None,
    };
    let probe = ratio(policy.get("probe")?)?;
    Some(
        pieces.iter().any(|iv| iv.contains(probe))
            && policy
                .get("winning_probe_intervals")?
                .same_value(&arr(pieces.into_iter().map(interval_tree))),
    )
}

/// The stored answer exposes both a command table and per-gain trajectories.
/// Check both against the audited threshold policy and the two reading
/// extremes independently replayed by the verifier for each gain.
fn policy_matches(
    policy: &Tree,
    audited: &Tree,
    worlds: usize,
    max_error: Ratio,
    open_upper_eps: bool,
) -> Option<bool> {
    let branches = policy.get("branches")?.as_array()?;
    let trajectories = policy.get("trajectories")?.as_array()?;
    let vertices = audited.get("error_vertices")?.as_array()?;
    if branches.len() != worlds
        || trajectories.len() != worlds
        || vertices.len() != 2 * worlds
        || *audited.get("worlds")? != Tree::Num(worlds.to_string())
    {
        return Some(false);
    }
    for branch in branches {
        if branch.as_object()?.len() != DOCKING_BRANCH_KEYS {
            return Some(false);
        }
    }
    let le = policy.get("reading_le")?;
    let gt = policy.get("reading_gt")?;
    let consistent = match branches {
        [only] => {
            policy.get("separation_margin")? == &Tree::Null
                && only.get("max_reading")? == &Tree::Null
                && only.get("commands")? == le
                && le == gt
                && le == policy.get("without_packet")?
        }
        [first, last] => {
            // Check the stored margin against the audited extreme readings.
            // At an open upper error limit the two readings can just meet;
            // at a closed upper limit the right interval must stay strictly above threshold.
            let [a_lo, a_hi, b_lo, b_hi] = vertices else {
                return None;
            };
            let (left_lo, left_hi, right_lo) =
                if ratio(a_lo.get("reading")?)? < ratio(b_lo.get("reading")?)? {
                    (a_lo, a_hi, b_lo)
                } else {
                    (b_lo, b_hi, a_lo)
                };
            let threshold = ratio(policy.get("threshold")?)?;
            let probe = ratio(policy.get("probe")?)?;
            let center = |v: &Tree| rat_mul(ratio(v.get("gain")?)?, probe).ok();
            let margin = rat_sub(
                ratio(right_lo.get("reading")?)?,
                ratio(left_hi.get("reading")?)?,
            )
            .ok()?;
            let right_edge = rat_sub(center(right_lo)?, max_error).ok()?;
            let right_ok = if open_upper_eps {
                right_edge >= threshold
            } else {
                right_edge > threshold
            };
            ratio(policy.get("separation_margin")?)? == margin
                && rat_add(center(left_lo)?, max_error).ok()? <= threshold
                && right_ok
                && first.get("max_reading")? == policy.get("threshold")?
                && first.get("commands")? == le
                && last.get("max_reading")? == &Tree::Null
                && last.get("commands")? == gt
        }
        _ => false,
    };
    if !consistent {
        return Some(false);
    }
    let one = Ratio::one();
    let zero = Ratio::zero();
    for (trajectory, ends) in trajectories.iter().zip(vertices.as_chunks::<2>().0) {
        if trajectory.as_object()?.len() != PER_WORLD_DOCKING_TRAJ_KEYS
            || ratio(trajectory.get("terminal_position")?)? != one
            || ratio(trajectory.get("terminal_velocity")?)? != zero
        {
            return Some(false);
        }
        let readings = trajectory.get("reading_interval")?.as_array()?;
        if readings.len() != 2 {
            return Some(false);
        }
        for (vertex, reading) in ends.iter().zip(readings) {
            if vertex.as_object()?.len() != DOCKING_ERROR_VERTEX_KEYS
                || !same(trajectory, vertex, &["commands", "gain"])
                || vertex.get("reading")? != reading
                || vertex.get("position")? != trajectory.get("terminal_position")?
                || vertex.get("velocity")? != trajectory.get("terminal_velocity")?
            {
                return Some(false);
            }
        }
    }
    Some(true)
}
