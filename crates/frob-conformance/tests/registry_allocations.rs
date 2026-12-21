#![deny(unsafe_code)]

//! Allocation ledger unit tests and `--ignored issue` tool (`N38a-40`, §38.1, §38.6,
//! §38.14, §38.17, §38.18, INV-GAUNT-07, GATE-GAUNT-02).
//!
//! Covers every named test of `N38a-40`'s test plan plus the 1,000-sequence random
//! request property test, metamorphic `[[block]]` permutation invariance, D0 determinism,
//! Round-4 review notes 1–3, live workspace validation, and the `--ignored issue` tool.
//!
//! Run tool as:
//! `cargo test -p frob-conformance --test registry_allocations -- --ignored issue`

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, ALLOCATIONS_SCHEMA, AllocBlock, AllocationLedger, BlockStatus, FIRST_FREE_CX,
    FIRST_FREE_KA, PLAN_TIME_CX_MAX, PLAN_TIME_KA_MAX, ProvisionalTagSpec, REQUESTS_ON_FILE_CX,
    REQUESTS_ON_FILE_KA, RegistryKind, issue_pending, validate_history, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::counterexamples::validate::{CxValidationOptions, validate as validate_cx};
use frob_conformance::known_answers::{
    PLAN_TIME_SEED_FIXTURE_PATH, ValidationOptions, load_and_validate as load_and_validate_ka,
    parse_and_validate as parse_and_validate_ka,
};
use frob_conformance::reasons::HarnessReason;
use frob_conformance::registry::alloc as registry_alloc;
use frob_core::testkit::registry::{
    CONTROLS_PATH, COUNTEREXAMPLES_PATH, Counterexamples, KNOWN_ANSWERS_PATH, KnownAnswers,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_ALLOCATIONS_ROOT") {
        return PathBuf::from(ov);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn scratch_dir(tag: &str) -> PathBuf {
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
        .join("frob-alloc-n38a40")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn write_file(root: &Path, rel: &str, body: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).expect("create parent dir");
    }
    fs::write(&full, body.as_bytes()).expect("write scratch file");
}

fn write_initial_reserved_allocations(dst: &Path) {
    // Isolate synthetic single-row allocation tests to the two initial reserved
    // post-plan blocks (N38-KA 836..=849, N38-CX 385..=400) so later chapters
    // transitioning blocks to `filled` (such as N39-CX 401..=427) never break
    // synthetic fixtures that intentionally omit those chapters' rows.
    let mut initial =
        AllocationLedger::load(&real_workspace_root()).expect("read live allocations.toml");
    initial
        .blocks
        .retain(|b| matches!(b.owner.as_str(), "N38-KA" | "N38-CX"));
    assert_eq!(
        initial.blocks.len(),
        2,
        "live allocations.toml must contain N38-KA and N38-CX initial blocks"
    );
    for b in &mut initial.blocks {
        b.status = BlockStatus::Reserved;
    }
    write_file(dst, ALLOCATIONS_PATH, &initial.to_canonical_toml());
}

struct KaRowSpec<'a> {
    id: &'a str,
    section: &'a str,
    owner: &'a str,
    fixture: &'a str,
    case: &'a str,
    control_text: &'a str,
    nc_list: &'a [&'a str],
    derivation: &'a str,
    due: &'a str,
    slug: &'a str,
}

fn ka_row_toml(spec: &KaRowSpec<'_>) -> String {
    let ncs: Vec<String> = spec.nc_list.iter().map(|s| format!("\"{s}\"")).collect();
    format!(
        "\n[[ka]]\n\
         id = \"{}\"\n\
         section = \"{}\"\n\
         owner = \"{}\"\n\
         fixture = \"{}\"\n\
         same_as = \"\"\n\
         case = \"{}\"\n\
         truth = {{ kind = \"text\", value = \"exact\" }}\n\
         tolerance = {{ kind = \"exact\" }}\n\
         tier = \"G1\"\n\
         sites = [\"host\"]\n\
         control = {{ text = \"{}\", nc = [{}] }}\n\
         derivation = \"{}\"\n\
         label = \"DESIGN\"\n\
         due = \"{}\"\n\
         printed = \"\"\n\
         slug = \"{}\"\n",
        spec.id,
        spec.section,
        spec.owner,
        spec.fixture,
        spec.case,
        spec.control_text,
        ncs.join(", "),
        spec.derivation,
        spec.due,
        spec.slug,
    )
}

fn cx_row_toml(id: &str, defined_in: &str, plant_id: &str, slug: &str) -> String {
    let slug_line = if slug.is_empty() {
        String::new()
    } else {
        format!("slug = \"{slug}\"\n")
    };
    format!(
        "\n[[cx]]\n\
         id = \"{id}\"\n\
         shortcut = \"shortcut for {id}\"\n\
         case = \"breaking case for {id}\"\n\
         numeric = true\n\
         plan_case = \"numbers\"\n\
         rule = \"GATE-GAUNT-02\"\n\
         rule_ids = [\"GATE-GAUNT-02\"]\n\
         defined_in = \"{defined_in}\"\n\
         label = \"DESIGN\"\n\
         control_kind = \"mutation\"\n\
         plant = \"{plant_id}\"\n\
         {slug_line}"
    )
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

// ============================================================================
// 1. Named unit tests from N38a-40 Test Plan
// ============================================================================

#[test]
fn first_blocks_exact() {
    let ws = real_workspace_root();
    let ledger = AllocationLedger::load(&ws).expect("live allocations.toml must load");
    assert_eq!(ledger.schema, ALLOCATIONS_SCHEMA);
    assert_eq!(PLAN_TIME_KA_MAX, 835);
    assert_eq!(FIRST_FREE_KA, 836);
    assert_eq!(PLAN_TIME_CX_MAX, 384);
    assert_eq!(FIRST_FREE_CX, 385);

    let report = registry_alloc::validate(&ledger, ALLOCATIONS_PATH)
        .expect("live allocations.toml must validate");
    assert!(!report.ka_blocks.is_empty());
    assert!(!report.cx_blocks.is_empty());
    // Preview all pending requests on one copy and require exact commit/table order per family.
    let mut issued = ledger.clone();
    let out = issue_pending(&mut issued, ALLOCATIONS_PATH).unwrap();
    assert_eq!(
        out.newly_issued.len(),
        report.ka_pending + report.cx_pending
    );
    let mut next_cx = report.cx_next_free;
    let mut next_ka = report.ka_next_free;
    let mut pending_cx = 0usize;
    let mut pending_ka = 0usize;
    for (family, owner, tags) in [
        (RegistryKind::Cx, "N13-CX", &["turn-count-is-state"][..]),
        (
            RegistryKind::Ka,
            "N13-KA",
            &["turn-A", "turn-B", "turn-C", "turn-D"][..],
        ),
        (
            RegistryKind::Ka,
            "N15-KA",
            &["sinew-late-01", "sinew-late-02"][..],
        ),
        (
            RegistryKind::Ka,
            "N24-KA",
            &[
                "KA-ARENA-W1",
                "KA-ARENA-W2",
                "KA-ARENA-A1",
                "KA-ARENA-A2",
                "KA-ARENA-I1",
                "KA-ARENA-I2",
                "KA-ARENA-E1",
                "KA-ARENA-E2",
            ][..],
        ),
        (
            RegistryKind::Ka,
            "N22c-04",
            &[
                "reflex-lift-linear",
                "reflex-lift-abs",
                "reflex-preslip-cart",
                "reflex-lane-cart",
                "reflex-planar-loop",
                "reflex-rimless-autonomous",
                "reflex-two-modes",
                "reflex-sampled-damper",
            ][..],
        ),
        (RegistryKind::Ka, "N27-KA", &["lane-1", "lane-2"][..]),
    ] {
        let requests: Vec<_> = ledger
            .blocks
            .iter()
            .filter(|b| b.registry == family && b.owner == owner)
            .collect();
        assert_eq!(requests.len(), 1, "{owner}");
        let request = requests[0];
        assert_eq!(request.count, tags.len() as u64);
        assert_eq!(request.tags, tags);
        if request.is_pending() {
            let next = match family {
                RegistryKind::Cx => {
                    pending_cx += 1;
                    let cur = next_cx;
                    next_cx += request.count;
                    cur
                }
                RegistryKind::Ka => {
                    pending_ka += 1;
                    let cur = next_ka;
                    next_ka += request.count;
                    cur
                }
            };
            let block = out
                .newly_issued
                .iter()
                .find(|b| b.registry == family && b.owner == owner)
                .unwrap_or_else(|| panic!("expected newly issued {family:?} block for {owner}"));
            assert_eq!((block.first, block.last), (next, next + request.count - 1));
            let mapping: Vec<_> = out.tag_table.iter().filter(|t| t.owner == owner).collect();
            assert_eq!(mapping.len(), tags.len());
            for (i, entry) in mapping.iter().enumerate() {
                assert_eq!(entry.registry, family);
                assert_eq!(entry.tag, tags[i]);
                assert_eq!(entry.number, next + i as u64);
            }
        }
    }
    assert_eq!(pending_cx, report.cx_pending);
    assert_eq!(pending_ka, report.ka_pending);
    let checked = validate_ledger(&issued, ALLOCATIONS_PATH).unwrap();
    assert_eq!((checked.ka_pending, checked.cx_pending), (0, 0));

    let ka0 = &report.ka_blocks[0];
    assert_eq!(ka0.registry, RegistryKind::Ka);
    assert_eq!(ka0.first, 836);
    assert_eq!(ka0.last, 849);
    assert_eq!(ka0.count, 14);
    assert_eq!(ka0.owner, "N38-KA");
    assert_eq!(ka0.status, BlockStatus::Reserved);
    assert_eq!(
        report.ka_next_free,
        report.ka_blocks.last().expect("at least one ka block").last + 1
    );

    let cx0 = &report.cx_blocks[0];
    assert_eq!(cx0.registry, RegistryKind::Cx);
    assert_eq!(cx0.first, 385);
    assert_eq!(cx0.last, 400);
    assert_eq!(cx0.count, 16);
    assert_eq!(cx0.owner, "N38-CX");
    assert_eq!(cx0.status, BlockStatus::Reserved);
    assert_eq!(
        report.cx_next_free,
        report.cx_blocks.last().expect("at least one cx block").last + 1
    );

    // Round-4 Review Notes 1, 2, 3 reflected in the documented requests-on-file reference tables:
    let ka_explicit_sum: u64 = REQUESTS_ON_FILE_KA.iter().filter_map(|r| r.count).sum();
    assert_eq!(ka_explicit_sum, 228);
    assert!(
        REQUESTS_ON_FILE_KA
            .iter()
            .any(|r| r.owner == "N20-KA" && r.count.is_none()),
        "N20-KA sensor pulse rows must remain dynamic (filed by N20b-45)"
    );
    assert!(
        REQUESTS_ON_FILE_KA
            .iter()
            .any(|r| r.owner == "N41-KA" && r.count == Some(40)),
        "Round-4 Note 1: N41-KA 40-row request must be recorded"
    );

    let cx_total: u64 = REQUESTS_ON_FILE_CX.iter().filter_map(|r| r.count).sum();
    assert_eq!(
        cx_total, 275,
        "269 base + 4 (N15-CX, Note 2) + 2 (N17-CX, Note 3) = 275"
    );
    assert!(
        REQUESTS_ON_FILE_CX
            .iter()
            .any(|r| r.owner == "N15-CX" && r.count == Some(4) && r.section == "§15.15"),
        "Round-4 Note 2: N15-CX must be in cx requests-on-file"
    );
    assert!(
        REQUESTS_ON_FILE_CX
            .iter()
            .any(|r| r.owner == "N17-CX" && r.count == Some(2) && r.section == "§17.21"),
        "Round-4 Note 3: N17-CX must be in cx requests-on-file"
    );

    // Canonical TOML round-trip is exact.
    let reparsed = AllocationLedger::parse_str(&ledger.to_canonical_toml(), ALLOCATIONS_PATH)
        .expect("canonical round-trip must parse");
    assert_eq!(reparsed, ledger);
}

#[test]
fn blocks_disjoint_contiguous() {
    // 1. Planted overlap: 845..=860 overlaps 836..=849 -> refused.
    let overlap_toml = r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 849
owner = "N38-KA"
section = "§38.17, §38.18"
count = 14
status = "reserved"

[[block]]
registry = "ka"
first = 845
last = 860
owner = "N25-KA"
section = "§25.29"
count = 16
status = "reserved"
"#;
    let overlap = AllocationLedger::parse_str(overlap_toml, "overlap.toml").expect("parse");
    let err = validate_ledger(&overlap, "overlap.toml").expect_err("overlap must be refused");
    assert_eq!(err.reason, HarnessReason::Reused);
    assert!(
        err.to_string().contains("reason=reused") && err.to_string().contains("overlaps"),
        "unexpected overlap error: {err}"
    );

    // 2. Planted hole at 850: 851..=860 after 849 -> refused (`reason=missing-number`).
    let hole_toml = r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 849
owner = "N38-KA"
section = "§38.17, §38.18"
count = 14
status = "reserved"

[[block]]
registry = "ka"
first = 851
last = 860
owner = "N25-KA"
section = "§25.29"
count = 10
status = "reserved"
"#;
    let hole = AllocationLedger::parse_str(hole_toml, "hole.toml").expect("parse");
    let err_hole = validate_ledger(&hole, "hole.toml").expect_err("hole at 850 must be refused");
    assert_eq!(err_hole.reason, HarnessReason::MissingNumber);
    assert!(
        err_hole.to_string().contains("reason=missing-number")
            && err_hole.to_string().contains("850"),
        "unexpected hole error: {err_hole}"
    );
}

#[test]
fn unallocated_number_refused() {
    let ws = real_workspace_root();
    let root = scratch_dir("unallocated");
    write_initial_reserved_allocations(&root);

    // Known-answer loader: KA-850 with no block -> `reason=unallocated-number`.
    let seed = fs::read_to_string(ws.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read 835 seed");
    let bad_ka = format!(
        "{seed}{}",
        ka_row_toml(&KaRowSpec {
            id: "KA-850",
            section: "§38.17",
            owner: "GATE-GAUNT-02",
            fixture: "fx-850",
            case: "unallocated post-plan KA row",
            control_text: "ctrl",
            nc_list: &["NC-0001"],
            derivation: "docs/derivations/d.md",
            due: "M0",
            slug: "unalloc-850",
        })
    );
    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = false;
    let err = parse_and_validate_ka(bad_ka.as_bytes(), &opts)
        .expect_err("KA-850 without an issued block must be refused");
    assert_eq!(err.reason, Some(HarnessReason::UnallocatedNumber));
    assert!(
        err.to_string().contains("reason=unallocated-number"),
        "validator must print reason=unallocated-number: {err}"
    );

    // Counterexample loader: CX-401 with no block -> `reason=unallocated-number`.
    let bad_cx = format!(
        "schema = \"frob.gauntlet.counterexamples/1\"{}",
        cx_row_toml("CX-401", "§38.17", "N38-CX:unalloc-401", "unalloc-401")
    );
    let cxs = Counterexamples::parse_str(&bad_cx, COUNTEREXAMPLES_PATH).expect("parse CX-401");
    let cx_errs = validate_cx(&cxs, &CxValidationOptions::for_root(&root))
        .expect_err("CX-401 without an issued block must be refused");
    assert!(
        cx_errs
            .iter()
            .any(|e| e.reason == HarnessReason::UnallocatedNumber
                && e.to_string().contains("reason=unallocated-number")),
        "expected reason=unallocated-number for CX-401, got {cx_errs:?}"
    );
}

#[test]
fn foreign_block_refused() {
    let ws = real_workspace_root();
    let root = scratch_dir("foreign_block");
    write_initial_reserved_allocations(&root);

    // Sensor chapter (§20.16) row numbered KA-840 inside N38-KA's (§38.17, §38.18) block.
    let seed = fs::read_to_string(ws.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read 835 seed");
    let foreign_ka = format!(
        "{seed}{}",
        ka_row_toml(&KaRowSpec {
            id: "KA-840",
            section: "§20.16",
            owner: "GATE-SENS-13",
            fixture: "fx-sensor-foreign",
            case: "sensor chapter row squatting inside N38-KA block",
            control_text: "ctrl",
            nc_list: &["NC-0001"],
            derivation: "docs/derivations/d.md",
            due: "M1",
            slug: "sensor-foreign",
        })
    );
    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = false;
    let err = parse_and_validate_ka(foreign_ka.as_bytes(), &opts)
        .expect_err("sensor row inside N38-KA's block must be refused");
    assert_eq!(err.reason, Some(HarnessReason::UnallocatedNumber));
    assert!(
        err.to_string().contains("reason=unallocated-number") && err.to_string().contains("N38-KA"),
        "expected unallocated-number naming N38-KA, got: {err}"
    );

    // Same check on counterexample loader: §20 row numbered CX-390 inside N38-CX's block.
    let foreign_cx = format!(
        "schema = \"frob.gauntlet.counterexamples/1\"{}",
        cx_row_toml(
            "CX-390",
            "§20.16",
            "N20-CX:sensor-foreign",
            "sensor-foreign"
        )
    );
    let cxs = Counterexamples::parse_str(&foreign_cx, COUNTEREXAMPLES_PATH).expect("parse CX-390");
    let cx_errs = validate_cx(&cxs, &CxValidationOptions::for_root(&root))
        .expect_err("sensor CX inside N38-CX's block must be refused");
    assert!(
        cx_errs
            .iter()
            .any(|e| e.reason == HarnessReason::UnallocatedNumber),
        "expected unallocated-number for foreign CX block, got {cx_errs:?}"
    );
}

#[test]
fn hole_inside_reserved_block_allowed() {
    let ws = real_workspace_root();
    let root = scratch_dir("hole_inside_reserved");
    write_initial_reserved_allocations(&root);

    // KA-001..=KA-835 + KA-845 (§38.17) while 836..=849 is `reserved` (836..=844 and 846..=849 absent).
    let seed = fs::read_to_string(ws.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read 835 seed");
    let with_845 = format!(
        "{seed}{}",
        ka_row_toml(&KaRowSpec {
            id: "KA-845",
            section: "§38.18",
            owner: "GATE-GAUNT-02",
            fixture: "fx-845",
            case: "late Gauntlet fixture inside reserved N38-KA block",
            control_text: "ctrl",
            nc_list: &["NC-0001"],
            derivation: "docs/derivations/d.md",
            due: "M0",
            slug: "gaunt-late-845",
        })
    );
    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = false;
    let (_, report) = parse_and_validate_ka(with_845.as_bytes(), &opts).expect(
        "KA-845 inside reserved block 836..=849 with 836..=844 & 846..=849 absent must pass",
    );
    assert_eq!(report.row_count, 836);

    // CX loader: CX-390 (§38.17) inside reserved block 385..=400 passes.
    let cx_390 = format!(
        "schema = \"frob.gauntlet.counterexamples/1\"{}",
        cx_row_toml("CX-390", "§38.17", "N38-CX:gaunt-390", "gaunt-390")
    );
    let cxs = Counterexamples::parse_str(&cx_390, COUNTEREXAMPLES_PATH).expect("parse CX-390");
    let cx_rep = validate_cx(&cxs, &CxValidationOptions::for_root(&root))
        .expect("CX-390 inside reserved N38-CX block must pass");
    assert_eq!(cx_rep.appended_count, 1);
}

#[test]
fn hole_outside_block_refused() {
    let ws = real_workspace_root();
    let root = scratch_dir("hole_outside_block");
    write_initial_reserved_allocations(&root);

    // Delete KA-412 from the 835-row plan-time fixture -> `reason=missing-number`.
    let seed = fs::read_to_string(ws.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read 835 seed");
    let start = seed.find("[[ka]]\nid = \"KA-412\"").expect("find KA-412");
    let end = seed.find("[[ka]]\nid = \"KA-413\"").expect("find KA-413");
    let without_412 = format!("{}{}", &seed[..start], &seed[end..]);

    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = false;
    let err = parse_and_validate_ka(without_412.as_bytes(), &opts)
        .expect_err("deleted KA-412 outside any reserved/filling block must fail");
    assert_eq!(err.reason, Some(HarnessReason::MissingNumber));
    assert!(
        err.to_string().contains("reason=missing-number") && err.to_string().contains("KA-412"),
        "expected missing-number naming KA-412, got: {err}"
    );

    // Also verify a hole inside a `filled` post-plan block is refused with `missing-number`.
    let filled_ledger = AllocationLedger::parse_str(
        r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 849
owner = "N38-KA"
section = "§38.17, §38.18"
count = 14
status = "filled"
"#,
        ALLOCATIONS_PATH,
    )
    .expect("parse filled ledger");
    let with_845 = format!(
        "{seed}{}",
        ka_row_toml(&KaRowSpec {
            id: "KA-845",
            section: "§38.18",
            owner: "GATE-GAUNT-02",
            fixture: "fx-845",
            case: "partial row in filled block",
            control_text: "ctrl",
            nc_list: &["NC-0001"],
            derivation: "docs/derivations/d.md",
            due: "M0",
            slug: "filled-hole",
        })
    );
    let mut filled_opts = ValidationOptions::for_root(&root);
    filled_opts.check_second_files = false;
    filled_opts.allocations = Some(&filled_ledger);
    let err_filled = parse_and_validate_ka(with_845.as_bytes(), &filled_opts)
        .expect_err("hole inside filled block must fail with missing-number");
    assert_eq!(err_filled.reason, Some(HarnessReason::MissingNumber));
}

#[test]
fn issue_is_idempotent_and_ordered() {
    let raw = r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 849
owner = "N38-KA"
section = "§38.17, §38.18"
count = 14
status = "reserved"

[[block]]
registry = "cx"
first = 385
last = 400
owner = "N38-CX"
section = "§38.17, §38.18"
count = 16
status = "reserved"

[[block]]
registry = "ka"
owner = "N25-KA"
section = "§25.29"
count = 18
status = "reserved"
milestone = "M2"
tags = ["late-01", "late-02", "late-03"]

[[block]]
registry = "ka"
owner = "N15-KA"
section = "§15.15"
count = 2
status = "reserved"
milestone = "M1"
tags = ["sinew-late-01", "sinew-late-02"]
"#;

    let mut ledger = AllocationLedger::parse_str(raw, ALLOCATIONS_PATH).expect("parse requests");
    let rep1 = issue_pending(&mut ledger, ALLOCATIONS_PATH).expect("first issue must succeed");
    assert_eq!(rep1.newly_issued.len(), 2);
    assert_eq!(rep1.newly_issued[0].owner, "N25-KA");
    assert_eq!(rep1.newly_issued[0].first, 850);
    assert_eq!(rep1.newly_issued[0].last, 867);
    assert_eq!(rep1.newly_issued[1].owner, "N15-KA");
    assert_eq!(rep1.newly_issued[1].first, 868);
    assert_eq!(rep1.newly_issued[1].last, 869);
    assert_eq!(rep1.ka_next_free, 870);
    assert_eq!(rep1.cx_next_free, 401);

    // Verify tag-to-number mapping in exact table order.
    assert_eq!(rep1.tag_table.len(), 5);
    assert_eq!(rep1.tag_table[0].tag, "late-01");
    assert_eq!(rep1.tag_table[0].id, "KA-850");
    assert_eq!(rep1.tag_table[2].tag, "late-03");
    assert_eq!(rep1.tag_table[2].id, "KA-852");
    assert_eq!(rep1.tag_table[3].tag, "sinew-late-01");
    assert_eq!(rep1.tag_table[3].id, "KA-868");
    assert_eq!(rep1.tag_table[4].tag, "sinew-late-02");
    assert_eq!(rep1.tag_table[4].id, "KA-869");

    let snap1 = ledger.to_canonical_toml();
    let rep2 = issue_pending(&mut ledger, ALLOCATIONS_PATH).expect("second issue must succeed");
    assert!(rep2.newly_issued.is_empty());
    assert!(rep2.tag_table.is_empty());
    assert_eq!(
        ledger.to_canonical_toml(),
        snap1,
        "re-running allocator must be byte-for-byte idempotent"
    );
}

#[test]
fn void_never_reissued() {
    let ws = real_workspace_root();
    let root = scratch_dir("void_never_reissued");

    let prev = AllocationLedger::parse_str(
        r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 849
owner = "N38-KA"
section = "§38.17, §38.18"
count = 14
status = "reserved"
void = [840]
"#,
        ALLOCATIONS_PATH,
    )
    .expect("parse prev with void 840");
    validate_ledger(&prev, ALLOCATIONS_PATH).expect("valid ledger with void 840");

    // 1. A KA row attempting to reuse void number KA-840 is refused.
    let seed = fs::read_to_string(ws.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read 835 seed");
    let reuse_void = format!(
        "{seed}{}",
        ka_row_toml(&KaRowSpec {
            id: "KA-840",
            section: "§38.17",
            owner: "GATE-GAUNT-02",
            fixture: "fx-void-840",
            case: "reusing withdrawn KA-840",
            control_text: "ctrl",
            nc_list: &["NC-0001"],
            derivation: "docs/derivations/d.md",
            due: "M0",
            slug: "reuse-void",
        })
    );
    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = false;
    opts.allocations = Some(&prev);
    let err = parse_and_validate_ka(reuse_void.as_bytes(), &opts)
        .expect_err("reusing void KA-840 must be refused");
    assert_eq!(err.reason, Some(HarnessReason::UnallocatedNumber));

    // 2. Dropping 840 from `void` in a subsequent ledger fails history validation.
    let unvoided = AllocationLedger::parse_str(
        r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 849
owner = "N38-KA"
section = "§38.17, §38.18"
count = 14
status = "reserved"
"#,
        ALLOCATIONS_PATH,
    )
    .expect("parse unvoided");
    let hist_err = validate_history(&prev, &unvoided, None, None, ALLOCATIONS_PATH)
        .expect_err("removing void 840 must fail append-only history");
    assert_eq!(hist_err.reason, HarnessReason::Reused);

    // 3. Issuing a new pending request starts at 850, NEVER reissuing void 840.
    let mut next_ledger = prev.clone();
    next_ledger.blocks.push(AllocBlock {
        registry: RegistryKind::Ka,
        first: None,
        last: None,
        owner: "N15-KA".to_owned(),
        section: "§15.15".to_owned(),
        count: 2,
        status: BlockStatus::Reserved,
        void: Vec::new(),
        milestone: None,
        tags: Vec::new(),
    });
    let issued = issue_pending(&mut next_ledger, ALLOCATIONS_PATH).expect("issue after void");
    assert_eq!(issued.newly_issued[0].first, 850);
    assert_eq!(issued.newly_issued[0].last, 851);
}

#[test]
fn block_never_shrinks() {
    let prev = AllocationLedger::parse_str(
        r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 849
owner = "N38-KA"
section = "§38.17, §38.18"
count = 14
status = "filling"
"#,
        ALLOCATIONS_PATH,
    )
    .expect("parse prev");

    // 1. Shrinking count/last from 836..=849 to 836..=845 -> refused.
    let shrunk = AllocationLedger::parse_str(
        r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 845
owner = "N38-KA"
section = "§38.17, §38.18"
count = 10
status = "filling"
"#,
        ALLOCATIONS_PATH,
    )
    .expect("parse shrunk");
    let used: BTreeSet<u64> = [836, 847].into_iter().collect();
    let err_shrink = validate_history(&prev, &shrunk, Some(&used), None, ALLOCATIONS_PATH)
        .expect_err("shrinking block must be refused");
    assert_eq!(err_shrink.reason, HarnessReason::Removed);

    // 2. Moving a block's start from 836 to 837 (even with another block taking 836) -> refused.
    let moved = AllocationLedger::parse_str(
        r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 836
owner = "N10c-09"
section = "§10"
count = 1
status = "reserved"

[[block]]
registry = "ka"
first = 837
last = 850
owner = "N38-KA"
section = "§38.17, §38.18"
count = 14
status = "filling"
"#,
        ALLOCATIONS_PATH,
    )
    .expect("parse moved");
    let err_move = validate_history(&prev, &moved, None, None, ALLOCATIONS_PATH)
        .expect_err("moving block start must be refused");
    assert_eq!(err_move.reason, HarnessReason::Renumbered);
}

#[test]
fn provisional_tag_past_due() {
    let root = scratch_dir("provisional_tag_past_due");
    let ledger = AllocationLedger::parse_str(
        r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 849
owner = "N38-KA"
section = "§38.17, §38.18"
count = 14
status = "reserved"
milestone = "M0"

[[block]]
registry = "ka"
first = 850
last = 867
owner = "N25-KA"
section = "§25.29"
count = 18
status = "reserved"
milestone = "M2"
tags = ["late-03"]

[[block]]
registry = "ka"
first = 868
last = 907
owner = "N41-KA"
section = "§41, §42, §45.10, §45.11, §46, §47"
count = 40
status = "reserved"
milestone = "M1"
tags = ["K41-01"]
"#,
        ALLOCATIONS_PATH,
    )
    .expect("parse ledger");

    // Put an unnumbered row with `late-03` in scratch `known_answers.toml`.
    let ka_stale = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}",
        ka_row_toml(&KaRowSpec {
            id: "",
            section: "§25.29",
            owner: "GATE-AUGUR-26",
            fixture: "fx-sill",
            case: "banded sill mount",
            control_text: "ctrl",
            nc_list: &["NC-0001"],
            derivation: "docs/derivations/sill.md",
            due: "M2",
            slug: "late-03",
        })
    );
    write_file(&root, KNOWN_ANSWERS_PATH, &ka_stale);

    // Before owner's milestone (M1 < M2): `late-03` is not yet past due.
    validate_provisional_tags(&root, &ledger, "M1", &[])
        .expect("late-03 before owner milestone M2 must be allowed");

    // At owner's milestone (M2 == M2): fails with `reason=provisional-tag-past-due` naming file.
    let errs = validate_provisional_tags(&root, &ledger, "M2", &[])
        .expect_err("late-03 at owner milestone M2 must fail");
    assert!(
        errs.iter().any(|v| {
            v.reason == HarnessReason::ProvisionalTagPastDue
                && v.file == KNOWN_ANSWERS_PATH
                && v.tag == "late-03"
                && v.to_string().contains("reason=provisional-tag-past-due")
        }),
        "expected provisional-tag-past-due naming known_answers.toml, got: {errs:?}"
    );

    // Round-4 Review Note 1 (N41-KA): K41-01 in numbered row's `slug` passes, but in a
    // derivation file fails `provisional-tag-past-due`.
    let root_n41 = scratch_dir("n41_slug_note1");
    let ka_n41_ok = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}",
        ka_row_toml(&KaRowSpec {
            id: "KA-868",
            section: "§41",
            owner: "GATE-GAUNT-02",
            fixture: "fx-n41",
            case: "delivery register row",
            control_text: "ctrl",
            nc_list: &["NC-0001"],
            derivation: "docs/derivations/n41.md",
            due: "M1",
            slug: "K41-01",
        })
    );
    write_file(&root_n41, KNOWN_ANSWERS_PATH, &ka_n41_ok);
    validate_provisional_tags(&root_n41, &ledger, "M1", &[])
        .expect("N41-KA K41-01 kept in numbered row slug only must pass");

    write_file(
        &root_n41,
        "docs/derivations/n41.md",
        "# Derivation\nStill cites K41-01 in body.\n",
    );
    let n41_errs = validate_provisional_tags(&root_n41, &ledger, "M1", &[])
        .expect_err("K41-01 in derivation body must fail provisional-tag-past-due");
    assert!(
        n41_errs
            .iter()
            .any(|v| v.reason == HarnessReason::ProvisionalTagPastDue
                && v.file == "docs/derivations/n41.md"
                && v.tag == "K41-01"),
        "expected derivation failure for K41-01, got: {n41_errs:?}"
    );
}

#[test]
fn slug_field_not_a_stale_tag() {
    let root = scratch_dir("slug_exempt");
    let ledger = AllocationLedger::parse_str(
        r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "cx"
first = 385
last = 400
owner = "N38-CX"
section = "§38.17, §38.18"
count = 16
status = "reserved"
milestone = "M0"

[[block]]
registry = "cx"
first = 401
last = 409
owner = "N33-CX"
section = "§33.6, §33.17, §33.18"
count = 9
status = "filling"
milestone = "M1"
tags = ["suite-chord-bound"]
"#,
        ALLOCATIONS_PATH,
    )
    .expect("parse cx ledger");

    // 1. Numbered CX-401 with `slug = "suite-chord-bound"` PASSES.
    let cx_ok = format!(
        "schema = \"frob.gauntlet.counterexamples/1\"{}",
        cx_row_toml("CX-401", "§33.6", "N33-CX:chord-plant", "suite-chord-bound")
    );
    write_file(&root, COUNTEREXAMPLES_PATH, &cx_ok);
    validate_provisional_tags(&root, &ledger, "M1", &[])
        .expect("numbered CX-401 with slug = suite-chord-bound must pass");

    // 2. Same text as the `nc` reference of another row FAILS naming file and field.
    let ka_bad_nc = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}",
        ka_row_toml(&KaRowSpec {
            id: "KA-001",
            section: "§33.6",
            owner: "GATE-SUITE-01",
            fixture: "fx-suite",
            case: "suite row",
            control_text: "ctrl",
            nc_list: &["suite-chord-bound"],
            derivation: "docs/derivations/suite.md",
            due: "M1",
            slug: "",
        })
    );
    write_file(&root, KNOWN_ANSWERS_PATH, &ka_bad_nc);
    let nc_errs = validate_provisional_tags(&root, &ledger, "M1", &[])
        .expect_err("suite-chord-bound in control.nc must fail");
    assert!(
        nc_errs.iter().any(|v| {
            v.reason == HarnessReason::ProvisionalTagPastDue
                && v.file == KNOWN_ANSWERS_PATH
                && v.field.contains("control.nc")
                && v.tag == "suite-chord-bound"
        }),
        "expected failure naming known_answers.toml and control.nc, got: {nc_errs:?}"
    );

    // 3. Same text in a Rust test function name FAILS naming file and function.
    let root_test = scratch_dir("slug_in_test_name");
    write_file(&root_test, COUNTEREXAMPLES_PATH, &cx_ok);
    write_file(
        &root_test,
        "tests/suite_checks.rs",
        "#[test]\nfn check_suite_chord_bound() {}\n",
    );
    let test_errs = validate_provisional_tags(&root_test, &ledger, "M1", &[])
        .expect_err("suite-chord-bound in test function name must fail");
    assert!(
        test_errs.iter().any(|v| {
            v.reason == HarnessReason::ProvisionalTagPastDue
                && v.file == "tests/suite_checks.rs"
                && v.field.contains("check_suite_chord_bound")
        }),
        "expected failure naming tests/suite_checks.rs and fn name, got: {test_errs:?}"
    );
}

#[test]
fn plant_id_not_a_stale_tag() {
    let root = scratch_dir("plant_id_exempt");
    let ledger = AllocationLedger::parse_str(
        r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "cx"
first = 385
last = 400
owner = "N38-CX"
section = "§38.17, §38.18"
count = 16
status = "reserved"
milestone = "M0"

[[block]]
registry = "cx"
first = 401
last = 404
owner = "N18-CX"
section = "§18"
count = 4
status = "filling"
milestone = "M1"
tags = ["trac-arc", "trac-resid", "trac-lambda", "trac-mode"]
"#,
        ALLOCATIONS_PATH,
    )
    .expect("parse N18-CX ledger");

    // 1. Numbered CX-401 with slug="trac-resid" and plant="N18b-40:trac-resid",
    //    seeded control with target="N18b-40:trac-resid" and feature="trac-resid",
    //    and KA row whose control cell names "N18b-40:trac-resid" -> ALL PASS!
    let cx_doc = format!(
        "schema = \"frob.gauntlet.counterexamples/1\"{}",
        cx_row_toml("CX-401", "§18.19", "N18b-40:trac-resid", "trac-resid")
    );
    let ctrl_doc = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0901"
seed = "CX-401"
gate = ["GATE-TRAC-01"]
kind = "mutation"
target = "N18b-40:trac-resid"
defect = "drop traction residual bound"
expect = "test traction_residual ... FAILED"
feature = "trac-resid"
due = "M1"
state = "runnable"
"#;
    let ka_doc = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}",
        ka_row_toml(&KaRowSpec {
            id: "KA-387",
            section: "§18.19",
            owner: "GATE-TRAC-01",
            fixture: "fx-trac",
            case: "traction residual check",
            control_text: "Caught by planted defect N18b-40:trac-resid",
            nc_list: &["NC-0901"],
            derivation: "docs/derivations/trac.md",
            due: "M1",
            slug: "",
        })
    );
    write_file(&root, COUNTEREXAMPLES_PATH, &cx_doc);
    write_file(&root, CONTROLS_PATH, ctrl_doc);
    write_file(&root, KNOWN_ANSWERS_PATH, &ka_doc);
    write_file(
        &root,
        "docs/derivations/trac.md",
        "# Traction derivation\nAll rows refer to CX-401 cleanly.\n",
    );

    validate_provisional_tags(&root, &ledger, "M1", &[]).expect(
        "exempt plant id in CX plant, control target/feature, and KA control cell must pass",
    );

    // 2. Placing `trac-resid` in a derivation file's body FAILS naming the file.
    write_file(
        &root,
        "docs/derivations/trac.md",
        "# Traction derivation\nOld provisional tag trac-resid still lingers here.\n",
    );
    let errs = validate_provisional_tags(&root, &ledger, "M1", &[])
        .expect_err("trac-resid in derivation body must fail provisional-tag-past-due");
    assert!(
        errs.iter().any(|v| {
            v.reason == HarnessReason::ProvisionalTagPastDue
                && v.file == "docs/derivations/trac.md"
                && v.tag == "trac-resid"
        }),
        "expected failure naming docs/derivations/trac.md, got: {errs:?}"
    );
}

#[test]
fn property_random_requests_partition_interval() {
    let base_seed: u64 = env::var("FROB_TEST_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut rng = base_seed ^ 0xA110_C040_3840;

    for seq in 0..1_000usize {
        let mut ledger = AllocationLedger {
            schema: ALLOCATIONS_SCHEMA.to_owned(),
            blocks: vec![
                AllocBlock {
                    registry: RegistryKind::Ka,
                    first: Some(836),
                    last: Some(849),
                    owner: "N38-KA".to_owned(),
                    section: "§38.17, §38.18".to_owned(),
                    count: 14,
                    status: BlockStatus::Reserved,
                    void: Vec::new(),
                    milestone: Some("M0".to_owned()),
                    tags: Vec::new(),
                },
                AllocBlock {
                    registry: RegistryKind::Cx,
                    first: Some(385),
                    last: Some(400),
                    owner: "N38-CX".to_owned(),
                    section: "§38.17, §38.18".to_owned(),
                    count: 16,
                    status: BlockStatus::Reserved,
                    void: Vec::new(),
                    milestone: Some("M0".to_owned()),
                    tags: Vec::new(),
                },
            ],
        };

        let n_reqs = ((splitmix64(&mut rng) % 12) + 1) as usize;
        let mut expected_ka_total = 14u64;
        let mut expected_cx_total = 16u64;

        for r in 0..n_reqs {
            let kind = if (splitmix64(&mut rng) & 1) == 0 {
                RegistryKind::Ka
            } else {
                RegistryKind::Cx
            };
            let count = (splitmix64(&mut rng) % 25) + 1;
            let ch = ((splitmix64(&mut rng) % 30) + 10) as u32;
            match kind {
                RegistryKind::Ka => expected_ka_total += count,
                RegistryKind::Cx => expected_cx_total += count,
            }
            ledger.blocks.push(AllocBlock {
                registry: kind,
                first: None,
                last: None,
                owner: format!("N{ch}-{}-{seq}-{r}", kind.as_str().to_uppercase()),
                section: format!("§{ch}"),
                count,
                status: BlockStatus::Reserved,
                void: Vec::new(),
                milestone: Some("M1".to_owned()),
                tags: Vec::new(),
            });
        }

        let rep = issue_pending(&mut ledger, "prop.toml")
            .unwrap_or_else(|e| panic!("seq {seq} issue failed: {e}"));
        assert_eq!(rep.ka_next_free, FIRST_FREE_KA + expected_ka_total);
        assert_eq!(rep.cx_next_free, FIRST_FREE_CX + expected_cx_total);

        // Verify exact partition with zero overlap and zero gap for both families.
        for (kind, expected_total) in [
            (RegistryKind::Ka, expected_ka_total),
            (RegistryKind::Cx, expected_cx_total),
        ] {
            let mut covered = BTreeSet::new();
            for b in ledger.blocks.iter().filter(|b| b.registry == kind) {
                let lo = b.first.expect("issued first");
                let hi = b.last.expect("issued last");
                assert_eq!(hi - lo + 1, b.count);
                for n in lo..=hi {
                    assert!(
                        covered.insert(n),
                        "seq {seq}: overlapping number {n} in {kind}"
                    );
                }
            }
            assert_eq!(covered.len() as u64, expected_total);
            assert_eq!(*covered.iter().next().unwrap(), kind.first_free());
            assert_eq!(
                *covered.iter().next_back().unwrap(),
                kind.first_free() + expected_total - 1
            );
        }

        // Idempotent second run.
        let before = ledger.to_canonical_toml();
        let rep2 = issue_pending(&mut ledger, "prop.toml").expect("idempotent second run");
        assert!(rep2.newly_issued.is_empty());
        assert_eq!(ledger.to_canonical_toml(), before);
    }
}

#[test]
fn metamorphic_block_permutation_and_determinism() {
    let mut base = AllocationLedger::parse_str(
        r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 849
owner = "N38-KA"
section = "§38.17, §38.18"
count = 14
status = "reserved"

[[block]]
registry = "ka"
first = 850
last = 867
owner = "N25-KA"
section = "§25.29"
count = 18
status = "filling"

[[block]]
registry = "cx"
first = 385
last = 400
owner = "N38-CX"
section = "§38.17, §38.18"
count = 16
status = "reserved"

[[block]]
registry = "cx"
first = 401
last = 404
owner = "N18-CX"
section = "§18"
count = 4
status = "reserved"
"#,
        ALLOCATIONS_PATH,
    )
    .expect("parse base");

    let expected = validate_ledger(&base, ALLOCATIONS_PATH).expect("base validates");

    // Reversing and rotating `[[block]]` order produces the exact same verdict and report.
    base.blocks.reverse();
    let rev = validate_ledger(&base, ALLOCATIONS_PATH).expect("reversed validates");
    assert_eq!(rev, expected);

    base.blocks.rotate_left(1);
    let rot = validate_ledger(&base, ALLOCATIONS_PATH).expect("rotated validates");
    assert_eq!(rot, expected);

    // Determinism lane: identical output twice.
    let toml_a = base.to_canonical_toml();
    let toml_b = base.to_canonical_toml();
    assert_eq!(toml_a, toml_b);

    // Invalid (overlapping) ledger also stays refused under permutation.
    let mut bad = AllocationLedger::parse_str(
        r#"schema = "frob.gauntlet.alloc/1"

[[block]]
registry = "ka"
first = 836
last = 849
owner = "N38-KA"
section = "§38.17"
count = 14
status = "reserved"

[[block]]
registry = "ka"
first = 845
last = 855
owner = "N25-KA"
section = "§25.29"
count = 11
status = "reserved"
"#,
        "bad.toml",
    )
    .expect("parse bad");
    let e1 = validate_ledger(&bad, "bad.toml").expect_err("overlap fails");
    bad.blocks.reverse();
    let e2 = validate_ledger(&bad, "bad.toml").expect_err("permuted overlap still fails");
    assert_eq!(e1.reason, e2.reason);
}

// ============================================================================
// 2. Workspace / scratch validator hook for scripts/e2e/registry_allocations.sh
// ============================================================================

#[test]
fn validate_workspace_root() {
    let root = workspace_root();
    let ledger = AllocationLedger::load(&root).unwrap_or_else(|e| panic!("{e}"));
    let report =
        registry_alloc::validate(&ledger, ALLOCATIONS_PATH).unwrap_or_else(|e| panic!("{e}"));

    let mut ka_opts = ValidationOptions::for_root(&root);
    ka_opts.check_second_files = false;
    ka_opts.allocations = Some(&ledger);
    if root.join(KNOWN_ANSWERS_PATH).exists() {
        load_and_validate_ka(&root, &ka_opts).unwrap_or_else(|e| panic!("{e}"));
    }

    if root.join(COUNTEREXAMPLES_PATH).exists() {
        let (cxs, _) = Counterexamples::load(&root).unwrap_or_else(|e| panic!("{e}"));
        let mut cx_opts = CxValidationOptions::for_root(&root);
        cx_opts.allocations = Some(&ledger);
        validate_cx(&cxs, &cx_opts).unwrap_or_else(|errs| {
            let lines: Vec<String> = errs.iter().map(ToString::to_string).collect();
            panic!("{}", lines.join("\n"));
        });
    }

    let check_ms = env::var("FROB_ALLOCATIONS_MILESTONE").unwrap_or_else(|_| "M0".to_owned());
    let extra_tags: Vec<ProvisionalTagSpec> = env::var("FROB_ALLOCATIONS_EXTRA_TAG")
        .ok()
        .and_then(|raw| {
            // Format: "<registry>:<owner>:<milestone>:<tag>"
            let parts: Vec<&str> = raw.splitn(4, ':').collect();
            if parts.len() == 4 {
                Some(ProvisionalTagSpec {
                    registry: RegistryKind::parse(parts[0])?,
                    owner: parts[1].to_owned(),
                    milestone: parts[2].to_owned(),
                    tag: parts[3].to_owned(),
                })
            } else {
                None
            }
        })
        .into_iter()
        .collect();

    if let Err(violations) = validate_provisional_tags(&root, &ledger, &check_ms, &extra_tags) {
        let lines: Vec<String> = violations.iter().map(ToString::to_string).collect();
        panic!("{}", lines.join("\n"));
    }

    for blk in report.ka_blocks.iter().chain(report.cx_blocks.iter()) {
        writeln!(
            std::io::stdout(),
            "ALLOC_BLOCK registry={} owner={} first={} last={} count={} status={}",
            blk.registry.as_str(),
            blk.owner,
            blk.first,
            blk.last,
            blk.count,
            blk.status.as_str()
        )
        .unwrap();
    }
    writeln!(
        std::io::stdout(),
        "ALLOC_SUMMARY ka_blocks={} cx_blocks={} ka_next_free={} cx_next_free={}",
        report.ka_blocks.len(),
        report.cx_blocks.len(),
        report.ka_next_free,
        report.cx_next_free
    )
    .unwrap();
}

// ============================================================================
// 3. Documented allocator tool (`--ignored issue`, ADR-GAUNT-01)
// ============================================================================

#[test]
#[ignore = "invoked explicitly via `cargo test -p frob-conformance --test registry_allocations -- --ignored issue`"]
fn issue() {
    let root = workspace_root();
    let alloc_path = root.join(ALLOCATIONS_PATH);
    let mut ledger = AllocationLedger::load(&root).unwrap_or_else(|e| panic!("{e}"));
    let before = ledger.to_canonical_toml();
    let report = issue_pending(&mut ledger, ALLOCATIONS_PATH).unwrap_or_else(|e| panic!("{e}"));
    let after = ledger.to_canonical_toml();

    if !report.newly_issued.is_empty() && after != before {
        fs::write(&alloc_path, after.as_bytes()).unwrap_or_else(|e| {
            panic!("failed writing {}: {e}", alloc_path.display());
        });
    }

    let table = report.format_tag_table();
    if !table.is_empty() {
        write!(std::io::stdout(), "{table}").unwrap();
    }
    writeln!(
        std::io::stdout(),
        "ALLOC_ISSUE newly_issued={} ka_next_free={} cx_next_free={}",
        report.newly_issued.len(),
        report.ka_next_free,
        report.cx_next_free
    )
    .unwrap();

    // Ensure `KnownAnswers` stays referenced cleanly in the binary.
    let _ = KnownAnswers::default();
}
