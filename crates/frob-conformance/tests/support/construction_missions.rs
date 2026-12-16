//! Host observations for the mission and sensing constructions.
//! A host result supplies neither an auditor verdict nor a runnable control.
use std::collections::{BTreeMap, BTreeSet};

use frob_conformance::compendium::{
    d5::MatQ,
    d6,
    d8::SplitMix64,
    rat::{Rat, r, ri},
};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};
use frob_core::{
    evidence::DetClass,
    id::hash_blob,
    proof::{CellRef, ProofRef},
};
use frob_lie::{LieError, So3, So3Ops, So3Tangent, Vec3};
use frob_mission::revalidate::{
    Amendment, FieldRef, Provenance, RevalidationIndex, RevalidationScope, missing_dependencies,
};

fn exact(name: &str, observed: String, expected: &str) -> Outcome {
    if observed != expected {
        return Outcome::fail(format!("{name} observed {observed}, expected {expected}"));
    }
    Outcome::Pass {
        measured: Some(Measured::exact(name, observed, "exact", expected)),
        determinism: Some(DetClass::D0Exact),
        synthetic: true,
    }
}

fn query(eps: Rat, packet_on_time: bool) -> d6::DockingQuery {
    d6::DockingQuery {
        u_max: r(3, 4),
        eps,
        gains: vec![ri(1), ri(2)],
        packet_on_time,
        pos_tol: ri(0),
        require_v2_nonneg: false,
    }
}

fn quantifiers(_: &mut Ctx) -> Outcome {
    let late = query(ri(0), false);
    // The diagonal of the success matrix witnesses two per-world policies.
    // A strictly positive minimax residual excludes *every* shared command.
    let mut accepts = Vec::new();
    for g in &late.gains {
        let (p, u, v) = d6::docking_commands_for_gain(g, &r(1, 4));
        accepts.push(
            late.gains
                .iter()
                .map(|world| {
                    let t = d6::docking_simulate(world, &p, &u, &v);
                    t.x3 == ri(1) && t.v3.is_zero()
                })
                .collect(),
        );
    }
    let verdict = d6::quantifier_order_finite(&accepts);
    if verdict != d6::mission_feasible_late_packet(&late.u_max)
        || d6::docking_unseparated_min_pos_error(&late.gains) != Some(r(1, 3))
    {
        return Outcome::fail(format!("late packet success matrix {accepts:?}"));
    }
    exact(
        "policies",
        format!(
            "individual={},joint={}",
            verdict.forall_worlds_exists_policy, verdict.exists_policy_forall_worlds
        ),
        "individual=true,joint=false",
    )
}

fn strictness(_: &mut Ctx) -> Outcome {
    let q = query(r(5, 16), true);
    let Some((_, p)) = d6::docking_first_command_interval(&q.gains, &q.u_max, false) else {
        return Outcome::fail("empty first-command interval");
    };
    let residual = p - ri(2) * q.eps.clone();
    if !residual.is_zero() || d6::docking_query_feasible(&q) {
        return Outcome::fail(format!("strict separation at contact: residual {residual}"));
    }
    // (0,1] has no least element: halving any candidate produces a smaller
    // admissible witness. Exercise that descent without rounding to zero.
    let mut w = ri(1);
    for _ in 0..64 {
        let next = &w / &ri(2);
        if !next.is_pos() || next >= w {
            return Outcome::fail(format!("invalid open-endpoint witness {next} below {w}"));
        }
        w = next;
    }
    exact(
        "strict boundary and descent",
        format!("{residual},{w}"),
        "0,1/18446744073709551616",
    )
}

fn stage_success(_: &mut Ctx) -> Outcome {
    let mut hist = BTreeMap::new();
    for a in 0..20 {
        for b in 0..20 {
            let reached = (0..20).filter(|&w| w != a);
            let passes = reached.clone().filter(|&w| w != b).count() as i64;
            let conditional = r(passes, reached.count() as i64);
            let joint = r(passes, 20);
            if passes != 18 + i64::from(a == b)
                || r(19, 20) * conditional != joint
                || r(19, 20).powu(2) == joint
            {
                return Outcome::fail(format!("failures at {a},{b}: {passes} worlds passed"));
            }
            *hist.entry(passes).or_insert(0) += 1;
        }
    }
    exact(
        "worlds passed: failure pairs",
        format!("{hist:?}"),
        "{18: 380, 19: 20}",
    )
}

fn shifted_feet(_: &mut Ctx) -> Outcome {
    let a = (&ri(0), &r(19, 10));
    let b = (&r(9, 10), &ri(1));
    let (e, w) = d6::midpoint_2d(a, b);
    let pairs = [a, b, (&e, &w)];
    let results = pairs.map(|(u, v)| {
        (
            d6::shifted_feet_positive_pair_force(u, v),
            d6::shifted_feet_feasible(u, v),
        )
    });
    let [left, right, mid] = results;
    if left != (r(19, 20), true) || right != left || mid.1 {
        return Outcome::fail(format!(
            "endpoint or midpoint verdicts {left:?} {right:?} {mid:?}"
        ));
    }
    exact("midpoint force", mid.0.to_string(), "841/800")
}

// Four finite C-17 mappings. Each negative specimen goes through the
// same checker as its positive partner. The independent auditor has its
// own site and cannot inherit any of these verdicts.
fn mappings(_: &mut Ctx) -> Outcome {
    // Exclusion: f1 + f2 = 2 with nonnegative slacks on the half-unit caps.
    let m = MatQ::from_ints(&[&[1, 1, 0, 0], &[1, 0, 1, 0], &[0, 1, 0, 1]]);
    let exclusion = |y: &[Rat]| {
        d6::verify_farkas_witness(&m.data, &[ri(2), r(1, 2), r(1, 2)], y)
            == d6::FarkasVerdict::InfeasibleCertified
    };
    // Inclusion on the affine load segment [0,1] by interpolation.
    let forces = [[ri(0), ri(0)], [r(1, 2), r(1, 2)]];
    let inclusion = |vertices: &[[Rat; 2]]| {
        vertices.len() == 2
            && vertices.iter().zip([ri(0), ri(1)]).all(|([a, b], load)| {
                a + b == load && [a, b].iter().all(|f| !f.is_neg() && **f <= r(1, 2))
            })
    };
    // Both amended queries are feasible. Only the smaller uncertainty set
    // can inherit the inclusion without a fresh proof. A larger *infeasible*
    // query here would let a checker ignoring direction pass by accident.
    let changes = [r(1, 8), r(9, 32)];
    if !changes
        .iter()
        .all(|eps| d6::docking_query_feasible(&query(eps.clone(), true)))
    {
        return Outcome::fail("R3 must isolate direction from feasibility");
    }
    let transport = |eps: &Rat| *eps <= r(1, 4);
    // Compose two stages only if the guarantee is contained in the
    // entry set and the stages do not spend the same clock tick twice.
    let compose = |end: [Rat; 2], ticks: [u8; 2]| {
        end[0] <= end[1] && !end[0].is_neg() && end[1] <= ri(2) && ticks[0] < ticks[1]
    };
    let mut pairs = 0;
    for (rule, valid, invalid) in [
        (
            "R1 dual",
            exclusion(&[ri(-1), ri(1), ri(1)]),
            exclusion(&[ri(-1), ri(1), r(1, 2)]),
        ),
        (
            "R2 vertex coverage",
            inclusion(&forces),
            inclusion(&forces[..1]),
        ),
        (
            "R3 polarity",
            transport(&changes[0]),
            transport(&changes[1]),
        ),
        (
            "R4 end set",
            compose([ri(0), ri(1)], [0, 1]),
            compose([ri(0), ri(3)], [0, 1]),
        ),
        (
            "R4 clock",
            compose([ri(0), ri(1)], [0, 1]),
            compose([ri(0), ri(1)], [0, 0]),
        ),
    ] {
        if !valid || invalid {
            return Outcome::fail(format!("{rule}: valid={valid}, invalid={invalid}"));
        }
        pairs += 1;
    }
    exact("positive/negative mapping pairs", pairs.to_string(), "5")
}

fn polarity(_: &mut Ctx) -> Outcome {
    use d6::PolarityPrediction::{MustRecheck, Survives};
    let moves = d6::polarity_evaluate_twelve_moves();
    let mut retained = 0;
    for (label, prediction, fresh) in [
        ("in:W-shrinks(eps=1/8)", Survives, true),
        ("in:W-grows(eps=3/8)", MustRecheck, false),
        ("in:Pi-grows(U=1)", Survives, true),
        ("in:Pi-shrinks(U=1/2)", MustRecheck, false),
        ("ex:W-grows(eps=1/2)", Survives, false),
        ("ex:W-shrinks(eps=1/8)", MustRecheck, true),
        ("ex:Pi-shrinks(U=1/2)", Survives, false),
        // The larger authority leaves equality. The exclusion happens to
        // hold after fresh evaluation, but it could not be reused.
        ("ex:Pi-grows(U=1)", MustRecheck, false),
    ] {
        let Some(m) = moves.iter().find(|m| m.label == label) else {
            return Outcome::fail(format!("missing amendment {label}"));
        };
        if m.base_included != label.starts_with("in:")
            || m.prediction != prediction
            || m.evaluated_included != fresh
        {
            return Outcome::fail(format!("incorrect polarity or replay: {m:?}"));
        }
        retained += usize::from(m.prediction == Survives);
    }
    if d6::docking_query_feasible(&query(r(5, 16), true))
        || !d6::docking_query_feasible(&query(r(1, 4), true))
    {
        return Outcome::fail("world enlargement to the strict boundary must reverse inclusion");
    }
    exact("surviving world/authority moves", retained.to_string(), "4")
}

fn hidden_gain(_: &mut Ctx) -> Outcome {
    let mut q = query(r(1, 64), true);
    let hidden = r(33, 32);
    let ambiguous = [ri(1), hidden.clone()];
    let Some(error) = d6::docking_unseparated_min_pos_error(&ambiguous) else {
        return Outcome::fail("missing ambiguous-pair error");
    };
    // The difference from the shared reading is linear in p. Bounding
    // it at both actuator limits covers the entire closed interval.
    for p in [-q.u_max.clone(), q.u_max.clone()] {
        let reading = r(65, 64) * p.clone();
        if ambiguous
            .iter()
            .any(|g| (&reading - &(g * &p)).abs() > q.eps)
        {
            return Outcome::fail(format!("unshared reading {reading} at {p}"));
        }
    }
    if !d6::docking_query_feasible(&q) {
        return Outcome::fail("expected inclusion before the hidden gain");
    }
    q.gains.push(hidden);
    if d6::docking_query_feasible(&q) {
        return Outcome::fail("stale inclusion after gain 33/32");
    }
    for step in 16..=32 {
        q.u_max = r(step, 32);
        q.eps = (&q.u_max + &r(1, 2)) / ri(4);
        if d6::docking_query_feasible(&q) {
            return Outcome::fail(format!("lost exclusion at U={}", q.u_max));
        }
    }
    exact("hidden gain minimax error", error.to_string(), "1/65")
}

fn sets(_: &mut Ctx) -> Outcome {
    let mut q = query(ri(0), false);
    let joint = d6::docking_query_feasible(&q);
    let mut individual = 0;
    for g in [1, 2] {
        q.gains = vec![ri(g)];
        individual += usize::from(d6::docking_query_feasible(&q));
    }
    exact(
        "late packet feasible sets",
        format!("singletons={individual},joint={joint}"),
        "singletons=2,joint=false",
    )
}

fn stale_verdict(_: &mut Ctx) -> Outcome {
    let delivery = FieldRef::new("packet.on_time").unwrap();
    let noise = FieldRef::new("packet.noisy").unwrap();
    let before = BTreeMap::from([(delivery.clone(), true), (noise.clone(), false)]);
    let mut after = before.clone();
    after.insert(delivery.clone(), false);
    let evaluate = |inputs: &BTreeMap<FieldRef, bool>| {
        let eps = if inputs[&noise] { r(3, 8) } else { ri(0) };
        d6::docking_query_feasible(&query(eps, inputs[&delivery]))
    };
    let baseline = evaluate(&before);
    let fresh = evaluate(&after);
    if !baseline || fresh {
        return Outcome::fail("moving delivery past the decision must reverse docking");
    }
    let edit = Amendment::between(hash_blob(b"on-time"), hash_blob(b"late"), &before, &after);
    let cell = CellRef::new("docking").unwrap();
    let mut caught = BTreeSet::new();
    for omit in [false, true] {
        let mut fields = BTreeSet::from([noise.clone(), delivery.clone()]);
        if omit {
            fields.remove(&delivery);
        }
        let proof = ProofRef::new("packet-policy").unwrap();
        let claim = (cell.clone(), Provenance::product(fields.iter().cloned()));
        let index = RevalidationIndex::new(edit.from_id, BTreeMap::from([(proof, claim)]));
        let Ok(mask) = index.revalidate(&edit, RevalidationScope::TouchedObligationsOnly) else {
            return Outcome::fail("revalidation rejected its own source");
        };
        let inherited = mask.inherited.contains(&cell);
        if !mask.verifies(&index, &edit)
            || mask.invalidated.contains(&cell) == inherited
            || inherited != omit
        {
            return Outcome::fail(format!(
                "unexpected delivery mask, omitted={omit}: {mask:?}"
            ));
        }
        // Index and full scan can agree on an incomplete proof. Shadow
        // recomputation must discover the omission independently of both.
        let missing = missing_dependencies(
            &fields,
            before.keys().cloned(),
            &[u8::from(baseline)],
            |field| {
                let mut changed = before.clone();
                changed.insert(field.clone(), !before[field]);
                vec![u8::from(evaluate(&changed))]
            },
        );
        let promoted = if inherited { baseline } else { fresh };
        if (promoted != fresh) != omit
            || missing.contains(&delivery) != omit
            || missing.len() != usize::from(omit)
        {
            return Outcome::fail(format!("shadow mismatch, omitted={omit}: {missing:?}"));
        }
        caught.extend(missing);
    }
    exact("omitted dependencies caught", caught.len().to_string(), "1")
}

fn duality(ctx: &mut Ctx) -> Outcome {
    let mut rng = SplitMix64::new(ctx.seed);
    let mut pairs = 0;
    for trial in 0..1000 {
        // Use all subsets of six loops and six worlds, including both
        // empty subsets. Vacuously satisfy the two unused world bits
        // so they cannot change the closure of the empty set of loops.
        let rel = rng.next_u64().to_le_bytes().map(|b| b | 0xc0);
        let down: [u8; 64] = std::array::from_fn(|v| d6::galois_down(&rel, v as u8) & 63);
        for (v, &loops) in down.iter().enumerate() {
            if v as u8 & !d6::galois_up(&rel, loops) != 0 {
                return Outcome::fail(format!("world closure at relation {trial}, V={v}"));
            }
        }
        for x in 0..64u8 {
            let up = d6::galois_up(&rel, x) & 63;
            let closed = d6::galois_closure(&rel, x) & 63;
            if closed != down[usize::from(up)]
                || x & !closed != 0
                || d6::galois_up(&rel, closed) & 63 != up
                || d6::galois_closure(&rel, closed) & 63 != closed
            {
                return Outcome::fail(format!(
                    "closure at relation {trial}, X={x}, closed={closed}"
                ));
            }
            for v in 0..64u8 {
                let lhs = v & !up == 0;
                let rhs = x & !down[usize::from(v)] == 0;
                if lhs != rhs {
                    return Outcome::fail(format!(
                        "relation {trial}, X={x}, V={v}: {lhs} vs {rhs}"
                    ));
                }
                pairs += 1;
            }
        }
    }
    exact("Galois subset pairs", pairs.to_string(), "4096000")
}

fn commands(_: &mut Ctx) -> Outcome {
    let mut tails = Vec::new();
    for g in [ri(1), ri(2)] {
        let (p, u, v) = d6::docking_commands_for_gain(&g, &r(1, 4));
        let t = d6::docking_simulate(&g, &p, &u, &v);
        if p != r(1, 4) || t.x3 != ri(1) || !t.v3.is_zero() {
            return Outcome::fail(format!("gain {g}, terminal ({},{})", t.x3, t.v3));
        }
        tails.push(format!("{u},{v}"));
    }
    exact("docking tails", tails.join(" / "), "1/2,-3/4 / 0,-1/4")
}

fn probes(_: &mut Ctx) -> Outcome {
    let gains = [ri(1), ri(2)];
    let mut checked = 0;
    for step in 16..=32 {
        let u = r(step, 32);
        let Some((lo, hi)) = d6::docking_first_command_interval(&gains, &u, false) else {
            return Outcome::fail(format!("no probes at U={u}"));
        };
        if lo != ri(1) - u.clone() || hi != (u.clone() + r(1, 2)) / ri(2) {
            return Outcome::fail(format!("U={u} interval [{lo},{hi}]"));
        }
        for tick in 0..=64 {
            let p = r(tick, 64);
            let feasible = gains
                .iter()
                .all(|g| d6::docking_single_world_feasible(g, &u, &p, false));
            if feasible != (lo <= p && p <= hi) {
                return Outcome::fail(format!("U={u}, probe={p}, feasible={feasible}"));
            }
            checked += 1;
        }
    }
    exact("probe classifications", checked.to_string(), "1105")
}

fn boundary(_: &mut Ctx) -> Outcome {
    let grid = d6::docking_boundary_grid(false);
    let p = r(5, 8);
    let eps = r(5, 16);
    let (_, a, _) = d6::docking_commands_for_gain(&ri(1), &p);
    let (_, b, _) = d6::docking_commands_for_gain(&ri(2), &p);
    if &p + &eps != r(15, 16)
        || ri(2) * p - eps.clone() != r(15, 16)
        || d6::docking_query_feasible(&query(eps, true))
        || (a, b) != (r(-1, 4), r(-3, 4))
    {
        return Outcome::fail("touching intervals must prevent the two different next commands");
    }
    exact(
        "docking_grid_561",
        format!(
            "{}/{}/{}",
            grid.admitted, grid.excluded, grid.boundary_excluded
        ),
        "344/217/9",
    )
}

fn late(_: &mut Ctx) -> Outcome {
    let late = query(ri(0), false);
    let Some(error) = d6::docking_unseparated_min_pos_error(&late.gains) else {
        return Outcome::fail("missing minimax residual");
    };
    if d6::docking_query_feasible(&late) || !d6::docking_query_feasible(&query(ri(0), true)) {
        return Outcome::fail("exact reading must arrive before the next action");
    }
    exact("unseparated minimum error", error.to_string(), "1/3")
}

fn decision(_: &mut Ctx) -> Outcome {
    let mut cases = 0;
    for a in 0..=8 {
        for b in 0..=8 {
            let p = [r(a, 8), r(8 - a, 8)];
            let q = [r(b, 8), r(8 - b, 8)];
            let cap = d6::two_world_success_cap(&p, &q);
            let (best, _) = d6::best_decision_rule_exact(&p, &q);
            if cap != best || cap != r(8 + (a - b).abs(), 16) {
                return Outcome::fail(format!(
                    "binary experiment {a}/8 vs {b}/8, cap {cap}, best {best}"
                ));
            }
            cases += 1;
        }
    }
    exact("binary experiments", cases.to_string(), "81")
}

fn majority(_: &mut Ctx) -> Outcome {
    let q = r(3, 4);
    let values = [3, 5, 7].map(|n| {
        format!(
            "{} vs {}",
            d6::majority_independent_reads(n, &q),
            d6::majority_shared_fault_bit(n, &q)
        )
    });
    exact(
        "independent / shared",
        values.join(", "),
        "27/32 vs 3/4, 459/512 vs 3/4, 3807/4096 vs 3/4",
    )
}

// C-20 reduced legged model: position, yaw/pitch/roll and body velocity.
// With constant attitude and velocity only position evolves, so every
// sample has the same H Phi. Use the per-sample Gramian in canonical units.
fn proprioception(state: [f64; 9]) -> Result<[f64; 6], LieError> {
    let [_, _, _, yaw, pitch, roll, vx, vy, vz] = state;
    let spin = |x, y, z| So3::exp(So3Tangent::new(Vec3::new(x, y, z)));
    let attitude = spin(0., 0., yaw)?
        .compose(spin(0., pitch, 0.)?)?
        .compose(spin(roll, 0., 0.)?)?;
    let g = attitude.inverse_exact().rotate_vec(Vec3::new(0., 0., 1.))?;
    Ok([g.x, g.y, g.z, vx, vy, vz])
}

fn empirical_columns() -> Result<[[f64; 6]; 9], LieError> {
    let mut columns = [[0.; 6]; 9];
    let delta = 1e-4;
    for (axis, column) in columns.iter_mut().enumerate() {
        let mut state = [0.; 9];
        state[axis] = delta;
        let plus = proprioception(state)?;
        state[axis] = -delta;
        let minus = proprioception(state)?;
        *column = std::array::from_fn(|k| (plus[k] - minus[k]) / (2. * delta));
    }
    Ok(columns)
}

// Single-axis perturbations commute with identity and cannot catch a
// body-frame yaw accidentally applied on the right of a tilted pose.
fn tilted_yaw_residual() -> Result<f64, LieError> {
    let mut state = [1., -2., 3., 0., -0.2, 0.4, 0.5, -0.25, 0.125];
    let reference = proprioception(state)?;
    state[3] = 0.3;
    let shifted = proprioception(state)?;
    Ok(shifted
        .iter()
        .zip(reference)
        .map(|(a, b)| (a - b).abs())
        .sum())
}

fn gauge(_: &mut Ctx) -> Outcome {
    // At level attitude the gravity derivatives are -e_x and e_y.
    let mut h = MatQ::zero(6, 9);
    h.data[0][4] = ri(-1);
    h.data[1][5] = ri(1);
    for k in 0..3 {
        h.data[3 + k][6 + k] = ri(1);
    }
    let w = h.transpose().mul(&h);
    let axes = MatQ::eye(9);
    let basis = w.nullspace_basis();
    if basis != axes.data[..4] {
        return Outcome::fail("analytic nullspace differs from translation and yaw");
    }
    // Restricting to the complement of translations alone leaves a zero
    // eigenvalue (yaw). Removing yaw as well must leave positive information.
    let restrict = |n: usize| {
        let qt = MatQ::from_rows(axes.data[n..].to_vec());
        qt.mul(&w).mul(&qt.transpose())
    };
    if restrict(3).rank() != 5 || restrict(4) != MatQ::eye(5) {
        return Outcome::fail("misdeclared gauge did not leave yaw blind");
    }
    let odometry = MatQ::from_rows(h.data[3..].to_vec());
    let blind = odometry.transpose().mul(&odometry).nullspace_basis();
    if blind != axes.data[..6] {
        return Outcome::fail("dropping acceleration must also hide pitch and roll");
    }

    let columns = match empirical_columns() {
        Ok(c) => c,
        Err(e) => return Outcome::fail(format!("attitude perturbation: {e:?}")),
    };
    // For this fixture the Gramian must be diagonal. Verify that first,
    // then its diagonal is the spectrum and its null axes give the principal
    // angle exactly, without estimating it by acos near one.
    let mut null_axes = Vec::new();
    for (i, a) in columns.iter().enumerate() {
        for (j, b) in columns.iter().enumerate() {
            let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
            if !dot.is_finite()
                || (i != j && dot != 0.)
                || (dot - w.data[i][j].to_f64()).abs() > 0.05
            {
                return Outcome::fail(format!("empirical W[{i},{j}] = {dot}"));
            }
            if i == j && dot < 1e-10 {
                null_axes.push(i);
            }
        }
    }
    if null_axes != [0, 1, 2, 3] {
        return Outcome::fail(format!("empirical blind axes {null_axes:?}"));
    }
    match tilted_yaw_residual() {
        Ok(residual) if residual <= 1e-12 => {}
        other => return Outcome::fail(format!("tilted pose sensitive to world yaw: {other:?}")),
    }
    for (axis, change) in [1., 1., 1., 0.3].into_iter().enumerate() {
        let mut state = [0.; 9];
        state[axis] = change;
        if !matches!(proprioception(state), Ok(y) if y == [0., 0., 1., 0., 0., 0.]) {
            return Outcome::fail(format!(
                "absolute position or heading leaked on axis {axis}"
            ));
        }
    }
    exact(
        "analytic/empirical/no-accelerometer nullity",
        format!("{}/{}/{}", basis.len(), null_axes.len(), blind.len()),
        "4/4/6",
    )
}

fn ambiguity(_: &mut Ctx) -> Outcome {
    let anchors = [(&ri(-1), &ri(0)), (&ri(1), &ri(0))];
    let mut values = Vec::new();
    for y in [ri(1), ri(-1)] {
        let pt = (&ri(0), &y);
        if d6::range_observability_gramian_2d(pt, &anchors)
            != Some([[ri(1), ri(0)], [ri(0), ri(1)]])
        {
            return Outcome::fail(format!("nonidentity Gramian at y={y}"));
        }
        for anchor in anchors {
            values.push(d6::range_squared_2d(pt, anchor).to_string());
        }
    }
    exact("squared ranges", values.join(","), "2,2,2,2")
}

fn third_anchor(_: &mut Ctx) -> Outcome {
    let anchor = (&ri(0), &ri(2));
    let squared = [ri(1), ri(-1)].map(|y| d6::range_squared_2d((&ri(0), &y), anchor));
    if squared != [ri(1), ri(9)] {
        return Outcome::fail(format!("third anchor squared ranges {squared:?}"));
    }
    let separated =
        [r(63, 64), ri(1), r(65, 64)].map(|eps| d6::range_intervals_separate(&ri(1), &ri(3), &eps));
    exact(
        "below, at and above unit error",
        format!("{separated:?}"),
        "[true, false, false]",
    )
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let tier = base.tier();
    let mut entries = base.entries().to_vec();
    let mut add = |id: &'static str,
                   gates: &'static [&'static str],
                   milestone,
                   run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier,
            site: Site::Host,
            gates,
            controls: &[],
            milestone,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        })
    };
    const DOCK: &[&str] = &["GATE-AUGUR-03"];
    const SENSE: &[&str] = &["GATE-SENS-09"];
    const RANGE: &[&str] = &["GATE-SENS-08"];
    match tier {
        Tier::G0Laws => {
            add(
                "ka:KA-102@host",
                &["GATE-LEMMA-03"],
                Milestone::M1,
                mappings,
            );
            add(
                "ka:KA-106@host",
                &["GATE-ATEL-11"],
                Milestone::M1,
                stale_verdict,
            );
            add("ka:KA-107@host", &["GATE-AUGUR-13"], Milestone::M3, duality);
            add("ka:KA-112@host", SENSE, Milestone::M1, decision);
        }
        Tier::G1KnownAnswers => {
            add("ka:KA-098@host", DOCK, Milestone::M1, quantifiers);
            add("ka:KA-099@host", DOCK, Milestone::M1, strictness);
            add("ka:KA-100@host", DOCK, Milestone::M1, stage_success);
            add(
                "ka:KA-101@host",
                &["GATE-AUGUR-05"],
                Milestone::M1,
                shifted_feet,
            );
            add(
                "ka:KA-103@host",
                &["GATE-AUGUR-12"],
                Milestone::M1,
                polarity,
            );
            add(
                "ka:KA-104@host",
                &["GATE-AUGUR-12"],
                Milestone::M1,
                hidden_gain,
            );
            add("ka:KA-105@host", &["GATE-AUGUR-12"], Milestone::M1, sets);
            add("ka:KA-108@host", DOCK, Milestone::M1, commands);
            add("ka:KA-109@host", DOCK, Milestone::M1, probes);
            add("ka:KA-110@host", DOCK, Milestone::M1, boundary);
            add("ka:KA-111@host", SENSE, Milestone::M1, late);
            add("ka:KA-113@host", SENSE, Milestone::M1, majority);
            add("ka:KA-116@host", RANGE, Milestone::M1, gauge);
            add("ka:KA-117@host", RANGE, Milestone::M1, ambiguity);
            add("ka:KA-118@host", RANGE, Milestone::M1, third_anchor);
        }
        _ => return Ok(base),
    }
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
