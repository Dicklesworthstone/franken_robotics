//! Bind an independently audited query to the request that is being replayed.
//!
//! Proof validity alone does not say which half-width, gain or load the user
//! asked about. Reconstruct the statement from the original mission and the
//! selected region, without repeating a search or solving a linear program.

use super::{
    ExactMissionDoc, MissionBody, RatInterval, Tree, VerifiedArtifact, arr, format_ratio,
    interval_tree, text,
};
use frob_core::id::Blake3;
use frob_core::proof::Ratio;
use frob_mission::doc::{DockingSpec, MissionTemplate, ParamRange, QuantifierOrder, StanceSpec};
use frob_mission::docking::{exact_command_bound_threshold, feasible_probe_interval_for_gain};
use frob_mission::rat::{parse_ratio, rat_add, rat_div, rat_inv, rat_mul, rat_neg, rat_sub};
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
    cell.get("certificate_ids").is_none()
        && matches!(cell.get("certificate_id"), None | Some(Tree::Null))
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
    if matches!(doc.body, MissionBody::Stance(_)) {
        check_joint_stance_budget_and_steps(
            axis,
            stored,
            stored.get("included")?.as_array()?,
            stored.get("excluded")?.as_array()?,
            stored.get("undecided")?.as_array()?,
            Some(doc.budget_steps),
        )?;
    }
    check_partition_pieces(axis, Some(range), stored, pieces)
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

fn check_stance_cert_record<'a>(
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
    let verts = recomputed.get("vertices")?.as_array()?;
    if verts.len() != PER_LOAD_CORNER_COUNT {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    for v in verts {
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
        "fixed" => (ratio(recomputed.get("gap")?)? == ratio(cell.get("gap")?)?).then_some(()),
        "affine-rhs-interval" => {
            let v_iv = inverse_interval(iv)?;
            let [lo, hi] = recomputed.get("endpoints")?.as_array()? else {
                return None;
            };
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
            let recomputed = check_stance_cert_record(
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
        let recomputed =
            check_stance_cert_record(records.next()?, cid, "lp-farkas", "family-exclusion")?;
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

/// Spec-free self-consistency check for stored-answer readers (`mission.show`,
/// `mission.separate`, `mission.refute`) that do not receive the original `.fmission` file.
///
/// Validates exact outer answer shape, quantifier/echo consistency, and
/// spec-independent stance invariants (blocking common-design impersonation,
/// invalid stop reasons / step bounds, and detectable physical splices) without
/// demanding unavailable `StanceSpec` bounds or touching docking cell semantics.
pub(super) fn check_stored_answer_for_reader(stored: &Tree) -> Option<()> {
    match check_stored_answer_shape(stored)? {
        (MissionTemplate::Docking, _) => Some(()),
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
            MissionBody::Docking(spec) => self.docking(spec, iv, statement, payload, art),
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
        art: &VerifiedArtifact,
    ) -> Option<bool> {
        let cell = self.cell;
        let inclusion = art.kind == "finite-game";
        let audited = art.recomputed.as_ref()?;
        let mut gains = spec.gains.clone();
        gains.sort();
        gains.dedup();
        let support = numbers(&gains);
        let game = statement.get("game")?;
        // Use the same representative as the family partition. Error and
        // command authority have opposite monotonicity.
        let (u, eps) = if spec.command_bound.is_point() {
            (spec.command_bound.lo, iv.pick_point(!inclusion).ok()?)
        } else {
            (iv.pick_point(inclusion).ok()?, spec.reading_error.lo)
        };
        // A midpoint proof cannot by itself settle the open end of a cell.
        // Uniform winning policies start at a closed command bound. Open
        // exclusions end at the algebraic feasibility limit, with no search.
        let varying_u = !spec.command_bound.is_point();
        if (inclusion == varying_u) && !iv.lo_closed {
            return Some(false);
        }
        if varying_u && !inclusion && !iv.hi_closed {
            let (limit, _) =
                exact_command_bound_threshold(&gains, eps, self.doc.quantifiers).ok()?;
            if iv.hi > limit {
                return Some(false);
            }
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
            Some(
                cell.get("status")?.as_str()? == "included"
                    && winning_probes_match(policy, &gains, u, eps)?
                    && policy_matches(
                        policy,
                        audited,
                        gains.len(),
                        if varying_u { eps } else { iv.hi },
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
            // The auditor returns the two gains and the probe, but the
            // answer also reports both sensor intervals. Rebuild them from
            // those checked values, including the zero and merged cases.
            let readings = |gain: &str| {
                let endpoints = match audited.get("reason")?.as_str()? {
                    "empty-probe-intersection" | "merged-observations" => {
                        [ratio(audited.get("shared_reading")?)?; 2]
                    }
                    "late-packet" | "observation-overlap" => {
                        let center =
                            rat_mul(ratio(audited.get(gain)?)?, ratio(audited.get("probe")?)?)
                                .ok()?;
                        [rat_sub(center, eps).ok()?, rat_add(center, eps).ok()?]
                    }
                    _ => return None,
                };
                Some(numbers(&endpoints))
            };
            Some(
                cell.get("status")?.as_str()? == "excluded"
                    && *reason.get("reading_interval_a")? == readings("gain_a")?
                    && *reason.get("reading_interval_b")? == readings("gain_b")?
                    && same(
                        reason,
                        witness,
                        &["gain_a", "gain_b", "reason", "shared_reading"],
                    )
                    && reason.get("witness_probe")? == witness.get("probe")?
                    && reason.get("separation_residual")? == audited.get("separation_residual")?
                    && reason.get("worst_case_position_error_lb_m")?
                        == audited.get("worst_case_position_error_lb")?,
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
                if a.get("first_moment")? != p.get("first_moment")?.get("value")?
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
fn policy_matches(policy: &Tree, audited: &Tree, worlds: usize, max_error: Ratio) -> Option<bool> {
    let branches = policy.get("branches")?.as_array()?;
    let trajectories = policy.get("trajectories")?.as_array()?;
    let vertices = audited.get("error_vertices")?.as_array()?;
    if branches.len() != worlds || trajectories.len() != worlds || vertices.len() != 2 * worlds {
        return Some(false);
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
            // At an open upper error limit the two readings can just meet.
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
            ratio(policy.get("separation_margin")?)? == margin
                && rat_add(center(left_lo)?, max_error).ok()? <= threshold
                && rat_sub(center(right_lo)?, max_error).ok()? >= threshold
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
    for (trajectory, ends) in trajectories.iter().zip(vertices.as_chunks::<2>().0) {
        let readings = trajectory.get("reading_interval")?.as_array()?;
        if readings.len() != 2 {
            return Some(false);
        }
        for (vertex, reading) in ends.iter().zip(readings) {
            if !same(trajectory, vertex, &["commands", "gain"])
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
