//! GATE-WS checks use the real admission reader, writer and workspace
//! checkers. Small numerical witnesses exercise the comparison rules even
//! before the larger, pinned campaigns have run.
mod graph;

use std::{fs, path::Path};

use super::{Control, ControlEval};
use crate::tiers::{Budget, Ctx, Entry, Milestone, Outcome, Site, TableError, Tier, TierTable};
use frob_core::{
    canon::write_admitted,
    json::{FaultKind, Limits, admit},
    registry::toml::{self, Table, Value},
};
use graph::Probe;

pub(super) const TARGET: &str = "frob-conformance::control_runner::workspace::evaluate";
const ORDER: &str = "crates/frob-conformance/fixtures/gauntlet/unsorted_keys.toml";
const WARM: &str = "crates/frob-conformance/fixtures/gauntlet/warm_workspace.toml";
const DUP: &str = "crates/frob-conformance/fixtures/gauntlet/escaped_duplicate.toml";
const WRENCH: &str = "crates/frob-conformance/fixtures/gauntlet/unconverted_wrench.toml";
const LOAD: &str = "crates/frob-conformance/fixtures/gauntlet/reduced_g1.toml";

fn triple(table: &Table, key: &str) -> Result<[i64; 3], String> {
    let values = table
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing array {key}"))?;
    let [a, b, c] = values else {
        return Err(format!("expected three values in {key}"));
    };
    let [Some(a), Some(b), Some(c)] = [a, b, c].map(|v| v.value.as_int()) else {
        return Err(format!("non-integer {key}"));
    };
    Ok([a, b, c])
}

const CHECKS: [&str; 6] = [
    "check-layers",
    "check-deps",
    "check-unsafe",
    "check-generated",
    "check-contracts",
    "check-stack",
];
const LIMIT_MS: i64 = 60_000;

/// N34-14 measures the median of the three *totals*. Summing per-check
/// medians would lose correlations between the six measurements in each run.
pub fn median_total_ms(table: &Table) -> Result<i64, String> {
    if table.len() != CHECKS.len() {
        return Err("expected exactly six workspace checks".into());
    }
    let mut totals = [0_i64; 3];
    for check in CHECKS {
        for (sum, elapsed) in totals.iter_mut().zip(triple(table, check)?) {
            if elapsed < 0 {
                return Err(format!("negative duration for {check}"));
            }
            *sum = sum.checked_add(elapsed).ok_or("duration overflow")?;
        }
    }
    totals.sort_unstable();
    Ok(totals[1])
}

fn byte_sample(table: &Table) -> Result<&[u8], String> {
    if table.len() != 1 {
        return Err("unexpected JSON fixture fields".into());
    }
    table
        .get("bytes")
        .and_then(Value::as_str)
        .map(str::as_bytes)
        .ok_or_else(|| "missing bytes".into())
}

fn key_order(bytes: &[u8]) -> Result<Option<String>, String> {
    let admitted = admit(bytes, &Limits::default()).map_err(|e| e.to_string())?;
    let canonical = write_admitted(&admitted).map_err(|e| e.to_string())?;
    if canonical.as_bytes() != br#"{"a":2,"b":1}"# {
        return Err("KA-781 canonical writer disagrees with the captured object".into());
    }
    if bytes == canonical.as_bytes() {
        return Ok(None);
    }
    if bytes != br#"{"b":1,"a":2}"# {
        return Err("wrong KA-781 spelling".into());
    }
    Ok(Some(
        "workspace KA-781 rejects noncanonical writer output at byte 2".into(),
    ))
}

fn duplicate(bytes: &[u8]) -> Result<Option<String>, String> {
    match admit(bytes, &Limits::default()) {
        Ok(_) => Ok(None),
        Err(e) if e.kind == FaultKind::DuplicateMember => {
            let dup = e.duplicate.ok_or("missing duplicate offsets")?;
            if dup.name != "a"
                || (dup.first_offset, dup.second_offset) != (1, 7)
                || bytes != br#"{"a":1,"\u0061":2}"#
            {
                return Err("not the escape-only duplicate".into());
            }
            Ok(Some(format!(
                "workspace duplicate-member rejects {} at offsets {} and {}",
                dup.name, dup.first_offset, dup.second_offset
            )))
        }
        Err(e) => Err(e.to_string()),
    }
}

fn wrench(body: [i64; 3], world: [i64; 3]) -> Result<Option<String>, String> {
    if body != [1, 0, 0] {
        return Err("expected CX-428 unit body force".into());
    }
    let rotated = [-body[1], body[0], body[2]];
    if world == rotated {
        return Ok(None);
    }
    if world != body {
        return Err("expected the unconverted body components".into());
    }
    let error = rotated
        .iter()
        .zip(world)
        .map(|(a, b)| (a - b).pow(2))
        .sum::<i64>();
    Ok(Some(format!(
        "workspace CX-428 rejects copied body force with squared error {error} N^2"
    )))
}

fn support(reduced: i64, full: i64, gravity: i64, limit: i64) -> Result<Option<String>, String> {
    if !(0 < reduced && reduced < full && gravity > 0 && limit > 0) {
        return Err("expected two ordered positive masses, gravity and support".into());
    }
    let weight = |mass: i64| i128::from(mass) * i128::from(gravity);
    let cap = i128::from(limit) * 10_000_000_000;
    Ok((weight(reduced) <= cap && weight(full) > cap).then(|| {
        format!(
            "workspace CX-431 rejects substitution at {limit} N: {} <= {cap} < {} units of 1e-10 N",
            weight(reduced),
            weight(full)
        )
    }))
}

fn inspect(gate: &str, fixture: &str, root: &Path, text: &str) -> Result<Option<String>, String> {
    let table = toml::parse(text.as_bytes()).map_err(|e| e.to_string())?;
    match (gate, fixture) {
        ("GATE-WS-01", graph::RANK) => {
            let path = table
                .get("dependencies")
                .and_then(Value::as_table)
                .filter(|t| t.len() == 1)
                .and_then(|t| t.get("frob-opt"))
                .and_then(Value::as_table)
                .filter(|t| t.len() == 1)
                .and_then(|t| t.get("path"))
                .and_then(Value::as_str);
            if table.len() != 1 || path != Some("../frob-opt") {
                return Err("wrong rank-edge manifest".into());
            }
            Probe::Rank.execute(root, Some(text))
        }
        ("GATE-WS-02", ORDER) => key_order(byte_sample(&table)?),
        ("GATE-WS-03", graph::DEP) => {
            if table.get("id").and_then(Value::as_str) != Some("N34-25:cert-depends-on-core")
                || table.get("gate").and_then(Value::as_str) != Some(gate)
                || table.get("expected_rule").and_then(Value::as_str) != Some("L-9.cert-has-deps")
            {
                return Err("wrong CX-362 auditor plant".into());
            }
            Probe::Auditor.execute(root, Some(text))
        }
        ("GATE-WS-04", WARM) => {
            let ms = median_total_ms(&table)?;
            Ok((ms > LIMIT_MS)
                .then(|| format!("workspace warm median {ms} ms exceeds {LIMIT_MS} ms")))
        }
        ("GATE-WS-05", DUP) => duplicate(byte_sample(&table)?),
        ("GATE-WS-06", WRENCH) if table.len() == 2 => {
            wrench(triple(&table, "body")?, triple(&table, "world")?)
        }
        ("GATE-WS-09", LOAD) if table.len() == 4 => {
            let get = |name| {
                table
                    .get(name)
                    .and_then(Value::as_int)
                    .ok_or_else(|| format!("missing {name}"))
            };
            support(
                get("reduced_mass")?,
                get("assembly_mass")?,
                get("gravity")?,
                get("support_newtons")?,
            )
        }
        _ => Err(format!("unbound workspace plant {gate} {fixture}")),
    }
}

pub(super) fn evaluate(ctrl: &Control, root: &Path, text: &str) -> ControlEval {
    match inspect(
        &ctrl.seed,
        ctrl.fixture.as_deref().unwrap_or_default(),
        root,
        text,
    ) {
        Ok(Some(observed)) => ControlEval::Failed { observed },
        Ok(None) => ControlEval::DidNotFail {
            detail: format!("{} accepted the plant", ctrl.seed),
        },
        Err(detail) => ControlEval::Stale { detail },
    }
}

fn pending(check: Result<Option<String>, String>, reason: &str) -> Outcome {
    match check {
        Ok(None) => Outcome::Obligation {
            reason: reason.into(),
        },
        Ok(Some(failure)) | Err(failure) => Outcome::fail(failure),
    }
}

fn check_budget(ctx: &mut Ctx) -> Outcome {
    let check = || -> Result<Option<String>, String> {
        let input = fs::read(ctx.workspace_root.join(WARM)).map_err(|e| e.to_string())?;
        let table = toml::parse(&input).map_err(|e| e.to_string())?;
        let elapsed = median_total_ms(&table)?;
        if elapsed != 61_000 {
            return Err(format!(
                "expected 61000 ms for the slow check, saw {elapsed}"
            ));
        }
        Ok(None)
    };
    pending(
        check(),
        "N34-14 requires three live warm runs of the six checks",
    )
}

/// Install the clean counterparts alongside KA-781, KA-889 and KA-920.
/// These entries alone cannot replace the owning Beads' end-to-end runs.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let template = Entry {
        id: "workspace::rank_edge",
        tier: base.tier(),
        site: Site::Host,
        gates: &["GATE-WS-01"],
        controls: &["NC-2766"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |ctx| {
            pending(
                Probe::Rank.execute(&ctx.workspace_root, None),
                "N34-14 requires the seven-plant check matrix",
            )
        },
    };
    match base.tier() {
        Tier::G0Laws => entries.extend([
            template,
            Entry {
                id: "workspace::independent_auditor",
                site: Site::Auditor,
                gates: &["GATE-WS-03"],
                controls: &["NC-2768"],
                milestone: Milestone::M1,
                run: |ctx| {
                    pending(
                        Probe::Auditor.execute(&ctx.workspace_root, None),
                        "N25b-05 requires independent canonicalizer checks",
                    )
                },
                ..template
            },
            Entry {
                id: "workspace::warm_median",
                gates: &["GATE-WS-04"],
                controls: &["NC-2769"],
                run: check_budget,
                ..template
            },
            Entry {
                id: "workspace::distinct_keys",
                gates: &["GATE-WS-05"],
                controls: &["NC-2770"],
                run: |_| {
                    pending(
                        duplicate(br#"{"a":1,"\u0062":2}"#),
                        "N34-21 requires 1000 artifacts on both surfaces across four builds",
                    )
                },
                ..template
            },
        ]),
        Tier::G1KnownAnswers => entries.extend([
            Entry {
                id: "workspace::mixed_wrench",
                gates: &["GATE-WS-06"],
                controls: &["NC-2772"],
                run: |_| {
                    pending(
                        wrench([1, 0, 0], [0, 1, 0]),
                        "N33c-40 requires the pinned conversion, pin-conflict and Metal witnesses",
                    )
                },
                ..template
            },
            Entry {
                id: "workspace::metal_fingerprint",
                gates: &["GATE-WS-06"],
                site: Site::Metal,
                controls: &[],
                run: |_| Outcome::Obligation {
                    reason: "N33c-40 row 8 needs the device fingerprint and INT-FT-01 admission".into(),
                },
                ..template
            },
            Entry {
                id: "workspace::catalog_support",
                gates: &["GATE-WS-09"],
                controls: &["NC-2779"],
                run: |_| {
                    pending(
                        support(3_196_314_202, 3_334_014_202, 981, 330),
                        "N33c-48 requires the catalog roll-up and sibling probe receipts",
                    )
                },
                ..template
            },
        ]),
        Tier::G3Metamorphic => entries.push(Entry {
            id: "workspace::format_roundtrips",
            gates: &["GATE-WS-02"],
            controls: &["NC-2767"],
            milestone: Milestone::M1,
            run: |_| pending(
                key_order(br#"{"a":2,"b":1}"#),
                "N34-22 needs KA-782 round trips, mutations and reader fuzzing for every format",
            ),
            ..template
        }),
        Tier::G5Determinism => entries.push(Entry {
            id: "workspace::repeat_resolution",
            controls: &[],
            run: |_| Outcome::Obligation {
                reason: "N33a-27 needs the two KA-767 resolution receipts and dirty sibling copy control".into(),
            },
            ..template
        }),
        _ => return Ok(base),
    }
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_runner::{
        ControlRunnerConfig, ControlStatus, run_controls_for_gate_default,
    };
    use frob_core::testkit::registry::Controls;

    #[test]
    fn secondary_workspace_sites_keep_their_own_campaigns_open() {
        use crate::tiers::{RunOptions, builtins, select_entries};
        for (table, gate, site, owner) in [
            (builtins::g1_table(), "GATE-WS-06", Site::Metal, "N33c-40"),
            (builtins::g3_table(), "GATE-WS-02", Site::Host, "N34-22"),
            (builtins::g5_table(), "GATE-WS-01", Site::Host, "N33a-27"),
        ] {
            let table = table.and_then(extend).expect("tier with secondary site");
            let opts = RunOptions {
                filter: Some(gate.into()),
                milestone: Milestone::M1,
                ..RunOptions::from_env()
            };
            let selected = select_entries(&table, &opts).expect("workspace gate");
            let entry = selected
                .entries
                .iter()
                .find(|e| e.site == site && e.id.starts_with("workspace::"))
                .expect("own site");
            let mut ctx = Ctx {
                seed: 0,
                tier: entry.tier,
                site,
                milestone: entry.milestone,
                workspace_root: Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
                requested_count: None,
                target_count: None,
            };
            assert!(
                matches!((entry.run)(&mut ctx), Outcome::Obligation { reason } if reason.contains(owner))
            );
        }
    }

    #[test]
    fn workspace_plants_match_their_own_observations() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&root).expect("read controls");
        let mut config = ControlRunnerConfig::new(root, Milestone::M1);
        config.evidence_dir = None;
        for (gate, id) in [
            ("GATE-WS-02", "NC-2767"),
            ("GATE-WS-04", "NC-2769"),
            ("GATE-WS-05", "NC-2770"),
            ("GATE-WS-06", "NC-2772"),
            ("GATE-WS-09", "NC-2779"),
        ] {
            let report = run_controls_for_gate_default(gate, true, &controls, &config);
            let result = report
                .lines
                .iter()
                .find(|c| c.id == id)
                .expect("workspace registration");
            assert_eq!(result.status, ControlStatus::Caught, "{result:?}");
            assert_eq!(result.expected, result.observed);
        }
        assert!(key_order(br#"{"a":2,"b":1}"#).unwrap().is_none());
        assert!(duplicate(br#"{"a":1,"\u0062":2}"#).unwrap().is_none());
        assert!(duplicate(br#"{"a":1,"a":2}"#).is_err());
        assert!(wrench([1, 0, 0], [0, 1, 0]).unwrap().is_none());
        assert!(wrench([1, 0, 0], [0, 0, 1]).is_err());
        for cap in [310, 330] {
            assert!(
                support(3_196_314_202, 3_334_014_202, 981, cap)
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn warm_budget_takes_the_median_of_totals_with_an_inclusive_limit() {
        let input = "check-layers=[0,30000,30000]\ncheck-deps=[30000,0,30000]\ncheck-unsafe=[30000,30000,0]\ncheck-generated=[0,0,0]\ncheck-contracts=[0,0,0]\ncheck-stack=[0,0,0]";
        let decide = |text: &str| inspect("GATE-WS-04", WARM, Path::new("."), text);
        assert_eq!(decide(input), Ok(None));
        assert_eq!(
            decide(&input.replace("check-stack=[0,0,0]", "check-stack=[0,1000,0]")),
            Ok(None)
        );
        assert!(
            decide(&input.replace("check-stack=[0,0,0]", "check-stack=[1,1,0]"))
                .unwrap()
                .is_some()
        );
        for bad in ["[0,0]", "[0,-1,0]", "[0,9223372036854775807,0]"] {
            assert!(decide(&input.replace("[0,0,0]", bad)).is_err());
        }
        assert!(decide(&input.replace("check-stack", "unknown")).is_err());
    }
}
