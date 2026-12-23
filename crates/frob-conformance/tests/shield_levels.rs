//! `N22b-27`: the shield levels in `registries/shield_levels.toml`, their arithmetic, and the rules
//! that keep them in one place and older than the data they judge.
//!
//! Decision records in the scratch roots are synthetic. The live record is not signed.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::exit::open;
use frob_conformance::shield_levels::{
    InsufficientCalibration, Level, LevelsError, PATH, QUESTION, ShieldLevels, Source, run_cli,
    second_definitions,
};
use frob_core::registry::toml::{self, Value};

static SEQ: AtomicU64 = AtomicU64::new(0);

const RECORD: &str = "docs/adr/ADR-OPEN-SHIELD-2.md";
const SIGNED: &str = "# Synthetic test record\n\n- Signed by: Owner\n";

fn live() -> PathBuf {
    open::workspace_root()
}

fn entry() -> String {
    fs::read_to_string(live().join(PATH)).expect("live entry")
}

fn level(text: &str) -> Level {
    Level::parse("alpha", text).expect("level")
}

fn close(value: f64, expected: f64) {
    assert!(
        (value - expected).abs() <= expected * 5e-3,
        "{value} is not {expected}"
    );
}

/// A fresh root with the entry, the register and the records its settled rows name.
fn scratch(entry: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map_or_else(env::temp_dir, PathBuf::from);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let root = base.join(format!("frob-n22b27-{nanos}-{seq}"));
    for file in [
        open::OPEN_PATH,
        open::OPEN_LOCK_PATH,
        "registries/subsystems.toml",
        "docs/adr/ADR-OPEN-SUITE-2.md",
    ] {
        put(
            &root,
            file,
            &fs::read_to_string(live().join(file)).expect(file),
        );
    }
    put(&root, PATH, entry);
    root
}

fn put(root: &Path, file: &str, text: &str) {
    let path = root.join(file);
    fs::create_dir_all(path.parent().expect("parent")).expect("create directory");
    fs::write(path, text).expect("write file");
}

/// Marks the question decided in the scratch register, with `record` as its decision record.
fn decide(root: &Path, record: &str) {
    let text = fs::read_to_string(root.join(open::OPEN_PATH)).expect("register");
    let at = text
        .find(&format!("id = \"{QUESTION}\""))
        .expect("question");
    let row = &text[at..];
    let row = &row[..row.find("[[open]]").unwrap_or(row.len())];
    let decided = row
        .replacen("status = \"open\"", "status = \"decided\"", 1)
        .replacen("adr = \"\"", &format!("adr = \"{RECORD}\""), 1);
    assert_ne!(row, decided, "the row must change");
    put(root, open::OPEN_PATH, &text.replacen(row, &decided, 1));
    put(root, RECORD, record);
}

fn decided_entry(alpha: &str, day: &str) -> String {
    entry()
        .replace("alpha = \"1/1000\"", &format!("alpha = \"{alpha}\""))
        .replace(
            "source = \"default\"",
            &format!("source = \"{RECORD}\"\ndecided_on = \"{day}\""),
        )
}

fn refused(entry: &str) -> LevelsError {
    ShieldLevels::parse(entry.as_bytes()).expect_err("must be refused")
}

fn cli(args: &[&str]) -> (Result<(), u8>, String, String) {
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_cli(&args, &mut out, &mut err);
    let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
    (code, text(out), text(err))
}

#[test]
fn min_calibration_size() {
    for (alpha, needed) in [("1/1000", 999), ("1/100", 99), ("1/10000", 9_999)] {
        let alpha = level(alpha);
        assert_eq!(alpha.min_calibration_size(), needed);
        // At the minimum the margin is the largest score. One episode fewer has no margin.
        assert_eq!(alpha.conformal_index(needed), Ok(needed));
        let episodes = needed - 1;
        assert_eq!(
            alpha.conformal_index(episodes),
            Err(InsufficientCalibration { episodes, needed })
        );
    }
    // ⌈(1 − 3/1000)/(3/1000)⌉ = ⌈332.3…⌉: a level that does not divide evenly rounds up.
    assert_eq!(level("3/1000").min_calibration_size(), 333);
    // Beyond the minimum the rank follows ⌈(n + 1)(1 − α)⌉.
    assert_eq!(level("1/1000").conformal_index(5_000), Ok(4_996));
    // Without the `+ 1`, 500 episodes would give the finite rank ⌈500 · 0.999⌉ = 500.
    let few = level("1/1000")
        .conformal_index(500)
        .expect_err("500 are too few");
    assert_eq!(
        few.to_string(),
        "insufficient-calibration: 500 episodes, 999 needed"
    );
}

#[test]
fn coverage_threshold() {
    let alpha = level("1/1000");
    assert_eq!(alpha.exceedances_allowed(10_000), 110);
    assert_eq!(alpha.exceedances_allowed(999), 10); // 10.989 rounds down
    assert_eq!(alpha.exceedances_allowed(0), 0);
    assert_eq!(level("1/100").exceedances_allowed(10_000), 200);
}

#[test]
fn zero_event_bounds() {
    let levels = ShieldLevels::load(&live()).expect("levels");
    close(levels.violation_upper_bound(0, 5_000), 5.99e-4);
    close(levels.smallest_stated_bound(15_000) / 3.0, 2.73e-4);
    close(levels.smallest_stated_bound(15_000), 8.19e-4);
    let budget = levels.violation_budget("any family").as_f64();
    assert!(levels.smallest_stated_bound(15_000) <= budget);
    // The decision record says about 12,300 episodes.
    assert!(levels.smallest_stated_bound(12_300) <= budget);
    assert!(levels.smallest_stated_bound(12_200) > budget);
}

#[test]
fn zero_violation_upper_bound() {
    let levels = ShieldLevels::load(&live()).expect("levels");
    let exact = 1.0 - 0.05_f64.powf(1.0 / 5_000.0);
    assert!((levels.violation_upper_bound(0, 5_000) - exact).abs() < 1e-15);
    close(levels.violation_upper_bound(5, 5_000), 2.10e-3);
    // One violation in the gate's 5,000 episodes still confirms the budget, two do not.
    let budget = levels.violation_budget("any family").as_f64();
    assert!(levels.violation_upper_bound(1, 5_000) <= budget);
    assert!(levels.violation_upper_bound(2, 5_000) > budget);
}

#[test]
fn loader_schema() {
    let good = entry();
    ShieldLevels::parse(good.as_bytes()).expect("the live entry");

    for field in [
        "schema",
        "alpha",
        "violation_budget",
        "confidence",
        "source",
    ] {
        let without: String = good
            .lines()
            .filter(|l| !l.starts_with(&format!("{field} =")))
            .map(|l| format!("{l}\n"))
            .collect();
        assert_ne!(without, good, "{field}");
        let error = refused(&without);
        assert_eq!((&*error.field, &*error.message), (field, "is missing"));
    }
    for field in ["alpha", "violation_budget"] {
        for bad in ["0/1", "1/1", "3/2", "-1/1000", "2/2000", "0.001", "1/0", ""] {
            let error = refused(&good.replace(
                &format!("{field} = \"1/1000\""),
                &format!("{field} = \"{bad}\""),
            ));
            assert_eq!(error.field, field, "{bad}: {error}");
        }
    }
    let extra = refused(&format!("{good}note = \"x\"\n"));
    assert!(extra.message.contains("note"), "{extra}");

    let decided = decided_entry("1/100", "2027-01-15");
    let per_family = |rows: &[(&str, &str)]| {
        let rows: String = rows
            .iter()
            .map(|(name, budget)| {
                format!("\n[[family]]\nname = \"{name}\"\nviolation_budget = \"{budget}\"\n")
            })
            .collect();
        decided.replace("violation_budget = \"1/1000\"\n", "") + &rows
    };
    let table =
        ShieldLevels::parse(per_family(&[("default", "1/1000"), ("wheeled", "1/5000")]).as_bytes())
            .expect("a table with a default row");
    assert_eq!(table.violation_budget("wheeled").to_string(), "1/5000");
    assert_eq!(table.violation_budget("legged").to_string(), "1/1000");
    for rows in [
        &[("wheeled", "1/5000")][..],
        &[("default", "1/1000"), ("default", "1/100")],
        &[],
    ] {
        let error = refused(&per_family(rows));
        let field = if rows.is_empty() {
            "violation_budget"
        } else {
            "family"
        };
        assert_eq!(error.field, field, "{rows:?}: {error}");
    }
    let both =
        format!("{decided}\n[[family]]\nname = \"default\"\nviolation_budget = \"1/1000\"\n");
    assert_eq!(refused(&both).field, "violation_budget");
}

#[test]
fn default_when_absent() {
    let levels = ShieldLevels::load(&live()).expect("levels");
    assert_eq!(levels.source, Source::Default);
    assert_eq!(levels.alpha.to_string(), "1/1000");
    assert_eq!(levels.violation_budget("any family").to_string(), "1/1000");
    assert_eq!(levels.confidence.to_string(), "19/20");
    assert_eq!(
        levels.source.to_string(),
        "default: OPEN-SHIELD-2 undecided"
    );

    // Nobody can loosen, or tighten, an undecided entry.
    for (from, to, field) in [
        ("alpha = \"1/1000\"", "alpha = \"1/100\"", "alpha"),
        (
            "violation_budget = \"1/1000\"",
            "violation_budget = \"1/10000\"",
            "violation_budget",
        ),
        ("\"19/20\"", "\"9/10\"", "confidence"),
        (
            "source = \"default\"",
            "source = \"default\"\ndecided_on = \"2027-01-15\"",
            "decided_on",
        ),
    ] {
        let error = refused(&entry().replace(from, to));
        assert_eq!(error.field, field, "{error}");
    }
    // An entry without a file is not a default either.
    let root = scratch(&entry());
    let elsewhere = root.join("elsewhere");
    assert_eq!(
        ShieldLevels::load(&elsewhere)
            .expect_err("no entry there")
            .field,
        "file"
    );
}

#[test]
fn a_decision_needs_a_signed_record_and_a_decided_row() {
    let decided = decided_entry("1/100", "2027-01-15");

    // The entry claims a decision that the register does not have.
    let root = scratch(&decided);
    let error = ShieldLevels::load(&root).expect_err("undecided row");
    assert_eq!(error.field, "source");

    // The live record, unsigned, cannot decide the row.
    let unsigned = fs::read_to_string(live().join(RECORD)).expect("live record");
    decide(&root, &unsigned);
    let error = ShieldLevels::load(&root).expect_err("unsigned record");
    assert!(error.message.contains("signed"), "{error}");

    put(&root, RECORD, SIGNED);
    let levels = ShieldLevels::load(&root).expect("signed record");
    assert_eq!(
        levels.source.to_string(),
        format!("decided on 2027-01-15: {RECORD}")
    );
    assert_eq!(levels.alpha.min_calibration_size(), 99);

    // The register has a decision that the entry does not follow.
    put(&root, PATH, &entry());
    let error = ShieldLevels::load(&root).expect_err("the entry still says default");
    assert_eq!(error.field, "source");
}

#[test]
fn a_late_decision_judges_nothing() {
    let levels = ShieldLevels::parse(decided_entry("1/1000", "2027-01-15").as_bytes())
        .expect("decided entry");
    levels
        .require_fixed_before("2027-01-16")
        .expect("decided the day before");
    for first in ["2027-01-15", "2027-01-14", "2026-12-31", "16.01.2027"] {
        let error = levels
            .require_fixed_before(first)
            .expect_err("not provably older than the data");
        assert_eq!(error.field, "decided_on", "{first}");
        assert!(error.message.contains(first), "{error}");
    }
    let default = ShieldLevels::load(&live()).expect("levels");
    default
        .require_fixed_before("2026-12-22")
        .expect("the default needs no decision");
    for day in ["2027-13-01", "tomorrow", ""] {
        let error = refused(&decided_entry("1/1000", day));
        assert_eq!(error.field, "decided_on", "{day}");
    }
}

#[test]
fn second_definition_lint() {
    let live_levels = ShieldLevels::load(&live()).expect("levels");
    let found = second_definitions(&live(), &live_levels).expect("read sources");
    assert_eq!(found, [], "the live tree has a second definition");

    let root = scratch(&decided_entry("1/50", "2027-01-15"));
    let levels =
        ShieldLevels::parse(decided_entry("1/50", "2027-01-15").as_bytes()).expect("levels");
    let clean = [
        (
            "crates/a/src/lib.rs",
            "// const ALPHA: f64 = 1e-3;\nconst BETA: f64 = 1e-3;\nlet alpha = 0.5;\n",
        ),
        (
            "scripts/a.sh",
            "# alpha=0.001\nlearning_rate=0.001\n[ \"$alpha\" = 0.5 ]\n",
        ),
        (
            "scripts/a.py",
            "alpha = level[\"alpha\"]\nif alpha == 0.001: pass\n",
        ),
        ("crates/a/target/gen.rs", "const ALPHA: f64 = 1e-3;\n"),
        ("docs/a.py", "alpha = 1e-3\n"),
    ];
    for (file, text) in clean {
        put(&root, file, text);
    }
    assert_eq!(second_definitions(&root, &levels).expect("scan"), []);

    let planted = [
        (
            "crates/b/src/lib.rs",
            "\nconst ALPHA: f64 = 1e-3;\n",
            2,
            "ALPHA",
        ),
        (
            "crates/c/src/lib.rs",
            "const ALPHA: f64 = 0.02;\n",
            1,
            "ALPHA",
        ),
        (
            "crates/d/tests/t.rs",
            "Shield { violation_budget: 1.0 / 1000.0 }\n",
            1,
            "violation_budget",
        ),
        (
            "scripts/b.py",
            "x = 1\nviolation_budget: float = 1e-3  # budget\n",
            2,
            "violation_budget",
        ),
        (
            "scripts/c.py",
            "cfg = {\"alpha\": 0.001, \"n\": 5}\n",
            1,
            "alpha",
        ),
        (
            "scripts/e2e/d.sh",
            "frob shield fit --alpha 0.001 --n 999\n",
            1,
            "alpha",
        ),
        (
            "scripts/e2e/d2.sh",
            "frob shield report \\\n  --violation-budget 1/1000\n",
            2,
            "violation_budget",
        ),
        (
            "scripts/e2e/e.sh",
            "SHIELD_ALPHA=\"1/1000\"\n",
            1,
            "SHIELD_ALPHA",
        ),
    ];
    for (file, text, _, _) in planted {
        put(&root, file, text);
    }
    let found = second_definitions(&root, &levels).expect("scan");
    let seen: Vec<_> = found
        .iter()
        .map(|d| (d.file.to_str().expect("UTF-8 path"), d.line, &*d.name))
        .collect();
    let expected: Vec<_> = planted.iter().map(|p| (p.0, p.2, p.3)).collect();
    assert_eq!(seen, expected);
    assert!(
        found[0]
            .to_string()
            .contains("crates/b/src/lib.rs:2: `ALPHA`"),
        "{}",
        found[0]
    );
}

#[test]
fn example_prints_entry() {
    let text = |json: &str, path: &[&str]| -> String {
        let doc =
            frob_core::json::admit(json.trim().as_bytes(), &frob_core::json::Limits::default())
                .expect("one JSON object");
        let mut at = doc.value();
        for key in path {
            at = at.get(key).expect(key);
        }
        at.as_str().expect("a string").to_owned()
    };
    let (code, out, err) = cli(&["--json", "--lint"]);
    assert_eq!((code, &*err), (Ok(()), ""));
    let levels = ShieldLevels::load(&live()).expect("levels");
    assert_eq!(text(&out, &["alpha"]), levels.alpha.to_string());
    assert_eq!(text(&out, &["confidence"]), levels.confidence.to_string());
    assert_eq!(text(&out, &["violation_budget", "default"]), "1/1000");
    assert_eq!(text(&out, &["source"]), levels.source.to_string());
    assert_eq!(text(&out, &["question", "status"]), "open");
    assert_eq!(text(&out, &["root"]), live().to_string_lossy());
    assert!(out.contains("\"calibration_episodes_min\":999"), "{out}");
    assert!(
        out.contains("\"exceedances_allowed_of_10000\":110"),
        "{out}"
    );

    let root = scratch(&decided_entry("1/100", "2027-01-15"));
    decide(&root, SIGNED);
    let shown = root.to_string_lossy().into_owned();
    let (code, out, _) = cli(&["--json", "--root", &shown]);
    assert_eq!(code, Ok(()));
    assert_eq!(text(&out, &["alpha"]), "1/100");
    assert_eq!(text(&out, &["root"]), shown);
    assert_eq!(text(&out, &["question", "adr"]), RECORD);

    let (code, out, err) = cli(&["--root", &shown, "--first-episode", "2027-01-15"]);
    assert_eq!((code, &*out), (Err(3), ""));
    assert!(err.contains("decided_on"), "{err}");
    put(&root, "scripts/x.sh", "alpha=0.01\n");
    let (code, _, err) = cli(&["--root", &shown, "--lint"]);
    assert_eq!(code, Err(3));
    assert!(err.contains("scripts/x.sh:1"), "{err}");
    for args in [&["--root"][..], &["--unknown"], &["--first-episode"]] {
        assert_eq!(cli(args).0, Err(2), "{args:?}");
    }
}

/// The register's row and the entry are two files; the live pair must state the same default.
#[test]
fn the_register_names_this_question_and_its_default() {
    let register = open::load_register(&live()).expect("register");
    let row = register.resolve(QUESTION).expect("row");
    assert_eq!(row.default, "α = 10⁻³ and a budget of 10⁻³ per episode");
    assert_eq!(row.decision_bead, "N22b-27");
    let table = toml::parse(entry().as_bytes()).expect("TOML");
    assert_eq!(table.get("source").and_then(Value::as_str), Some("default"));
}
