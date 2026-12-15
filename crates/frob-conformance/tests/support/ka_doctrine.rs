//! §9 host checks shared by the numbered tier selectors and N09-KA.
//! A reproduced pilot is a prerequisite. It cannot supply a gate's control run.
use std::path::Path;

use docking_exact::{self as dock, Rat};
use frob_cert::rational::Rational;
use frob_conformance::control_runner::examples as wheel;
use frob_conformance::known_answers::{
    Eligibility, ValidationOptions, load_and_validate, load_derivation_file,
};
use frob_conformance::pilots::{PilotRecord, load_register, rerun_status_in, stance};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Milestone, Outcome, Site, TableError, Tier, TierTable,
};
use frob_core::qty::Resistance;
use frob_core::registry::toml::Value;
use frob_core::testkit::registry::Row;

pub struct Case {
    pub id: &'static str,
    pub pilot: &'static str,
    pub owner: &'static str,
    pub truth: &'static str,
    pub check: fn(&PilotRecord) -> Result<String, String>,
}

pub const CASES: [Case; 4] = [
    Case {
        id: "KA-033",
        pilot: "PILOT-PT-01",
        owner: "BD-042",
        truth: "Each takes one solve and finds minimum half-width 3/14 m",
        check: stance_optimum,
    },
    Case {
        id: "KA-034",
        pilot: "PILOT-PT-15",
        owner: "BD-030",
        truth: "Unguarded f32 gives 452 false admissions and 23438 false exclusions. The guarded and exact kernels each give zero errors.",
        check: boundary_counts,
    },
    Case {
        id: "KA-035",
        pilot: "PILOT-PT-17",
        owner: "N38a-11",
        truth: "One-tick radii 1.4820 and 0.9207 (1.48 and 0.92 at two digits), exactly 24 of 156 labels change",
        check: wheel_radii,
    },
    Case {
        id: "KA-036",
        pilot: "PILOT-PT-07",
        owner: "BD-041",
        truth: "All 34590 positive labels per grid reverse. Exact docking is infeasible with worst-case error at least 1/65 m.",
        check: docking_bound,
    },
];

impl Case {
    pub fn verify_source(&self, root: &Path, row: &Row) -> Result<(), String> {
        if row.label != format!("FACT pilot {}", self.pilot)
            || row.truth.kind != "text"
            || row.truth.value != Value::Str(self.truth.to_owned())
        {
            return Err(format!("{} label or truth differs from §9", self.id));
        }
        let file = load_derivation_file(root, &row.derivation)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("{} missing {}", self.id, row.derivation))?;
        if !file.front_matter.serves_row(row)
            || file.front_matter.pilot.as_deref() != Some(self.pilot)
        {
            return Err(format!(
                "{} derivation requires pilot {}",
                self.id, self.pilot
            ));
        }
        Ok(())
    }
}

fn recorded(rec: &PilotRecord, key: &str, value: &str) -> Result<(), String> {
    let kind = if key.starts_with("spectral_radius_") {
        "printed-digits"
    } else {
        "exact"
    };
    let field = rec
        .expected
        .iter()
        .find(|v| v.name == key)
        .ok_or_else(|| format!("{} missing {key}", rec.id))?;
    if field.value != value || field.kind != kind {
        return Err(format!(
            "{} {key}: expected {value} ({kind}), got {field:?}",
            rec.id
        ));
    }
    Ok(())
}

fn stance_optimum(rec: &PilotRecord) -> Result<String, String> {
    let (inverse, width) = stance::solve_exact_boundary();
    // (160 - 3*60/2) b >= 30/2 from the pair of opposite feet.
    if width != Rational::from_i64_pair(15, 160 - 90).expect("positive denominator") {
        return Err(format!("stance minimum {width}"));
    }
    recorded(rec, "half_width", &width.to_string())?;
    let narrow = stance::StanceDesign::from_ints(3, 5, [160; 4]);
    let mut design = narrow.clone();
    design.v = inverse;
    for (index, load) in stance::standard_mission_vertices().iter().enumerate() {
        let witness = [160, 130, 110, 0];
        let forces = std::array::from_fn(|i| Rational::from_i64(witness[i ^ index]));
        stance::verify_primal_witness(&design, load, &forces).map_err(|e| e.to_string())?;
        if stance::interval_feasible_allocation(&design, load) != Some(forces)
            || !stance::zonotope_feasible(&design, load)
            || stance::interval_feasible(&narrow, load)
            || stance::zonotope_feasible(&narrow, load)
        {
            return Err(format!("corner {index}: interval or projection disagreed"));
        }
    }
    let centre = stance::StanceWrench::from_ints(400, 0, 0);
    for v in [1, 5, 1000] {
        let nominal = stance::StanceDesign::from_ints(3, v, [160; 4]);
        stance::verify_primal_witness(&nominal, &centre, &[100; 4].map(Rational::from_i64))
            .map_err(|e| e.to_string())?;
    }
    Ok(format!(
        "four corners at {width} m, nominal feasible below optimum"
    ))
}

fn boundary_counts(rec: &PilotRecord) -> Result<String, String> {
    const H: i64 = 1 << 27;
    const UNIT: f32 = 1.0 / 268_435_456.0;
    let mut errors = [0_u32; 2];
    for scale in [1, 2048] {
        let mut deferred = 0;
        let mut positives = 0;
        for n in 0..65_536_i64 {
            let a = H + (n * 65_537) % (H + 1);
            let b = (a + H) / 4 + (n % 9 - 4) * scale;
            let truth = a + H - 4 * b > 0;
            positives += usize::from(truth);
            let exact = (b as u32) << 2 < a as u32 + (1 << 27);
            let r = (a as f32 * UNIT + 0.5) - 4.0 * (b as f32 * UNIT);
            let guarded = if r.abs() <= 128.0 * UNIT {
                deferred += 1;
                exact
            } else {
                r > 0.0
            };
            if exact != truth || guarded != truth {
                return Err(format!(
                    "scale={scale} row={n} residual={r} exact={exact} guarded={guarded}"
                ));
            }
            if scale == 1 && (r > 0.0) != truth {
                errors[usize::from(truth)] += 1;
            }
        }
        if positives != dock::integer_corpus_counts(scale.into()).0
            || deferred != if scale == 1 { 65_536 } else { 7_282 }
        {
            return Err(format!(
                "scale={scale} positives={positives} deferred={deferred}"
            ));
        }
    }
    if errors != [452, 23_438] || dock::CORPUS_ROWS != 65_536 {
        return Err(format!("dense grid: unexpected bare counts {errors:?}"));
    }
    recorded(rec, "rows_total", &dock::CORPUS_ROWS.to_string())?;
    recorded(
        rec,
        "unguarded_f32_false_admissions",
        &errors[0].to_string(),
    )?;
    recorded(
        rec,
        "unguarded_f32_false_exclusions",
        &errors[1].to_string(),
    )?;
    recorded(rec, "guarded_fallback_final_errors", "0")?;
    recorded(rec, "exact_integer_errors", "0")?;
    Ok(format!(
        "bare errors {errors:?}, guarded and integer errors 0"
    ))
}

fn wheel_radii(rec: &PilotRecord) -> Result<String, String> {
    let mut radii = Vec::new();
    for (key, gain, analytic, short, full) in [
        (
            "target",
            wheel::WHEEL_KI + wheel::WHEEL_R,
            wheel::wheel_loop_spectral_radius_r_iref(),
            1.48,
            1.4820,
        ),
        (
            "measured",
            wheel::WHEEL_KI,
            wheel::wheel_loop_spectral_radius_exact(),
            0.92,
            0.9207,
        ),
    ] {
        let measured = wheel::wheel_loop_stage_radius(Resistance::new(gain))?;
        for radius in [analytic, measured] {
            if !radius.is_finite()
                || (radius - short).abs() > 0.005
                || (radius - full).abs() > 0.00005
            {
                return Err(format!("{key} radius {radius} outside printed digits"));
            }
        }
        recorded(
            rec,
            &format!("spectral_radius_{key}_current_ff"),
            &format!("{measured:.4}"),
        )?;
        radii.push(measured);
    }
    recorded(rec, "labels_changed", "24")?;
    recorded(rec, "labels_total", "156")?;
    Ok(format!("stage radii {radii:?}, pilot labels 24/156"))
}

fn docking_bound(rec: &PilotRecord) -> Result<String, String> {
    let summary = dock::third_gain_summary();
    let g = Rat::new(33, 32);
    let c = Rat::from_int(2) / (Rat::one() + g);
    let bound = Rat::one() - c;
    if bound != Rat::new(1, 65)
        || g * c - Rat::one() != bound
        || summary.optimal_c != c
        || summary.min_worst_error_m != bound
        || summary.exact_docking_satisfiable
    {
        return Err(format!("third gain minimax mismatch: {summary:?}"));
    }
    recorded(rec, "added_gain", &summary.added_gain.to_string())?;
    recorded(rec, "exact_docking_satisfiable", "false")?;
    recorded(rec, "worst_error_lower_bound", &bound.to_string())?;
    for scale in [1, 2048] {
        let (positive, overlaps) = dock::integer_corpus_counts(scale);
        if positive != 34_590 || overlaps != dock::CORPUS_ROWS {
            return Err(format!(
                "scale={scale}: {positive} positives, {overlaps} ambiguous readings"
            ));
        }
        recorded(rec, "positive_labels_total_per_grid", &positive.to_string())?;
        recorded(
            rec,
            "positive_labels_reversed_per_grid",
            &positive.to_string(),
        )?;
    }
    // On the coarse grid an exact reading distinguishes all three gains.
    let mut reverse = 0;
    let mut survive = 0;
    for i in 0..17 {
        let u = dock::grid_u(i);
        for j in 0..33 {
            if !dock::classify_cell(i, j) {
                continue;
            }
            if u / Rat::from_int(64) <= dock::grid_eps(j) {
                reverse += 1;
            } else {
                let p = (u + Rat::new(1, 2)) / Rat::from_int(2);
                for gain in [Rat::one(), g, Rat::from_int(2)] {
                    let commands = dock::docking_commands(gain, p);
                    if j != 0
                        || dock::max_abs_command(commands) > u
                        || dock::integrate_cart(gain, commands) != (Rat::one(), Rat::zero())
                    {
                        return Err(format!(
                            "invalid exact-reading witness at ({i},{j}), gain={gain}"
                        ));
                    }
                }
                survive += 1;
            }
        }
    }
    if (reverse, survive) != (327, 17) {
        return Err(format!("561 cells: {reverse} reversed, {survive} survived"));
    }
    Ok(format!(
        "minimax error {bound} m, {reverse} reversed, {survive} survived on 561 cells"
    ))
}

fn observe(root: &Path, site: Site, case: &Case) -> Result<Outcome, String> {
    let pilots = load_register(root).map_err(|e| e.to_string())?;
    let mut options = ValidationOptions::for_root(root);
    options.pilots = Some(&pilots);
    let (rows, report) = load_and_validate(root, &options).map_err(|e| e.to_string())?;
    let row = rows
        .get(case.id)
        .ok_or_else(|| format!("missing {}", case.id))?;
    case.verify_source(root, row)?;
    let rec = pilots
        .get(case.pilot)
        .ok_or_else(|| format!("missing {}", case.pilot))?;
    let result = if site == Site::Host {
        (case.check)(rec)?
    } else {
        format!("unbound: {} kernel", site.as_str())
    };
    let state = report.row(case.id).expect("validated row");
    let status = rerun_status_in(&pilots, case.pilot, Some(root), None).expect("registered pilot");
    let mut pending: Vec<_> = state.states.iter().map(Eligibility::label).collect();
    if state.is_eligible() {
        pending = vec!["unbound: full carrier run and registered controls required".to_owned()];
    }
    Ok(Outcome::Obligation {
        reason: format!(
            "{} {} {status} ({}), {result}, {}",
            case.id,
            case.pilot,
            case.owner,
            pending.join(", ")
        ),
    })
}

fn run(ctx: &mut Ctx, case: &Case) -> Outcome {
    if matches!(ctx.site, Site::Cuda | Site::Metal) {
        return Outcome::Skipped {
            why: format!(
                "{} unavailable for {} until BD-182",
                ctx.site.as_str(),
                case.id
            ),
        };
    }
    observe(&ctx.workspace_root, ctx.site, case).unwrap_or_else(Outcome::fail)
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let tier = base.tier();
    let mut entries = base.entries().to_vec();
    let mut add = |id, site, run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier,
            site,
            // These numbered selectors cannot run or credit the G0 pilot gate.
            // N38a-13 owns gate accounting once the full carriers are bound.
            gates: &[],
            controls: &[],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    };
    match tier {
        Tier::G2Parity => add("ka:KA-033@host", Site::Host, |ctx| run(ctx, &CASES[0])),
        Tier::G1KnownAnswers => {
            for (id, site) in [
                ("ka:KA-034@host", Site::Host),
                ("ka:KA-034@referee", Site::Referee),
                ("ka:KA-034@strict", Site::Strict),
                ("ka:KA-034@lockstep", Site::Lockstep),
                ("ka:KA-034@cuda", Site::Cuda),
                ("ka:KA-034@metal", Site::Metal),
            ] {
                add(id, site, |ctx| run(ctx, &CASES[1]));
            }
            add("ka:KA-035@host", Site::Host, |ctx| run(ctx, &CASES[2]));
            add("ka:KA-036@host", Site::Host, |ctx| run(ctx, &CASES[3]));
        }
        _ => return Ok(base),
    }
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
