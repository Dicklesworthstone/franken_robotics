//! The golden layer of Appendix L (`NJL-07`): manifest, identity map, field classes, the eight facts of
//! the story and the rule for blessing.
//!
//! The tests work on temporary copies of two directories below `tests/data`. `golden_appendix_l` is a
//! synthetic tree with the fields that the facts read, at the values that Appendix L prints.
//! `golden_appendix_l_logs` holds five logs that `frob-e2e` wrote for a script that reports two
//! identities of L.1 and computes neither.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use frob_conformance::e2e::json::{self, JsonValue};
use frob_conformance::e2e::sha256::sha256_hex;
use frob_conformance::golden::bless::{Request, bless};
use frob_conformance::golden::fields::{Class, FieldRules, Mismatch};
use frob_conformance::golden::story::{self, FactResult, Outcome};
use frob_conformance::golden::{
    FIELDS, GOLDEN_DIR, IDENTITIES, IdentityMap, Layer, MANIFEST, Tree, run_cli,
};

const DESIGN: &str = "L1/quad-tray.resolved.fbot.json";
const PLAN: &str = "L8/plan.specimen.json";
const PLAN_RESOLVED: &str = "L8/plan.resolved.json";
const ENTRY_E2: &str = "L7/e2.specimen.frobcert.json";

fn package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A temporary copy of the test tree, removed at the end of its test.
struct Copy {
    dir: PathBuf,
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create a directory of the copy");
    for entry in fs::read_dir(from).expect("read the test tree") {
        let path = entry.expect("read an entry").path();
        let target = to.join(path.file_name().expect("a name"));
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            fs::copy(&path, &target).expect("copy a file");
        }
    }
}

impl Copy {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("frob-golden-{}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        copy_dir(&package().join("tests/data/golden_appendix_l"), &dir);
        Self { dir }
    }

    fn load(&self) -> Tree {
        Tree::load(&self.dir).expect("manifest and map are valid")
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.dir.join(rel)).expect("read a golden file")
    }

    /// Replace the one occurrence of `old`, without touching the manifest.
    fn edit(&self, rel: &str, old: &str, new: &str) {
        let text = self.read(rel);
        assert_eq!(text.matches(old).count(), 1, "{rel}: {old}");
        fs::write(self.dir.join(rel), text.replace(old, new)).expect("write a golden file");
    }

    /// The same, with the new hash entered in the manifest: a change that somebody means to make.
    fn enter(&self, rel: &str, old: &str, new: &str) {
        let before = sha256_hex(self.read(rel).as_bytes());
        self.edit(rel, old, new);
        self.edit(MANIFEST, &before, &sha256_hex(self.read(rel).as_bytes()));
        if rel.contains(".specimen.") {
            let mut tree = self.load();
            tree.resolve(&self.dir, None).expect("resolve the specimen");
        }
    }

    /// Path and reason of every finding.
    fn findings(&self) -> Vec<(String, &'static str)> {
        let found = self.load().check(&self.dir, None);
        found.into_iter().map(|(p, e)| (p, e.reason)).collect()
    }

    fn facts(&self) -> Vec<FactResult> {
        story::evaluate(&self.load(), &self.dir)
    }

    /// The fact fails in the named comparisons, and the seven others still pass.
    fn only_fails(&self, number: u8, names: &[&str]) {
        for fact in self.facts() {
            let failed: Vec<&str> = fact
                .checks
                .iter()
                .filter(|c| !c.holds())
                .map(|c| c.name.as_str())
                .collect();
            if fact.number == number {
                assert_eq!(fact.outcome, Outcome::Fail, "{fact:?}");
                assert_eq!(failed, names, "{fact:?}");
            } else {
                assert_eq!(
                    (&fact.outcome, failed.len()),
                    (&Outcome::Pass, 0),
                    "{fact:?}"
                );
            }
        }
    }

    /// The fact passes, and it compared these values.
    fn compared(&self, number: u8, values: &[(&str, &str)]) {
        let facts = self.facts();
        let fact = facts.iter().find(|f| f.number == number).expect("the fact");
        assert_eq!(fact.outcome, Outcome::Pass, "{fact:?}");
        for (name, value) in values {
            let check = fact.checks.iter().find(|c| c.name == *name);
            let check = check.unwrap_or_else(|| panic!("no comparison `{name}` in {fact:?}"));
            assert_eq!(
                (check.observed.as_str(), check.expected.as_str()),
                (*value, *value)
            );
        }
    }
}

fn full(tree: &Tree, abbrev: &str) -> String {
    tree.identities
        .get(abbrev)
        .expect("a row of the map")
        .full
        .clone()
}

// ---------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------

#[test]
fn manifest_hashes_match() {
    let copy = Copy::new();
    assert_eq!(copy.findings(), []);
    let tree = copy.load();
    assert_eq!(tree.manifest.files.len(), 17);
    assert_eq!(tree.manifest.render(), copy.read(MANIFEST));
    assert_eq!(tree.identities.render(), copy.read(IDENTITIES));

    // The real tree is valid at every commit, however many artifacts it holds.
    let real = package().join("../..").join(GOLDEN_DIR);
    let tree = Tree::load(&real).expect("the committed manifest and map are valid");
    assert!(
        tree.check(&real, None).is_empty(),
        "{:?}",
        tree.check(&real, None)
    );
    for fact in story::evaluate(&tree, &real) {
        assert_ne!(fact.outcome, Outcome::Fail, "{fact:?}");
    }
}

#[test]
fn manifest_detects_changed_specimen() {
    let copy = Copy::new();
    copy.edit(PLAN, "\"n\": 64", "\"n\": 65");
    assert_eq!(copy.findings(), [(PLAN.to_owned(), "golden-changed")]);
    // `resolve` does not carry a change into the resolved layer that nobody entered.
    let refused = copy
        .load()
        .resolve(&copy.dir, None)
        .expect_err("a changed specimen");
    assert_eq!(refused.reason, "golden-changed");
}

#[test]
fn manifest_lists_every_file() {
    let copy = Copy::new();
    fs::write(copy.dir.join("L8/notes.json"), "{}\n").expect("write");
    assert_eq!(
        copy.findings(),
        [("L8/notes.json".to_owned(), "golden-unlisted")]
    );
    fs::remove_file(copy.dir.join("L8/notes.json")).expect("remove");
    fs::remove_file(copy.dir.join(DESIGN)).expect("remove");
    let found = copy.findings();
    assert_eq!(found, [(DESIGN.to_owned(), "golden-missing")]);
}

// ---------------------------------------------------------------------------
// Identities
// ---------------------------------------------------------------------------

#[test]
fn identity_pattern_lenient() {
    // Printed form in a specimen: accepted. The same text in a resolved file: refused.
    let copy = Copy::new();
    assert!(copy.read(PLAN).contains("\"d:7a3e…\""));
    let tree = copy.load();
    let design = full(&tree, "d:7a3e…");
    copy.enter(PLAN_RESOLVED, &format!("\"{design}\""), "\"d:7a3e…\"");
    let found = copy.findings();
    let reasons: BTreeSet<&str> = found.iter().map(|(_, reason)| *reason).collect();
    assert!(reasons.contains("resolved-abbreviated"), "{found:?}");

    // An abbreviation stands for 64 lower-case digits behind its own prefix, and for nothing else.
    let row = tree.identities.get("d:7a3e…").expect("a row").clone();
    let digits = design.trim_start_matches("d:");
    assert!(row.admits(&design));
    for wrong in [
        "d:7a3e…".to_owned(),
        format!("m:{digits}"),
        format!("d:{}", &digits[1..]),
        format!("d:{}", digits.to_uppercase()),
        format!("{design}0"),
        String::new(),
    ] {
        assert!(!row.admits(&wrong), "{wrong}");
    }

    // An abbreviation that the map lacks is refused, also as the tail of a longer one.
    for unknown in ["d:ffff…", "split:d:7a3e…"] {
        let copy = Copy::new();
        let before = sha256_hex(copy.read(PLAN).as_bytes());
        copy.edit(PLAN, "\"d:7a3e…\"", &format!("\"{unknown}\""));
        copy.edit(MANIFEST, &before, &sha256_hex(copy.read(PLAN).as_bytes()));
        let refused = copy
            .load()
            .resolve(&copy.dir, None)
            .expect_err("an unknown abbreviation");
        assert_eq!(refused.reason, "abbreviation-unknown");
        assert!(refused.message.contains(unknown), "{}", refused.message);
    }
}

#[test]
fn one_identity_per_abbreviation() {
    let copy = Copy::new();
    let tree = copy.load();
    let design = full(&tree, "d:7a3e…");
    let map = copy.read(IDENTITIES);

    // A second row for the same abbreviation.
    let from = map
        .find("\n[[identity]]\nabbrev = \"d:7a3e…\"")
        .expect("the row");
    let row = &map[from..map[from + 1..].find("\n[[").expect("a next row") + from + 1];
    let other = format!("d:{}", "1".repeat(64));
    let doubled = map.replacen(row, &format!("{row}{}", row.replace(&design, &other)), 1);
    let refused = IdentityMap::parse(&doubled).expect_err("two values");
    assert_eq!(refused.reason, "identity-second-value");
    assert!(refused.message.contains(&design) && refused.message.contains(&other));

    // Two abbreviations of one digest, `q:3c9d…` and `b3:3c9d…`, with different values.
    let query = full(&tree, "q:3c9d…");
    let split = map.replacen(&query, &format!("q:{}", "2".repeat(64)), 1);
    let refused = IdentityMap::parse(&split).expect_err("one digest with two values");
    assert_eq!(refused.reason, "identity-second-value");

    // An identity that no blessing sets.
    let typed = map.replacen("set = [\"d:7a3e…\", ", "set = [", 1);
    assert_ne!(typed, map);
    let refused = IdentityMap::parse(&typed).expect_err("an identity without a blessing");
    assert_eq!(refused.reason, "identity-map-invalid");
}

// ---------------------------------------------------------------------------
// Resolve
// ---------------------------------------------------------------------------

#[test]
fn resolve_replaces_every_abbreviation() {
    let copy = Copy::new();
    let tree = copy.load();
    let resolved: Vec<String> = tree
        .manifest
        .files
        .iter()
        .filter(|f| f.path.contains(".specimen."))
        .map(|f| f.path.replace(".specimen.", ".resolved."))
        .collect();
    assert_eq!(resolved.len(), 4);
    let committed: Vec<String> = resolved.iter().map(|p| copy.read(p)).collect();
    let manifest = copy.read(MANIFEST);

    // The files come back byte for byte, also when they and their rows are gone.
    let mut bare = tree;
    bare.manifest.files.retain(|f| !resolved.contains(&f.path));
    for path in &resolved {
        fs::remove_file(copy.dir.join(path)).expect("remove a resolved file");
    }
    assert_eq!(bare.resolve(&copy.dir, None).expect("resolve"), resolved);
    for (path, before) in resolved.iter().zip(&committed) {
        let text = copy.read(path);
        assert!(!text.contains('…'), "{path} is abbreviated");
        assert_eq!(&text, before, "{path}");
    }
    assert_eq!(copy.findings(), []);

    // A second run changes nothing.
    copy.load().resolve(&copy.dir, None).expect("resolve again");
    assert_eq!(copy.read(MANIFEST), manifest);
    for (path, before) in resolved.iter().zip(&committed) {
        assert_eq!(&copy.read(path), before, "{path}");
    }
}

/// Take the blessing of L.1 back, so that its two identities are empty.
fn unblessed(copy: &Copy) -> Tree {
    let mut tree = copy.load();
    for row in &mut tree.identities.rows {
        if row.defined_by == "L1" {
            row.full.clear();
            row.blessed = Default::default();
        }
    }
    tree.identities.blessings.retain(|b| b.artifact != "L1");
    fs::write(copy.dir.join(IDENTITIES), tree.identities.render()).expect("write the map");
    copy.load()
}

#[test]
fn resolve_refuses_empty_identity() {
    let copy = Copy::new();
    let mut tree = unblessed(&copy);
    let before = copy.read(PLAN_RESOLVED);
    // The specimen of L.6 needs neither identity, and still nothing is written.
    copy.edit("L6/kitchen-tray.resolved.fmcw.json", "\"dry\"", "\"wet\"");
    let world = copy.read("L6/kitchen-tray.resolved.fmcw.json");
    let refused = tree
        .resolve(&copy.dir, None)
        .expect_err("two empty identities");
    assert_eq!(refused.reason, "identity-empty");
    assert!(
        refused.message.contains("d:7a3e… d:c05b…") || refused.message.contains("d:c05b… d:7a3e…")
    );
    assert_eq!(copy.read(PLAN_RESOLVED), before);
    assert_eq!(copy.read("L6/kitchen-tray.resolved.fmcw.json"), world);
}

// ---------------------------------------------------------------------------
// Field classes
// ---------------------------------------------------------------------------

#[test]
fn field_classes_default_exact() {
    let copy = Copy::new();
    let tree = copy.load();
    let rules = FieldRules::parse(&copy.read(&format!("L8/{FIELDS}"))).expect("the field classes");
    let golden = copy.read(PLAN_RESOLVED);
    let compare = |text: &str| {
        rules
            .compare(
                &tree,
                &copy.dir,
                "L8",
                "plan.resolved.json",
                text.as_bytes(),
            )
            .expect("both sides are readable")
    };
    let same = compare(&golden);
    assert_eq!(same.mismatches, []);
    assert_eq!(same.compared, [8, 1, 2, 2]);
    // The rule for `/estimate/interval_90` holds although the one above it is illustrative.
    let missing: Vec<(String, Class)> = compare(&golden.replace("\"estimate\":", "\"guess\":"))
        .mismatches
        .into_iter()
        .map(|m| (m.pointer, m.class))
        .collect();
    assert_eq!(
        missing,
        [
            ("/estimate/interval_90".to_owned(), Class::Structural),
            ("/guess".to_owned(), Class::Exact)
        ]
    );

    let one = |old: &str, new: &str| -> Vec<(String, Class)> {
        assert_eq!(golden.matches(old).count(), 1, "{old}");
        let found = compare(&golden.replace(old, new)).mismatches;
        found
            .into_iter()
            .map(|m: Mismatch| (m.pointer, m.class))
            .collect()
    };
    // No row names `/study/n`, so it is exact.
    assert_eq!(
        one("\"n\": 64", "\"n\": 65"),
        [("/study/n".to_owned(), Class::Exact)]
    );
    assert_eq!(
        one("\"margin\": \"0.05\"", "\"margin\": \"0.050\""),
        [("/study/margin".to_owned(), Class::Exact)]
    );
    // Any number from 1 to 1,000 has the right shape here, and a text has not.
    assert_eq!(one("[78, 121]", "[80, 119]"), []);
    let bound = || [("/estimate/interval_90/0".to_owned(), Class::Structural)];
    assert_eq!(one("[78, 121]", "[0, 121]"), bound());
    assert_eq!(one("[78, 121]", "[\"soon\", 121]"), bound());
    // An illustrative number is listed and never compared.
    assert_eq!(one("\"gpu_s\": 96", "\"gpu_s\": 97"), []);
    // An identity has to be the one of the map.
    let design = full(&tree, "d:7a3e…");
    let other = format!("d:{}", "3".repeat(64));
    assert_eq!(
        one(&design, &other),
        [("/designs/A".to_owned(), Class::Identity)]
    );
    // A field too many and a field too few.
    assert_eq!(
        one("\"n\": 64", "\"n\": 64, \"m\": 1"),
        [("/study/m".to_owned(), Class::Exact)]
    );
    assert_eq!(
        one("\"n\": 64,", ""),
        [("/study/n".to_owned(), Class::Exact)]
    );

    for (bad, why) in [
        ("class = \"rough\"", "unknown class"),
        (
            "class = \"exact\"\nmin = \"1\"",
            "a range on an exact field",
        ),
    ] {
        let text = format!(
            "schema = \"frob.golden-fields/1\"\n[[field]]\nfile = \"a.json\"\npointer = \"/a\"\n{bad}\n"
        );
        assert_eq!(
            FieldRules::parse(&text).expect_err(why).reason,
            "fields-invalid"
        );
    }
}

// ---------------------------------------------------------------------------
// The story
// ---------------------------------------------------------------------------

#[test]
fn story_fact_1_cell_centre() {
    let copy = Copy::new();
    copy.compared(
        1,
        &[
            ("v is the centre of the cell", "7"),
            ("r is the centre of the cell", "47/20"),
        ],
    );
    copy.enter(DESIGN, "\"1/7 m\"", "\"1/6 m\"");
    copy.only_fails(1, &["v is the centre of the cell"]);
}

#[test]
fn story_fact_2_module_equals_limb() {
    let copy = Copy::new();
    copy.compared(
        2,
        &[
            ("links", "R R R foot"),
            ("conductance that the modules assume", "8/5 W/K"),
        ],
    );
    copy.enter("L2/leg-3r-qdd.resolved.fmodule.json", "0.4 W/K", "0.5 W/K");
    copy.only_fails(2, &["conductance that the modules assume"]);

    let copy = Copy::new();
    copy.enter(
        "L2/leg-3r-qdd.resolved.fmodule.json",
        "\"2 mm\"",
        "\"3 mm\"",
    );
    copy.only_fails(2, &["links that differ"]);
}

#[test]
fn story_fact_3_study_defaults() {
    let copy = Copy::new();
    copy.compared(
        3,
        &[("n of the study", "64"), ("margin of the study", "1/20")],
    );
    copy.enter(PLAN, "\"n\": 64", "\"n\": 96");
    copy.only_fails(3, &["n of the study"]);
}

#[test]
fn story_fact_4_margin() {
    // (12 - 17.04) / 12 = -0.42 = -21/50.
    let copy = Copy::new();
    copy.compared(4, &[("margin", "-21/50")]);
    copy.enter("L6/invariants.expect.json", "17.04 deg", "17.05 deg");
    copy.only_fails(4, &["margin"]);
}

#[test]
fn story_fact_5_three_edits() {
    let world = "L6/kitchen-tray.specimen.fmcw.json";
    let last = "\"from\": \"0.50\", \"to\": \"0.80\"}";
    let copy = Copy::new();
    copy.compared(5, &[("edits", "3")]);
    let fourth = ", {\"op\": \"set\", \"path\": \"/payloads/tray/film\", \"from\": \"dry\", \"to\": \"wet\"}";
    copy.enter(world, last, &format!("{last}{fourth}"));
    let facts = copy.facts();
    assert_eq!(facts[4].outcome, Outcome::Fail, "{:?}", facts[4]);
    let edits = facts[4]
        .checks
        .iter()
        .find(|c| c.name == "edits")
        .expect("the count");
    assert_eq!(
        (edits.observed.as_str(), edits.expected.as_str()),
        ("4", "3")
    );
    assert!(
        facts
            .iter()
            .all(|f| f.number == 5 || f.outcome == Outcome::Pass)
    );

    // The interventions take back what the edits did, and not something else.
    let copy = Copy::new();
    copy.enter(
        "L9/session.expect.json",
        "closer_torque := 14 N·m",
        "closer_torque := 19 N·m",
    );
    copy.only_fails(5, &["interventions of the session"]);
}

#[test]
fn story_fact_6_partition_thirteen() {
    let copy = Copy::new();
    copy.compared(
        6,
        &[
            ("load vertices at v = 8", "4"),
            ("cells of the answer", "13"),
        ],
    );
    // One newton moved in the first of the four load vertices.
    copy.enter(
        ENTRY_E2,
        "[[\"88\", \"1\"], [\"32\"",
        "[[\"87\", \"1\"], [\"33\"",
    );
    let facts = copy.facts();
    assert_eq!(facts[5].outcome, Outcome::Fail, "{:?}", facts[5]);
    let failed: Vec<_> = facts[5].checks.iter().filter(|c| !c.holds()).collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(
        failed[0].name.starts_with("forces at load vertex"),
        "{failed:?}"
    );
    assert!(
        facts
            .iter()
            .all(|f| f.number == 6 || f.outcome == Outcome::Pass)
    );

    let copy = Copy::new();
    copy.enter("L7/listing.specimen.json", "        \"c:06b\",\n", "");
    copy.only_fails(6, &["cells of the partition"]);
}

#[test]
fn story_fact_7_receipt_index() {
    let copy = Copy::new();
    copy.compared(
        7,
        &[
            ("index of the receipt", "1"),
            ("units of the receipt", "200"),
        ],
    );
    copy.enter("L9/session.expect.json", "\"index\": 1", "\"index\": 2");
    copy.only_fails(7, &["index of the receipt"]);
}

#[test]
fn story_fact_8_load_path() {
    let copy = Copy::new();
    copy.compared(8, &[("names that are no body of the design", "")]);
    copy.enter(
        "L5/pass_counter_stop.resolved.fenergy.json",
        "leg_rr",
        "leg_br",
    );
    copy.only_fails(8, &["names that are no body of the design"]);
}

#[test]
fn fact_not_due_when_artifact_missing() {
    let copy = Copy::new();
    let mut tree = copy.load();
    tree.manifest.files.retain(|f| f.artifact != "L2");
    fs::write(copy.dir.join(MANIFEST), tree.manifest.render()).expect("write the manifest");
    fs::remove_dir_all(copy.dir.join("L2")).expect("remove L.2");
    let facts = copy.facts();
    assert_eq!(facts[1].outcome, Outcome::NotDue(vec!["L2"]));
    assert!(facts[1].checks.is_empty());
    assert!(
        facts
            .iter()
            .all(|f| f.number == 2 || f.outcome == Outcome::Pass)
    );
    let (code, out) = tool(&["check", "--story", "--dir", &copy.dir.to_string_lossy()]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("fact 2: not-due, L2 missing"), "{out}");
    assert!(out.contains("7 passed, 0 failed, 1 not due"), "{out}");
}

// ---------------------------------------------------------------------------
// Blessing
// ---------------------------------------------------------------------------

fn log(kind: &str) -> PathBuf {
    package().join(format!("tests/data/golden_appendix_l_logs/{kind}.ndjson"))
}

fn request(log: &Path) -> Request<'_> {
    Request {
        artifact: "L1",
        log,
        reviewed_by: "reviewer",
        implemented_by: "author, second-author",
    }
}

#[test]
fn bless_refusals() {
    let copy = Copy::new();
    let mut tree = unblessed(&copy);
    let before = copy.read(IDENTITIES);
    let clean = log("clean");
    let mut refuse = |request: Request<'_>, reason: &str| {
        let refused = bless(&mut tree, &copy.dir, request).expect_err(reason);
        assert_eq!(refused.reason, reason, "{}", refused.message);
        assert_eq!(copy.read(IDENTITIES), before, "{reason}: the map changed");
    };
    for (kind, reason) in [
        ("dirty", "bless-dirty-commit"),
        ("failed", "bless-failed-log"),
        ("small", "bless-small-mode"),
        ("private", "bless-private-log"),
    ] {
        refuse(request(&log(kind)), reason);
    }
    let by = |reviewed_by| Request {
        reviewed_by,
        ..request(&clean)
    };
    refuse(by("second-author"), "bless-self");
    refuse(by("reviewer, session:author"), "bless-self");
    refuse(by(" "), "bless-session-unknown");
    refuse(
        Request {
            implemented_by: "",
            ..request(&clean)
        },
        "bless-session-unknown",
    );
    refuse(
        Request {
            artifact: "L3",
            ..request(&clean)
        },
        "bless-not-defined-here",
    );

    // A log that was edited after the run.
    let text = fs::read_to_string(&clean).expect("read the clean log");
    let forged = copy.dir.join("forged.ndjson");
    fs::write(
        &forged,
        text.replace("\"title\":\"Identities", "\"title\":\"Two identities"),
    )
    .expect("write");
    refuse(request(&forged), "bless-log-invalid");
}

#[test]
fn bless_records_who_and_from_what() {
    let copy = Copy::new();
    let mut tree = unblessed(&copy);
    let clean = log("clean");
    let record = bless(&mut tree, &copy.dir, request(&clean)).expect("a valid blessing");
    let bytes = fs::read(&clean).expect("read the log");
    assert_eq!(record.set, ["d:7a3e…", "d:c05b…"]);
    assert_eq!(
        (record.by.as_str(), record.log.as_str()),
        ("reviewer", sha256_hex(&bytes).as_str())
    );
    assert!(record.replaced.is_empty());
    let loaded = copy.load();
    assert_eq!(loaded.identities.blessings.last(), Some(&record));
    // The identities are those of the committed tree, so its resolved files are right again.
    assert_eq!(copy.findings(), []);

    // A later blessing with another value names the one that it replaced.
    let old = full(&loaded, "d:7a3e…");
    let other = format!("d:{}", "4".repeat(64));
    let body = fs::read_to_string(&clean)
        .expect("read")
        .replace(&old, &other);
    let later = copy.dir.join("later.ndjson");
    fs::write(&later, sealed(&body)).expect("write");
    let record = bless(&mut tree, &copy.dir, request(&later)).expect("a second blessing");
    assert_eq!(record.replaced, [format!("d:7a3e… = {old}")]);
    fs::remove_file(&later).expect("remove");
    // Until `resolve` runs again, the resolved plan holds an identity that the map no longer has.
    let stale = [
        (PLAN.to_owned(), "resolved-stale"),
        (format!("L8/{FIELDS}"), "fields-invalid"),
    ];
    assert_eq!(copy.findings(), stale);
    tree.resolve(&copy.dir, None).expect("resolve");
    assert_eq!(copy.findings(), []);
    assert!(copy.read(PLAN_RESOLVED).contains(&other));
}

#[test]
fn map_names_the_users_of_an_identity() {
    // The plan prints the design of L.1. A map that does not say so, or that says more, is refused.
    for (old, new) in [
        (
            "defined_by = \"L1\"\nused_by = [\"L8\"]",
            "defined_by = \"L1\"\nused_by = []",
        ),
        (
            "defined_by = \"L4\"\nused_by = []",
            "defined_by = \"L4\"\nused_by = [\"L8\"]",
        ),
    ] {
        let copy = Copy::new();
        let map = copy.read(IDENTITIES);
        fs::write(copy.dir.join(IDENTITIES), map.replacen(old, new, 1)).expect("write the map");
        assert_eq!(
            copy.findings(),
            [(IDENTITIES.to_owned(), "identity-map-invalid")]
        );
    }
}

/// Renew the hash with which the last line of a log covers the lines before it.
fn sealed(log: &str) -> String {
    let at = log.trim_end().rfind('\n').expect("more than one line") + 1;
    let (body, summary) = log.split_at(at);
    let last = json::parse_strict(summary.trim_end()).expect("the summary");
    let old = last
        .get("body_sha256")
        .and_then(JsonValue::as_str)
        .expect("its hash");
    format!(
        "{body}{}",
        summary.replace(old, &sha256_hex(body.as_bytes()))
    )
}

// ---------------------------------------------------------------------------
// The tool
// ---------------------------------------------------------------------------

fn tool(args: &[&str]) -> (u8, String) {
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_cli(&args, &mut out, &mut err);
    out.extend(err);
    (code, String::from_utf8(out).expect("UTF-8"))
}

#[test]
fn tool_reports_and_exit_codes() {
    let copy = Copy::new();
    let dir = copy.dir.to_string_lossy().into_owned();
    let (code, out) = tool(&["check", "--story", "--json", "--dir", &dir]);
    assert_eq!(code, 0, "{out}");
    let report = json::parse_strict(out.trim()).expect("one JSON object");
    let facts = report
        .get("facts")
        .and_then(JsonValue::as_array)
        .expect("facts");
    assert_eq!(facts.len(), 8);
    let count = |outcome: &str| {
        let of = |f: &&JsonValue| f.get("outcome").and_then(JsonValue::as_str) == Some(outcome);
        facts.iter().filter(of).count()
    };
    assert_eq!((count("pass"), count("fail")), (8, 0));

    copy.enter(DESIGN, "\"1/7 m\"", "\"1/6 m\"");
    let (code, out) = tool(&["check", "--story", "--dir", &dir]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("fact 1: fail"), "{out}");
    let (code, _) = tool(&["check", "--dir", &dir]);
    assert_eq!(code, 0, "without --story the files alone are checked");

    for wrong in [
        &["check", "--artifact", "L10"][..],
        &["bless"],
        &["improve"],
        &[],
    ] {
        assert_eq!(tool(wrong).0, 2, "{wrong:?}");
    }
}

/// Schemas of registered formats that the source names outside the table of owners' readers, and
/// entries of that table whose reader is not the owner's.
fn foreign_readers(source: &str, formats: &[(String, String)]) -> Vec<String> {
    let code: String = source
        .lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    let from = code.find("const READERS").unwrap_or(code.len());
    let to = code[from..].find("];").map_or(code.len(), |i| from + i);
    let mut found = Vec::new();
    for (schema, owner) in formats {
        for (at, _) in code.match_indices(&format!("\"{schema}\"")) {
            let entry = code[at..].split(')').next().unwrap_or_default();
            if !(from..to).contains(&at)
                || !entry.contains(&format!("{}::", owner.replace('-', "_")))
            {
                found.push(schema.clone());
            }
        }
    }
    if code.contains("serde_json") {
        found.push("serde_json".to_owned());
    }
    found
}

#[test]
fn tool_has_no_parser_of_its_own() {
    let root = package().join("../..");
    let text =
        fs::read_to_string(root.join("registries/formats.toml")).expect("the format registry");
    let value = |line: &str| line.split('"').nth(1).map(str::to_owned);
    let schemas = text
        .lines()
        .filter(|l| l.starts_with("schema = "))
        .filter_map(value)
        .skip(1);
    let owners = text
        .lines()
        .filter(|l| l.starts_with("owner = "))
        .filter_map(value);
    let formats: Vec<(String, String)> = schemas.zip(owners).collect();
    assert!(formats.len() >= 13, "{formats:?}");
    assert!(formats.contains(&("frob.design/1".to_owned(), "frob-design".to_owned())));

    let src = package().join("src");
    let mut files = vec![src.join("golden.rs"), src.join("bin/frob-golden.rs")];
    for entry in fs::read_dir(src.join("golden")).expect("the modules") {
        files.push(entry.expect("an entry").path());
    }
    assert_eq!(files.len(), 6, "{files:?}");
    for file in files {
        let source = fs::read_to_string(&file).expect("read a source file");
        assert_eq!(
            foreign_readers(&source, &formats),
            Vec::<String>::new(),
            "{file:?}"
        );
    }

    // An owner's reader in the table is right; a reader of one's own is not, there or elsewhere.
    let table = |reader: &str| {
        format!("const READERS: &[(&str, Reader)] = &[(\"frob.design/1\", {reader})];\n")
    };
    assert!(foreign_readers(&table("frob_design::canonical"), &formats).is_empty());
    assert_eq!(
        foreign_readers(&table("my_design"), &formats),
        ["frob.design/1"]
    );
    let elsewhere = "fn read_design(s: &str) -> bool { s == \"frob.design/1\" }";
    assert_eq!(foreign_readers(elsewhere, &formats), ["frob.design/1"]);
}

#[test]
fn layers_follow_the_file_names() {
    let tree = Copy::new().load();
    for file in &tree.manifest.files {
        let by_name = [("specimen", Layer::Specimen), ("resolved", Layer::Resolved)];
        for (word, layer) in by_name {
            assert_eq!(
                file.path.contains(&format!(".{word}.")),
                file.layer == layer,
                "{file:?}"
            );
        }
    }
}
