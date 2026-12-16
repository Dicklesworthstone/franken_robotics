#![deny(unsafe_code)]
//! N11-KA. Compare the live conventions to the plan, seed a private copy
//! and check owner bindings without promoting pending tests to passes.
use frob_conformance::{
    compendium::{
        d1,
        rat::{mat3_diag, mat3_eye, r, ri, vec3_zero},
    },
    counterexamples::{RuleGates, SeedFindings, SeedInput, SeedMap, seed_in_memory},
    gates_v0::GateRegistry,
    known_answers::{
        CoveragePlanTime, Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions,
        check_changes_are_dated, check_printouts_match, check_row_eligible_for_gate,
        format_registry_toml, load_and_validate, load_derivation_file, load_plan_time_seed,
        parse_derivation_bytes, validate_rows,
    },
    pilots::load_register,
};
use frob_core::{
    json::{self, Limits},
    testkit::registry::{Controls, Counterexamples, KnownAnswers, Row, Tolerance},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
fn log(message: impl std::fmt::Display) {
    writeln!(io::stdout().lock(), "{message}").unwrap();
}
fn scratch(name: &str) -> PathBuf {
    let path = std::env::var_os("FROB_KA_SCRATCH")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from)
        .join(format!(
            "{name}-{}-{}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn chapter(ka: &KnownAnswers) -> impl Iterator<Item = &Row> {
    ka.all().iter().filter(|r| r.section.starts_with("§11."))
}

#[test]
fn ka_registry_conventions_complete() {
    let ws = root();
    let (ka, report) = load_and_validate(&ws, &ValidationOptions::for_root(&ws)).unwrap();
    check_printouts_match(&ws, ka.all(), &report).unwrap();
    let plan = load_plan_time_seed(&ws).unwrap();
    let coverage = CoveragePlanTime::load(&ws).unwrap();
    check_changes_are_dated(&coverage, plan.all(), ka.all()).unwrap();
    let ids: Vec<_> = chapter(&ka).map(|r| r.id.as_str()).collect();
    assert_eq!(
        ids,
        (191..=206).map(|n| format!("KA-{n}")).collect::<Vec<_>>()
    );
    let mut supplied = Vec::new();
    let mut unset = Vec::new();
    for row in chapter(&ka) {
        let id = &row.id;
        let original = plan.get(id).unwrap();
        assert_eq!(
            (&row.section, &row.tier, &row.sites),
            (&original.section, &original.tier, &original.sites),
            "{id}"
        );
        assert_eq!(row.label, "DESIGN");
        assert_eq!(row.due, "M1");
        assert_eq!(
            row.derivation,
            format!("docs/derivations/{}.md", row.fixture)
        );
        assert!(!row.case.is_empty() && !row.control.text.is_empty());
        if id == "KA-204" {
            assert!(row.truth.value.as_str().unwrap().contains("OpensAt [a,b)"));
            assert!(row.truth.value.as_str().unwrap().contains("20 N once"));
        } else {
            assert_eq!(row.truth, original.truth, "{id}");
        }
        let supplied_here = row.control.text.contains("supplied by the test bead");
        assert_eq!(
            supplied_here,
            original.control.text.starts_with("none stated"),
            "{id}"
        );
        if supplied_here {
            supplied.push(id.as_str());
        }
        if matches!(original.tolerance, Tolerance::ToSet) {
            unset.push(id.as_str());
        } else {
            assert_eq!(row.tolerance, Tolerance::Exact, "{id}");
        }
        let status = report.row(id).unwrap();
        assert!(
            !status.has_state(&Eligibility::ObligationDerivation),
            "{id}"
        );
        log(format_args!(
            "KA_CONVENTION {id} {} {} {:?} {} {} {}",
            row.tier,
            row.sites.join(","),
            row.tolerance,
            row.owner,
            status.eligibility.label().replace(' ', "-"),
            row.truth.value.as_str().unwrap()
        ));
    }
    assert_eq!(
        supplied,
        ["KA-196", "KA-198", "KA-202", "KA-203", "KA-204", "KA-205"]
    );
    assert_eq!(unset, ["KA-191", "KA-194", "KA-197", "KA-200"]);
}

// Read the tracker export once. A missing status is not evidence of an open owner.
fn owners(ws: &Path, keys: &BTreeSet<String>) -> BTreeMap<String, String> {
    let map =
        fs::read(ws.join("planning/fable/beads/integration/load_state/main/idmap.json")).unwrap();
    let limits = Limits::default();
    let ids = json::admit(&map, &limits).unwrap();
    let by_id: BTreeMap<_, _> = keys
        .iter()
        .map(|key| (ids.root().get(key).unwrap().as_str().unwrap(), key))
        .collect();
    let mut statuses = BTreeMap::new();
    for line in fs::read_to_string(ws.join(".beads/issues.jsonl"))
        .unwrap()
        .lines()
    {
        if !by_id.keys().any(|id| line.contains(id)) {
            continue;
        }
        let item = json::admit(line.as_bytes(), &limits).unwrap();
        let id = item.root().get("id").unwrap().as_str().unwrap();
        if let Some(&key) = by_id.get(id) {
            statuses.insert(
                key.clone(),
                item.root()
                    .get("status")
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_owned(),
            );
        }
    }
    assert_eq!(statuses.len(), keys.len(), "owner status missing");
    statuses
}

fn tests_under(dir: &Path, found: &mut BTreeSet<String>, tags: &mut BTreeSet<String>) {
    if !dir.exists() {
        return;
    }
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            tests_under(&path, found, tags);
            continue;
        }
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let src = fs::read_to_string(path).unwrap();
        // Include test-side references independently of derivation membership.
        // A deleted row with its entire derivation removed must still be caught.
        for reference in src.split("KA-").skip(1) {
            let digits = reference
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .unwrap();
            if digits.len() == 3 && ("191"..="206").contains(&digits) {
                tags.insert(format!("KA-{digits}"));
            }
        }
        let mut annotated = false;
        for line in src.lines().map(str::trim) {
            if line == "#[test]" {
                annotated = true;
                continue;
            }
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            if line.starts_with("#[ignore") {
                annotated = false;
            }
            if line.starts_with("#[") {
                continue;
            }
            if annotated
                && let Some((name, _)) = line.strip_prefix("fn ").and_then(|s| s.split_once('('))
            {
                found.insert(name.to_string());
            }
            annotated = false;
        }
    }
}

fn binding(row: &str, spec: &str, closed: bool, tests: &BTreeSet<String>) -> Result<bool, String> {
    let (target, owner) = spec
        .strip_suffix(')')
        .and_then(|s| s.split_once(" ("))
        .ok_or_else(|| format!("{row} malformed {spec}"))?;
    if !tests.contains(target) {
        if closed {
            return Err(format!("{row} missing {target} for closed {owner}"));
        }
        log(format_args!("KA_PENDING {row} {owner} {target}"));
        return Ok(false);
    }
    Ok(true)
}

fn tagged_rows(ka: &KnownAnswers, tags: &BTreeSet<String>) -> Result<(), String> {
    for tag in tags {
        if ka.get(tag).is_none() {
            return Err(format!("missing row {tag}"));
        }
    }
    Ok(())
}

#[test]
fn ka_registry_tests_exist() {
    let ws = root();
    let ka = KnownAnswers::load(&ws).unwrap().0;
    let mut tags = BTreeSet::new();
    let mut specs = Vec::new();
    let mut keys = BTreeSet::new();
    let mut crates = BTreeSet::new();
    for row in chapter(&ka) {
        let doc = load_derivation_file(&ws, &row.derivation).unwrap().unwrap();
        for entry in &doc.front_matter.row_entries {
            tags.insert(entry.id.clone());
        }
        let entry = doc
            .front_matter
            .row_entries
            .iter()
            .find(|e| e.id == row.id)
            .unwrap();
        let declared: BTreeSet<_> = entry.carrier.as_ref().unwrap().split(", ").collect();
        let mut named = BTreeSet::new();
        for test in &entry.tests {
            let (target, owner) = test.strip_suffix(')').unwrap().split_once(" (").unwrap();
            let (krate, _) = target.split_once("::").unwrap();
            assert!(matches!(
                krate,
                "frob-lie" | "frob-model" | "frob-conformance"
            ));
            crates.insert(krate.to_owned());
            named.insert(owner);
            keys.insert(owner.to_owned());
            specs.push((row.id.clone(), test.clone(), owner.to_owned()));
        }
        assert!(!named.is_empty());
        assert_eq!(named, declared, "{}", row.id);
    }
    let status = owners(&ws, &keys);
    let mut tests = BTreeSet::new();
    for krate in crates {
        let mut names = BTreeSet::new();
        for dir in ["tests", "src"] {
            tests_under(
                &ws.join("crates").join(&krate).join(dir),
                &mut names,
                &mut tags,
            );
        }
        tests.extend(names.into_iter().map(|name| format!("{krate}::{name}")));
    }
    tagged_rows(&ka, &tags).unwrap();
    for (id, test, owner) in specs {
        binding(&id, &test, status[&owner] == "closed", &tests).unwrap();
    }
    // Remove a record without touching the independent test tag.
    let dir = scratch("missing-row");
    let mut copy = ka.all().to_vec();
    copy.retain(|r| r.id != "KA-202");
    let file = dir.join("known_answers.toml");
    fs::write(&file, format_registry_toml(&copy)).unwrap();
    let parsed = KnownAnswers::parse_bytes(&fs::read(&file).unwrap(), KNOWN_ANSWERS_PATH).unwrap();
    assert_eq!(
        tagged_rows(&parsed, &tags).unwrap_err(),
        "missing row KA-202"
    );
    log(format_args!(
        "KA_REJECT missing-row KA-202 {}",
        file.display()
    ));

    let dir = scratch("unknown-test");
    let deriv = &ka.get("KA-192").unwrap().derivation;
    let source = fs::read_to_string(ws.join(deriv)).unwrap();
    let path = dir.join("coadjoint.md");
    fs::write(
        &path,
        source.replace("coad_is_transpose_of_ad", "nonexistent_coadjoint_test"),
    )
    .unwrap();
    let changed = parse_derivation_bytes(&fs::read(&path).unwrap(), deriv).unwrap();
    let entry = changed
        .front_matter
        .row_entries
        .iter()
        .find(|e| e.id == "KA-192")
        .unwrap();
    let spec = entry
        .tests
        .iter()
        .find(|t| t.contains("nonexistent_coadjoint_test"))
        .unwrap();
    assert!(
        binding("KA-192", spec, true, &tests)
            .unwrap_err()
            .contains("nonexistent_coadjoint_test")
    );
    log(format_args!(
        "KA_REJECT unknown-test KA-192 {}",
        path.display()
    ));
}

#[test]
fn ka_registry_no_unset_tolerance_at_gate() {
    let ws = root();
    let rows = KnownAnswers::load(&ws).unwrap().0;
    let gate = GateRegistry::load(&ws).unwrap();
    let mut copy = rows.all().to_vec();
    let row = copy.iter_mut().find(|r| r.id == "KA-191").unwrap();
    row.tolerance = Tolerance::ToSet;
    let report = validate_rows(&copy, &ValidationOptions::for_root(&ws)).unwrap();
    let path = scratch("unset-tolerance").join("citation");
    fs::write(&path, "GATE-MARROW-01 KA-191").unwrap();
    let citation = fs::read_to_string(&path).unwrap();
    let (owner, id) = citation.split_once(' ').unwrap();
    assert!(gate.get(owner).is_some());
    let row = copy.iter().find(|r| r.id == id).unwrap();
    assert_eq!(row.owner, owner);
    let reason = check_row_eligible_for_gate(row, report.row(id).unwrap()).unwrap_err();
    assert!(
        reason.contains(id) && reason.contains("tolerance"),
        "{reason}"
    );
    log(format_args!(
        "KA_REJECT unset-tolerance-at-gate {id} {}",
        path.display()
    ));
    if std::env::var("FROB_MILESTONE_EXIT").is_ok_and(|v| v == "1" || v == "true") {
        for row in chapter(&rows) {
            assert_ne!(row.tolerance, Tolerance::ToSet, "{} {}", row.id, row.owner);
        }
    }
}

#[test]
fn ka_registry_controls_registered() {
    let ws = root();
    let pilots = load_register(&ws).unwrap();
    let gates = GateRegistry::load(&ws).unwrap();
    let (mut rule_gates, exists) = RuleGates::load(&ws).unwrap();
    if !exists {
        rule_gates = RuleGates::derive_from_workspace(&ws, &gates);
    }
    let out = seed_in_memory(SeedInput {
        root: &ws,
        counterexamples: Counterexamples::load(&ws).unwrap().0,
        known_answers: KnownAnswers::load(&ws).unwrap().0,
        controls: Controls::load(&ws).unwrap().0,
        gates,
        rule_gates,
        seed_map: SeedMap::load(&ws).unwrap().0,
        existing_findings: SeedFindings::load(&ws).unwrap().0,
        pilots: Some(&pilots),
    })
    .unwrap();
    for (i, plants) in [
        "N13-18:M1",
        "N13-18:M1",
        "BD-047:cx-099",
        "BD-047:wrong-map-type",
        "N13-18:M4",
        "N13-18:M4",
        "N13-04:solid-torso",
        "N13-04:negative-eigenvalue",
        "N13-04:collision-proxy",
        "N13-18:M7",
        "N13-06:cx-103",
        "N13-06:float-time",
        "N13-06:omit-queue",
        "N13-06:closed-closed",
        "N13-06:cx-105",
        "N13-06:read-early N13-06:private-truth",
    ]
    .iter()
    .enumerate()
    {
        let id = format!("KA-{}", 191 + i);
        let row = out.known_answers.iter().find(|row| row.id == id).unwrap();
        assert_eq!(
            row.control.nc.len(),
            plants.split_whitespace().count(),
            "{id}"
        );
        for (plant, nc) in plants.split_whitespace().zip(&row.control.nc) {
            assert_eq!(
                out.seed_map.get(&id, plant),
                Some(nc.as_str()),
                "{id} {plant}"
            );
            let ctrl = out.controls.iter().find(|c| c.id == *nc).unwrap();
            assert!(ctrl.gate.contains(&row.owner), "{id} {nc}");
            assert_eq!(ctrl.target, plant, "{id}");
            if matches!(id.as_str(), "KA-194" | "KA-204") {
                assert_eq!(ctrl.seed, id);
            }
            log(format_args!("KA_LINK {id} {nc} {plant} {}", row.owner));
        }
    }
}

fn frame_maps() {
    use d1::{Momentum, Pose, Twist, TwistMap, Wrench, WrenchPullback, WrenchPushforward};
    let x = [ri(1), ri(0), ri(0)];
    let y = [ri(0), ri(1), ri(0)];
    let z = [ri(0), ri(0), ri(1)];
    let t = Twist::new([ri(1), ri(1), ri(0)], z.clone());
    let m = Momentum::new([ri(1), ri(2), ri(0)], z.clone());
    let rate = d1::ad_star(&t, &m);
    assert_eq!(rate.pi, [ri(0), ri(0), ri(-1)]);
    assert_eq!(rate.ell, [ri(-1), ri(1), ri(0)]);
    // Trilinearity makes the 216 basis triples a coefficient check of the full polynomial.
    let basis = |k| std::array::from_fn(|j| ri(i64::from(k == j)));
    for i in 0..6 {
        let xi = Twist::from_vec6(&basis(i));
        for j in 0..6 {
            let eta = Twist::from_vec6(&basis(j));
            let bracket = d1::bracket(&xi, &eta);
            for k in 0..6 {
                let mu = Momentum::from_vec6(&basis(k));
                assert_eq!(
                    d1::momentum_pairing(&d1::ad_star(&xi, &mu), &eta),
                    d1::momentum_pairing(&mu, &bracket)
                );
            }
        }
    }
    let g = Pose::new(mat3_eye(), x.clone());
    let h = Pose::new(
        d1::rotation_from_rational_quat(ri(1), ri(1), ri(2), ri(3)),
        y.clone(),
    );
    let w = Wrench::new(vec3_zero(), z.clone());
    let moved = WrenchPushforward::from_pose(&g).apply(&w);
    assert_eq!(moved.tau, [ri(0), ri(-1), ri(0)]);
    assert_eq!(moved.f, z);
    assert_eq!(
        TwistMap::from_pose(&g)
            .apply(&Twist::from_vec6(&w.to_vec6()))
            .omega,
        vec3_zero()
    );
    let gh = g.compose(&h);
    let combined = TwistMap::from_pose(&gh).apply(&t);
    assert_eq!(
        combined,
        TwistMap::from_pose(&g).apply(&TwistMap::from_pose(&h).apply(&t))
    );
    let pushed = WrenchPushforward::from_pose(&gh).apply(&w);
    assert_eq!(WrenchPullback::from_pose(&gh).apply(&pushed), w);
    assert_eq!(
        d1::power_pairing(&w, &t),
        d1::power_pairing(&pushed, &combined)
    );
    let p = mat3_diag(&[ri(1), ri(-1), ri(1)]);
    assert_eq!(d1::parity_axial(&p, &x), [ri(-1), ri(0), ri(0)]);
    assert_eq!(d1::parity_axial(&p, &y), y);
    assert_eq!(d1::parity_axial(&p, &z), [ri(0), ri(0), ri(-1)]);
    let reflect = |u| d1::parity_transform_twist(&p, u);
    assert_eq!(
        d1::power_pairing(&d1::parity_transform_wrench(&p, &w), &reflect(&t)),
        d1::power_pairing(&w, &t)
    );
    assert_eq!(
        reflect(&d1::bracket(&t, &combined)),
        d1::bracket(&reflect(&t), &reflect(&combined))
    );
    let curv = d1::connection_curvature_so3(&vec3_zero(), &vec3_zero(), &x, &y);
    assert_eq!(curv, [ri(0), ri(0), ri(-1)]);
    let area = r(1, 1000);
    assert_eq!(&(&z[2] * &area) - &(&curv[2] * &area), &ri(2) * &area);
}

fn inertia() {
    let shell = d1::spherical_shell_inertia_ratio(&ri(1), &r(1, 10));
    assert_eq!(shell, r(40951, 67750));
    assert!(shell >= r(6_044_425, 10_000_000) && shell < r(6_044_435, 10_000_000));
    let solid = d1::spherical_shell_inertia_ratio(&ri(1), &ri(1));
    assert_eq!(solid, r(2, 5));
    // Cancelling 1-u, the two geometric sums at u=1 have 5 and 3 terms.
    assert_eq!(&solid * &r(5, 3), r(2, 3));
    let (x, y, z, rho) = (r(2, 5), r(3, 10), r(1, 5), ri(2700));
    let full = d1::solid_box_pseudo_inertia(&x, &y, &z, &rho);
    let hollow = d1::box_shell_pseudo_inertia(&x, &y, &z, &r(1, 400), &rho);
    assert_eq!(full[3][3], r(324, 5));
    assert_eq!(hollow[3][3], r(34_495_875, 10_000_000));
    let ratio = &full[3][3] / &hollow[3][3];
    assert!(ratio >= r(1875, 100) && ratio < r(1885, 100));
    for (last, positive) in [(ri(1), true), (ri(3), false)] {
        let inertia = mat3_diag(&[ri(1), ri(1), last]);
        assert_eq!(
            d1::rotational_inertia_from_sigma(&d1::sigma_from_rotational_inertia(&inertia)),
            inertia
        );
        let p = d1::pseudo_inertia_from_rotational(&ri(1), &vec3_zero(), &inertia);
        assert_eq!(d1::pseudo_inertia_is_consistent(&p), positive);
    }
    let ic = mat3_diag(&[r(2, 3), r(2, 3), r(2, 3)]);
    assert_eq!(
        d1::mass_support_lhs(&vec3_zero(), &vec3_zero(), &ri(1), &ic),
        ri(1)
    );
    assert!(!d1::mass_support_holds(
        &vec3_zero(),
        &vec3_zero(),
        &ri(1),
        &ic,
        &r(99, 100)
    ));
}

#[test]
fn ka_conventions_arithmetic() {
    frame_maps();
    inertia();
    fn lcm(a: i64, b: i64) -> i64 {
        let (mut x, mut y) = (a, b);
        while y != 0 {
            (x, y) = (y, x % y);
        }
        (a / x) * b
    }
    let rates = [400, 100, 30];
    let base = rates.into_iter().fold(1, lcm);
    let periods = rates.map(|hz| base / hz);
    assert_eq!((base, periods), (1200, [3, 12, 40]));
    let cycle = periods.into_iter().fold(1, lcm);
    assert_eq!((cycle, r(cycle, base)), (120, r(1, 10)));
    let lower = periods[2] / periods[0] * periods[0];
    assert_eq!((lower, periods[2], lower + periods[0]), (39, 40, 42));
    for period in periods {
        for phase in 0..period {
            let mut actual = 0;
            for n in 0..=base {
                if n % period == phase {
                    actual += 1
                }
                assert_eq!(
                    (n - phase).div_euclid(period) + 1,
                    actual,
                    "n={n} period={period} phase={phase}"
                );
            }
        }
    }
    assert_eq!(&r(1, 5) / &r(1, 100), ri(20));
}
