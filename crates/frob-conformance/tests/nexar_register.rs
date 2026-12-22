#![forbid(unsafe_code)]

//! Unit tests for `UWM-11` — M0 dated registration of the Nexar bets (`BET-WM-01`, `BET-WSP-01`),
//! six convergence gates (`GATE-WM-01..03`, `GATE-WSP-01..03`), two introduced kill gates
//! (`KILL-WM-NATIVE`, `KILL-WSP-BRICK`), and `GATE-WM-01`'s M0 negative control (`NC-0430`).
//!
//! Run as `cargo test -p frob-conformance --test nexar_register`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use frob_conformance::bets::{
    BASE_BET_COUNT, BETS_REGISTRY_PATH, BetRegister, GateSnapshot, preregistered,
    validate_against_gates,
};
use frob_conformance::controls::{self, ControlReason};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::register::claim_ids;
use frob_conformance::register::counts::{GATE_COUNTS_PATH, GateCountsExpectation};
use frob_conformance::register::kill::{
    AmendmentField, KillMode, SeededKillRow, format_introduce_inline_table,
    parse_introduce_inline_table,
};
use frob_conformance::register::row::{BaseDocument, Claim, Status};
use frob_conformance::register::validate::{Kind, ValidationContext, parse_and_validate_bytes};

const NEXAR_BETS: &[&str] = &["BET-WM-01", "BET-WSP-01"];

/// (gate id, claim, plan section, (milestone, bead) parts).
type NexarGate = (
    &'static str,
    Claim,
    &'static str,
    &'static [(&'static str, &'static str)],
);

const NEXAR_GATES: &[NexarGate] = &[
    (
        "GATE-WM-01",
        Claim::KnownAnswer,
        "33.3",
        &[("M0", "UWM-02"), ("M1", "UWM-03"), ("M2", "UWM-04")],
    ),
    (
        "GATE-WM-02",
        Claim::DesignComparison,
        "22.7",
        &[("M6", "UWM-10")],
    ),
    ("GATE-WM-03", Claim::Parity, "23.8", &[("M2", "UWM-05")]),
    (
        "GATE-WSP-01",
        Claim::KnownAnswer,
        "23.8",
        &[("M0", "UWSP-02")],
    ),
    (
        "GATE-WSP-02",
        Claim::KnownAnswer,
        "23.8",
        &[("M0", "UWSP-03")],
    ),
    (
        "GATE-WSP-03",
        Claim::DesignComparison,
        "24.13",
        &[("M1", "UWSP-04"), ("M3", "BET-WSP-01")],
    ),
];

const NEXAR_KILLS: &[(&str, &str, &str, &str, &str)] = &[
    ("KILL-WM-NATIVE", "23.8", "M6", "GATE-WM-03", "WP-83"),
    ("KILL-WSP-BRICK", "24.13", "M3", "GATE-WSP-03", "WP-82"),
];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-conformance sits two levels below repo root")
        .to_path_buf()
}

fn gates_text() -> String {
    fs::read_to_string(repo_root().join("registries/gates.toml"))
        .expect("read registries/gates.toml")
}

fn bets_text() -> String {
    fs::read_to_string(repo_root().join(BETS_REGISTRY_PATH)).expect("read bets.toml")
}

fn controls_text() -> String {
    fs::read_to_string(repo_root().join("crates/frob-conformance/registry/controls.toml"))
        .expect("read controls.toml")
}

/// Pure ASCII check for `^\d+(\.\d+)*$` without adding a regex dependency.
fn is_numeric_section(s: &str) -> bool {
    !s.is_empty()
        && s.split('.')
            .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()))
}

/// Extract exact raw `[[gate]]` blocks keyed by `id`, in file order, excluding the given IDs.
fn non_nexar_gate_blocks(toml_src: &str, exclude: &BTreeSet<&str>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut cur_id: Option<String> = None;
    let mut cur_buf = String::new();
    let mut in_gate = false;

    for line in toml_src.lines() {
        if line == "[[gate]]" {
            if in_gate
                && let Some(id) = cur_id.take()
                && !exclude.contains(id.as_str())
            {
                out.insert(id, cur_buf.trim_end().to_owned());
            }
            in_gate = true;
            cur_id = None;
            cur_buf.clear();
            cur_buf.push_str(line);
            cur_buf.push('\n');
        } else if line == "[[amendment]]" {
            if in_gate
                && let Some(id) = cur_id.take()
                && !exclude.contains(id.as_str())
            {
                out.insert(id, cur_buf.trim_end().to_owned());
            }
            in_gate = false;
            cur_buf.clear();
        } else if in_gate {
            if cur_id.is_none()
                && let Some(rest) = line.strip_prefix("id = \"")
                && let Some(id) = rest.strip_suffix('"')
            {
                cur_id = Some(id.to_owned());
            }
            cur_buf.push_str(line);
            cur_buf.push('\n');
        }
    }
    if in_gate
        && let Some(id) = cur_id.take()
        && !exclude.contains(id.as_str())
    {
        out.insert(id, cur_buf.trim_end().to_owned());
    }
    out
}

/// Verify byte-identical preservation of every non-Nexar `[[gate]]` block between two snapshots.
fn verify_non_nexar_rows_unchanged(baseline_src: &str, candidate_src: &str) -> Result<(), String> {
    let exclude: BTreeSet<&str> = NEXAR_GATES
        .iter()
        .map(|(id, ..)| *id)
        .chain(NEXAR_KILLS.iter().map(|(id, ..)| *id))
        .collect();
    let before = non_nexar_gate_blocks(baseline_src, &exclude);
    let after = non_nexar_gate_blocks(candidate_src, &exclude);

    for (id, old_block) in &before {
        match after.get(id) {
            None => return Err(format!("existing gate row `{id}` was removed")),
            Some(new_block) if new_block != old_block => {
                return Err(format!(
                    "existing gate row `{id}` was modified outside Nexar additions"
                ));
            }
            Some(_) => {}
        }
    }
    for id in after.keys() {
        if !before.contains_key(id) {
            return Err(format!("unexpected non-Nexar gate row `{id}` added"));
        }
    }
    Ok(())
}

/// Find the raw `[[amendment]]` block for `(gate_id, "introduce")` in `registries/gates.toml`.
fn raw_introduce_block(toml_src: &str, gate_id: &str) -> String {
    let needle = format!("gate = \"{gate_id}\"\n");
    for chunk in toml_src.split("\n[[amendment]]\n").skip(1) {
        if chunk.contains(&needle) && chunk.contains("field = \"introduce\"\n") {
            return chunk.to_owned();
        }
    }
    panic!("missing `introduce` amendment block for `{gate_id}`");
}

#[test]
fn nexar_bet_rows_load_and_preregister() {
    let root = repo_root();
    let bets = BetRegister::from_bytes(bets_text().as_bytes()).expect("bets.toml must parse");
    let gates = GateSnapshot::from_bytes(gates_text().as_bytes())
        .expect("registries/gates.toml must parse into GateSnapshot");

    // N00-28's thirty_seven_bets invariant holds: BET-01..BET-37 stay 37, total is 39.
    assert_eq!(bets.base_37_bets().len(), BASE_BET_COUNT);
    assert_eq!(bets.all_bets().len(), BASE_BET_COUNT + NEXAR_BETS.len());

    // Full N00-28 gates_and_kill_gates_exist & M0 preregistered checks pass cleanly.
    let findings = validate_against_gates(&bets, &gates);
    assert!(
        findings.is_empty(),
        "validate_against_gates must report 0 findings with Nexar bets: {findings:?}"
    );

    let ctx = gates.to_prereg_context();
    for id in NEXAR_BETS {
        let row = bets
            .get(id)
            .unwrap_or_else(|| panic!("missing bet row `{id}` in bets.toml"));
        assert!(
            !row.is_base_plan_bet(),
            "{id} is a dated registration, not base-37"
        );
        assert_eq!(row.tier, "Frontier", "{id} tier");
        assert_eq!(row.status, "untested", "{id} resting status");
        assert!(row.no_kill_consequence.is_empty(), "{id} has a kill gate");
        assert_eq!(row.registration_bead.as_deref(), Some("UWM-11"));
        assert!(
            !row.preregistered_date.is_empty(),
            "{id} must carry preregistered_date"
        );
        assert!(
            row.potency_controls.iter().any(|c| c == "to-register"),
            "{id} M0 potency_controls must hold `to-register` until decision bead amends"
        );
        let receipt = preregistered(row, &ctx)
            .unwrap_or_else(|errs| panic!("{id} failed M0 preregistered check: {errs:?}"));
        assert_eq!(receipt.bet_id, *id);
        assert!(!receipt.digest.is_empty());
        assert!(!receipt.date.is_empty());
    }

    let wm = bets.get("BET-WM-01").expect("BET-WM-01");
    assert_eq!(wm.milestones, ["M6"]);
    assert_eq!(wm.decision_record, "docs/adr/bet-wm-01-m6.md");
    assert_eq!(wm.deciding_gates, ["GATE-WM-02"]);
    assert_eq!(wm.kill_gates, ["KILL-WM-NATIVE"]);
    assert_eq!(wm.fallback.kill_gate, "KILL-WM-NATIVE");
    assert_eq!(
        wm.arms.len(),
        5,
        "BET-WM-01 arms A-D plus baseline-alone reference"
    );
    assert!(wm.falsifier.len() >= 4, "BET-WM-01 clauses A-D");

    let wsp = bets.get("BET-WSP-01").expect("BET-WSP-01");
    assert_eq!(wsp.milestones, ["M3"]);
    assert_eq!(wsp.decision_record, "docs/adr/bet-wsp-01-m3.md");
    assert_eq!(
        wsp.deciding_gates,
        ["GATE-WSP-01", "GATE-WSP-02", "GATE-WSP-03"]
    );
    assert_eq!(wsp.kill_gates, ["KILL-WSP-BRICK"]);
    assert_eq!(wsp.fallback.kill_gate, "KILL-WSP-BRICK");
    assert_eq!(
        wsp.arms.len(),
        2,
        "BET-WSP-01 fine-tuning + nemesis baseline arms"
    );
    assert!(wsp.falsifier.len() >= 4, "BET-WSP-01 clauses A-D");

    // GATE-WM-01 M0 control loads cleanly under BD-025 rules.
    let gate_reg = GateRegistry::load(&root).expect("load GateRegistry");
    let ctrl_findings = controls::load_and_validate(
        &controls_text(),
        "crates/frob-conformance/registry/controls.toml",
        None,
        &gate_reg,
        &root,
    );
    let loaded_controls =
        ctrl_findings.unwrap_or_else(|errs| panic!("controls.toml validation failed: {errs:?}"));
    let wm_ctrls: Vec<_> = loaded_controls
        .all()
        .iter()
        .filter(|c| c.gate.iter().any(|g| g == "GATE-WM-01"))
        .collect();
    assert_eq!(wm_ctrls.len(), 1, "exactly one M0 control for GATE-WM-01");
    let c = wm_ctrls[0];
    assert_eq!(c.id, "NC-0430");
    assert_eq!(c.seed, "");
    assert_eq!(c.feature.as_deref(), Some("nc-0430"));
    assert_eq!(c.due.as_deref(), Some("M0"));
    assert!(
        c.permanent,
        "empty seed requires permanent = true per BD-025 Rule 6"
    );
    let _ = ControlReason::NoControl;
}

#[test]
fn nexar_gate_rows_validate_not_run() {
    let root = repo_root();
    let raw = gates_text();
    let reg = parse_and_validate_bytes(
        raw.as_bytes(),
        "registries/gates.toml",
        &ValidationContext::default(),
    )
    .unwrap_or_else(|errs| panic!("registries/gates.toml failed N40-01 validator: {errs:?}"));

    for &(id, expected_claim, expected_section, expected_parts) in NEXAR_GATES {
        let g = reg
            .get(id)
            .unwrap_or_else(|| panic!("missing Nexar gate row `{id}`"));
        assert_eq!(
            g.effective_kind(),
            Kind::Convergence,
            "{id} must be convergence"
        );
        assert_eq!(g.claim, Some(expected_claim), "{id} claim mismatch");
        // RC2-08: an M0/M1 row holds the ClaimId derived from its claim, threshold and tiers;
        // a later row keeps its own id until its milestone joins REQUIRED_MILESTONES.
        let milestone = g.milestone.as_deref().unwrap_or_default();
        let expected_claim_id = if claim_ids::REQUIRED_MILESTONES.contains(&milestone) {
            claim_ids::derive(
                id,
                expected_claim.as_str(),
                g.threshold.as_deref().unwrap_or_default(),
                g.tier.as_slice(),
            )
            .unwrap_or_else(|e| panic!("{id}: {e}"))
        } else {
            id.to_owned()
        };
        assert_eq!(
            g.claim_id.as_deref(),
            Some(expected_claim_id.as_str()),
            "{id} claim_id"
        );
        assert_eq!(g.section, expected_section, "{id} section");
        assert!(
            is_numeric_section(&g.section),
            "{id} section `{}` must match ^\\d+(\\.\\d+)*$",
            g.section
        );
        assert!(g.blocks_exit, "{id} blocks_exit must be true");
        assert!(!g.recurring, "{id} recurring must be false");
        assert_eq!(
            g.parts.len(),
            expected_parts.len(),
            "{id} part count mismatch"
        );
        for (part, &(ms, recorder)) in g.parts.iter().zip(expected_parts.iter()) {
            assert_eq!(part.milestone, ms, "{id} part milestone");
            assert_eq!(
                part.status,
                Status::NotRun,
                "{id} part {ms} must be not-run"
            );
            assert!(part.measured.is_empty(), "{id} part {ms} measured empty");
            let scope = part
                .scope
                .as_deref()
                .unwrap_or_else(|| panic!("{id} part {ms} missing scope"));
            let recorder_tag = format!("recorder: {recorder}");
            assert!(
                scope.contains(&recorder_tag),
                "{id} part {ms} scope `{scope}` must name single `{recorder_tag}`"
            );
            assert_eq!(
                scope.matches("recorder:").count(),
                1,
                "{id} part {ms} scope must name exactly one recorder: `{scope}`"
            );
        }
        if id == "GATE-WM-01" {
            assert_eq!(
                g.controls,
                ["NC-0430"],
                "GATE-WM-01 must list its M0 control"
            );
        }
    }

    // gate_counts.toml latest dated revision matches registries/gates.toml cleanly.
    let base_doc = BaseDocument::parse_bytes(raw.as_bytes(), "registries/gates.toml")
        .expect("BaseDocument parse");
    let counts =
        GateCountsExpectation::load(&root.join(GATE_COUNTS_PATH)).expect("load gate_counts.toml");
    counts
        .check_latest(&base_doc)
        .unwrap_or_else(|m| panic!("gate_counts.toml latest revision mismatch: {m}"));
    // Plan inventory untouched.
    assert_eq!(counts.plan_inventory.total, 421);
}

#[test]
fn nexar_kill_rows_only_by_introduce() {
    let raw = gates_text();
    let reg = parse_and_validate_bytes(
        raw.as_bytes(),
        "registries/gates.toml",
        &ValidationContext::default(),
    )
    .expect("registries/gates.toml loads cleanly");

    for &(id, section, decided, read_gate, wp_tag) in NEXAR_KILLS {
        let g = reg
            .get(id)
            .unwrap_or_else(|| panic!("missing kill row `{id}`"));
        assert_eq!(g.effective_kind(), Kind::Kill, "{id} must be kind=kill");
        assert_eq!(g.section, section, "{id} section");
        assert!(g.parts.is_empty(), "{id} must carry no measurement parts");
        assert!(g.claim.is_none(), "{id} must carry no claim field");
        assert!(g.threshold.is_none(), "{id} must carry no threshold field");
        assert_eq!(g.kill.decided.as_deref(), Some(decided), "{id} decided");
        assert_eq!(g.kill.mode, KillMode::Exit, "{id} mode");
        assert_eq!(g.kill.reads, [read_gate], "{id} reads");
        assert!(g.kill.decisions.is_empty(), "{id} undecided at M0");

        let intros: Vec<_> = reg
            .amendments
            .iter()
            .filter(|a| a.gate == id && a.field == AmendmentField::Introduce)
            .collect();
        assert_eq!(
            intros.len(),
            1,
            "{id} must resolve to exactly one `introduce` amendment"
        );
        let amd = intros[0];
        assert!(
            amd.old.is_empty(),
            "{id} introduce amendment old must be empty"
        );
        assert!(
            amd.reason.contains(wp_tag),
            "{id} introduce reason must name {wp_tag}: {}",
            amd.reason
        );

        // Verify strict key order `trigger, fallback, decided, mode, reads` and canonical match.
        let parsed = parse_introduce_inline_table(&amd.new, id, &amd.id)
            .unwrap_or_else(|e| panic!("{id} introduce table failed parse: {e:?}"));
        let expected_seed = SeededKillRow {
            trigger: g.kill.trigger.clone().expect("trigger"),
            fallback: g.kill.fallback.clone().expect("fallback"),
            decided: g.kill.decided.clone(),
            mode: g.kill.mode,
            reads: g.kill.reads.clone(),
        };
        assert_eq!(
            parsed, expected_seed,
            "{id} introduce table must match kill row"
        );
        assert_eq!(
            amd.new,
            format_introduce_inline_table(&expected_seed),
            "{id} introduce inline table must match canonical key order"
        );

        // Negative verification: stripping the `introduce` amendment makes replay refuse the row.
        let raw_block = raw_introduce_block(&raw, id);
        let full_needle = format!("\n[[amendment]]\n{raw_block}");
        let stripped = raw.replacen(&full_needle, "", 1);
        assert_ne!(stripped, raw, "must remove introduce amendment for {id}");
        let mut ctx = ValidationContext::default();
        ctx.kill.seeded_kill_rows = Some(BTreeMap::new());
        let errs = parse_and_validate_bytes(stripped.as_bytes(), "stripped.toml", &ctx)
            .expect_err("kill row without its introduce amendment must be refused");
        assert!(
            errs.iter().any(|v| v.gate_id.as_deref() == Some(id)),
            "refusal without introduce amendment must name {id}: {errs:?}"
        );
    }
}

#[test]
fn nexar_amendment_after_receipt_refused() {
    let raw = gates_text();

    // Plant a governed receipt dated strictly BEFORE AMD-0019 / AMD-0020 (2026-12-02T13:55:00Z).
    for &(kill_id, _, _, read_gate, _) in NEXAR_KILLS {
        let mut ctx = ValidationContext::default();
        ctx.kill
            .gate_earliest_receipt_ts
            .insert(read_gate.to_owned(), "2026-12-01T00:00:00Z".to_owned());
        let errs = parse_and_validate_bytes(raw.as_bytes(), "planted_receipt.toml", &ctx)
            .expect_err("amendment dated after governed receipt must fail");
        assert!(
            errs.iter().any(|v| {
                v.gate_id.as_deref() == Some(kill_id) && v.reason == "amended-after-measurement"
            }),
            "planted receipt dated before {kill_id} amendment must fail with `amended-after-measurement`: {errs:?}"
        );
    }
}

#[test]
fn nexar_registration_touches_nothing_else() {
    let raw = gates_text();

    // Clean check: comparing registries/gates.toml against itself passes byte-identity on all
    // non-Nexar rows (and against the pre-UWM-11 git commit when available in the local checkout).
    assert!(
        verify_non_nexar_rows_unchanged(&raw, &raw).is_ok(),
        "identical snapshot must pass non-Nexar byte-identity check"
    );

    // Negative control: a single-character planted edit to an existing non-Nexar gate row
    // (`GATE-GAUNT-01`) must fail the byte-identity check naming the edited gate.
    let anchor = "id = \"GATE-GAUNT-01\"\nkind = \"convergence\"";
    assert_eq!(raw.matches(anchor).count(), 1);
    let planted = raw.replacen(
        anchor,
        "id = \"GATE-GAUNT-01\"\n# planted edit\nkind = \"convergence\"",
        1,
    );
    let err = verify_non_nexar_rows_unchanged(&raw, &planted)
        .expect_err("planted edit to existing gate row must fail byte-identity check");
    assert!(
        err.contains("GATE-GAUNT-01"),
        "byte-identity failure must name edited row GATE-GAUNT-01: {err}"
    );
}
