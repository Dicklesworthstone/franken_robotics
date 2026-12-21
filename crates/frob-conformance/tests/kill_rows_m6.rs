#![deny(unsafe_code)]

//! Conformance tests for kill rows `KILL-RUT`, `KILL-TACTILE`, and `KILL-TAXEL`
//! (plus Round-4 review notes `KILL-QDMAP` [slice S-08] and `KILL-GRAMIAN` [slice S-10])
//! entered by dated `introduce` amendments before funding (`N38a-37`, §0.7, §18.17, §20.7,
//! §17.19, §20.11, §38.5, §40.1, §40.4, §43.9, §45.7).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::pilots::{
    PILOTS_PATH, PilotTier, WorkspacePackages, fundable_bead_in, load_register,
};
use frob_conformance::reasons::{HarnessReason, workspace_root};
use frob_conformance::register::kill::{
    AmendmentField, KillMode, ScopeKind, SeededKillRow, parse_introduce_inline_table,
};
use frob_conformance::register::late::late_counts;
use frob_conformance::register::print::print_register_bytes;
use frob_conformance::register::validate::{Register, ValidationContext, parse_and_validate_bytes};
use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Fields, Value};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const M6_KILL_IDS: [&str; 3] = ["KILL-RUT", "KILL-TACTILE", "KILL-TAXEL"];
const ROUND4_KILL_IDS: [&str; 2] = ["KILL-QDMAP", "KILL-GRAMIAN"];
const ALL_INTRODUCED_HERE: [&str; 5] = [
    "KILL-RUT",
    "KILL-TACTILE",
    "KILL-TAXEL",
    "KILL-QDMAP",
    "KILL-GRAMIAN",
];

fn live_gates_text() -> String {
    fs::read_to_string(workspace_root().join("registries/gates.toml"))
        .expect("read live registries/gates.toml")
}

fn load_live_register() -> Register {
    let raw = live_gates_text();
    parse_and_validate_bytes(
        raw.as_bytes(),
        "registries/gates.toml",
        &ValidationContext::default(),
    )
    .expect("live registries/gates.toml must validate cleanly")
}

fn scratch_repo(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n38a-37")
        .join(format!("kill_rows_m6-{label}-{nanos}-{seq}"));
    fs::create_dir_all(dir.join("crates/frob-conformance/registry"))
        .expect("create scratch registry dir");
    fs::create_dir_all(dir.join("docs/pilots")).expect("create scratch docs/pilots");
    fs::create_dir_all(dir.join("docs/adr")).expect("create scratch docs/adr");
    fs::create_dir_all(dir.join("receipts/pilots")).expect("create scratch receipts/pilots");
    fs::create_dir_all(dir.join("registries")).expect("create scratch registries");
    dir
}

fn write_protocol(root: &Path, rel: &str, body: &str) -> String {
    let path = root.join(rel);
    fs::write(&path, body.as_bytes()).expect("write protocol");
    hash_blob(body.as_bytes()).to_hex()
}

fn commit_pilot_receipt(root: &Path, body: &str) -> String {
    let hash = hash_blob(body.as_bytes()).to_hex();
    let path = root.join(format!("receipts/pilots/{hash}.json"));
    fs::write(&path, body.as_bytes()).expect("write pilot receipt");
    format!("blake3:{hash}")
}

#[allow(clippy::too_many_arguments)]
fn pilot_record_toml(
    id: &str,
    mechanism: &str,
    tier: &str,
    bead: &str,
    wp: &str,
    milestone: &str,
    gated_beads: &[&str],
    proto_path: &str,
    proto_hash: &str,
    status: &str,
    kill_gate: &str,
    fallback_ships: &str,
    fallback_tier: &str,
    result_opt: Option<(&str, &str, &str)>,
) -> String {
    let gated = gated_beads
        .iter()
        .map(|b| format!("\"{b}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let fallback_line = if kill_gate == "to-register" {
        format!(
            "fallback = {{ ships = \"{fallback_ships}\", tier = \"{fallback_tier}\", kill_gate = \"to-register\", proposed_wording = \"trigger: falsifier holds; fallback: {fallback_ships}\" }}\n"
        )
    } else {
        format!(
            "fallback = {{ ships = \"{fallback_ships}\", tier = \"{fallback_tier}\", kill_gate = \"{kill_gate}\" }}\n"
        )
    };
    let mut out = format!(
        "\n[[pilot]]\nid = \"{id}\"\nmechanism = \"{mechanism}\"\ntier = \"{tier}\"\nowner = \"§18.17\"\nbead = \"{bead}\"\nwork_package = \"{wp}\"\nmilestone = \"{milestone}\"\ngated_beads = [{gated}]\nprotocol = {{ path = \"{proto_path}\", blake3 = \"{proto_hash}\", frozen = \"2026-11-24\", ledger_seq = \"10\" }}\nfalsifier = \"leak count above zero or added cost above 25%\"\nceiling = {{ statement = \"bounded paper-scale gain\", value = \"1.25x cost cap\", basis = \"N38a-37 known answers\" }}\n{fallback_line}cost = {{ cpu_core_h = \"1\", gpu_h = \"0\", wall_h = \"0.5\", envelope = \"default\" }}\ntool = {{ name = \"pilot-tool\", pin = \"v1\", site = \"host\" }}\nstatus = \"{status}\"\n"
    );
    if let Some((verdict, receipt, date)) = result_opt {
        out.push_str(&format!(
            "\n[[pilot.result]]\ndate = \"{date}\"\nledger_seq = \"11\"\nprotocol_blake3 = \"{proto_hash}\"\nsite = \"referee\"\nenvironment = \"cpu-ref\"\ncommands = [\"pilot-tool run\"]\nvalues = [{{ name = \"leak_count\", observed = \"0\", expected = \"0\", kind = \"count\" }}]\nverdict = \"{verdict}\"\nlimits = [\"paper scale\"]\nreceipt = \"{receipt}\"\nsynthetic = true\n"
        ));
    }
    out
}

/// Replace the `[[gate]]` block for `gate_id` in `raw` with `replacement`.
fn replace_gate_block(raw: &str, gate_id: &str, replacement: &str) -> String {
    let needle = format!("[[gate]]\nid = \"{gate_id}\"");
    let start = raw
        .find(&needle)
        .unwrap_or_else(|| panic!("gate block {gate_id} not found"));
    let rest = &raw[start + needle.len()..];
    let next_gate = rest.find("\n[[gate]]\n");
    let next_amd = rest.find("\n[[amendment]]\n");
    let rel_end = match (next_gate, next_amd) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => rest.len(),
    };
    let end = start + needle.len() + rel_end;
    let mut out = String::with_capacity(raw.len() + replacement.len());
    out.push_str(&raw[..start]);
    out.push_str(replacement.trim_end());
    out.push_str(&raw[end..]);
    out
}

/// Remove the `[[amendment]]` block for `amd_id` in `raw`.
fn remove_amendment_block(raw: &str, amd_id: &str) -> String {
    let needle = format!("[[amendment]]\nid = \"{amd_id}\"");
    let start = raw
        .find(&needle)
        .unwrap_or_else(|| panic!("amendment block {amd_id} not found"));
    let rest = &raw[start + needle.len()..];
    let rel_end = rest.find("\n[[amendment]]\n").unwrap_or(rest.len());
    let end = start + needle.len() + rel_end;
    let mut out = String::with_capacity(raw.len());
    out.push_str(raw[..start].trim_end());
    out.push('\n');
    out.push_str(&raw[end..]);
    out
}

/// Build a `seeded_kill_rows` map containing every kill row EXCEPT `excluded_ids`
/// (reversing any post-seed `trigger`/`fallback`/`decided`/`reads` amendments so every
/// existing kill row replays from its original pre-amendment seed).
fn seeded_map_excluding(reg: &Register, excluded_ids: &[&str]) -> BTreeMap<String, SeededKillRow> {
    let excluded: BTreeSet<&str> = excluded_ids.iter().copied().collect();
    let mut map = BTreeMap::new();
    for g in &reg.gates {
        if g.is_kill() && !excluded.contains(g.id.as_str()) {
            let mut seed = SeededKillRow {
                trigger: g.kill.trigger.clone().unwrap_or_default(),
                fallback: g.kill.fallback.clone().unwrap_or_default(),
                decided: g.kill.decided.clone(),
                mode: g.kill.mode,
                reads: g.kill.reads.clone(),
            };
            for amd in reg.amendments.iter().rev() {
                if amd.gate != g.id {
                    continue;
                }
                match amd.field {
                    AmendmentField::Trigger => seed.trigger = amd.old.clone(),
                    AmendmentField::Fallback => seed.fallback = amd.old.clone(),
                    AmendmentField::Decided => seed.decided = Some(amd.old.clone()),
                    AmendmentField::Reads => {
                        seed.reads = reads_list(&amd.old)
                            .expect("a reads amendment's `old` is a TOML string array");
                    }
                    AmendmentField::Introduce
                    | AmendmentField::Threshold
                    | AmendmentField::Claim => {}
                }
            }
            map.insert(g.id.clone(), seed);
        }
    }
    map
}

/// The `reads` list on one side of a `reads` amendment: a TOML string array such as
/// `[]` or `["PILOT-SINEW-01"]`, parsed the way the register's replay parses it.
fn reads_list(raw: &str) -> Option<Vec<String>> {
    let doc = format!("reads = {raw}\n");
    let mut top = Fields::new(toml::parse(doc.as_bytes()).ok()?, "amendment.reads");
    let items = top.require_array("reads").ok()?;
    top.finish().ok()?;
    items
        .into_iter()
        .map(|item| match item.value {
            Value::Str(s) => Some(s),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 1. three_rows_present_and_valid (plus Round-4 KILL-QDMAP & KILL-GRAMIAN)
// ---------------------------------------------------------------------------

#[test]
fn three_rows_present_and_valid() {
    let reg = load_live_register();

    let rut = reg.get("KILL-RUT").expect("KILL-RUT must exist");
    assert!(rut.is_kill());
    assert_eq!(rut.section, "18.17");
    assert_eq!(rut.consumers, vec!["18.10", "45.7"]);
    assert_eq!(rut.kill.decided.as_deref(), Some("M6"));
    assert_eq!(rut.kill.mode, KillMode::Exit);
    assert_eq!(rut.kill.reads, vec!["GATE-TRAC-08"]);
    assert_eq!(rut.kill.scope_kind, Some(ScopeKind::Backend));
    assert!(rut.kill.decisions.is_empty());
    assert!(
        rut.kill
            .trigger
            .as_deref()
            .is_some_and(|t| t.contains("256 KiB") && t.contains("1.25"))
    );
    assert!(
        rut.kill
            .fallback
            .as_deref()
            .is_some_and(|f| f.contains("persistent deformation off"))
    );

    let tactile = reg.get("KILL-TACTILE").expect("KILL-TACTILE must exist");
    assert!(tactile.is_kill());
    assert_eq!(tactile.section, "18.17");
    assert_eq!(tactile.consumers, vec!["20.5", "45.7"]);
    assert_eq!(tactile.kill.decided.as_deref(), Some("M6"));
    assert_eq!(tactile.kill.mode, KillMode::Exit);
    assert!(tactile.kill.reads.is_empty());
    assert_eq!(tactile.kill.scope_kind, Some(ScopeKind::Resolution));
    assert!(tactile.kill.decisions.is_empty());
    assert!(
        tactile
            .kill
            .trigger
            .as_deref()
            .is_some_and(|t| t.contains("32 contacts") && t.contains("21"))
    );
    assert!(
        tactile
            .kill
            .fallback
            .as_deref()
            .is_some_and(|f| f.contains("one patch per pad"))
    );

    let taxel = reg.get("KILL-TAXEL").expect("KILL-TAXEL must exist");
    assert!(taxel.is_kill());
    assert_eq!(taxel.section, "20.7");
    assert_eq!(taxel.consumers, vec!["20.5", "45.7"]);
    assert_eq!(taxel.kill.decided.as_deref(), Some("M6"));
    assert_eq!(taxel.kill.mode, KillMode::Exit);
    assert!(taxel.kill.reads.is_empty());
    assert_eq!(taxel.kill.scope_kind, None);
    assert!(taxel.kill.decisions.is_empty());
    assert!(
        taxel
            .kill
            .trigger
            .as_deref()
            .is_some_and(|t| t.contains("25%"))
    );
    assert!(
        taxel
            .kill
            .fallback
            .as_deref()
            .is_some_and(|f| f.contains("contact mask per taxel"))
    );

    // Round-4 review notes (slice S-08 KILL-QDMAP, slice S-10 KILL-GRAMIAN):
    let qdmap = reg.get("KILL-QDMAP").expect("KILL-QDMAP must exist");
    assert!(qdmap.is_kill());
    assert_eq!(qdmap.section, "17.19");
    assert_eq!(qdmap.kill.decided.as_deref(), Some("M4"));
    assert_eq!(qdmap.kill.mode, KillMode::Exit);
    assert_eq!(qdmap.kill.reads, vec!["GATE-PHYLUM-08"]);
    assert_eq!(qdmap.kill.scope_kind, None);
    assert!(qdmap.kill.decisions.is_empty());

    let gramian = reg.get("KILL-GRAMIAN").expect("KILL-GRAMIAN must exist");
    assert!(gramian.is_kill());
    assert_eq!(gramian.section, "20.11");
    assert_eq!(gramian.kill.decided.as_deref(), Some("M4"));
    assert_eq!(gramian.kill.mode, KillMode::Exit);
    assert!(gramian.kill.reads.is_empty());
    assert_eq!(gramian.kill.scope_kind, None);
    assert!(gramian.kill.decisions.is_empty());

    // None of the five rows carries any measurement field.
    for id in ALL_INTRODUCED_HERE {
        let row = reg.get(id).expect("row present");
        assert!(row.claim.is_none(), "{id} must have no claim");
        assert!(row.claim_id.is_none(), "{id} must have no claim_id");
        assert!(row.threshold.is_none(), "{id} must have no threshold");
        assert!(row.tier.is_empty(), "{id} must have no tier");
        assert!(row.controls.is_empty(), "{id} must have no controls");
        assert!(row.parts.is_empty(), "{id} must have no parts");
    }

    // Seeded count (N40-10) stays unchanged while introduced count accounts for these rows.
    let counts = late_counts(&reg);
    assert_eq!(counts.seeded_kill_total, 144);
    assert!(
        counts.introduced >= 21,
        "expected >= 21 introduced kills, got {}",
        counts.introduced
    );

    // Printed register contains all five rows.
    let printed = print_register_bytes(live_gates_text().as_bytes()).expect("print register");
    for id in ALL_INTRODUCED_HERE {
        assert!(
            printed.contains(&format!("| {id} |")),
            "printed REGISTER.md must list {id}"
        );
    }
}

// ---------------------------------------------------------------------------
// 2. kill_row_no_measurement_fields
// ---------------------------------------------------------------------------

#[test]
fn kill_row_no_measurement_fields() {
    let raw = live_gates_text();

    // Planted `claim` on KILL-RUT (the withdrawn draft's field) must fail naming `claim`.
    let with_claim = replace_gate_block(
        &raw,
        "KILL-RUT",
        r#"[[gate]]
id = "KILL-RUT"
kind = "kill"
section = "18.17"
consumers = ["18.10", "45.7"]
claim = "persistent ruts are kept"
trigger = "the pilot's falsifier holds (N18b-16: leak count above zero, or a marked world's digest differs from its solo run, or a planted leak goes undetected); or the pilot's funding flags stand (memory above 256 KiB per world on its fixture, or the paired lower bound of its step-cost ratio above 1.25); or at batch scale any leak in 10^3 resets on a backend the epic claims; or the rut buffers break the fixed launch shape or the determinism class of a batch; or the paired lower bound of the step-cost ratio with ruts on against ruts off exceeds 1.25 on the reference tracked workload"
fallback = "persistent deformation off: terrain resets each episode and sinkage is computed per step from the soil law with no memory"
decided = "M6"
mode = "exit"
reads = ["GATE-TRAC-08"]
scope_kind = "backend"
decision = { outcome = "", adr = "", date = "", session = "", receipts = [] }"#,
    );
    let err_claim = parse_and_validate_bytes(
        with_claim.as_bytes(),
        "scratch:rut_claim.toml",
        &ValidationContext::default(),
    )
    .expect_err("KILL-RUT carrying `claim` must fail load");
    assert!(
        err_claim.iter().any(|v| {
            v.gate_id.as_deref() == Some("KILL-RUT")
                && (v.field.as_deref() == Some("claim") || v.message.contains("claim"))
        }),
        "expected error naming `claim` on KILL-RUT, got {err_claim:?}"
    );

    // Planted `controls` on KILL-RUT must fail naming `controls`.
    let with_controls = replace_gate_block(
        &raw,
        "KILL-RUT",
        r#"[[gate]]
id = "KILL-RUT"
kind = "kill"
section = "18.17"
consumers = ["18.10", "45.7"]
controls = ["NC-0001"]
trigger = "the pilot's falsifier holds (N18b-16: leak count above zero, or a marked world's digest differs from its solo run, or a planted leak goes undetected); or the pilot's funding flags stand (memory above 256 KiB per world on its fixture, or the paired lower bound of its step-cost ratio above 1.25); or at batch scale any leak in 10^3 resets on a backend the epic claims; or the rut buffers break the fixed launch shape or the determinism class of a batch; or the paired lower bound of the step-cost ratio with ruts on against ruts off exceeds 1.25 on the reference tracked workload"
fallback = "persistent deformation off: terrain resets each episode and sinkage is computed per step from the soil law with no memory"
decided = "M6"
mode = "exit"
reads = ["GATE-TRAC-08"]
scope_kind = "backend"
decision = { outcome = "", adr = "", date = "", session = "", receipts = [] }"#,
    );
    let err_controls = parse_and_validate_bytes(
        with_controls.as_bytes(),
        "scratch:rut_controls.toml",
        &ValidationContext::default(),
    )
    .expect_err("KILL-RUT carrying `controls` must fail load");
    assert!(
        err_controls.iter().any(|v| {
            v.gate_id.as_deref() == Some("KILL-RUT")
                && (v.field.as_deref() == Some("controls") || v.message.contains("controls"))
        }),
        "expected error naming `controls` on KILL-RUT, got {err_controls:?}"
    );
}

// ---------------------------------------------------------------------------
// 3. fallback_is_lower_tier
// ---------------------------------------------------------------------------

const fn tier_rank(tier: PilotTier) -> u8 {
    match tier {
        PilotTier::S => 0,
        PilotTier::F => 1,
        PilotTier::M => 2,
    }
}

#[test]
fn fallback_is_lower_tier() {
    let reg = load_live_register();

    let expected: [(&str, PilotTier, PilotTier, &str); 5] = [
        (
            "KILL-RUT",
            PilotTier::M,
            PilotTier::S,
            "sinkage is computed per step from the soil law with no memory",
        ),
        (
            "KILL-TACTILE",
            PilotTier::M,
            PilotTier::S,
            "one patch per pad",
        ),
        (
            "KILL-TAXEL",
            PilotTier::F,
            PilotTier::S,
            "contact mask per taxel",
        ),
        (
            "KILL-QDMAP",
            PilotTier::F,
            PilotTier::S,
            "reporting and archive surfaces",
        ),
        (
            "KILL-GRAMIAN",
            PilotTier::F,
            PilotTier::S,
            "Gramian remains a report",
        ),
    ];

    for (id, mech_tier, fb_tier, needle) in expected {
        let row = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        let fb = row.kill.fallback.as_deref().unwrap_or("");
        assert!(
            fb.contains(needle),
            "{id} fallback must name Solid lower-tier mechanism `{needle}`, got `{fb}`"
        );
        assert!(
            tier_rank(fb_tier) < tier_rank(mech_tier),
            "{id} fallback tier {fb_tier:?} must be strictly lower than mechanism tier {mech_tier:?}"
        );
    }

    // Negative control: a Frontier pilot whose fallback declares a Moonshot tier (higher than
    // the mechanism) must be rejected by the pilot register loader.
    let root = scratch_repo("fallback_higher_tier");
    let ph = write_protocol(
        &root,
        "docs/pilots/PILOT-BAD-FB.md",
        "# bad fallback tier\n",
    );
    let doc = format!(
        "schema = \"frob.gauntlet.pilot/1\"\n{}",
        pilot_record_toml(
            "PILOT-TRAC-99",
            "tactile-arrays",
            "F",
            "N20a-18",
            "WP-30",
            "M6",
            &["N20a-19"],
            "docs/pilots/PILOT-BAD-FB.md",
            &ph,
            "registered",
            "KILL-TAXEL",
            "moonshot tactile fallback",
            "M",
            None,
        )
    );
    fs::write(root.join(PILOTS_PATH), doc.as_bytes()).expect("write pilots.toml");
    let err = load_register(&root)
        .expect_err("pilot with higher-tier (M) fallback for Frontier (F) mechanism must fail");
    assert!(
        !err.detail.is_empty(),
        "expected tier-ordering failure detail, got {err:?}"
    );
}

// ---------------------------------------------------------------------------
// 4. introduce_replays
// ---------------------------------------------------------------------------

#[test]
fn introduce_replays() {
    let raw = live_gates_text();
    let reg = load_live_register();

    let expected_amds = [
        ("AMD-0021", "KILL-RUT"),
        ("AMD-0022", "KILL-TACTILE"),
        ("AMD-0023", "KILL-TAXEL"),
        ("AMD-0024", "KILL-QDMAP"),
        ("AMD-0025", "KILL-GRAMIAN"),
    ];

    for (amd_id, gate_id) in expected_amds {
        let amds: Vec<_> = reg
            .amendments
            .iter()
            .filter(|a| a.gate == gate_id && a.field == AmendmentField::Introduce)
            .collect();
        assert_eq!(
            amds.len(),
            1,
            "{gate_id} must have exactly one `introduce` amendment"
        );
        let amd = amds[0];
        assert_eq!(amd.id, amd_id);
        assert!(amd.old.is_empty(), "{amd_id} `old` must be empty");

        // Verify exact key order trigger, fallback, decided, mode, reads and byte-for-byte replay.
        let seeded = parse_introduce_inline_table(&amd.new, gate_id, amd_id)
            .expect("introduce inline table must parse with exact key order");
        let row = reg.get(gate_id).expect("row present");
        assert_eq!(row.kill.trigger.as_deref(), Some(seeded.trigger.as_str()));
        assert_eq!(row.kill.fallback.as_deref(), Some(seeded.fallback.as_str()));
        assert_eq!(row.kill.decided, seeded.decided);
        assert_eq!(row.kill.mode, seeded.mode);
        assert_eq!(row.kill.reads, seeded.reads);
    }

    // Full replay check with all OTHER kill rows seeded and these five unseeded (so they MUST
    // replay strictly from AMD-0021..AMD-0025).
    let mut ctx = ValidationContext::default();
    ctx.kill.seeded_kill_rows = Some(seeded_map_excluding(&reg, &ALL_INTRODUCED_HERE));
    parse_and_validate_bytes(raw.as_bytes(), "live:replay.toml", &ctx)
        .expect("live register must replay all 5 introduced kill rows cleanly");

    // Negative control 1: removing AMD-0021 fails with `changed-without-amendment`.
    let no_amd21 = remove_amendment_block(&raw, "AMD-0021");
    let errs_no_amd = parse_and_validate_bytes(no_amd21.as_bytes(), "scratch:no_amd21.toml", &ctx)
        .expect_err("KILL-RUT without introduce amendment must fail");
    assert!(
        errs_no_amd.iter().any(|v| {
            v.gate_id.as_deref() == Some("KILL-RUT") && v.reason == "changed-without-amendment"
        }),
        "expected changed-without-amendment for KILL-RUT, got {errs_no_amd:?}"
    );

    // Negative control 2: editing KILL-TAXEL trigger without an amendment fails with `changed-without-amendment`.
    let edited_taxel = raw.replacen(
        "exceeds 25% of the contact-and-sensing stage on the registered task (N20a-19)",
        "exceeds 30% of the contact-and-sensing stage on the registered task (N20a-19)",
        1,
    );
    let errs_edited =
        parse_and_validate_bytes(edited_taxel.as_bytes(), "scratch:edited_taxel.toml", &ctx)
            .expect_err("unamended edit to KILL-TAXEL must fail");
    assert!(
        errs_edited.iter().any(|v| {
            v.gate_id.as_deref() == Some("KILL-TAXEL") && v.reason == "changed-without-amendment"
        }),
        "expected changed-without-amendment for edited KILL-TAXEL, got {errs_edited:?}"
    );
}

// ---------------------------------------------------------------------------
// 5. introduce_amendment_precedes_receipts
// ---------------------------------------------------------------------------

#[test]
fn introduce_amendment_precedes_receipts() {
    let raw = live_gates_text();

    // 1. Scratch M6 receipt of N38a-29's leak run (GATE-TRAC-08's M6 part) dated BEFORE AMD-0021
    //    (2026-12-03T12:00:00Z) must be REFUSED with `amended-after-measurement` on KILL-RUT.
    let m6_block = r#"[[gate]]
id = "GATE-TRAC-08"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-TRAC-08"
section = "18.17"
threshold = "Soil, track and tyre: law evaluations match the closed forms within 10⁻⁶ in `f64`; simulated plate sinkage and drawbar pull within 2% of them; rut leak zero over 10³ resets."
milestone = "M4"
tier = ["unassigned"]
controls = []

[[gate.part]]
milestone = "M4"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate.part]]
milestone = "M6"
scope = "batch-scale rut leak (N38a-29)"
status = "pass"
measured = "rut leak 0 over 1000 resets"
evidence = ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"]
recorded = { date = "2026-12-01", session = "N38a-29", implemented_by = "N38a-29" }"#;
    let with_early_m6 = replace_gate_block(&raw, "GATE-TRAC-08", m6_block);
    let errs_m6 = parse_and_validate_bytes(
        with_early_m6.as_bytes(),
        "scratch:early_m6_receipt.toml",
        &ValidationContext::default(),
    )
    .expect_err("GATE-TRAC-08 M6 receipt dated before AMD-0021 must fail");
    assert!(
        errs_m6.iter().any(|v| {
            v.gate_id.as_deref() == Some("KILL-RUT") && v.reason == "amended-after-measurement"
        }),
        "expected amended-after-measurement on KILL-RUT for pre-amendment M6 receipt, got {errs_m6:?}"
    );

    // 2. Positive control A: a scratch M4 receipt of GATE-TRAC-08's soil-law part dated BEFORE
    //    AMD-0021 is governed by KILL-SOIL (M4), NOT compared against KILL-RUT (decided M6).
    let m4_block = r#"[[gate]]
id = "GATE-TRAC-08"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-TRAC-08"
section = "18.17"
threshold = "Soil, track and tyre: law evaluations match the closed forms within 10⁻⁶ in `f64`; simulated plate sinkage and drawbar pull within 2% of them; rut leak zero over 10³ resets."
milestone = "M4"
tier = ["unassigned"]
controls = []

[[gate.part]]
milestone = "M4"
scope = "soil law evaluation (M4)"
status = "pass"
measured = "closed-form max err 3e-7 in f64; plate sinkage err 0.8%"
evidence = ["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"]
recorded = { date = "2026-12-01", session = "N18b-15", implemented_by = "N18b-15" }"#;
    let with_early_m4 = replace_gate_block(&raw, "GATE-TRAC-08", m4_block);
    let m4_res = parse_and_validate_bytes(
        with_early_m4.as_bytes(),
        "scratch:early_m4_soil_receipt.toml",
        &ValidationContext::default(),
    );
    if let Err(ref errs) = m4_res {
        assert!(
            !errs.iter().any(|v| {
                v.gate_id.as_deref() == Some("KILL-RUT") && v.reason == "amended-after-measurement"
            }),
            "GATE-TRAC-08 M4 soil-law receipt must NOT trigger amended-after-measurement on KILL-RUT: {errs:?}"
        );
    }

    // 3. Positive control B: a scratch M4 receipt of the rut pilot N18b-16 older than AMD-0021
    //    is admitted because KILL-RUT reads the pilot only through its frozen decision rule.
    let mut pilot_ctx = ValidationContext::default();
    pilot_ctx.kill.gate_earliest_receipt_ts.insert(
        "PILOT-TRAC-RUT".to_owned(),
        "2026-11-25T10:00:00Z".to_owned(),
    );
    parse_and_validate_bytes(raw.as_bytes(), "scratch:older_rut_pilot.toml", &pilot_ctx)
        .expect("older rut pilot receipt must be admitted for KILL-RUT");

    // 4. Regression guard (single-reader cross-milestone RC-10): KILL-D1 (decided M2) reads
    //    GATE-SPARK-01 (whose only part is M0, claimed by no other kill gate). An M0 receipt on
    //    GATE-SPARK-01 dated before a KILL-D1 amendment MUST still fail `amended-after-measurement`.
    let spark_block = r#"[[gate]]
id = "GATE-SPARK-01"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-SPARK-01"
section = "40.2"
threshold = "Determinism class D0/D1 check"
milestone = "M0"
tier = ["G5:host"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M0"
status = "pass"
measured = "D1 digest parity exact"
evidence = ["cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"]
recorded = { date = "2026-12-01", session = "N00-01", implemented_by = "N00-01" }"#;
    let d1_row = load_live_register();
    let d1_trigger = d1_row
        .get("KILL-D1")
        .and_then(|g| g.kill.trigger.clone())
        .expect("KILL-D1 trigger");
    let with_spark_rcpt = replace_gate_block(&raw, "GATE-SPARK-01", spark_block);
    let with_late_d1_amd = format!(
        "{with_spark_rcpt}\n\n[[amendment]]\nid = \"AMD-9999\"\ngate = \"KILL-D1\"\nfield = \"trigger\"\nold = {old:?}\nnew = {old:?}\nreason = \"late post-receipt test amendment\"\ndate = \"2026-12-05T12:00:00Z\"\ncommit = \"deadbeef\"\n",
        old = d1_trigger
    );
    let errs_d1 = parse_and_validate_bytes(
        with_late_d1_amd.as_bytes(),
        "scratch:late_d1_amendment.toml",
        &ValidationContext::default(),
    )
    .expect_err("cross-milestone single-reader KILL-D1 amendment after M0 receipt must fail");
    assert!(
        errs_d1.iter().any(|v| {
            v.gate_id.as_deref() == Some("KILL-D1") && v.reason == "amended-after-measurement"
        }),
        "expected amended-after-measurement on KILL-D1 for M0 GATE-SPARK-01 receipt, got {errs_d1:?}"
    );
}

// ---------------------------------------------------------------------------
// 6. pilot_records_name_gate
// ---------------------------------------------------------------------------

#[test]
fn pilot_records_name_gate() {
    // Live pilot register must not hold any `to-register` record for these mechanisms.
    let live_pilots = load_register(&workspace_root()).expect("load live pilots.toml");
    let covered_beads: BTreeSet<&str> = [
        "N18b-16", "N18b-17", "N38a-29", "N18b-35", "N38a-31", "N20a-18", "N20a-19", "N17b-16",
        "BD-342", "N20a-35", "N20a-36",
    ]
    .into_iter()
    .collect();
    for rec in &live_pilots.pilots {
        let touches_covered = covered_beads.contains(rec.bead.as_str())
            || rec
                .gated_beads
                .iter()
                .any(|b| covered_beads.contains(b.as_str()));
        if touches_covered {
            assert_ne!(
                rec.fallback.kill_gate, "to-register",
                "pilot record {} must not remain `to-register` after N38a-37",
                rec.id
            );
        }
    }

    // Scratch test: N20a-18 record with `KILL-TAXEL` + `falsifier-rejected` makes N20a-19 Fundable;
    // the same record with `to-register` makes N20a-19 Blocked{kill-gate-to-register}.
    let live_gates = GateRegistry::load(&workspace_root()).expect("load live GateRegistry");
    let ws = WorkspacePackages::default();

    let root = scratch_repo("pilot_records_name_gate");
    let ph_taxel = write_protocol(&root, "docs/pilots/PILOT-TAXEL-01.md", "# taxel pilot\n");
    let rc_taxel = commit_pilot_receipt(&root, "{\"pilot\":\"PILOT-TAXEL-01\",\"cost\":0.14}\n");

    let to_reg_doc = format!(
        "schema = \"frob.gauntlet.pilot/1\"\n{}",
        pilot_record_toml(
            "PILOT-TAXEL-01",
            "tactile-arrays",
            "F",
            "N20a-18",
            "WP-30",
            "M6",
            &["N20a-19"],
            "docs/pilots/PILOT-TAXEL-01.md",
            &ph_taxel,
            "falsifier-rejected",
            "to-register",
            "mask-only model: contact mask per taxel",
            "S",
            Some(("falsifier-rejected", &rc_taxel, "2026-12-03")),
        )
    );
    fs::write(root.join(PILOTS_PATH), to_reg_doc.as_bytes()).expect("write to-register pilots");
    let reg_toreg = load_register(&root).expect("load scratch pilots (to-register)");
    let f_toreg = fundable_bead_in(
        &reg_toreg,
        "N20a-19",
        None,
        Some(&live_gates),
        Some(&root),
        None,
        &ws,
    );
    assert!(!f_toreg.fundable, "to-register must block N20a-19");
    assert_eq!(
        f_toreg.reason,
        Some(HarnessReason::KillGateToRegister),
        "expected KillGateToRegister, got {f_toreg:?}"
    );

    let named_doc = format!(
        "schema = \"frob.gauntlet.pilot/1\"\n{}",
        pilot_record_toml(
            "PILOT-TAXEL-01",
            "tactile-arrays",
            "F",
            "N20a-18",
            "WP-30",
            "M6",
            &["N20a-19"],
            "docs/pilots/PILOT-TAXEL-01.md",
            &ph_taxel,
            "falsifier-rejected",
            "KILL-TAXEL",
            "mask-only model: contact mask per taxel",
            "S",
            Some(("falsifier-rejected", &rc_taxel, "2026-12-03")),
        )
    );
    fs::write(root.join(PILOTS_PATH), named_doc.as_bytes()).expect("write named pilots");
    let reg_named = load_register(&root).expect("load scratch pilots (KILL-TAXEL)");
    let f_named = fundable_bead_in(
        &reg_named,
        "N20a-19",
        None,
        Some(&live_gates),
        Some(&root),
        None,
        &ws,
    );
    assert!(
        f_named.fundable,
        "KILL-TAXEL + falsifier-rejected must make N20a-19 Fundable, got {f_named:?}"
    );

    // Round-4 checks: KILL-QDMAP funds BD-342 and KILL-GRAMIAN funds N20a-36 once their pilots pass.
    let ph_qd = write_protocol(&root, "docs/pilots/PILOT-QDMAP-01.md", "# qdmap pilot\n");
    let rc_qd = commit_pilot_receipt(&root, "{\"pilot\":\"PILOT-QDMAP-01\",\"ratio\":0.41}\n");
    let ph_gr = write_protocol(
        &root,
        "docs/pilots/PILOT-GRAMIAN-01.md",
        "# gramian pilot\n",
    );
    let rc_gr = commit_pilot_receipt(&root, "{\"pilot\":\"PILOT-GRAMIAN-01\",\"share\":0.32}\n");
    let r4_doc = format!(
        "schema = \"frob.gauntlet.pilot/1\"\n{}{}",
        pilot_record_toml(
            "PILOT-QDMAP-01",
            "quality-diversity-maps",
            "F",
            "N17b-16",
            "WP-62",
            "M4",
            &["BD-342"],
            "docs/pilots/PILOT-QDMAP-01.md",
            &ph_qd,
            "falsifier-rejected",
            "KILL-QDMAP",
            "maps as reporting and archive surfaces",
            "S",
            Some(("falsifier-rejected", &rc_qd, "2026-12-03")),
        ),
        pilot_record_toml(
            "PILOT-GRAMIAN-01",
            "gramian-sensor-placement",
            "F",
            "N20a-35",
            "WP-49",
            "M4",
            &["N20a-36"],
            "docs/pilots/PILOT-GRAMIAN-01.md",
            &ph_gr,
            "falsifier-rejected",
            "KILL-GRAMIAN",
            "Gramian remains a report",
            "S",
            Some(("falsifier-rejected", &rc_gr, "2026-12-03")),
        ),
    );
    fs::write(root.join(PILOTS_PATH), r4_doc.as_bytes()).expect("write round-4 scratch pilots");
    let reg_r4 = load_register(&root).expect("load round-4 scratch pilots");
    let f_bd342 = fundable_bead_in(
        &reg_r4,
        "BD-342",
        None,
        Some(&live_gates),
        Some(&root),
        None,
        &ws,
    );
    assert!(
        f_bd342.fundable,
        "KILL-QDMAP + falsifier-rejected must fund BD-342, got {f_bd342:?}"
    );
    let f_n20a36 = fundable_bead_in(
        &reg_r4,
        "N20a-36",
        None,
        Some(&live_gates),
        Some(&root),
        None,
        &ws,
    );
    assert!(
        f_n20a36.fundable,
        "KILL-GRAMIAN + falsifier-rejected must fund N20a-36, got {f_n20a36:?}"
    );
}

// ---------------------------------------------------------------------------
// 7. rut_field_fundable_at_m4
// ---------------------------------------------------------------------------

#[test]
fn rut_field_fundable_at_m4() {
    let root = scratch_repo("rut_field_fundable_at_m4");
    let ph = write_protocol(&root, "docs/pilots/PILOT-RUT-01.md", "# rut leak fixture\n");
    let rc = commit_pilot_receipt(&root, "{\"pilot\":\"PILOT-RUT-01\",\"leaks\":0}\n");
    let ws = WorkspacePackages::default();

    let rut_doc = format!(
        "schema = \"frob.gauntlet.pilot/1\"\n{}",
        pilot_record_toml(
            "PILOT-RUT-01",
            "persistent-ruts",
            "M",
            "N18b-16",
            "WP-30",
            "M4",
            &["N18b-17", "N38a-29"],
            "docs/pilots/PILOT-RUT-01.md",
            &ph,
            "falsifier-rejected",
            "KILL-RUT",
            "persistent deformation off: terrain resets each episode",
            "S",
            Some(("falsifier-rejected", &rc, "2026-12-03")),
        )
    );
    fs::write(root.join(PILOTS_PATH), rut_doc.as_bytes()).expect("write rut pilots.toml");
    let reg = load_register(&root).expect("load rut pilots");

    // With live registries/gates.toml (holding KILL-RUT), N18b-17 is Fundable at M4.
    let live_gates = GateRegistry::load(&workspace_root()).expect("load live GateRegistry");
    let with_row = fundable_bead_in(
        &reg,
        "N18b-17",
        None,
        Some(&live_gates),
        Some(&root),
        None,
        &ws,
    );
    assert!(
        with_row.fundable,
        "N18b-17 must be Fundable at M4 when KILL-RUT is registered and N18b-16 passes, got {with_row:?}"
    );

    // Without KILL-RUT in gates.toml, N18b-17 is Blocked with `kill-gate-to-register`.
    let without_rut = live_gates_text();
    let stripped = replace_gate_block(&without_rut, "KILL-RUT", "");
    fs::write(root.join("registries/gates.toml"), stripped.as_bytes())
        .expect("write gates.toml without KILL-RUT");
    let gates_no_rut = GateRegistry::load(&root).expect("load GateRegistry without KILL-RUT");
    let without_row = fundable_bead_in(
        &reg,
        "N18b-17",
        None,
        Some(&gates_no_rut),
        Some(&root),
        None,
        &ws,
    );
    assert!(
        !without_row.fundable,
        "without KILL-RUT row, N18b-17 must be blocked"
    );
    assert_eq!(
        without_row.reason,
        Some(HarnessReason::KillGateToRegister),
        "without KILL-RUT row, expected KillGateToRegister, got {without_row:?}"
    );
}

// ---------------------------------------------------------------------------
// 8. soil_fired_blocks_rut_funding
// ---------------------------------------------------------------------------

#[test]
fn soil_fired_blocks_rut_funding() {
    let root = scratch_repo("soil_fired_blocks_rut_funding");
    let adr_rel = "docs/adr/ADR-KILL-SOIL-M4.md";
    fs::write(
        root.join(adr_rel),
        "# ADR-KILL-SOIL-M4\n\nOutcome: fired. Fallback: rigid floor with assumed drag card.\n",
    )
    .expect("write scratch KILL-SOIL ADR");

    // Scratch gates.toml with KILL-SOIL recorded as `fired`.
    let raw = live_gates_text();
    let soil_fired = replace_gate_block(
        &raw,
        "KILL-SOIL",
        r#"[[gate]]
id = "KILL-SOIL"
kind = "kill"
section = "18.17"
consumers = []
trigger = "GATE-TRAC-08 fails after one repair cycle, or no soil card can be sourced with provenance"
fallback = "A rigid floor with rolling resistance and a drag card labeled `assumed`; soft-ground results labeled exploratory"
decided = "M4"
mode = "exit"
reads = ["GATE-TRAC-08"]
decision = { outcome = "fired", adr = "docs/adr/ADR-KILL-SOIL-M4.md", date = "2026-12-03", session = "N18b-18", receipts = [] }"#,
    );
    fs::write(root.join("registries/gates.toml"), soil_fired.as_bytes())
        .expect("write soil-fired gates.toml");

    let ctx = ValidationContext {
        repo_root: Some(root.clone()),
        ..ValidationContext::default()
    };
    let reg = parse_and_validate_bytes(soil_fired.as_bytes(), "scratch:soil_fired.toml", &ctx)
        .expect("register with KILL-SOIL fired must validate cleanly");

    // Row 1 (KILL-RUT) remains present with derived state `not-run` (no decisions recorded).
    let rut = reg.get("KILL-RUT").expect("KILL-RUT must remain present");
    assert!(
        rut.kill.decisions.is_empty(),
        "KILL-RUT remains undecided (`not-run`) even when KILL-SOIL fires"
    );
    assert_eq!(M6_KILL_IDS[0], "KILL-RUT");
    assert_eq!(ROUND4_KILL_IDS[0], "KILL-QDMAP");

    // With N18b-16's pilot record `withdrawn`, fundable_bead blocks both N18b-17 and N38a-29.
    let ph = write_protocol(&root, "docs/pilots/PILOT-RUT-01.md", "# rut leak fixture\n");
    let withdrawn_doc = format!(
        "schema = \"frob.gauntlet.pilot/1\"\n{}",
        pilot_record_toml(
            "PILOT-RUT-01",
            "persistent-ruts",
            "M",
            "N18b-16",
            "WP-30",
            "M4",
            &["N18b-17", "N38a-29"],
            "docs/pilots/PILOT-RUT-01.md",
            &ph,
            "withdrawn",
            "KILL-RUT",
            "persistent deformation off: terrain resets each episode",
            "S",
            None,
        )
    );
    fs::write(root.join(PILOTS_PATH), withdrawn_doc.as_bytes()).expect("write withdrawn rut pilot");
    let pilot_reg = load_register(&root).expect("load withdrawn rut pilot");
    let gates = GateRegistry::load(&root).expect("load soil-fired GateRegistry");
    let ws = WorkspacePackages::default();

    for bead in ["N18b-17", "N38a-29"] {
        let funding =
            fundable_bead_in(&pilot_reg, bead, None, Some(&gates), Some(&root), None, &ws);
        assert!(
            !funding.fundable,
            "withdrawn N18b-16 pilot must block `{bead}`, got {funding:?}"
        );
        assert!(
            funding.detail.contains("withdrawn"),
            "blocked detail for `{bead}` must cite withdrawn pilot, got {:?}",
            funding.detail
        );
    }
}
