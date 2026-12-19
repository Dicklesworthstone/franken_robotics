#![deny(unsafe_code)]
//! N23b-22. Independent checks of the frozen incumbent study and its readings.
//! No simulator invocation or new measurement belongs in a Cargo test.

mod pilots_registry {
    use frob_conformance::e2e::json::{JsonValue, parse_strict};
    use frob_conformance::e2e::sha256::sha256_hex;
    use frob_conformance::pilots::{
        PilotSite, PilotStatus, PilotTier, check_completeness, load_register, workspace_root,
    };
    use frob_core::id::hash_blob;
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;

    const ID: &str = "PILOT-EQUIV-01";
    const HASH: &str = "216b0fb019e4061b3071bddc7278c86b4f2be6e03627cb50bfa1deb4ff933b51";
    const SEEDS: [u64; 5] = [40217, 57139, 68351, 78433, 91463];
    const ARMS: [&str; 3] = ["raw", "augment", "equivariant"];

    #[test]
    fn pilot_equiv_schema() {
        let root = workspace_root();
        let registry = load_register(&root).expect("registered pilots and receipts");
        let rec = registry.get(ID).expect("equivariance experiment");
        assert_eq!(rec.tier, PilotTier::F);
        assert_eq!(rec.bead, "N23b-22");
        assert_eq!(rec.work_package, "WP-29");
        assert_eq!(rec.owner, "§23.13");
        assert_eq!(rec.gated_beads, ["BD-325", "BD-326", "N23a-31"]);
        assert_eq!(rec.fallback.tier, Some(PilotTier::S));
        assert_eq!(rec.fallback.kill_gate, "KILL-EQUIV");
        assert_eq!(rec.ceiling.basis, "GB-02");
        assert_eq!(rec.ceiling.value, "2 to 4");
        assert!(rec.falsifier.contains("> 0.70") && rec.falsifier.contains("equal compute"));
        assert_eq!(rec.cost.envelope, "E1");
        assert_eq!(rec.cost.gpu_h, "10");
        assert_eq!(rec.tool.site, PilotSite::DevelopmentOracle);
        assert_eq!(
            rec.status,
            PilotStatus::Registered,
            "append the verdict, retain the registration"
        );
        let report = check_completeness(&registry, &root).expect("pilot coverage");
        assert!(report.is_ok(), "{:?}", report.missing);
    }

    #[test]
    fn pilot_protocol_hash_frozen() {
        let root = workspace_root();
        let registry = load_register(&root).expect("register");
        let rec = registry.get(ID).expect("pilot");
        assert!(rec.protocol.is_registered());
        assert_eq!(rec.protocol.normalized_hash(), Some(HASH));
        let protocol = fs::read_to_string(root.join(&rec.protocol.path)).expect("protocol");
        assert_eq!(hash_blob(protocol.as_bytes()).to_hex(), HASH);
        for name in ["pilot.py", "robot.py", "policy.py", "analysis.py", "run.sh"] {
            let script = root.join("tools/pilots/cortex_equiv").join(name);
            let digest = sha256_hex(&fs::read(script).expect("pinned component"));
            let line = format!("{digest}  {name}");
            assert_eq!(protocol.lines().filter(|s| *s == line).count(), 1, "{name}");
        }
        for result in &rec.results {
            assert_eq!(result.normalized_protocol_hash(), Some(HASH));
            assert_eq!(result.site, PilotSite::DevelopmentOracle);
        }
    }

    // Deliberately use integer step counts, including the 7/10 boundary.
    fn reading(
        steps: u64,
        raw: u64,
        gain: f64,
        censored: bool,
        valid: bool,
        ceiling: bool,
    ) -> PilotStatus {
        let exceeds = u128::from(steps) * 10 > u128::from(raw) * 7;
        if !valid || ceiling || !gain.is_finite() || raw == 0 || steps == 0 {
            PilotStatus::Inconclusive
        } else if gain < 0.0 || (exceeds && !censored) {
            PilotStatus::FalsifierHolds
        } else if censored || gain == 0.0 {
            PilotStatus::Inconclusive
        } else {
            PilotStatus::FalsifierRejected
        }
    }

    #[test]
    fn falsifier_reading_equiv() {
        let compare = |n, gain| reading(n, 100, gain, false, true, false);
        assert_eq!(compare(62, 0.1), PilotStatus::FalsifierRejected);
        assert_eq!(compare(75, 0.1), PilotStatus::FalsifierHolds);
        assert_eq!(compare(62, -0.1), PilotStatus::FalsifierHolds);
        assert_eq!(compare(70, 0.1), PilotStatus::FalsifierRejected);
        assert_eq!(compare(62, 0.0), PilotStatus::Inconclusive);
        assert_eq!(compare(62, f64::NAN), PilotStatus::Inconclusive);
        for (censored, valid, ceiling) in [
            (false, true, true),
            (true, true, false),
            (false, false, false),
        ] {
            assert_eq!(
                reading(62, 100, 0.1, censored, valid, ceiling),
                PilotStatus::Inconclusive
            );
        }
    }

    struct Launch<'a> {
        key: String,
        scope: &'a str,
        request: &'a str,
        token: String,
        cost: u64,
    }

    fn coverage(expected: &BTreeSet<String>, rows: &[Launch<'_>]) -> Result<u64, String> {
        let mut remaining = expected.clone();
        let mut tokens = BTreeSet::new();
        let mut used = 0_u64;
        for row in rows {
            if !remaining.remove(&row.key)
                || row.scope != "gate:KILL-EQUIV"
                || row.request != "R15"
                || row.token.is_empty()
                || !tokens.insert(&row.token)
                || row.cost == 0
                || row.cost > 1_200_000_000
            {
                return Err(format!("invalid {}", row.key));
            }
            used = used.checked_add(row.cost).ok_or("device time overflow")?;
        }
        if let Some(name) = remaining.first() {
            return Err(format!("missing {name}"));
        }
        Ok(used)
    }

    fn text<'a>(value: &'a JsonValue, key: &str) -> &'a str {
        value.get(key).and_then(JsonValue::as_str).expect(key)
    }
    fn number(value: &JsonValue, key: &str) -> u64 {
        value.get(key).and_then(JsonValue::as_u64).expect(key)
    }
    fn flag(value: &JsonValue, key: &str) -> bool {
        value.get(key).and_then(JsonValue::as_bool).expect(key)
    }

    fn scalar(value: &JsonValue, key: &str) -> f64 {
        value
            .pointer(key)
            .and_then(JsonValue::as_num_str)
            .expect(key)
            .parse::<f64>()
            .expect("numeric")
    }

    fn check_panel(panel: &JsonValue, split: &str) -> u64 {
        assert_eq!(text(panel, "split"), split);
        assert_eq!(number(panel, "n"), 64);
        assert_eq!(number(panel, "commands"), 640);
        let passes = number(panel, "passes");
        assert!(passes <= 64 && number(panel, "falls") <= 64 - passes);
        let scores = panel
            .get("returns")
            .and_then(JsonValue::as_array)
            .expect("episodes");
        assert_eq!(scores.len(), 64);
        let mut sum = 0.0;
        for score in scores {
            let value = scalar(score, "");
            assert!((0.0..=1.0).contains(&value));
            sum += value;
        }
        assert!((sum / 64.0 - scalar(panel, "/mean_return")).abs() < 1e-12);
        passes
    }

    #[test]
    fn launch_rows_cover_runs() {
        let mut expected: BTreeSet<_> = SEEDS
            .into_iter()
            .flat_map(|s| ARMS.map(|a| format!("{a}-{s}")))
            .collect();
        let mut rows: Vec<_> = expected
            .iter()
            .enumerate()
            .map(|(i, key)| Launch {
                key: key.clone(),
                token: format!("test-{i}"),
                scope: "gate:KILL-EQUIV",
                request: "R15",
                cost: 10,
            })
            .collect();
        assert_eq!(coverage(&expected, &rows), Ok(150));
        assert_eq!(
            coverage(&expected, &rows[..14]),
            Err(format!("missing {}", rows[14].key))
        );
        rows[0].scope = "adhoc";
        assert!(coverage(&expected, &rows).is_err());
        rows[0].scope = "gate:KILL-EQUIV";
        rows[0].request = "R29";
        assert!(coverage(&expected, &rows).is_err());
        rows[0].request = "R15";
        rows[0].token = rows[1].token.clone();
        assert!(coverage(&expected, &rows).is_err());

        // After registration, exercise the *actual* immutable receipt too.
        let root = workspace_root();
        let registry = load_register(&root).expect("register");
        let rec = registry.get(ID).expect("pilot");
        expected.extend(SEEDS.map(|s| format!("oversized-{s}")));
        expected.extend(["potency-40217".to_owned(), "nulls-40217".to_owned()]);
        for result in &rec.results {
            let path = result.receipt_rel_path().expect("content address");
            let data = fs::read_to_string(root.join(path)).expect("receipt");
            let report = parse_strict(&data).expect("receipt JSON");
            assert_eq!(text(&report, "protocol"), HASH);
            assert_eq!(text(&report, "pilot"), ID);
            let launches = report
                .get("launches")
                .and_then(JsonValue::as_array)
                .expect("launches");
            let actual: Vec<_> = launches
                .iter()
                .map(|entry| {
                    let arm = text(entry, "arm");
                    let seed = number(entry, "seed");
                    assert!(text(entry, "job").ends_with(&format!("pilot.py run {arm} {seed}")));
                    assert_eq!(text(entry, "outcome"), "completed");
                    assert!(
                        (1..=5 * 1024 * 1024 * 1024).contains(&number(entry, "peak_memory_bytes"))
                    );
                    Launch {
                        key: format!("{arm}-{seed}"),
                        token: text(entry, "token").to_owned(),
                        scope: text(entry, "scope"),
                        request: text(entry, "request"),
                        cost: number(entry, "device_us"),
                    }
                })
                .collect();
            let elapsed = coverage(&expected, &actual).expect("every genuine launch has one meter");
            assert_eq!(elapsed, number(&report, "device_us"));
            let total = number(&report, "total_r15_us");
            assert_eq!(
                number(&report, "prior_r15_us").checked_add(elapsed),
                Some(total)
            );
            assert!(total <= 36_000_000_000);
            let inputs = report
                .get("measurements")
                .and_then(JsonValue::as_object)
                .expect("curves");
            assert_eq!(
                inputs
                    .iter()
                    .map(|(k, _)| k.clone())
                    .collect::<BTreeSet<_>>(),
                expected
            );
            assert_eq!(text(&report, "verdict"), result.verdict.as_str());
            assert_eq!(from_measurements(&report, total), result.verdict);
        }
    }

    fn from_measurements(report: &JsonValue, total: u64) -> PilotStatus {
        let controls = report.get("controls").expect("controls");
        let valid = ["oversized", "potency", "nulls", "latches"]
            .iter()
            .all(|k| flag(controls, k));
        let mut censored = false;
        let mut delta = 0.0;
        let mut counts = BTreeMap::from([("raw", 0), ("equivariant", 0)]);
        for seed in SEEDS {
            let curves = ARMS.map(|a| {
                report
                    .pointer(&format!("/measurements/{a}-{seed}/curve"))
                    .and_then(JsonValue::as_array)
                    .expect("paired curve")
            });
            let budget = curves
                .iter()
                .map(|r| number(r.last().expect("full horizon"), "wall_ns"))
                .min()
                .expect("wall");
            for (arm, curve) in ARMS.into_iter().zip(curves) {
                assert_eq!(curve.len(), 7);
                let mut previous = 0;
                for (row, episodes) in curve.iter().zip([1, 2, 4, 8, 16, 32, 64]) {
                    assert_eq!(number(row, "steps"), 10 * episodes);
                    assert_eq!(number(row, "episodes"), episodes);
                    assert!(number(row, "wall_ns") > previous);
                    previous = number(row, "wall_ns");
                    let look = row.get("look").expect("validation");
                    assert_eq!(number(look, "batch"), episodes);
                    assert_eq!(flag(row, "attained"), check_panel(look, "look") >= 52);
                    check_panel(row.get("test").expect("test"), "final");
                }
                let reached = curve
                    .iter()
                    .find(|row| number(row.get("look").expect("validation"), "passes") >= 52);
                if let Some(n) = counts.get_mut(arm) {
                    censored |= reached.is_none();
                    *n += reached.map_or(640, |r| number(r, "steps"));
                }
                let score = curve
                    .iter()
                    .rev()
                    .find(|r| number(r, "wall_ns") <= budget)
                    .map_or(0.0, |r| scalar(r, "/test/mean_return"));
                assert!((0.0..=1.0).contains(&score));
                if arm == "equivariant" {
                    delta += score;
                }
                if arm == "augment" {
                    delta -= score;
                }
            }
        }
        assert_eq!(flag(report, "censored"), censored);
        let ratio = counts["equivariant"] as f64 / counts["raw"] as f64;
        assert!((scalar(report, "/ratio/value") - ratio).abs() < 1e-12);
        assert_eq!(flag(report, "sample_clause"), !censored && ratio <= 0.70);
        let claimed = scalar(report, "/wall_delta/value");
        assert!((claimed - delta / 5.0).abs() < 1e-12);
        assert_eq!(flag(report, "compute_clause"), claimed > 0.0);
        reading(
            counts["equivariant"],
            counts["raw"],
            claimed,
            censored,
            valid,
            total >= 36_000_000_000,
        )
    }

    #[test]
    fn reynolds_projection_idempotent() {
        fn project(w: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
            std::array::from_fn(|i| std::array::from_fn(|j| 0.5 * (w[i][j] + w[i ^ 1][j ^ 1])))
        }
        let w = [
            [1., -3., 2., 4.],
            [5., 12., -7., 8.],
            [1., -2., 7., 4.],
            [3., 5., 7., 9.],
        ];
        let once = project(w);
        assert_ne!(once, w);
        assert_eq!(once[0], [6.5, 1., 5., -1.5]);
        assert_eq!(project(once), once);
        for i in 0..4 {
            for j in 0..4 {
                assert_eq!(once[i ^ 1][j], once[i][j ^ 1]);
            }
        }
    }
}
