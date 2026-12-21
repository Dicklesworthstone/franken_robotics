//! §38.7, MR-15..28. Arithmetic witnesses exercise the host oracles. Only
//! registered G3 callbacks can discharge the per-site release obligations.
#![forbid(unsafe_code)]

#[path = "support/c02.rs"]
mod c02;
#[path = "support/construction_mechanics.rs"]
mod construction_mechanics;
#[path = "support/construction_monitors.rs"]
mod construction_monitors;
#[path = "support/construction_scaling.rs"]
mod construction_scaling;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use frob_conformance::compendium::{
    d3,
    d7::{self, Robustness, StreamingMinDeque},
    rat::{Rat, r, ri},
};
use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, ControlStatus, MutationRoute,
    check_manifest_declares_feature, inspect_cargo_args, mutation::resolve_mutation_route,
    run_controls_for_gate,
};
use frob_conformance::counterexamples::SeedMap;
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::relations::{self, GATE, TARGET, generator};
use frob_conformance::tiers::{Milestone, TierTable, builtins};
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{CompareKind, ControlKind, Controls, Relations};
use frob_lie::{Isometry, Twist, Vec3, Wrench};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn registry() -> (Relations, Controls) {
    let (rows, have_rows) = Relations::load(root()).unwrap();
    let (controls, have_controls) = Controls::load(root()).unwrap();
    assert!(have_rows && have_controls);
    relations::validate(&rows, &controls).unwrap();
    (rows, controls)
}

// Match the G3 executable, including owners that extend the built-in table.
fn table() -> TierTable {
    builtins::g3_table()
        .and_then(c02::extend)
        .and_then(construction_mechanics::extend)
        .and_then(construction_monitors::extend)
        .and_then(construction_scaling::extend)
        .unwrap()
}

#[test]
fn time_contact_registry_and_mutation_routes() {
    use CompareKind::{Bits, Bound, Exact, LeadingOrder};
    let (rows, controls) = registry();
    let gates = GateRegistry::load(root()).unwrap();
    let (seeds, present) = SeedMap::load(root()).unwrap();
    assert!(present);
    let clock = seeds.get("CX-200", "BD-078:sched-every-13th").unwrap();
    let clock_controls: Vec<_> = controls
        .all()
        .iter()
        .filter(|c| c.feature.as_deref() == Some("sched-every-13th"))
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(clock_controls, [clock]);
    let all = "host referee strict lockstep cuda metal";
    let devices = "referee strict lockstep cuda metal";
    let cpu = "referee strict lockstep";
    let family = "lockstep cuda metal";
    let mut direct = BTreeSet::new();
    for (id, due, sites, comparison, owner) in [
        ("MR-15", "M2", all, Exact, "frob-sense"),
        ("MR-16", "M2", devices, Bits, "frob-sense"),
        ("MR-17", "M2", cpu, Bits, "frob-sense"),
        ("MR-18", "M2", devices, Bits, "frob-sense"),
        ("MR-19", "M2", "host", Bound, "frob-spec"),
        ("MR-20", "M2", "host lockstep", Bits, "frob-spec"),
        ("MR-21", "M4", "host lockstep", LeadingOrder, "frob-learn"),
        ("MR-22", "M4", "host strict", Exact, "frob-shield"),
        ("MR-23", "M4", family, Bits, "frob-learn"),
        ("MR-24", "M4", "host lockstep", Bits, "frob-learn"),
        ("MR-25", "M4", family, Bits, "frob-learn"),
        ("MR-26", "M3", "host strict lockstep", Bound, "frob-contact"),
        ("MR-27", "M2", "host", Bits, "frob-arena"),
        ("MR-28", "M2", cpu, Bits, "frob-arena"),
    ] {
        let row = rows.get(id).unwrap();
        assert_eq!(row.due, due, "{id}");
        assert_eq!(row.sites.join(" "), sites, "{id}");
        assert_eq!(row.compare, comparison, "{id}");
        assert!(!row.bound.is_empty(), "{id}");
        let [plant] = row.mutations.as_slice() else {
            panic!("{id} needs exactly one mutation");
        };
        let control = controls.get(&plant.control).unwrap();
        assert_eq!(control.kind, ControlKind::Mutation);
        assert_eq!(control.defect, plant.text);
        assert_eq!(control.feature.as_ref(), Some(&plant.feature));
        if id == "MR-15" {
            assert_eq!(control.id, clock);
            assert_eq!(control.seed, "CX-200");
            assert_eq!(plant.feature, "sched-every-13th");
            assert!(control.gate.iter().any(|g| g == "GATE-SENS-04"));
        } else {
            assert!(direct.insert(&control.id));
            assert_eq!(control.seed, id);
            assert_eq!(control.due.as_deref(), Some(due));
            assert_eq!(plant.feature, control.id.to_ascii_lowercase());
            assert_eq!(
                control.expect,
                format!(
                    "{id} reports at least one violation on {}",
                    row.sites.join(", ")
                )
            );
        }
        for gate in &control.gate {
            assert!(gates.get(gate).unwrap().controls.contains(&control.id));
        }
        let route = resolve_mutation_route(root(), control, GATE, "g3_metamorphic", false).unwrap();
        assert_eq!(
            route,
            MutationRoute::WorkspaceTier {
                crate_name: owner.into(),
                feature: plant.feature.clone(),
                tier_target: "g3_metamorphic".into(),
                gate_filter: format!("mutant:{id}"),
            }
        );
        let args = inspect_cargo_args(root(), &route, true);
        let features = format!("gauntlet-mutations,{owner}/{}", plant.feature);
        assert!(
            args.windows(2)
                .any(|p| p == ["--features", features.as_str()])
        );
        assert_eq!(args.last().unwrap(), &format!("mutant:{id}"));
    }
    assert_eq!(direct.len(), 13);
}

#[test]
fn time_contact_bindings_and_plantability_at_each_milestone() {
    let (rows, controls) = registry();
    let table = table();
    // A None evidence_dir falls back to FROB_TEST_EVIDENCE_DIR. Keep these
    // preflight-only gate failures out of the caller's release evidence.
    let evidence = std::env::var_os("BIG_SCRATCH")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join(format!("frob-mr-preflight-{}", std::process::id()));
    for (milestone, due_count) in [
        (Milestone::M1, 0),
        (Milestone::M2, 26),
        (Milestone::M3, 29),
        (Milestone::M4, 41),
    ] {
        let mut config = ControlRunnerConfig::new(root().to_owned(), milestone);
        config.evidence_dir = Some(evidence.join(milestone.to_string()));
        config.tier_target = "g3_metamorphic".into();
        // Run the real manifest preflight without invoking a child build.
        let verdict = run_controls_for_gate(GATE, true, &controls, &config, |_, _| {
            ControlEval::DidNotFail {
                detail: "preflight only".into(),
            }
        });
        let error = relations::check_bindings(&rows, &table, milestone).err();
        let missing: BTreeSet<_> = error
            .as_deref()
            .into_iter()
            .flat_map(|e| e.strip_prefix("reason=due-unbound ").expect(e).split(", "))
            .collect();
        let mut due = 0;
        for n in 15..=28 {
            let row = rows.get(&format!("MR-{n}")).unwrap();
            let plant = &row.mutations[0];
            let c = controls.get(&plant.control).unwrap();
            let line = verdict.lines.iter().find(|l| l.id == c.id).unwrap();
            let (owner, feature) =
                frob_conformance::control_runner::mutation::resolve_crate_and_feature(c).unwrap();
            let declared = check_manifest_declares_feature(root(), &owner, &feature);
            let control_due = Milestone::parse(c.due.as_deref().unwrap()).unwrap() <= milestone;
            let expected = if !control_due {
                ControlStatus::NotYetDue
            } else if declared.is_err() {
                ControlStatus::Stale
            } else {
                ControlStatus::Missed
            };
            assert_eq!(line.status, expected, "{line:?}");
            let row_due = Milestone::parse(&row.due).unwrap() <= milestone;
            for site in &row.sites {
                let key = format!("{}@{site}", row.entry);
                let entry = table.get(&key);
                assert_eq!(
                    missing.contains(key.as_str()),
                    row_due && entry.is_none(),
                    "{key} at {milestone}"
                );
                if row_due {
                    due += 1;
                    if let Some(bound) = entry {
                        assert_eq!(bound.target_count, Some(TARGET));
                        assert!(bound.controls.contains(&c.id.as_str()));
                        assert!(declared.is_ok(), "{key}: {declared:?}");
                    }
                }
            }
        }
        assert_eq!(due, due_count, "{milestone}");
    }
}

#[test]
fn mr_15_integer_equals_rational() {
    // Express period and phase in units of 1/den seconds. Compare an
    // integer accumulator to the direct rational formula at every event,
    // including multiple nominal events falling on a single hold boundary.
    fn check(physics: u64, den: u64, period: u64, phase: u64) -> u64 {
        let (mut a, mut b) = (physics, den);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let q = physics / a * den;
        let step = q / physics;
        let mut nominal = phase * (q / den);
        let mut k = 0;
        for tick in 0..=20 * physics {
            while nominal < 20 * q && nominal <= tick * step {
                let numerator = phase + k * period;
                assert_eq!(nominal * den, numerator * q);
                assert_eq!(tick, (numerator * physics).div_ceil(den));
                let late = tick * step - nominal;
                assert!(late < step);
                if (physics, den, period, phase) == (400, 30, 1, 0) && k < 4 {
                    assert_eq!(q, 1200);
                    let expected = [(0, 0, 0), (40, 14, 2), (80, 27, 1), (120, 40, 0)];
                    assert_eq!((nominal, tick, late), expected[k as usize]);
                }
                nominal += period * (q / den);
                k += 1;
            }
        }
        assert_eq!(k, (20 * den - phase).div_ceil(period));
        k
    }
    for physics in [250, 400, 480, 1000, 2000] {
        for rate in [30, 50, 100, 400, 1000] {
            assert_eq!(check(physics, rate, 1, 0), 20 * rate);
            check(physics, 2 * rate, 3, 1);
        }
    }
    let wrong = (0..20 * 400).step_by(13).count();
    assert_eq!(wrong, 616);
    assert_eq!(check(400, 30, 1, 0), 600);
    assert_eq!(format!("{:.2}", 400.0 / 13.0), "30.77");
}

#[test]
fn mr_17_same_instant_commute() {
    // Two sensor writes have disjoint destinations. The time is fixed and
    // the state digest uses the sensor ID, independent of completion order.
    let digest = |events: [(u8, u8); 2]| {
        let mut state = BTreeMap::new();
        let mut arrival = Vec::new();
        for (id, reading) in events {
            assert_eq!(state.insert(id, reading), None);
            arrival.extend([id, reading]);
        }
        let bytes: Vec<_> = state.into_iter().flat_map(|(k, v)| [k, v]).collect();
        (hash_blob(&bytes), hash_blob(&arrival))
    };
    let (a, b) = ((3, 17), (2, 42));
    let ab = digest([a, b]);
    let ba = digest([b, a]);
    assert_eq!(ab.0, ba.0);
    assert_ne!(ab.1, ba.1);
    assert_ne!(ab.0, digest([a, (2, 43)]).0);
}

#[test]
fn mr_19_unit_change_binding_atom() {
    let normalize = |margin: Rat, scale: Rat| d7::atom_robustness(&margin, &scale);
    let si = [normalize(r(2, 100), r(1, 10)), normalize(ri(3), ri(20))];
    let other = [
        normalize(ri(20), ri(100)),
        normalize(r(3, 1000), r(20, 1000)),
    ];
    assert_eq!(si, [r(1, 5), r(3, 20)]);
    assert_eq!(si, other);
    assert!(si[1] < si[0]);
    assert_eq!(
        d7::rob_and(
            &Robustness::Known(si[0].clone()),
            &Robustness::Known(si[1].clone())
        ),
        Robustness::Known(r(3, 20))
    );
    // The raw minimum switches from clearance to force under m,N -> mm,kN.
    assert_eq!(r(2, 100).min(ri(3)), r(2, 100));
    assert_eq!(ri(20).min(r(3, 1000)), r(3, 1000));
    for case in 0..TARGET {
        let mut g = generator("MR-19", 189, case);
        let margins = [g.i64_range(0, -1000, 1000), g.i64_range(1, -1000, 1000)];
        let scales = [g.i64_range(2, 1, 1000), g.i64_range(3, 1, 1000)];
        let scaled = |factors: [i64; 2]| {
            [0, 1].map(|i| normalize(ri(margins[i] * factors[i]), ri(scales[i] * factors[i])))
        };
        let base = scaled([1, 1]);
        assert_eq!(base, scaled([1024, 8]));
        assert_eq!(base, scaled([1000, 3]));
        for i in 0..2 {
            let (x, s) = (margins[i] as f64, scales[i] as f64);
            assert_eq!((x / s).to_bits(), ((8.0 * x) / (8.0 * s)).to_bits());
            let converted = (x * 0.001) / (s * 0.001);
            assert!((converted - x / s).abs() <= 1e-12 * (x / s).abs());
        }
    }
}

#[test]
fn mr_20_g_equals_h() {
    let trace = [r(3, 10), r(-1, 10), r(4, 10), r(2, 10)];
    let expected = Robustness::Known(r(-1, 10));
    assert_eq!(d7::always_future_bruteforce(&trace, 0, 3), expected);
    assert_eq!(d7::historically_past_bruteforce(&trace, 3, 3), expected);
    let mut stream = StreamingMinDeque::new(3);
    for x in &trace[..3] {
        assert_eq!(stream.push(x.clone()), Robustness::Undetermined);
    }
    assert_eq!(stream.push(trace[3].clone()), expected);
    let padded = vec![trace[0].clone(); 4];
    let wrong = d7::historically_past_bruteforce(&padded, 3, 3);
    assert_eq!(wrong, Robustness::Known(trace[0].clone()));
    assert_ne!(wrong, d7::historically_past_bruteforce(&trace, 0, 3));

    for case in 0..TARGET {
        let mut g = generator("MR-20", 189, case);
        let width = g.u64_range(0, 0, 10) as usize;
        let trace: Vec<_> = (0..12).map(|_| ri(g.i64_range(1, -5, 5))).collect();
        let mut stream = StreamingMinDeque::new(width);
        for (t, x) in trace.iter().enumerate() {
            let h = d7::historically_past_bruteforce(&trace, t, width);
            assert_eq!(stream.push(x.clone()), h, "case {case} at {t}");
            if let Some(start) = t.checked_sub(width) {
                assert_eq!(d7::always_future_bruteforce(&trace, start, width), h);
            } else {
                assert_eq!(h, Robustness::Undetermined);
            }
        }
    }
}

#[test]
fn mr_21_rate_total() {
    let beta = 0.5025_f64;
    let mut residuals = Vec::new();
    let mut per_step = Vec::new();
    for hz in [50_i64, 100, 200] {
        // Sum with the common denominator hz. The rate change at t=3 is
        // a control boundary for each of these partitions.
        let integrate = |rate: fn(i64) -> i64| r((0..10 * hz).map(|k| rate(k / hz)).sum(), hz);
        assert_eq!(integrate(|_| 100), ri(1000));
        assert_eq!(integrate(|s| if s < 3 { 150 } else { 50 }), ri(800));
        per_step.push((0..10 * hz).map(|_| 1_i64).sum::<i64>());

        // For a unit rate, dt/(1-exp(-β dt)) = 1/β + dt/2 + β dt²/12 + O(dt⁴).
        let dt = 1.0 / hz as f64;
        let value = dt / -(-beta * dt).exp_m1();
        let residual = value - beta.recip() - dt / 2.0;
        assert!((residual / (dt * dt) - beta / 12.0).abs() < 1e-7);
        residuals.push(residual);
    }
    assert_eq!(per_step, [500, 1000, 2000]);
    for pair in residuals.windows(2) {
        assert!((pair[0] / pair[1] - 4.0).abs() < 1e-5);
    }
}

#[test]
fn mr_22_stored_source_changes_admissibility() {
    // All terms are source or absorber bounds. Neither policy weights nor
    // the contact model enter this exact calculation.
    let mut card = d7::EnergyBudgetInputs {
        m_cap_kg: ri(4),
        v_mps: ri(3),
        p_elec_w: ri(100),
        t_cutoff_s: r(1, 20),
        e_stored_j: ri(7),
        e_gravity_j: ri(2),
        e_other_j: ri(3),
        e_reserve_j: ri(1),
        w_abs_min_j: ri(32),
    };
    let full = d7::energy_budget_evaluate(&card);
    assert_eq!(full.total_energy_j, ri(36));
    assert_eq!(full.margin_j, ri(-4));
    assert!(!full.admissible);
    card.e_stored_j = ri(0);
    let omitted = d7::energy_budget_evaluate(&card);
    assert_eq!(omitted.total_energy_j, ri(29));
    assert!(omitted.admissible);
}

#[test]
fn mr_26_radius_power_four() {
    let sigma = 1e-5;
    let film = |h| d3::squeeze_film_mu_eff(h, sigma, 0.25, 0.8, 0.001, 1., 100., 0.02, (0., 1.));
    assert_eq!(film(0.).mu_eff.to_bits(), 0.8_f64.to_bits());
    // INV-TRAC-07 and CX-178 distinguish absence of film from a thin,
    // boundary-lubricated film. Continuity is between the wet regimes.
    assert_eq!(film(sigma / 1000.).mu_eff.to_bits(), 0.25_f64.to_bits());
    for boundary in [sigma, 3. * sigma] {
        let at = film(boundary).mu_eff;
        for side in [-1., 1.] {
            let near = film(boundary + side * sigma * 1e-9).mu_eff;
            assert!((near - at).abs() < 1e-8);
        }
    }
    for case in 0..10 {
        let mut g = generator("MR-26", 189, case);
        let radius = g.u64_range(0, 10, 60) as f64 * 1e-3;
        let h = g.u64_range(1, 1, 100) as f64 * 1e-6;
        let time = |radius, h| d3::squeeze_film_time_from_thick(h, 100., 0.001, radius);
        let t = time(radius, h);
        let twice = time(2. * radius, h);
        assert!((twice / t / 16. - 1.).abs() <= 0.02);
        // Integrate the squeeze law independently, from finite thickness.
        let result = d3::squeeze_film_thickness(2. * h, 100., 0.001, 2. * radius, 0.75 * twice);
        assert!((result.thickness_m / h - 1.).abs() < 1e-12);
        // If one of four equal-area contributions is masked on receipt,
        // the doubled pad gets only 3/4 of the intended thickness.
        let lost = time(2. * radius, 0.75 * h);
        assert!((lost / t / 16. - 1.).abs() > 0.02);
    }
}

#[test]
fn mr_27_duplicate_point() {
    let mean = |points: &[(f64, f64)]| {
        let load: f64 = points.iter().map(|p| p.0).sum();
        let weighted: f64 = points.iter().map(|(w, v)| w * v).sum();
        weighted / load
    };
    let unweighted =
        |points: &[(f64, f64)]| points.iter().map(|p| p.1).sum::<f64>() / points.len() as f64;
    let original = [(1., 2.), (1., 4.)];
    let split = [(1., 2.), (0.5, 4.), (0.5, 4.)];
    assert_eq!(mean(&original).to_bits(), 3_f64.to_bits());
    assert_eq!(mean(&original).to_bits(), mean(&split).to_bits());
    assert_ne!(
        unweighted(&original).to_bits(),
        unweighted(&split).to_bits()
    );
    // Dyadic loads and speeds keep both reductions exact before division.
    for case in 0..TARGET {
        let mut g = generator("MR-27", 189, case);
        let n = g.u64_range(0, 2, 12);
        let mut points: Vec<_> = (0..n)
            .map(|_| {
                (
                    g.u64_range(1, 1, 128) as f64,
                    g.u64_range(2, 0, 128) as f64 / 16.,
                )
            })
            .collect();
        let before = mean(&points);
        let i = g.u64_range(3, 0, n - 1) as usize;
        points[i].0 /= 2.;
        points.push(points[i]);
        assert_eq!(before.to_bits(), mean(&points).to_bits(), "case {case}");
    }
}

#[test]
fn mr_28_axial_polar() {
    let mirror = Isometry::from_signed_axes([[1, 0, 0], [0, -1, 0], [0, 0, 1]]).unwrap();
    let v = Vec3::new(1., 2., 3.);
    let bits = |v: Vec3| [v.x, v.y, v.z].map(f64::to_bits);
    let polar = Vec3::new(1., -2., 3.);
    let axial = Vec3::new(-1., 2., -3.);
    let wrench = Wrench::new(v, v);
    let twist = Twist::new(v, v);
    let reflected = mirror.wrench(wrench);
    let motion = mirror.twist(twist);
    assert_eq!(bits(reflected.force), bits(polar));
    assert_eq!(bits(reflected.torque), bits(axial));
    assert_eq!(bits(motion.angular), bits(axial));
    assert_eq!(bits(motion.linear), bits(polar));
    assert_eq!(bits(mirror.twist(motion).angular), bits(v));
    let p = Vec3::new(-2., 5., 4.);
    assert_eq!(
        bits(mirror.polar(p).cross(polar)),
        bits(mirror.axial(p.cross(v)))
    );
    let power = wrench.pairing(twist);
    assert_eq!(power.to_bits(), reflected.pairing(motion).to_bits());
    let wrong = Twist::new(mirror.polar(v), motion.linear);
    assert_ne!(power.to_bits(), reflected.pairing(wrong).to_bits());
}
