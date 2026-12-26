//! Bind an independently audited query to the request that is being replayed.
//!
//! Proof validity alone does not say which half-width, gain or load the user
//! asked about. Reconstruct the statement from the original mission and the
//! selected region, without repeating a search or solving a linear program.

use super::{
    ExactMissionDoc, MissionBody, RatInterval, Tree, VerifiedArtifact, arr, format_ratio,
    interval_tree, text,
};
use frob_core::proof::Ratio;
use frob_mission::doc::{DockingSpec, ParamRange, StanceSpec};
use frob_mission::docking::{exact_command_bound_threshold, feasible_probe_interval_for_gain};
use frob_mission::rat::{parse_ratio, rat_add, rat_div, rat_inv, rat_mul, rat_neg, rat_sub};
use frob_mission::stance::normalized_rect_matrix;

const PER_LOAD_INCLUDED_ID: &str = "stance-per-load-included";
const PER_LOAD_EXCLUDED_ID: &str = "stance-per-load-excluded";
const PER_LOAD_UNDECIDED_ID: &str = "stance-per-load-undecided";
const PER_LOAD_BUDGET_REASON: &str = "step budget exhausted during exact rational LP simplex";
const PER_LOAD_SIMPLEX_LIMIT_REASON: &str = "exact rational LP simplex iteration limit reached";
const PER_LOAD_SIMPLEX_ITER_CAP: usize = 512;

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
    let mut boundary = None;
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
            let iv = interval(cell.get("interval")?)?;
            // Width exclusion ends just below the reported critical width.
            // A cut at the very end of the requested range is not interior.
            if axis == "half_width_m" && group == "excluded" && !iv.hi_closed && iv.hi < range.hi {
                boundary = Some(iv.hi);
            }
            pieces.push((iv, group));
        }
    }
    pieces.sort_unstable_by_key(|(iv, _)| (iv.lo, iv.hi));
    let mut next = (range.lo, true);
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
    (next == (range.hi, false)
        && *stored.get("exact_boundary_m")?
            == boundary.map_or(Tree::Null, |b| text(format_ratio(b)))
        && *stored.get("boundary_included")? == boundary_included)
        .then_some(())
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
    if *stored.get("exact_boundary_m")? != Tree::Null
        || *stored.get("boundary_included")? != Tree::Null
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
    if budget_steps.is_some_and(|limit| steps > limit) {
        return None;
    }

    let (axis, range) = stance_axis_and_range(spec);
    let expected_iv = range.as_closed_interval();
    let check_cell_header = |cell: &Tree, expected_id: &str, expected_keys: usize| -> Option<()> {
        if cell.as_object()?.len() != expected_keys
            || cell.get("id")?.as_str()? != expected_id
            || cell.get("parameter")?.as_str()? != axis
            || interval(cell.get("interval")?)? != expected_iv
        {
            return None;
        }
        Some(())
    };

    if let [cell] = included {
        if steps < 4 {
            return None;
        }
        check_cell_header(cell, PER_LOAD_INCLUDED_ID, 5)?;
        if !cell.get("certificate_ids")?.as_array()?.is_empty() {
            return None;
        }
        let witnesses = cell.get("per_load_witnesses")?.as_array()?;
        if witnesses.len() != 4 {
            return None;
        }
        let [px0, px1] = spec.load_px;
        let [py0, py1] = spec.load_py;
        let corners = [[px1, py1], [px1, py0], [px0, py1], [px0, py0]];
        let mut seen = std::collections::BTreeSet::new();
        let zero = Ratio::zero();
        for witness in witnesses {
            if witness.as_object()?.len() != 5 {
                return None;
            }
            let [px, py] = ratios::<2>(witness.get("first_moment")?)?;
            if !corners.contains(&[px, py]) || !seen.insert([px, py]) {
                return None;
            }
            let [tx, ty, tz] = ratios::<3>(witness.get("support_torque")?)?;
            if tx != py || ty != rat_neg(px).ok()? || !tz.is_zero() {
                return None;
            }
            let b = ratio(witness.get("chosen_half_width_m")?)?;
            let dx = ratio(witness.get("chosen_center_shift_x_m")?)?;
            if b <= zero
                || b < spec.half_width_m.lo
                || b > spec.half_width_m.hi
                || dx < spec.center_shift_x_m.lo
                || dx > spec.center_shift_x_m.hi
            {
                return None;
            }
            let forces = ratios::<4>(witness.get("forces_newton")?)?;
            let feet = stance_feet(spec.half_length_m, b, dx)?;
            let mut sum_f = zero;
            let mut sum_px = zero;
            let mut sum_py = zero;
            for ((&fj, foot), (&floor, &cap)) in forces
                .iter()
                .zip(&feet)
                .zip(spec.force_floors_newton.iter().zip(&spec.capacities_newton))
            {
                if fj < floor || fj > cap {
                    return None;
                }
                sum_f = rat_add(sum_f, fj).ok()?;
                sum_px = rat_add(sum_px, rat_mul(foot[0], fj).ok()?).ok()?;
                sum_py = rat_add(sum_py, rat_mul(foot[1], fj).ok()?).ok()?;
            }
            if sum_f != spec.weight_newton || sum_px != px || sum_py != py {
                return None;
            }
        }
        return (seen.len() == 4).then_some(());
    }

    if let [cell] = excluded {
        if steps < 1 {
            return None;
        }
        check_cell_header(cell, PER_LOAD_EXCLUDED_ID, 10)?;
        if *cell.get("certificate_id")? != Tree::Null
            || cell.get("explanation")?.as_str()?.is_empty()
        {
            return None;
        }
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
                (interval(cell.get("v_interval")?)? == v_iv
                    && g_lo > zero
                    && g_hi > zero
                    && gap.as_object()?.len() == 2
                    && ratio(gap.get("at_lower_v")?)? == g_lo
                    && ratio(gap.get("at_upper_v")?)? == g_hi)
                    .then_some(())
            }
            "fixed" if shift || spec.half_width_m.is_point() => {
                if *cell.get("v_interval")? != Tree::Null {
                    return None;
                }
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

    if let [cell] = undecided {
        check_cell_header(cell, PER_LOAD_UNDECIDED_ID, 4)?;
        return match cell.get("reason")?.as_str()? {
            PER_LOAD_BUDGET_REASON => (budget_steps == Some(steps)).then_some(()),
            PER_LOAD_SIMPLEX_LIMIT_REASON => (steps >= PER_LOAD_SIMPLEX_ITER_CAP).then_some(()),
            _ => None,
        };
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
