//! KA-149..156. Run the exact D.7 oracles on the printed construction inputs.
use frob_conformance::{
    compendium::{
        d7::{self, Robustness},
        d8::SplitMix64,
        rat::{Rat, r, ri},
    },
    tiers::{Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable},
};
use frob_core::evidence::DetClass;

fn exact(name: &str, observed: String, expected: &str) -> Outcome {
    if observed != expected {
        return Outcome::fail(format!("{name}: {observed}, expected {expected}"));
    }
    Outcome::Pass {
        measured: Some(Measured::exact(name, observed, "exact", expected)),
        determinism: Some(DetClass::D0Exact),
        synthetic: true,
    }
}

fn normalized(_: &mut Ctx) -> Outcome {
    let clearance = r(2, 100);
    let thermal = ri(15);
    let a = d7::atom_robustness(&clearance, &r(1, 10));
    let b = d7::atom_robustness(&thermal, &ri(10));
    let mm = &clearance * &ri(1000);
    if !(clearance < thermal && thermal < mm)
        || d7::atom_robustness(&mm, &ri(100)) != a
        || d7::rob_and(&Robustness::Known(a.clone()), &Robustness::Known(b.clone()))
            != Robustness::Known(a.clone())
    {
        return Outcome::fail("binding atom changed after conversion or raw control survived");
    }
    exact("clearance,thermal", format!("{a},{b}"), "1/5,3/2")
}

fn streaming(ctx: &mut Ctx) -> Outcome {
    let mut rng = SplitMix64::new(ctx.seed);
    let mut count = 0;
    for width in [0, 1, 7, 31, 63] {
        let mut deque = d7::StreamingMinDeque::new(width);
        let mut trace = vec![ri(-10)];
        trace.extend((1..256).map(|_| r((rng.next_u64() % 33) as i64 - 16, 4)));
        for (tick, value) in trace.iter().enumerate() {
            let observed = deque.push(value.clone());
            let expected = d7::historically_past_bruteforce(&trace, tick, width);
            // Without expiry the initial, unique minimum persists forever.
            if observed != expected
                || deque.current_len() > width + 1
                || (tick > width && observed == Robustness::Known(trace[0].clone()))
            {
                return Outcome::fail(format!(
                    "seed={} width={width} tick={tick}: {observed:?} vs {expected:?}",
                    ctx.seed
                ));
            }
            count += 1;
        }
    }
    exact("window samples compared", count.to_string(), "1280")
}

fn truncation(_: &mut Ctx) -> Outcome {
    let signal = vec![ri(1); 31];
    let full = d7::always_future_bruteforce(&signal, 0, 45);
    if d7::always_future_streaming_deque(&signal, 45).0[0] != full
        || d7::always_future_wrong_truncated(&signal, 0, 45) != Robustness::Known(ri(1))
    {
        return Outcome::fail("truncated and streaming windows did not separate");
    }
    exact(
        "30 s trace, 45 s horizon",
        format!("{full:?}"),
        "Undetermined",
    )
}

fn rewrite(_: &mut Ctx) -> Outcome {
    let mut count = 0;
    for end in 1..=45 {
        // The only negative sample is at the right endpoint. H_[1,T]
        // would omit it, so a one-tick shift cannot pass this check.
        let mut signal = vec![ri(1); end + 1];
        signal[end] = ri(-1);
        let g = d7::always_future_bruteforce(&signal, 0, end);
        let h = d7::historically_past_bruteforce(&signal, end, end);
        if g != h
            || g != Robustness::Known(ri(-1))
            || g != d7::always_future_streaming_deque(&signal, end).0[0]
            || g == d7::historically_past_bruteforce(&signal, end - 1, end - 1)
        {
            return Outcome::fail(format!("bounded rewrite at T={end}: {g:?} vs {h:?}"));
        }
        count += 1;
    }
    exact("closed windows compared", count.to_string(), "45")
}

// Cross-check the D.7 witnesses used by the available controls. This
// exercises the inclusive end and the undetermined tail at every tick.
pub(super) fn compare_windows(
    trace: &[Rat],
    width: usize,
    streamed: &[Robustness],
) -> Result<(), String> {
    if trace.is_empty() || trace.len() != streamed.len() {
        return Err(format!(
            "{} ticks, {} observations",
            trace.len(),
            streamed.len()
        ));
    }
    for (start, observation) in streamed.iter().enumerate() {
        let direct = d7::always_future_bruteforce(trace, start, width);
        let delayed = start
            .checked_add(width)
            .map_or(Robustness::Undetermined, |end| {
                d7::historically_past_bruteforce(trace, end, width)
            });
        if direct != delayed || *observation != direct {
            return Err(format!(
                "width={width} tick={start}: direct={direct:?} delayed={delayed:?} deque={observation:?}"
            ));
        }
    }
    Ok(())
}

fn window_replay(ctx: &mut Ctx) -> Outcome {
    let mut rng = SplitMix64::new(ctx.seed);
    let mut trace = vec![ri(-10)];
    trace.extend((1..64).map(|_| r((rng.next_u64() % 33) as i64 - 16, 4)));
    trace.push(ri(-11));
    for width in [0, 1, 7, 31, 64, 65] {
        let (streamed, _) = d7::always_future_streaming_deque(&trace, width);
        if let Err(e) = compare_windows(&trace, width, &streamed) {
            return Outcome::fail(format!("seed={} {e}", ctx.seed));
        }
    }
    Outcome::Obligation {
        reason:"BD-121 still owns KA-597 across all operators and rates. N24a-42 also needs the nine N24c-06 refusal rows.".into(),
    }
}

fn budget(_: &mut Ctx) -> Outcome {
    let mut input = d7::EnergyBudgetInputs {
        m_cap_kg: ri(8),
        v_mps: r(2, 5),
        p_elec_w: ri(20),
        t_cutoff_s: r(25, 1000),
        e_stored_j: r(1, 10),
        e_gravity_j: r(1, 4),
        e_other_j: ri(0),
        e_reserve_j: ri(0),
        w_abs_min_j: ri(50) * r(40, 1000),
    };
    let result = d7::energy_budget_evaluate(&input);
    let limit = d7::energy_budget_max_cutoff_s(&input);
    input.e_reserve_j = r(1, 10);
    if !result.admissible
        || limit != Some(r(505, 10000))
        || d7::energy_budget_max_cutoff_s(&input) != Some(r(455, 10000))
    {
        return Outcome::fail("cutoff limits with or without reserve");
    }
    input.t_cutoff_s = r(46, 1000);
    if d7::energy_budget_evaluate(&input).admissible
        || !d7::energy_budget_without_gravity(&input).admissible
    {
        return Outcome::fail("gravity omission did not flip the 46 ms verdict");
    }
    exact(
        "total energy (J)",
        result.total_energy_j.to_string(),
        "149/100",
    )
}

fn sill(_: &mut Ctx) -> Outcome {
    let energy = d7::energy_gravity_j(&ri(8), &r(981, 100), &r(12, 1000));
    let available = r(9, 10);
    if energy <= available || energy > available + r(5, 100) {
        return Outcome::fail("approach kinetic energy did not remove the exclusion");
    }
    exact("lift energy (J)", energy.to_string(), "2943/3125")
}

fn filter(_: &mut Ctx) -> Outcome {
    let ones = [ri(1), ri(1)];
    let lo = [ri(0), ri(0)];
    let u = [ri(1), ri(0)];
    let b = r(3, 2);
    let Some(sol) = d7::single_row_shield_exact(&ones, &u, &ones, &b, &lo, &ones) else {
        return Outcome::fail("feasible filter reported infeasible");
    };
    let (raw, clipped) = d7::shield_wrong_project_then_clip(&ones, &u, &ones, &b, &lo, &ones);
    if !d7::verify_shield_kkt(&ones, &u, &ones, &b, &lo, &ones, &sol)
        || raw != [r(5, 4), r(1, 4)]
        || clipped != [ri(1), r(1, 4)]
        || d7::dot_q(&ones, &clipped) >= b
    {
        return Outcome::fail("KKT or project-then-clip control");
    }
    exact(
        "filtered command",
        format!("{},{}", sol.u[0], sol.u[1]),
        "1,1/2",
    )
}

fn quantifiers(_: &mut Ctx) -> Outcome {
    let disturbances = [ri(-1), ri(1)];
    let (lo, hi, band) = (ri(-1), ri(1), r(1, 2));
    let common = d7::shield_quantifier_exists_u_forall_w(&lo, &hi, &band, &disturbances);
    let separate = d7::shield_wrong_quantifier_forall_w_exists_u(&lo, &hi, &band, &disturbances);
    exact(
        "common,separate witnesses",
        format!("{common},{separate}"),
        "false,true",
    )
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    use Milestone::{M1, M3, M4};
    use Site::{Auditor, Host};
    let tier = base.tier();
    let mut entries = base.entries().to_vec();
    let mut add =
        |id, site, gates: &'static [&'static str], milestone, run: fn(&mut Ctx) -> Outcome| {
            entries.push(Entry {
                id,
                site,
                gates,
                milestone,
                run,
                tier,
                controls: &[],
                budget: Budget::DEFAULT,
                target_count: None,
            });
        };
    const ARENA: &[&str] = &["GATE-ARENA-03"];
    const ENERGY: &[&str] = &["GATE-SHIELD-01"];
    const FILTER: &[&str] = &["GATE-SHIELD-02"];
    match tier {
        Tier::G0Laws => add("ka:KA-156@auditor", Auditor, FILTER, M4, quantifiers),
        Tier::G1KnownAnswers => {
            add("ka:KA-149@host", Host, ARENA, M1, normalized);
            add("ka:KA-150@host", Host, &["GATE-CORTEX-10"], M3, streaming);
            add("ka:KA-151@host", Host, ARENA, M1, truncation);
            add("ka:KA-153@auditor", Auditor, ENERGY, M4, budget);
            add("ka:KA-154@auditor", Auditor, ENERGY, M4, sill);
            add("ka:KA-155@host", Host, FILTER, M4, filter);
        }
        Tier::G3Metamorphic => add("ka:KA-152@host", Host, ARENA, M1, rewrite),
        Tier::G5Determinism => add("arena:window-replay@host", Host, ARENA, M1, window_replay),
        _ => return Ok(base),
    }
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
