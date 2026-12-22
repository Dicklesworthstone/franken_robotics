#![deny(unsafe_code)]

//! G3 uses the real registry reader, tier, shrinker and receipts, with examples
//! confined to their own registry so they cannot buy product gate coverage.

use std::cmp::Reverse;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::control_runner::mutation::relation_verdict;
use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, ControlStatus, check_mutation_guard, inspect_cargo_args,
    resolve_mutation_route, run_controls_for_gate,
};
use frob_conformance::relations::{self, GATE, Relation, TARGET};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Milestone, Outcome, ReducedCount, RunOptions, Site, Tier, TierTable,
    read_and_verify_receipt, run_tier,
};
use frob_core::testkit::GateOutcome;
use frob_core::testkit::prop::Gen;
use frob_core::testkit::registry::{CONTROLS_PATH, Controls, RELATIONS_PATH, Relations};

fn scratch() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = env::var_os("BIG_SCRATCH")
        .map_or_else(env::temp_dir, PathBuf::from)
        .join(format!(
            "g3-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(root.join(RELATIONS_PATH).parent().unwrap()).unwrap();
    root
}

fn context() -> Ctx {
    context_in(scratch())
}

fn context_in(workspace_root: PathBuf) -> Ctx {
    Ctx {
        seed: 189,
        tier: Tier::G3Metamorphic,
        site: Site::Host,
        milestone: Milestone::M2,
        workspace_root,
        requested_count: None,
        target_count: Some(TARGET),
    }
}

#[derive(Clone, Copy)]
enum Sorting {
    Exact,
    DefectAt911,
    Unstable,
}

impl Relation for Sorting {
    type Scenario = Vec<u64>;
    type Observed = Vec<(u64, usize)>;

    fn scenario(&self, g: &mut Gen) -> Vec<u64> {
        let mut values: Vec<_> = (0..8).map(|i| g.u64_range(i, 1, 99) * 8 + i).collect();
        if !matches!(self, Self::DefectAt911) || g.case() == 911 {
            values[6] = values[7];
        }
        values
    }
    fn base(&self, s: &Self::Scenario, _: Site) -> Self::Observed {
        let mut tagged: Vec<_> = s.iter().copied().zip(0..).collect();
        tagged.sort();
        tagged.reverse();
        tagged
    }
    fn follow_up(&self, s: &Self::Scenario, _: Site) -> Self::Observed {
        let mut tagged: Vec<_> = s.iter().copied().zip(0..).collect();
        match self {
            Self::Exact => tagged.sort_by_key(|&item| Reverse(item)),
            // Drop the descending tie-break, changing the order of equal keys.
            Self::DefectAt911 | Self::Unstable => tagged.sort_by_key(|&(v, _)| Reverse(v)),
        }
        tagged
    }
    fn compare(&self, a: &Self::Observed, b: &Self::Observed) -> Result<(), String> {
        if a == b {
            Ok(())
        } else {
            Err(format!("tie order {a:?} != {b:?}"))
        }
    }
    fn encode(&self, s: &Self::Scenario) -> Vec<u8> {
        s.iter().flat_map(|k| k.to_le_bytes()).collect()
    }
    fn decode(&self, bytes: &[u8]) -> Result<Self::Scenario, String> {
        bytes
            .chunks(8)
            .map(|b| {
                b.try_into()
                    .map(u64::from_le_bytes)
                    .map_err(|_| "incomplete key".into())
            })
            .collect()
    }
    fn planted_feature(&self) -> Option<&'static str> {
        matches!(self, Self::Unstable).then_some("nc-9997")
    }
}

#[derive(Clone, Copy)]
enum Period {
    Exact,
    Ten,
    Rename,
}

fn period(length: f64) -> f64 {
    std::f64::consts::TAU * (length / 9.81).sqrt()
}

impl Relation for Period {
    type Scenario = u32;
    type Observed = u64;
    fn scenario(&self, g: &mut Gen) -> u32 {
        u32::try_from(g.u64_range(0, 1, 1_000_000)).unwrap()
    }
    fn base(&self, s: &u32, _: Site) -> u64 {
        period(f64::from(*s)).to_bits()
    }
    fn follow_up(&self, s: &u32, _: Site) -> u64 {
        let length = f64::from(*s);
        let scaled = match self {
            Self::Exact => 4.0 * length,
            Self::Ten => 10.0 * length,
            Self::Rename => {
                let distance = length;
                4.0 * distance
            }
        };
        (period(scaled) / 2.0).to_bits()
    }
    fn compare(&self, a: &u64, b: &u64) -> Result<(), String> {
        if a == b {
            Ok(())
        } else {
            Err(format!("period bits {a:x} != {b:x}"))
        }
    }
    fn encode(&self, s: &u32) -> Vec<u8> {
        s.to_le_bytes().to_vec()
    }
    fn decode(&self, bytes: &[u8]) -> Result<u32, String> {
        bytes
            .try_into()
            .map(u32::from_le_bytes)
            .map_err(|_| "bad length".into())
    }
    fn planted_feature(&self) -> Option<&'static str> {
        match self {
            Self::Exact => None,
            Self::Ten => Some("nc-9998"),
            Self::Rename => Some("nc-9999"),
        }
    }
}

fn sort_site(ctx: &mut Ctx) -> Outcome {
    let relation = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-9997") {
        Sorting::Unstable
    } else {
        Sorting::Exact
    };
    relations::run(ctx, "MR-97", &relation)
}

fn period_site(ctx: &mut Ctx) -> Outcome {
    let relation = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-9998") {
        Period::Ten
    } else if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-9999") {
        Period::Rename
    } else {
        Period::Exact
    };
    relations::run(ctx, "MR-98", &relation)
}

const SORT: Entry = Entry {
    id: "mr:MR-97@host",
    tier: Tier::G3Metamorphic,
    site: Site::Host,
    gates: &[GATE],
    controls: &["NC-9997"],
    milestone: Milestone::M2,
    budget: Budget::DEFAULT,
    target_count: Some(TARGET),
    run: sort_site,
};
const PERIOD: Entry = Entry {
    id: "mr:MR-98@referee",
    site: Site::Referee,
    controls: &["NC-9998"],
    run: period_site,
    ..SORT
};

fn relation(n: u32, site: &str, mutation: &str) -> String {
    let statement = if n == 97 {
        "reverse ascending equals descending"
    } else {
        "quadruple length doubles the period"
    };
    format!(
        r#"
[[relation]]
id = "MR-{n}"
source = ["C-21"]
statement = "{statement}"
sites = ["{site}"]
compare = "bits"
entry = "mr:MR-{n}"
owner = "N38a-14"
due = "M2"
mutation = {mutation}
"#
    )
}

const TIES: &str = r#"{ name="ties", text="unstable ties", control="NC-9997", feature="nc-9997" }"#;
const TEN: &str = r#"{ name="scale", text="scale by ten", control="NC-9998", feature="nc-9998" }"#;
const RENAME: &str =
    r#"{ name="rename", text="rename length", control="NC-9999", feature="nc-9999" }"#;

fn control(number: u32, seed: &str, feat: &str, site: &str) -> String {
    format!(
        r#"
[[control]]
id = "NC-{number}"
seed = "{seed}"
gate = ["GATE-GAUNT-03"]
kind = "mutation"
target = "frob-conformance::relation_harness"
defect = "planted {feat}"
expect = "{seed} reports at least one violation on {site}"
feature = "{feat}"
due = "M2"
"#
    )
}

fn examples() -> (TierTable, RunOptions) {
    let root = scratch();
    fs::write(
        root.join(RELATIONS_PATH),
        relation(97, "host", TIES) + &relation(98, "referee", TEN),
    )
    .unwrap();
    fs::write(
        root.join(CONTROLS_PATH),
        control(9997, "MR-97", "nc-9997", "host") + &control(9998, "MR-98", "nc-9998", "referee"),
    )
    .unwrap();
    let opts = RunOptions::for_scratch(root.clone(), root.join("receipts"));
    (
        TierTable::new(Tier::G3Metamorphic, &[SORT, PERIOD]).unwrap(),
        opts,
    )
}

#[test]
fn scenario_is_address_function() {
    let draw = |i| Sorting::Exact.scenario(&mut relations::generator("MR-97", 37, i));
    let alone = draw(137);
    let batch: Vec<_> = (0..TARGET).map(draw).collect();
    assert_eq!(alone, batch[137]);
    assert_ne!(alone, batch[138]);
}

fn regression(ctx: &Ctx) -> PathBuf {
    ctx.workspace_root
        .join("crates/frob-conformance/registry/relation_regressions/MR-97.toml")
}

fn failure(out: Outcome) -> Result<(String, String), String> {
    match out {
        Outcome::Fail {
            first_diff,
            measured: Some(m),
            ..
        } => Ok((first_diff, m.value)),
        other => Err(format!("expected measured failure, got {other:?}")),
    }
}

#[test]
fn violation_stops_and_shrinks() -> Result<(), String> {
    let ctx = context();
    let (diff, count) = failure(relations::run(&ctx, "MR-97", &Sorting::DefectAt911))?;
    assert_eq!(count, "912");
    assert!(diff.contains("case=911 shrink_steps="));
    let file = fs::read_to_string(regression(&ctx)).unwrap();
    assert_eq!(file.matches("[[regression]]").count(), 1);
    let hex = file
        .lines()
        .find_map(|s| s.strip_prefix("scenario_hex = "))
        .unwrap()
        .trim_matches('"');
    assert_eq!(hex.len(), 32);
    assert_eq!(hex[..16], hex[16..]);
    Ok(())
}

#[test]
fn regression_replayed_first() -> Result<(), String> {
    let mut ctx = context();
    failure(relations::run(&ctx, "MR-97", &Sorting::DefectAt911))?;
    ctx.seed = 300;
    ctx.requested_count = Some(1);
    let (diff, n) = failure(relations::run(&ctx, "MR-97", &Sorting::DefectAt911))?;
    assert!(diff.contains("regression=0"));
    assert_eq!(n, "0");
    assert!(matches!(
        relations::run(&ctx, "MR-97", &Sorting::Exact),
        Outcome::Pass { .. }
    ));
    assert_eq!(
        fs::read_to_string(regression(&ctx))
            .unwrap()
            .matches("[[regression]]")
            .count(),
        1
    );
    Ok(())
}

#[test]
fn mutant_must_fail() -> Result<(), String> {
    let mut ctx = context();
    ctx.requested_count = Some(10);
    let (diff, n) = failure(relations::run(&ctx, "MR-98", &Period::Ten))?;
    assert!(diff.contains("reports at least one violation feature=nc-9998 case=0"));
    assert_eq!(n, "1");
    assert_eq!(
        failure(relations::run(&ctx, "MR-97", &Sorting::Unstable))?.1,
        "1"
    );
    assert!(!regression(&ctx).exists());
    Ok(())
}

#[test]
fn survivor_reported() -> Result<(), String> {
    let (diff, n) = failure(relations::run(&context(), "MR-98", &Period::Rename))?;
    assert!(diff.contains("reason=mutation-survived MR-98 feature=nc-9999"));
    assert_eq!(n, "1000");
    Ok(())
}

#[test]
fn stale_mutation_reported() {
    let (table, mut opts) = examples();
    opts.filter = Some("mutant:MR-97".into());
    let table = TierTable::new(
        table.tier(),
        &[Entry {
            run: |c| relations::run(c, "MR-97", &Sorting::Exact),
            ..SORT
        }],
    )
    .unwrap();
    let out = run_tier(&table, &opts).unwrap();
    assert!(out.has_failure && out.text_summary.contains("reason=mutation-stale MR-97"));
    assert!(out.receipt.controls.is_empty());
}

#[test]
fn reduced_count_printed() {
    let (_, mut opts) = examples();
    let table = TierTable::new(
        Tier::G3Metamorphic,
        &[
            Entry {
                run: |c| relations::run(c, "MR-97", &Sorting::Exact),
                ..SORT
            },
            Entry {
                run: |c| relations::run(c, "MR-98", &Period::Exact),
                ..PERIOD
            },
        ],
    )
    .unwrap();
    for (filter, count, expected) in [
        ("MR-98@referee", None, 1000),
        ("MR-97@host", Some(32), 32),
        ("MR-97", None, TARGET),
        ("MR-98", Some(TARGET), TARGET),
    ] {
        opts.filter = Some(filter.into());
        opts.count_override = count;
        let out = run_tier(&table, &opts).unwrap();
        assert!(!out.has_failure, "{}", out.text_summary);
        let (receipt, _) = read_and_verify_receipt(&out.receipt_path).unwrap();
        assert_eq!(receipt.filter, filter);
        let entry = &receipt.entries[0];
        assert_eq!(
            entry.reduced,
            (expected < TARGET).then_some(ReducedCount {
                count: expected,
                target: TARGET
            })
        );
        assert_eq!(
            out.text_summary
                .contains(&format!("reduced: {expected} of {TARGET}")),
            expected < TARGET
        );
        assert!(
            out.text_summary
                .contains(&format!("scenarios={expected} violations=0"))
        );
        assert_eq!(
            out.text_summary,
            run_tier(&table, &opts).unwrap().text_summary
        );
        let measured = entry.measured.as_ref().unwrap();
        writeln!(
            io::stdout(),
            "\nG3 {filter} scenarios={} violations=0",
            measured.value
        )
        .unwrap();
    }
}

#[test]
fn compiled_plant() {
    let (table, mut opts) = examples();
    let nc9997 = frob_core::planted!(frob_conformance::planted::CATALOG, "nc-9997");
    let nc9998 = frob_core::planted!(frob_conformance::planted::CATALOG, "nc-9998");
    let nc9999 = frob_core::planted!(frob_conformance::planted::CATALOG, "nc-9999");
    let (filter, marker) = if nc9997 {
        (
            "mutant:MR-97",
            "reports at least one violation feature=nc-9997",
        )
    } else if nc9998 {
        (
            "mutant:MR-98",
            "reports at least one violation feature=nc-9998",
        )
    } else if nc9999 {
        let ws = &opts.workspace_root;
        fs::write(ws.join(RELATIONS_PATH), relation(98, "referee", RENAME)).unwrap();
        fs::write(
            ws.join(CONTROLS_PATH),
            control(9999, "MR-98", "nc-9999", "referee"),
        )
        .unwrap();
        (
            "mutant:MR-98",
            "reason=mutation-survived MR-98 feature=nc-9999 scenarios=1000",
        )
    } else {
        ("mutant:MR-98", "reason=mutation-stale MR-98")
    };
    let renamed = TierTable::new(
        table.tier(),
        &[Entry {
            controls: &["NC-9999"],
            ..PERIOD
        }],
    )
    .unwrap();
    opts.filter = Some(filter.into());
    let out = run_tier(if nc9999 { &renamed } else { &table }, &opts).unwrap();
    assert!(
        out.has_failure && out.text_summary.contains(marker),
        "{}",
        out.text_summary
    );
    assert!(out.receipt.controls.is_empty());
    let (receipt, _) = read_and_verify_receipt(&out.receipt_path).unwrap();
    let id = filter.strip_prefix("mutant:").unwrap();
    let (controls, _) = Controls::load(&opts.workspace_root).unwrap();
    let ctrl = controls.all().iter().find(|c| c.seed == id).unwrap();
    let (rows, _) = Relations::load(&opts.workspace_root).unwrap();
    let verdict = relation_verdict(ctrl, rows.get(id).unwrap(), &receipt);
    if nc9999 {
        assert!(matches!(verdict, ControlEval::DidNotFail { .. }));
    } else if nc9997 || nc9998 {
        assert!(
            matches!(verdict,ControlEval::DriverLine(line) if line.status == ControlStatus::Caught)
        );
    } else {
        assert!(matches!(verdict, ControlEval::Stale { .. }));
    }
    writeln!(io::stdout(), "{}", out.text_summary).unwrap();
}

fn validate(rows: &str, ctrls: &str) -> Result<(), String> {
    let rows = Relations::parse_str(rows, RELATIONS_PATH).map_err(|e| e.to_string())?;
    let ctrls = Controls::parse_str(ctrls, CONTROLS_PATH).map_err(|e| e.to_string())?;
    relations::validate(&rows, &ctrls)
}

#[test]
fn generated_from_form() {
    let row = relation(97, "host", TIES);
    let ctrl = control(9997, "MR-97", "nc-9997", "host");
    validate(&row, &ctrl).unwrap();
    for origin in ["C-21.S3", "C-21", "c-21.s3", "C-14.S5"] {
        let result = validate(&format!("{row}generated_from = \"{origin}\"\n"), &ctrl);
        if origin == "C-21.S3" {
            result.unwrap()
        } else {
            assert!(result.unwrap_err().contains("MR-97"))
        }
    }
    assert!(validate(&(relation(98, "referee", TEN) + &row), &ctrl).is_err());
}

#[test]
fn mutation_is_registered_control() {
    let (_, opts) = examples();
    let root = &opts.workspace_root;
    let (rows, _) = Relations::load(root).unwrap();
    let (controls, _) = Controls::load(root).unwrap();
    relations::validate(&rows, &controls).unwrap();
    assert_eq!(controls.all().len(), 2);
    for row in rows.all() {
        assert_eq!(row.mutations.len(), 1);
        let m = row.mutations.first().unwrap();
        let c = controls.get(&m.control).unwrap();
        assert_eq!(c.seed, row.id);
        assert_eq!(c.feature.as_ref(), Some(&m.feature));
        assert_eq!(c.gate, [GATE]);
        let route = resolve_mutation_route(root, c, GATE, "g0_laws", false).unwrap();
        let args = inspect_cargo_args(root, &route, true);
        assert!(args.contains(&format!("gauntlet-mutations,{}", m.feature)));
        assert!(args.contains(&"g3_metamorphic".to_owned()));
        assert_eq!(args.last().unwrap(), &format!("mutant:{}", row.id));
    }
    assert!(
        relations::validate(&rows, &Controls::default())
            .unwrap_err()
            .contains("relation-without-control")
    );
    let reuse = relation(99, "host", &TIES.replace("nc-9997", "cx-262"));
    let cx = control(9997, "CX-262", "cx-262", "host");
    validate(&reuse, &cx).unwrap();
    let duplicate = cx.clone() + &control(9999, "MR-99", "nc-9999", "host");
    assert!(
        validate(&reuse, &duplicate)
            .unwrap_err()
            .contains("control-without-relation")
    );
    assert!(
        validate(&reuse, &cx.replace(GATE, "GATE-DEMO-01"))
            .unwrap_err()
            .contains("NC-9997")
    );
    let both = relation(98, "referee", &format!("[{TEN}, {RENAME}]"));
    let single = control(9998, "MR-98", "nc-9998", "referee");
    assert!(validate(&both, &single).unwrap_err().contains("NC-9999"));
    validate(
        &both,
        &(single + &control(9999, "MR-98", "nc-9999", "referee")),
    )
    .unwrap();
    assert!(
        validate(&relation(97, "host", "[]"), "")
            .unwrap_err()
            .contains("relation-without-control")
    );
}

#[test]
fn one_catch_cannot_cover_a_survivor() {
    let root = scratch();
    fs::write(
        root.join("crates/frob-conformance/Cargo.toml"),
        include_str!("../Cargo.toml"),
    )
    .unwrap();
    fs::create_dir_all(root.join("crates/frob-conformance/src")).unwrap();
    fs::write(
        root.join("crates/frob-conformance/src/planted.rs"),
        include_str!("../src/planted.rs"),
    )
    .unwrap();
    fs::write(
        root.join(RELATIONS_PATH),
        relation(98, "referee", &format!("[{TEN}, {RENAME}]")),
    )
    .unwrap();
    fs::write(
        root.join(CONTROLS_PATH),
        control(9998, "MR-98", "nc-9998", "referee")
            + &control(9999, "MR-98", "nc-9999", "referee"),
    )
    .unwrap();
    let (controls, _) = Controls::load(&root).unwrap();
    let mut config = ControlRunnerConfig::new(root.clone(), Milestone::M2);
    config.evidence_dir = Some(root.join("evidence"));
    let mut opts = RunOptions::for_scratch(root.clone(), root.join("receipts"));
    opts.filter = Some("mutant:MR-98".into());
    opts.milestone = Milestone::M2;
    let (rows, _) = Relations::load(&root).unwrap();
    let row = rows.get("MR-98").unwrap();
    let verdict = run_controls_for_gate(GATE, true, &controls, &config, |ctrl, _| {
        let run: fn(&mut Ctx) -> Outcome = match ctrl.id.as_str() {
            "NC-9998" => |ctx| relations::run(ctx, "MR-98", &Period::Ten),
            _ => |ctx| relations::run(ctx, "MR-98", &Period::Rename),
        };
        let table = TierTable::new(
            Tier::G3Metamorphic,
            &[Entry {
                controls: &["NC-9998", "NC-9999"],
                run,
                ..PERIOD
            }],
        )
        .unwrap();
        let out = run_tier(&table, &opts).unwrap();
        let (receipt, _) = read_and_verify_receipt(&out.receipt_path).unwrap();
        let other = if ctrl.id == "NC-9998" {
            "NC-9999"
        } else {
            "NC-9998"
        };
        assert!(matches!(
            relation_verdict(controls.get(other).unwrap(), row, &receipt),
            ControlEval::Stale { .. }
        ));
        relation_verdict(ctrl, row, &receipt)
    });
    assert_eq!(verdict.caught_count(), 1);
    assert_eq!(verdict.missed_count(), 1);
    assert_eq!(*verdict.gate_line.outcome(), GateOutcome::Fail);
}

#[test]
fn null_campaign_receipts_require_the_synthetic_label() {
    // This scratch table uses the harness's sorting witnesses to isolate
    // origin propagation. It does not run the qualification or study owners.
    let mut ctx = context();
    ctx.requested_count = Some(5);
    for id in ["MR-13", "MR-14"] {
        assert!(matches!(
            relations::run(&ctx, id, &Sorting::Exact),
            Outcome::Pass {
                synthetic: true,
                ..
            }
        ));
    }
    let root = scratch();
    fs::write(root.join(RELATIONS_PATH), relation(14, "host", TIES)).unwrap();
    fs::write(
        root.join(CONTROLS_PATH),
        control(9997, "MR-14", "nc-9997", "host"),
    )
    .unwrap();
    let (rows, _) = Relations::load(&root).unwrap();
    let (controls, _) = Controls::load(&root).unwrap();
    let mut opts = RunOptions::for_scratch(root.clone(), root.join("receipts"));
    opts.filter = Some("mutant:MR-14".into());
    opts.milestone = Milestone::M2;
    let run = |callback: fn(&mut Ctx) -> Outcome| {
        let table = TierTable::new(
            Tier::G3Metamorphic,
            &[Entry {
                id: "mr:MR-14@host",
                run: callback,
                ..SORT
            }],
        )
        .unwrap();
        let out = run_tier(&table, &opts).unwrap();
        let (receipt, _) = read_and_verify_receipt(&out.receipt_path).unwrap();
        assert_eq!(receipt.origin_labels(), ["synthetic"]);
        receipt
    };
    let verdict = |receipt: &frob_conformance::tiers::GauntletReceipt| {
        relation_verdict(
            controls.get("NC-9997").unwrap(),
            rows.get("MR-14").unwrap(),
            receipt,
        )
    };
    let mut receipt = run(|ctx| relations::run(ctx, "MR-14", &Sorting::Unstable));
    assert!(matches!(verdict(&receipt), ControlEval::DriverLine(line)
        if line.status == ControlStatus::Caught));
    receipt.entries[0].synthetic = false;
    assert!(matches!(verdict(&receipt), ControlEval::Stale { .. }));
    let stripped = run(|ctx| {
        let mut result = relations::run(ctx, "MR-14", &Sorting::Unstable);
        if let Outcome::Fail { synthetic, .. } = &mut result {
            *synthetic = false;
        }
        result
    });
    assert_eq!(
        stripped.entries[0].first_diff.as_deref(),
        Some("reason=origin-label-mismatch MR-14@host")
    );
    assert!(matches!(verdict(&stripped), ControlEval::Stale { .. }));
}

#[test]
fn zero_fresh_mutant_cases_require_a_replayed_violation() -> Result<(), String> {
    let (_, mut opts) = examples();
    opts.filter = Some("mutant:MR-97".into());
    opts.milestone = Milestone::M2;
    let table = TierTable::new(
        Tier::G3Metamorphic,
        &[
            Entry {
                run: |ctx| relations::run(ctx, "MR-97", &Sorting::Unstable),
                ..SORT
            },
            PERIOD,
        ],
    )
    .unwrap();
    let (rows, _) = Relations::load(&opts.workspace_root).unwrap();
    let (controls, _) = Controls::load(&opts.workspace_root).unwrap();
    let row = rows.get("MR-97").unwrap();
    let control = controls.get("NC-9997").unwrap();
    let stale = |r: &frob_conformance::tiers::GauntletReceipt| {
        matches!(relation_verdict(control, row, r), ControlEval::Stale { .. })
    };
    for (count, location, wrong) in [("1", "case=0 ", "0"), ("0", "regression=0:", "1")] {
        if count == "0" {
            // The ordinary unplanted failure actually stores a minimized case.
            let ctx = context_in(opts.workspace_root.clone());
            failure(relations::run(&ctx, "MR-97", &Sorting::DefectAt911))?;
        }
        let out = run_tier(&table, &opts).unwrap();
        let (mut receipt, _) = read_and_verify_receipt(&out.receipt_path).unwrap();
        assert_eq!(receipt.entries.len(), 1);
        let e = &receipt.entries[0];
        assert_eq!(e.measured.as_ref().unwrap().value, count);
        assert!(e.first_diff.as_deref().unwrap().contains(location));
        assert!(
            matches!(relation_verdict(control, row, &receipt), ControlEval::DriverLine(l) if l.status == ControlStatus::Caught)
        );
        let mut malformed = receipt.clone();
        let (prefix, _) = e.first_diff.as_deref().unwrap().split_once(": ").unwrap();
        malformed.entries[0].first_diff = Some(format!("{prefix}:   "));
        assert!(stale(&malformed));
        if count == "1" {
            let steps = frob_core::testkit::prop::MAX_SHRINK_STEPS + 1;
            malformed.entries[0].first_diff = Some(format!(
                "MR-97 reports at least one violation feature=nc-9997 case=0 shrink_steps={steps}: tie"
            ));
            assert!(stale(&malformed));
        }
        let mut wrong_threshold = receipt.clone();
        let measurement = wrong_threshold.entries[0].measured.as_mut().unwrap();
        measurement.threshold = "violations <= 1".into();
        assert!(stale(&wrong_threshold));
        let mut wrong_origin = receipt.clone();
        wrong_origin.entries[0].synthetic = true;
        assert!(stale(&wrong_origin));
        receipt.entries[0].measured.as_mut().unwrap().value = wrong.into();
        assert!(stale(&receipt));
    }
    Ok(())
}

#[test]
fn reused_clock_plant_checks_sensor_manifest_on_active_gates() {
    use frob_conformance::controls::{ControlReason, serialize_controls_file, validate};
    use frob_conformance::gates_v0::GateRegistry;

    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (rows, _) = Relations::load(&workspace).unwrap();
    let (catalogue, _) = Controls::load(&workspace).unwrap();
    let id = &rows.get("MR-15").unwrap().mutations[0].control;
    let clock = catalogue.get(id).unwrap();
    let document = serialize_controls_file(std::slice::from_ref(clock));
    let controls = Controls::parse_str(&document, CONTROLS_PATH).unwrap();

    // Activate the loader's plantability rule without writing a gate result.
    let mut input = String::from("schema = \"frob.gates/1\"\n");
    for gate in &clock.gate {
        input.push_str(&format!(
            r#"
[[gate]]
id = "{gate}"
claim = "known-answer"
claim_id = "{gate}"
section = "20.21"
threshold = "exact schedule"
milestone = "M2"
tier = ["G3:host"]
controls = ["{id}"]
[[gate.part]]
milestone = "M2"
status = "fail"
measured = ""
evidence = []
recorded = {{ date = "", session = "", implemented_by = "" }}
"#
        ));
    }
    let gates = GateRegistry::parse_str(&input, "clock-test").unwrap();
    let root = scratch();
    let package = root.join("crates/frob-sense");
    fs::create_dir_all(&package).unwrap();
    let manifest = package.join("Cargo.toml");
    let header = "[package]\nname = \"frob-sense\"\n[features]\n";
    fs::write(
        &manifest,
        format!("{header}{} = []\n", id.to_ascii_lowercase()),
    )
    .unwrap();
    let missing = validate(&controls, None, &gates, &root);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert_eq!(missing[0].reason, ControlReason::FeatureMissing);
    assert!(missing[0].detail.contains("sched-every-13th"));
    assert!(missing[0].detail.contains("frob-sense"));
    fs::write(&manifest, format!("{header}sched-every-13th = []\n")).unwrap();
    let findings = validate(&controls, None, &gates, &root);
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn shared_clock_preflight_follows_the_requested_gate() {
    use frob_conformance::controls::serialize_controls_file;

    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (catalogue, _) = Controls::load(&workspace).unwrap();
    let mut clock = catalogue.get("NC-1487").unwrap().clone();
    // In this scratch workspace we explicitly declare `sched-every-13th` on
    // `frob-sense`, so stage the cloned control as runnable to exercise the
    // two-gate preflight routing (`GATE-SENS-04` vs `GATE-GAUNT-03`).
    clock.state = frob_core::testkit::registry::ControlState::Runnable;
    let root = scratch();
    let package = root.join("crates/frob-sense");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("Cargo.toml"),
        "[package]\nname = \"frob-sense\"\n[features]\nsched-every-13th = []\n",
    )
    .unwrap();
    let mut config = ControlRunnerConfig::new(root.clone(), Milestone::M2);
    config.evidence_dir = Some(root.join("evidence"));
    // An evaluator that misses distinguishes a successful preflight from a
    // stale route. No mutation is built or counted as caught by this test.
    let preflight = |gate, controls: &Controls| {
        let verdict = run_controls_for_gate(gate, true, controls, &config, |_, _| {
            ControlEval::DidNotFail {
                detail: "reached evaluator".into(),
            }
        });
        assert_eq!(verdict.lines.len(), 1);
        verdict.lines.into_iter().next().unwrap()
    };
    for _ in 0..2 {
        let doc = serialize_controls_file(std::slice::from_ref(&clock));
        let controls = Controls::parse_str(&doc, CONTROLS_PATH).unwrap();
        // With no MR-15 row, only the sensor test has a valid route.
        assert_eq!(
            preflight("GATE-SENS-04", &controls).status,
            ControlStatus::Missed
        );
        let g3 = preflight(GATE, &controls);
        assert_eq!(g3.status, ControlStatus::Stale);
        assert!(g3.detail.contains("control-without-relation NC-1487"));
        clock.gate.reverse();
    }
    fs::copy(workspace.join(RELATIONS_PATH), root.join(RELATIONS_PATH)).unwrap();
    let doc = serialize_controls_file(&[clock]);
    let controls = Controls::parse_str(&doc, CONTROLS_PATH).unwrap();
    assert_eq!(preflight(GATE, &controls).status, ControlStatus::Missed);
}

#[test]
fn multi_site_mutation_requires_every_site_once() {
    let root = scratch();
    fs::write(
        root.join(RELATIONS_PATH),
        relation(98, r#"host", "referee"#, TEN),
    )
    .unwrap();
    fs::write(
        root.join(CONTROLS_PATH),
        control(9998, "MR-98", "nc-9998", "referee, host"),
    )
    .unwrap();
    let (controls, _) = Controls::load(&root).unwrap();
    let control = controls.get("NC-9998").unwrap();
    let (rows, _) = Relations::load(&root).unwrap();
    let row = rows.get("MR-98").unwrap();
    let mut opts = RunOptions::for_scratch(root.clone(), root.join("receipts"));
    opts.filter = Some("mutant:MR-98".into());
    opts.milestone = Milestone::M2;
    let run: fn(&mut Ctx) -> Outcome = |ctx| relations::run(ctx, "MR-98", &Period::Ten);
    let table = TierTable::new(
        Tier::G3Metamorphic,
        &[
            Entry {
                id: "mr:MR-98@host",
                site: Site::Host,
                run,
                ..PERIOD
            },
            Entry { run, ..PERIOD },
        ],
    )
    .unwrap();
    let out = run_tier(&table, &opts).unwrap();
    let (mut receipt, _) = read_and_verify_receipt(&out.receipt_path).unwrap();
    let verdict = |r: &frob_conformance::tiers::GauntletReceipt| relation_verdict(control, row, r);
    assert!(
        matches!(verdict(&receipt), ControlEval::DriverLine(line) if line.status == ControlStatus::Caught)
    );
    // As with CX-200, a reused control may describe a physical symptom
    // without naming a single site. The same real two-site receipt applies.
    let mut reused = control.clone();
    reused.expect = "period fails to double".into();
    assert!(
        matches!(relation_verdict(&reused, row, &receipt), ControlEval::DriverLine(line) if line.status == ControlStatus::Caught)
    );
    let mut detached = reused.clone();
    detached.id = "NC-9999".into();
    assert!(matches!(
        relation_verdict(&detached, row, &receipt),
        ControlEval::Stale { .. }
    ));
    let mut wrong_site = receipt.clone();
    wrong_site.entries[0].site = Site::Strict;
    wrong_site.entries[0].id = "mr:MR-98@strict".into();
    assert!(matches!(
        relation_verdict(&reused, row, &wrong_site),
        ControlEval::Stale { .. }
    ));
    let mut mixed = receipt.clone();
    let e = &mut mixed.entries[0];
    e.first_diff = Some("reason=mutation-survived MR-98 feature=nc-9998 scenarios=1000".into());
    e.measured.as_mut().unwrap().value = "1000".into();
    assert!(matches!(verdict(&mixed), ControlEval::DidNotFail { .. }));
    mixed.entries.pop();
    assert!(matches!(verdict(&mixed), ControlEval::Stale { .. }));
    receipt.entries.pop();
    assert!(matches!(verdict(&receipt), ControlEval::Stale { .. }));
    assert!(matches!(
        relation_verdict(&reused, row, &receipt),
        ControlEval::Stale { .. }
    ));
    receipt.entries.push(receipt.entries[0].clone());
    assert!(matches!(verdict(&receipt), ControlEval::Stale { .. }));
}

#[test]
fn due_unbound() {
    let (_, mut opts) = examples();
    opts.milestone = Milestone::M2;
    let table = TierTable::new(Tier::G3Metamorphic, &[SORT]).unwrap();
    assert!(
        run_tier(&table, &opts)
            .unwrap_err()
            .to_string()
            .contains("due-unbound mr:MR-98@referee")
    );
}

#[test]
fn mut_feature_guard() {
    let root = scratch();
    fs::write(
        root.join("crates/frob-conformance/Cargo.toml"),
        r#"
[package]
name="frob-conformance"
version="0.0.0"
[features]
default=["alias"]
alias=["nc-0001"]
nc-0001=[]
mut-obsolete=[]
"#,
    )
    .unwrap();
    let report = check_mutation_guard(&root, false).unwrap();
    for rule in ["obsolete-mutation-feature", "mutation-in-default"] {
        assert!(
            report.violations.iter().any(|v| v.rule == rule),
            "{report:?}"
        );
    }
}
