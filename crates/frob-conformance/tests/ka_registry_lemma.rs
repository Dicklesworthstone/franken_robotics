//! N12-KA. Source bindings, control ownership and receipts are separate
//! checks. None of them can stand in for running a certificate checker.
#![deny(unsafe_code)]

use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::limits::COMPILED_LIMITS;
use frob_cert::{Verdict, audit_bytes_with_query};
use frob_conformance::compendium::d6::{
    DockingQuery, docking_query_feasible, docking_unseparated_min_pos_error,
};
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::known_answers::{
    ControlObligationsPlanTime, Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions,
    check_printouts_match, is_no_stated_control, load_and_validate, load_derivation_file,
    row_has_valid_registered_control,
};
use frob_conformance::tiers::Milestone;
use frob_core::json::{Limits, admit};
use frob_core::proof::{AliasPairPayload, AliasScope, Ratio};
use frob_core::testkit::evidence::EVIDENCE_SCHEMA;
use frob_core::testkit::registry::{Controls, KnownAnswers, Row, Tolerance};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rows() -> &'static KnownAnswers {
    static REGISTRY: OnceLock<KnownAnswers> = OnceLock::new();
    REGISTRY.get_or_init(|| KnownAnswers::load(&root()).unwrap().0)
}

fn row(n: u16) -> &'static Row {
    rows().get(&format!("KA-{n}")).unwrap()
}

#[test]
fn lemma_rows_207_to_227_present() {
    let root = root();
    let (ka, report) = load_and_validate(&root, &ValidationOptions::for_root(&root)).unwrap();
    let ids: Vec<_> = ka
        .all()
        .iter()
        .filter(|r| r.section.starts_with("§12."))
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(
        ids,
        (207..=227).map(|n| format!("KA-{n}")).collect::<Vec<_>>()
    );
    for n in 207..=227 {
        let r = row(n);
        let site = if matches!(n, 221 | 226 | 227) {
            "host"
        } else {
            "auditor"
        };
        let tier = match n {
            207..=210 | 224 => "G1",
            223 | 225 => "G2",
            222 => "G3",
            _ => "G0",
        };
        let due = match n {
            211 | 214..=217 | 220 | 221 => "M0",
            212 => "M2",
            213 => "M4",
            227 => "M5",
            _ => "M1",
        };
        assert_eq!(r.sites, [site]);
        assert_eq!(r.tier, tier);
        assert_eq!(r.due, due);
        assert_eq!(r.tolerance, Tolerance::Exact);
        assert!(r.printed.is_empty() && r.slug.is_empty());
        assert_eq!(r.label, "DESIGN");
        assert!(!r.truth.value.as_str().unwrap().is_empty());
        let status = report.row(&r.id).unwrap();
        assert!(
            !status.has_state(&Eligibility::ObligationDerivation),
            "{}",
            r.id
        );
        if r.control.nc.is_empty() {
            assert!(
                status.has_state(&Eligibility::ObligationControl),
                "{}",
                r.id
            );
        }
        let anchor = match n {
            207 | 208 => 19,
            209 | 210 => 23,
            212 => 87,
            213 => 153,
            214 | 216 => 30,
            217 => 32,
            _ => {
                assert!(r.same_as.is_empty() && r.fixture.starts_with("lemma-"));
                assert_eq!(r.derivation, format!("docs/derivations/{}.md", r.fixture));
                continue;
            }
        };
        let original = ka.get(&format!("KA-{anchor:03}")).unwrap();
        assert_eq!(r.same_as, original.id);
        assert_eq!(r.fixture, original.fixture);
        assert_eq!(r.derivation, original.derivation);
    }
    assert!(
        row(227)
            .truth
            .value
            .as_str()
            .unwrap()
            .contains("60 s per specimen (TARGET)")
    );
    check_printouts_match(&root, ka.all(), &report).unwrap();
}

fn bindings(r: &Row) -> Vec<String> {
    let doc = load_derivation_file(&root(), &r.derivation)
        .unwrap()
        .unwrap();
    let mut entries = doc
        .front_matter
        .row_entries
        .into_iter()
        .filter(|e| e.id == r.id);
    let entry = entries.next().unwrap();
    assert!(entries.next().is_none(), "duplicate entry for {}", r.id);
    assert!(
        entry
            .carrier
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    );
    entry.tests
}

// Check the conventional top-level integration tests used in the derivations.
// #[ignore] can appear on either side of #[test] in an attribute group.
fn declares_test(source: &str, name: &str) -> bool {
    let signature = format!("fn {name}(");
    let mut test = false;
    let mut ignored = false;
    for line in source.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with("#[") {
            test |= line == "#[test]";
            ignored |= line.starts_with("#[ignore");
            continue;
        }
        if test && !ignored && line.starts_with(&signature) {
            return true;
        }
        test = false;
        ignored = false;
    }
    false
}

fn check_bindings(r: &Row, tests: &[String], milestone: Milestone) -> Result<(), String> {
    if Milestone::parse(&r.due).unwrap() > milestone {
        return Ok(());
    }
    if tests.is_empty() {
        return Err(format!("{}: missing binding", r.id));
    }
    for test in tests {
        let parts: Vec<_> = test.split("::").collect();
        let [krate, target, name] = parts.as_slice() else {
            return Err(format!("{}: invalid test {test}", r.id));
        };
        if parts.iter().any(|s| {
            s.is_empty()
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        }) {
            return Err(format!("{}: invalid test {test}", r.id));
        }
        let source = fs::read_to_string(root().join(format!("crates/{krate}/tests/{target}.rs")))
            .map_err(|e| format!("{}: {test}: {e}", r.id))?;
        if !declares_test(&source, name) {
            return Err(format!("{}: missing test {test}", r.id));
        }
    }
    Ok(())
}

#[test]
fn each_row_has_test() {
    for n in 207..=227 {
        let r = row(n);
        check_bindings(r, &bindings(r), Milestone::parse(&r.due).unwrap()).unwrap();
    }
}

#[test]
fn row_missing_test_fails_check() {
    let r = row(210);
    let mut tests = bindings(r);
    tests.clear();
    assert!(check_bindings(r, &tests, Milestone::M0).is_ok());
    assert!(
        check_bindings(r, &tests, Milestone::M1)
            .unwrap_err()
            .contains("KA-210")
    );
    for name in ["bindings", "flag_true_rejects"] {
        let wrong = format!("frob-conformance::ka_registry_lemma::{name}");
        assert!(check_bindings(r, &[wrong], Milestone::M1).is_err());
    }
    let alias = "frob-conformance::../tests/ka_registry_lemma::ka210_added_control_rejects";
    assert!(check_bindings(r, &[alias.to_owned()], Milestone::M1).is_err());
    for attrs in ["#[ignore]\n#[test]", "#[test]\n#[ignore = \"deferred\"]"] {
        let source = format!("{attrs}\nfn missing() {{}}\n#[test]\nfn live() {{}}");
        assert!(!declares_test(&source, "missing"));
        assert!(declares_test(&source, "live"));
    }
}

#[test]
fn stated_controls_registered() {
    use frob_conformance::counterexamples::{
        RuleGates, SeedFindings, SeedInput, SeedMap, seed_in_memory,
    };
    use frob_conformance::gates_v0::GateRegistry;
    use frob_core::testkit::registry::Counterexamples;

    let root = root();
    let controls = Controls::load(&root).unwrap().0;
    let gates = GateRegistry::load(&root).unwrap();
    let pilots = frob_conformance::pilots::load_register(&root).unwrap();
    // N38b-05 owns allocation. Exercise its real join without allocating
    // IDs in the checkout, then separately check any persisted links.
    let seeded = seed_in_memory(SeedInput {
        root: &root,
        counterexamples: Counterexamples::load(&root).unwrap().0,
        known_answers: rows().clone(),
        controls: controls.clone(),
        gates: GateRegistry::load(&root).unwrap(),
        rule_gates: RuleGates::load(&root).unwrap().0,
        seed_map: SeedMap::load(&root).unwrap().0,
        existing_findings: SeedFindings::load(&root).unwrap().0,
        pilots: Some(&pilots),
    })
    .unwrap();
    for r in (207..=227).map(row) {
        if is_no_stated_control(&r.control) {
            continue;
        }
        let linked = seeded.known_answers.iter().find(|s| s.id == r.id).unwrap();
        assert!(!linked.control.nc.is_empty(), "no seed for {}", r.id);
        for nc in &linked.control.nc {
            let control = seeded.controls.iter().find(|c| &c.id == nc).unwrap();
            assert_eq!(control.seed, r.id);
            assert!(!control.gate.is_empty(), "{nc} has no gate");
            if r.id == "KA-221" {
                // A refusal at the class boundary is not itself a planted defect.
                assert_eq!(
                    control.removed_check.as_deref(),
                    Some("Reject evidence stronger than the minimum class of the claim inputs")
                );
            }
        }
        if r.control.nc.is_empty() {
            assert!(
                !controls.all().iter().any(|c| c.seed == r.id),
                "orphaned {}",
                r.id
            );
            writeln!(
                std::io::stdout().lock(),
                "{} obligation: control (seeding pending)",
                r.id
            )
            .unwrap();
        } else {
            for nc in &r.control.nc {
                assert_eq!(controls.get(nc).unwrap().seed, r.id);
            }
            assert!(
                row_has_valid_registered_control(r, &controls, &gates, &root),
                "{}",
                r.id
            );
        }
    }
}

#[test]
fn none_stated_rows_listed() {
    use frob_conformance::gates_v0::GateRegistry;
    let root = root();
    let plan = ControlObligationsPlanTime::load(&root).unwrap();
    let chapter = plan
        .chapters
        .iter()
        .find(|c| c.owner_bead == "N12-KA")
        .unwrap();
    assert_eq!(
        chapter.rows,
        ["KA-210", "KA-222", "KA-223", "KA-224", "KA-225", "KA-226"]
    );
    let gates = GateRegistry::load(&root).unwrap();
    let controls = Controls::load(&root).unwrap().0;
    let blank: Vec<_> = (207..=227)
        .map(row)
        .filter(|r| is_no_stated_control(&r.control))
        .map(|r| r.id.clone())
        .collect();
    assert_eq!(blank, chapter.rows[1..]);
    let owed: Vec<_> = blank
        .iter()
        .filter(|id| {
            let r = rows().get(id).unwrap();
            !row_has_valid_registered_control(r, &controls, &gates, &root)
        })
        .collect();
    writeln!(
        std::io::stdout().lock(),
        "Lemma controls at plan time {:?}, still owed {owed:?}",
        chapter.rows
    )
    .unwrap();
    for id in owed {
        assert!(
            rows().get(id).unwrap().control.nc.is_empty(),
            "{id}: control is not runnable"
        );
    }
}

#[test]
fn unbound_lemma_sites_are_never_passes() {
    use frob_conformance::tiers::{RunOptions, Tier, TierTable, read_and_verify_receipt, run_tier};
    let scratch = std::env::temp_dir().join(format!(
        "frob-lemma-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let path = scratch.join(KNOWN_ANSWERS_PATH);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::copy(root().join(KNOWN_ANSWERS_PATH), path).unwrap();
    let mut opts = RunOptions::for_scratch(scratch.clone(), scratch.join("receipts"));
    for r in (207..=227).map(row) {
        opts.filter = Some(r.id.clone());
        opts.milestone = Milestone::parse(&r.due).unwrap();
        let table = TierTable::new(Tier::parse(&r.tier).unwrap(), &[]).unwrap();
        let run = run_tier(&table, &opts).unwrap();
        assert!(run.has_failure);
        let (receipt, _) = read_and_verify_receipt(&run.receipt_path).unwrap();
        assert_eq!(receipt.counts.obligations, 1);
        assert_eq!(receipt.entries.len(), 1);
        let entry = &receipt.entries[0];
        assert_eq!(entry.id, format!("ka:{}@{}", r.id, r.sites[0]));
        assert_eq!(entry.site.as_str(), r.sites[0]);
        assert_eq!(entry.outcome, "obligation");
        assert!(entry.first_diff.as_deref().unwrap().starts_with("unbound:"));
        assert!(entry.measured.is_none());
    }
}

// An exact witness specified independently of the example's policy search.
fn docking_input() -> frob_lemma::bundle::docking::DockingBundleInput {
    use frob_core::evidence::EvidenceClass;
    use frob_lemma::bundle::docking::{
        DockingBundleInput, DockingContext, DockingGame, ThresholdPolicy,
    };
    let q = |num, den| Ratio::new(num, den).unwrap();
    DockingBundleInput {
        context: DockingContext {
            model: "docking:known-two-gain-game".into(),
            class: EvidenceClass::Certified,
        },
        game: DockingGame {
            gains: vec![Ratio::one(), Ratio::from_int(2)],
            command_bound: q(3, 4),
            reading_error: q(1, 4),
            packet_arrival_time: Ratio::one(),
        },
        policy: ThresholdPolicy {
            probe: q(5, 8),
            threshold: q(7, 8),
            without_packet: [Ratio::zero(); 2],
            reading_le: [q(-1, 4), q(-3, 8)],
            reading_gt: [q(-3, 4), q(1, 8)],
        },
    }
}

fn field<'a>(doc: &'a mut JsonValue, key: &str) -> Result<&'a mut JsonValue, String> {
    let JsonValue::Obj(fields) = doc else {
        return Err(format!("expected an object containing {key}"));
    };
    fields
        .iter_mut()
        .find(|(k, _)| k == key)
        .map(|(_, value)| value)
        .ok_or_else(|| format!("missing field {key}"))
}

#[test]
fn docking_policy_replays_only_with_original_quantifiers() -> Result<(), String> {
    use frob_lemma::bundle::docking::write_docking_bundle;
    let mut input = docking_input();
    let written = write_docking_bundle(&input).unwrap();
    let audit = |bytes: &[u8]| {
        audit_bytes_with_query(bytes, Some(&written.query_bytes), COMPILED_LIMITS, false)
    };
    let good = audit(&written.bundle_bytes);
    assert_eq!(good.verdict, Verdict::Accept);
    assert_eq!(good.canonical_bytes.as_ref(), Some(&written.bundle_bytes));
    assert_eq!(good.blake3_hex, written.bundle_digest.to_hex());
    let mut doc = parse_canonical(&written.bundle_bytes, &COMPILED_LIMITS).unwrap();
    let JsonValue::Arr(prefix) = field(field(&mut doc, "claim")?, "quantifiers")? else {
        return Err("expected a quantifier array".into());
    };
    assert_eq!(prefix.len(), 3);
    prefix.swap(0, 1);
    let leaf = frob_cert::schema::bundle_leaf_digest(&doc).unwrap();
    *field(field(&mut doc, "lineage")?, "merkle_root")? =
        JsonValue::Str(frob_cert::blake3::to_hex(&leaf));
    let bad = audit(serialize_canonical(&doc).as_bytes());
    assert!(
        matches!(&bad.verdict, Verdict::Reject {
        rule: "query.prefix", refusal: Some("FROB-REF-826"), path, ..
    } if path == "claim.quantifiers"),
        "{:?}",
        bad.verdict
    );

    // A late reading cannot justify an earlier action. This rejection
    // alone does not establish that *every* policy fails (KA-210).
    input.game.packet_arrival_time = Ratio::from_int(3);
    let late = write_docking_bundle(&input).unwrap();
    let bad = audit_bytes_with_query(
        &late.bundle_bytes,
        Some(&late.query_bytes),
        COMPILED_LIMITS,
        false,
    );
    assert!(
        matches!(
            &bad.verdict,
            Verdict::Reject {
                rule: "finite-game.check-failed",
                refusal: Some("FROB-REF-829"),
                ..
            }
        ),
        "{:?}",
        bad.verdict
    );
    Ok(())
}

// KA-210's independent fixture oracle. A history contains the received
// prefix at each of the three commitments. Identical histories force one
// common command sequence. At terminal rest x3 = gain * (2*u0 + u1), so
// reaching x3 = 1 requires incompatible values 1 and 1/2 regardless of U
// or epsilon. BD-132 owns the separate alias-pair wire checker.
fn check_late_pair(query: &DockingQuery, pair: &AliasPairPayload) -> Result<(), &'static str> {
    pair.validate_shape().map_err(|_| "shape")?;
    if pair.observation_set_a != pair.observation_set_b {
        return Err("packet histories differ");
    }
    if query.packet_on_time || pair.observation_set_a != ["[]", "[]", "[]"] {
        return Err("packet visible before commitment");
    }
    let [a, b] = query.gains.as_slice() else {
        return Err("expected two gains");
    };
    if pair.scope != AliasScope::AllAdmittedProbes
        || !query.pos_tol.is_zero()
        || query.u_max.is_neg()
        || query.eps.is_neg()
        || !a.is_pos()
        || !b.is_pos()
        || pair.world_a != format!("gain={a}")
        || pair.world_b != format!("gain={b}")
    {
        return Err("wrong query or worlds");
    }
    let required_a = &ri(1) / a;
    let required_b = &ri(1) / b;
    if pair.success_set_a != [required_a.to_string()]
        || pair.success_set_b != [required_b.to_string()]
        || required_a == required_b
        || docking_query_feasible(query)
    {
        return Err("invalid disjointness witness");
    }
    Ok(())
}

#[test]
fn ka210_added_control_rejects() {
    let gains = vec![ri(1), ri(2)];
    assert_eq!(docking_unseparated_min_pos_error(&gains), Some(r(1, 3)));
    let mut query = DockingQuery {
        u_max: r(3, 4),
        eps: r(1, 4),
        gains,
        packet_on_time: false,
        pos_tol: ri(0),
        require_v2_nonneg: false,
    };
    let history = vec!["[]".to_owned(); 3];
    let clean = AliasPairPayload {
        world_a: "gain=1".into(),
        world_b: "gain=2".into(),
        observation_set_a: history.clone(),
        observation_set_b: history,
        success_set_a: vec!["1".into()],
        success_set_b: vec!["1/2".into()],
        scope: AliasScope::AllAdmittedProbes,
    };
    // The exclusion witness cannot depend on the probe or the reading
    // error. Check it across the same 561 cells as the finite-game oracle.
    for i in 0..=16 {
        for j in 0..=32 {
            let cell = DockingQuery {
                u_max: r(16 + i, 32),
                eps: r(j, 64),
                ..query.clone()
            };
            assert_eq!(check_late_pair(&cell, &clean), Ok(()), "cell {i},{j}");
        }
    }
    query.packet_on_time = true;
    assert!(docking_query_feasible(&query));
    assert_eq!(
        check_late_pair(&query, &clean),
        Err("packet visible before commitment")
    );
    query.packet_on_time = false;
    // At tolerance 1/3 the open-loop choice S = 2/3 serves both gains.
    query.pos_tol = r(1, 3);
    assert!(docking_query_feasible(&query));
    assert_eq!(
        check_late_pair(&query, &clean),
        Err("wrong query or worlds")
    );
    query.pos_tol = ri(0);
    for tick in 0..3 {
        let mut bad = clean.clone();
        bad.observation_set_b[tick] = "[reading=5/4]".into();
        bad.validate_shape().unwrap();
        assert_eq!(
            check_late_pair(&query, &bad),
            Err("packet histories differ")
        );
        bad.observation_set_a.clone_from(&bad.observation_set_b);
        assert_eq!(
            check_late_pair(&query, &bad),
            Err("packet visible before commitment")
        );
    }
    let mut overlap = clean;
    overlap.success_set_b.clone_from(&overlap.success_set_a);
    assert_eq!(
        check_late_pair(&query, &overlap),
        Err("invalid disjointness witness")
    );
}

// The test kit records the Rust test thread name. Top-level integration
// tests normally have just the function name, without the target prefix.
fn declared_producer(r: &Row, krate: &str, test: &str) -> bool {
    bindings(r).iter().any(|binding| {
        let Some((owner, qualified)) = binding.split_once("::") else {
            return false;
        };
        owner == krate
            && (test == qualified
                || qualified
                    .split_once("::")
                    .is_some_and(|(_, name)| test == name))
    })
}

// These three owners emit test-kit lines instead of running a verb. Preserve
// failed runs even if a later line says "pass". Evidence is ordinary JSON
// with a u64 seed, not a certificate with the auditor's int53 restriction.
fn read_measurements(
    stream: &str,
    received: &mut std::collections::BTreeSet<String>,
) -> Result<(), String> {
    for line in stream.lines().filter(|line| !line.trim().is_empty()) {
        let doc = admit(line.as_bytes(), &Limits::default()).map_err(|e| e.to_string())?;
        let field = |key: &str| doc.value().get(key).map(|v| &v.value);
        let get = |key: &str| field(key).and_then(|v| v.as_str());
        let Some(id @ ("KA-223" | "KA-225" | "KA-226")) = get("id") else {
            continue;
        };
        let r = rows().get(id).unwrap();
        if get("schema") != Some(EVIDENCE_SCHEMA)
            || get("kind") != Some("ka")
            || get("tier") != Some(r.tier.as_str())
            || get("site") != Some(r.sites[0].as_str())
            || field("synthetic").and_then(|v| v.as_bool()) != Some(false)
            || field("seed")
                .and_then(|v| v.as_num_lexeme()?.parse::<u64>().ok())
                .is_none()
            || !get("crate")
                .zip(get("test"))
                .is_some_and(|(krate, test)| declared_producer(r, krate, test))
        {
            return Err(format!("{id}: invalid measurement provenance"));
        }
        match get("status") {
            Some("obligation") => continue,
            Some("pass")
                if get("tolerance") == Some("exact")
                    && get("observed").is_some_and(|s| !s.trim().is_empty())
                    && get("observed") == get("expected") =>
            {
                received.insert(id.to_owned());
            }
            _ => return Err(format!("{id}: failed or incomplete measurement")),
        }
    }
    Ok(())
}

#[test]
fn build_and_host_evidence() {
    use frob_core::testkit::{EvidenceKind, EvidenceRecord, EvidenceStatus};
    // Exercise the real writer's format in memory. Never emit this example.
    for r in [row(223), row(225), row(226)] {
        let names = bindings(r);
        let (owner, qualified) = names[0].split_once("::").unwrap();
        let mut input = EvidenceRecord::new(EvidenceKind::Ka, &r.id, EvidenceStatus::Pass);
        input.crate_name = owner.to_owned();
        input.test_name = qualified.split_once("::").unwrap().1.to_owned();
        input.tier = Some(r.tier.clone());
        input.site = Some(r.sites[0].clone());
        input.tolerance = Some(r.tolerance.to_string());
        input.observed = Some("0".into());
        input.expected = Some("0".into());
        input.seed = u64::MAX;
        let mut sample = std::collections::BTreeSet::new();
        let good = input.to_ndjson_line();
        read_measurements(&good, &mut sample).unwrap();
        assert_eq!(sample, std::collections::BTreeSet::from([r.id.clone()]));
        let mut bad = input.clone();
        bad.status = EvidenceStatus::Fail;
        let failed = bad.to_ndjson_line();
        for stream in [format!("{failed}\n{good}"), format!("{good}\n{failed}")] {
            assert!(read_measurements(&stream, &mut sample).is_err());
        }
        bad.status = EvidenceStatus::Obligation;
        bad.reason = Some("control".into());
        sample.clear();
        read_measurements(&bad.to_ndjson_line(), &mut sample).unwrap();
        assert!(sample.is_empty());

        for mutate in [
            |e: &mut EvidenceRecord| e.synthetic = true,
            |e: &mut EvidenceRecord| e.crate_name = "unrelated-crate".into(),
            |e: &mut EvidenceRecord| e.test_name = "unrelated_test".into(),
            |e: &mut EvidenceRecord| e.site = Some("cuda".into()),
            |e: &mut EvidenceRecord| e.tier = Some("G5".into()),
            |e: &mut EvidenceRecord| e.observed = None,
            |e: &mut EvidenceRecord| e.expected = None,
            |e: &mut EvidenceRecord| e.observed = Some("1".into()),
            |e: &mut EvidenceRecord| e.tolerance = Some("abs(1)".into()),
            |e: &mut EvidenceRecord| {
                e.observed = Some("  ".into());
                e.expected.clone_from(&e.observed);
            },
        ] {
            let mut bad = input.clone();
            mutate(&mut bad);
            assert!(read_measurements(&bad.to_ndjson_line(), &mut sample).is_err());
            assert!(sample.is_empty());
        }
    }
}

#[test]
fn recorded_build_and_host_runs() {
    let mut received = std::collections::BTreeSet::new();
    if let Some(dir) = std::env::var_os("FROB_TEST_EVIDENCE_DIR").filter(|s| !s.is_empty())
        && Path::new(&dir).is_dir()
    {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "ndjson") {
                read_measurements(&fs::read_to_string(path).unwrap(), &mut received).unwrap();
            }
        }
    }
    for r in [row(223), row(225), row(226)] {
        if !received.contains(&r.id) {
            writeln!(
                std::io::stdout().lock(),
                "{} obligation: no measured test-kit run",
                r.id
            )
            .unwrap();
        }
    }
}
