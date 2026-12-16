//! Exact host observations for the mission and sensing constructions.
//! A host result supplies neither an auditor verdict nor a runnable control.
use frob_conformance::compendium::{
    d6,
    d8::SplitMix64,
    rat::{Rat, r, ri},
};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};
use frob_core::evidence::DetClass;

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
            add("ka:KA-107@host", &["GATE-AUGUR-13"], Milestone::M3, duality);
            add("ka:KA-112@host", SENSE, Milestone::M1, decision);
        }
        Tier::G1KnownAnswers => {
            add("ka:KA-098@host", DOCK, Milestone::M1, quantifiers);
            add(
                "ka:KA-101@host",
                &["GATE-AUGUR-05"],
                Milestone::M1,
                shifted_feet,
            );
            add("ka:KA-105@host", &["GATE-AUGUR-12"], Milestone::M1, sets);
            add("ka:KA-108@host", DOCK, Milestone::M1, commands);
            add("ka:KA-109@host", DOCK, Milestone::M1, probes);
            add("ka:KA-110@host", DOCK, Milestone::M1, boundary);
            add("ka:KA-111@host", SENSE, Milestone::M1, late);
            add("ka:KA-113@host", SENSE, Milestone::M1, majority);
            add("ka:KA-117@host", RANGE, Milestone::M1, ambiguity);
            add("ka:KA-118@host", RANGE, Milestone::M1, third_anchor);
        }
        _ => return Ok(base),
    }
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
