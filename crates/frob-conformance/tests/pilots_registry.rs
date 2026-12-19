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

    // The decision changes at an exact tie. Sum the two panels separately
    // as in the protocol, retaining each roundoff residual until final
    // rounding. A tolerance on a submitted margin could turn zero into a win.
    fn sum_scores(xs: impl IntoIterator<Item = f64>) -> f64 {
        let mut parts = Vec::<f64>::new();
        for mut x in xs {
            assert!((0.0..=1.0).contains(&x));
            let mut kept = 0;
            for i in 0..parts.len() {
                let mut y = parts[i];
                if x.abs() < y.abs() {
                    std::mem::swap(&mut x, &mut y);
                }
                let hi = x + y;
                let lo = y - (hi - x);
                if lo != 0.0 {
                    parts[kept] = lo;
                    kept += 1;
                }
                x = hi;
            }
            parts.truncate(kept);
            if x != 0.0 {
                parts.push(x);
            }
        }
        let mut sum = parts.pop().unwrap_or(0.0);
        while let Some(tail) = parts.pop() {
            let rounded = sum + tail;
            let err = tail - (rounded - sum);
            sum = rounded;
            if err != 0.0 {
                // Break a midpoint tie toward a same-sign nonzero tail.
                if parts
                    .last()
                    .is_some_and(|v| v.is_sign_positive() == err.is_sign_positive())
                {
                    let adjusted = sum + 2.0 * err;
                    if (adjusted - sum).to_bits() == (2.0 * err).to_bits() {
                        sum = adjusted;
                    }
                }
                break;
            }
        }
        sum
    }

    #[test]
    fn equal_compute_cannot_round_a_tie_into_a_win() {
        let half = f64::EPSILON / 2.0;
        assert_eq!(sum_scores([1.0, half]).to_bits(), 1.0_f64.to_bits());
        assert_eq!(
            sum_scores([1.0, half, f64::MIN_POSITIVE]).to_bits(),
            1.0_f64.next_up().to_bits()
        );
        assert_eq!(
            sum_scores([half, 1.0, half]).to_bits(),
            sum_scores([1.0, f64::EPSILON]).to_bits()
        );
        assert_eq!(sum_scores([0.0; 64]).to_bits(), 0);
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
        let sum = sum_scores(scores.iter().map(|v| scalar(v, "")));
        assert_eq!(
            (sum / 64.0).to_bits(),
            scalar(panel, "/mean_return").to_bits()
        );
        if split == "patch" {
            assert!(number(panel, "left_contacts") > 0);
        }
        assert_eq!(text(panel, "trace").len(), 64);
        for key in ["wall_ns", "cpu_ns", "inference_ns"] {
            assert!(number(panel, key) > 0);
        }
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

        // The first R15 settlement stays on file, even after a later amendment.
        let root = workspace_root();
        let registry = load_register(&root).expect("register");
        let rec = registry.get(ID).expect("pilot");
        let first = rec.results.first().expect("the measured R15 campaign");
        assert_eq!(
            first.receipt_hash(),
            Some("5da4d798807da6714d34a44ce5f7e247a6e487f6b8388c7e28e2c3cdefcb2e2c")
        );
        assert!(!first.synthetic);
        assert_eq!(first.verdict, PilotStatus::FalsifierRejected);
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

    fn measured_controls(report: &JsonValue) -> bool {
        let controls = report.get("controls").expect("controls");
        let data = report.get("measurements").expect("raw measurements");
        let potency = data.get("potency-40217").expect("potency");
        let half = potency.get("half").expect("half");
        let full = potency.get("full").expect("full");
        check_panel(half, "final");
        check_panel(full, "final");
        let redundant = number(potency, "originals") == 320
            && number(potency, "virtual") == 320
            && number(potency, "full_rows") == 640
            && (0.0..1e-12).contains(&scalar(potency, "/defect"))
            && text(half, "trace") == text(full, "trace");
        let nulls = data.get("nulls-40217").expect("nulls");
        let trials = nulls
            .get("trials")
            .and_then(JsonValue::as_array)
            .expect("trials");
        assert_eq!(trials.len(), ARMS.len());
        let mut negative = true;
        for (trial, arm) in trials.iter().zip(ARMS) {
            assert_eq!(text(trial, "arm"), arm);
            for name in ["zero", "random"] {
                negative &= check_panel(trial.get(name).expect("null panel"), "final") < 52;
            }
        }
        let left = number(nulls, "left");
        let right = number(nulls, "right");
        let latches = !flag(nulls, "deterministic")
            && (0.0..=2e-12).contains(&scalar(nulls, "/fixed_defect"))
            && left.min(right) >= 128
            && left.checked_add(right).is_some_and(|n| n <= 1024);
        let patch = |arm: &str| {
            sum_scores(SEEDS.map(|seed| {
                let row = data.get(&format!("{arm}-{seed}")).expect("trained arm");
                check_panel(row.get("patch").expect("patch"), "patch");
                check_panel(row.get("shift").expect("shift"), "shift");
                scalar(row, "/patch/mean_return")
            }))
        };
        let margin = (patch("equivariant") - patch("oversized")) / SEEDS.len() as f64;
        assert_eq!(
            scalar(controls, "/patch_margin/value").to_bits(),
            margin.to_bits()
        );
        assert_eq!(flag(controls, "oversized"), margin > 0.0);
        assert_eq!(flag(controls, "potency"), redundant);
        assert_eq!(flag(controls, "latches"), latches);
        assert_eq!(flag(controls, "nulls"), negative);
        redundant && negative && latches && margin > 0.0
    }

    fn from_measurements(report: &JsonValue, total: u64) -> PilotStatus {
        let valid = measured_controls(report);
        let mut censored = false;
        let mut tied = Vec::new();
        let mut augmented = Vec::new();
        let mut counts = BTreeMap::from([("raw", 0), ("equivariant", 0)]);
        for seed in SEEDS {
            let records = ["raw", "augment", "equivariant", "oversized"].map(|a| {
                report
                    .pointer(&format!("/measurements/{a}-{seed}"))
                    .expect("arm")
            });
            assert_eq!(text(records[0], "initial"), text(records[1], "initial"));
            let curves = records.map(|r| {
                r.get("curve")
                    .and_then(JsonValue::as_array)
                    .expect("paired curve")
            });
            let budget = curves[..ARMS.len()]
                .iter()
                .map(|r| number(r.last().expect("full horizon"), "wall_ns"))
                .min()
                .expect("wall");
            for (i, arm) in ["raw", "augment", "equivariant", "oversized"]
                .into_iter()
                .enumerate()
            {
                let curve = curves[i];
                let record = records[i];
                let exact = matches!(arm, "equivariant" | "oversized");
                if exact {
                    assert!((0.0..=2e-12).contains(&scalar(record, "/initial_defect")));
                }
                check_panel(record.get("patch").expect("patch"), "patch");
                check_panel(record.get("shift").expect("shift"), "shift");
                assert_eq!(curve.len(), 7);
                let mut previous = 0;
                let mut visits = 0;
                for (index, (row, episodes)) in
                    curve.iter().zip([1, 2, 4, 8, 16, 32, 64]).enumerate()
                {
                    if exact {
                        assert!((0.0..=2e-12).contains(&scalar(row, "/defect")));
                    }
                    assert_eq!(text(row, "source"), text(&curves[0][index], "source"));
                    visits += 24 * 10 * episodes;
                    let synthetic = if arm == "augment" { visits } else { 0 };
                    assert_eq!(number(row, "synthetic"), synthetic);
                    assert_eq!(number(row, "train_views"), visits + synthetic);
                    assert_eq!(number(row, "backwards"), visits + synthetic);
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
                    tied.push(score);
                }
                if arm == "augment" {
                    augmented.push(score);
                }
            }
        }
        assert_eq!(flag(report, "censored"), censored);
        let ratio = counts["equivariant"] as f64 / counts["raw"] as f64;
        assert!((scalar(report, "/ratio/value") - ratio).abs() < 1e-12);
        assert_eq!(flag(report, "sample_clause"), !censored && ratio <= 0.70);
        let margin = (sum_scores(tied) - sum_scores(augmented)) / SEEDS.len() as f64;
        assert_eq!(
            scalar(report, "/wall_delta/value").to_bits(),
            margin.to_bits()
        );
        assert_eq!(flag(report, "compute_clause"), margin > 0.0);
        reading(
            counts["equivariant"],
            counts["raw"],
            margin,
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
