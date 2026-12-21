#![deny(unsafe_code)]

//! Numerics and determinism known-answer registry tests (`N35-KA`, `KA-785..=KA-805`,
//! Appendix M.34, §35.1–§35.15, §38.6).
//!
//! Covers all six named unit tests from `N35-KA`, the shared-plant conflict test and the `--ignored` CLI
//! inspector invoked by `scripts/e2e/numerics_ka_registry.sh`:
//! - `ka_numerics_rows_load`
//! - `ka_numerics_sections_owners_due`
//! - `ka_numerics_values_match_literals`
//! - `ka_numerics_owner_tests_exist`
//! - `ka_numerics_controls_registered`
//! - `ka_numerics_conflicting_shared_plant_is_rejected`
//! - `ka_row_value_not_rewritten`
//! - `numerics_ka_check` (`#[ignore]`, invoked by `scripts/e2e/numerics_ka_registry.sh`)
//!
//! Honors `FROB_N35_KA_ROOT` (falling back to workspace root) so `scripts/e2e/numerics_ka_registry.sh`
//! can run planted scratch negatives against isolated copies without mutating live files.
//! Never deletes files or directories (AGENTS.md Rule 6).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::controls::{
    CONTROLS_PATH, load_and_validate as load_and_validate_controls, serialize_controls_file,
};
use frob_conformance::counterexamples::{
    RULE_GATES_PATH, SEED_MAP_PATH, SeedError, SeedMap, seed_tree,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    COVERAGE_PRINTOUT_PATH, CoveragePlanTime, Eligibility, SUITE_PRINTOUT_PATH, ValidationOptions,
    check_changes_are_dated, check_printouts_match, format_registry_toml, is_boundary_only,
    is_no_stated_control, load_and_validate, load_derivation_file, load_plan_time_seed,
    parse_and_validate, render_coverage_markdown, render_suite_markdown, validate_ids_and_history,
};
use frob_conformance::pilots::PILOTS_PATH;
use frob_conformance::reasons::HarnessReason;
use frob_conformance::tiers::Milestone;
use frob_core::registry::toml::{self as strict_toml, Table, Value};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, KNOWN_ANSWERS_PATH, KnownAnswers, Row, Tolerance,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const NUM_START: u32 = 785;
const NUM_END: u32 = 805;

const ALL_TIERS: &[&str] = &["host", "referee", "strict", "lockstep", "cuda", "metal"];

#[derive(Clone, Copy)]
enum ExpectedTolerance {
    Exact,
    Gate(&'static str),
}

struct ExpectedNumericsRow {
    id: &'static str,
    section: &'static str,
    owner: &'static str,
    fixture: &'static str,
    tier: &'static str,
    sites: &'static [&'static str],
    due: &'static str,
    tolerance: ExpectedTolerance,
    stated_control: bool,
    truth_table_toml: &'static str,
}

/// Compiled-in specification of the 21 Numerics known-answer rows (`KA-785..=KA-805`).
/// Held strictly inside the test binary (never in the loader) so registry drift is caught.
const EXPECTED_ROWS: &[ExpectedNumericsRow] = &[
    ExpectedNumericsRow {
        id: "KA-785",
        section: "§35.5, §35.14",
        owner: "GATE-SPARK-15",
        fixture: "num-batch-composition",
        tier: "G5",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: true,
        truth_table_toml: r#"value = { bucket_capacities = 2, co_tenancies = 100, episodes_per_workload = 1000, invariant = "INV-NUM-03", per_world_digest_equal = true, shard_counts = [1, 2], summary = "Identical per-world digests: given a policy (weights and normalizers), a world's trajectory is a function of its address, design, scene and task alone (INV-NUM-03)", workloads = ["Q", "H"] }"#,
    },
    ExpectedNumericsRow {
        id: "KA-786",
        section: "§35.5, §35.14",
        owner: "GATE-SPARK-15",
        fixture: "num-padding-neg-zero",
        tier: "G5",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: true,
        truth_table_toml: r#"value = { active_element = "-0.0", capacities = 2, control_pad_value = "+0.0", control_sum_bits = "0x00000000", invariant = "INV-NUM-02", pad_value = "-0.0", sum_bits = "0x80000000", summary = "−0.0 both times, bit for bit (pattern 0x80000000): padding trails the active lanes and holds −0.0 for sums (INV-NUM-02)" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-787",
        section: "§35.5, §35.14",
        owner: "GATE-SPARK-15",
        fixture: "num-frozen-normalizer",
        tier: "G5",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: true,
        truth_table_toml: r#"value = { actions_equal_isolated = true, control_batch_mean = 2, control_isolated_first_world = 0, control_shifted_outputs = [-1, 1], normalizer_frozen_in_segment = true, observations = [1, 3], summary = "Each world's actions equal those of its isolated run: observation normalizers are frozen within a collection segment and are constants of the policy in evaluation" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-788",
        section: "§35.4, §35.14",
        owner: "GATE-SPARK-16",
        fixture: "num-boundary-discordance",
        tier: "G1",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: true,
        truth_table_toml: r#"value = { flag = "boundary-sensitive", placement_a_m = "1.0000001", placement_b_m = "0.9999999", predicate = "x >= 1 m", reported_discordant = true, state_error_m = "2e-7", summary = "State error 2·10⁻⁷ m, inside any envelope; the verdicts differ; the pair is reported as discordant and `boundary-sensitive` on both placements", verdicts_differ = true }"#,
    },
    ExpectedNumericsRow {
        id: "KA-789",
        section: "§35.4",
        owner: "GATE-SPARK-16",
        fixture: "num-decision-equivalence-bound",
        tier: "G1",
        sites: &["host"],
        due: "M2",
        tolerance: ExpectedTolerance::Gate("GATE-SPARK-16"),
        stated_control: true,
        truth_table_toml: r#"value = { confidence = "0.95", control_bias_fraction = "1/50", control_bound_pct = "2.40%", control_k = 82, control_n = 4096, k0_n298_bound_pct = "1.0002%", k0_n299_bound_pct = "0.9969%", max_discordant_rate_bound_pct = "1%", max_net_one_sided_bound_pct = "0.5%", min_admissible_n = 299, n4096_k30_bound_pct = "0.9921%", n4096_k31_bound_pct = "1.0201%", n4096_max_admitted_discordant = 30, n4096_rejected_discordant = 31, open_question = "OPEN-NUM-2", stated_round_n = 300, summary = "The one-sided 95% exact binomial (Clopper–Pearson) upper bound on the discordant rate must be at most 1%: min admissible n = 299 (stated round figure 300; 1.0002% at 298, 0.9969% at 299); at n = 4,096 the bound is 0.9921% for 30 and 1.0201% for 31 (at most 30 admitted); net one-sided rate bound at most 0.5%" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-790",
        section: "§35.8, §35.14",
        owner: "GATE-SPARK-05",
        fixture: "num-anchored-offset",
        tier: "G0",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: true,
        truth_table_toml: r#"value = { centred_range_m = "[-4, 4)", control_range_m = "[0, 8)", control_result = "8.0", control_result_bits = "0x41000000", control_spacing_below_8 = "2^-21", offset_m = "-2^-25", offset_unchanged = true, summary = "The centred convention (offset in [−4, 4) m) leaves the offset unchanged; it never adds the cell side to a small number, and every shift it does make is exact" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-791",
        section: "§35.8, §35.13",
        owner: "PO-NUM-01",
        fixture: "num-reanchoring-sterbenz",
        tier: "G0",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: true,
        truth_table_toml: r#"value = { binades = ["[4, 8)", "[8, 16)"], domain = "4 <= abs(x) <= 16", exhaustive_count = 33554432, exhaustive_count_expr = "2^25", proof_obligation = "PO-NUM-01", shift_m = "8.0", signs = 2, sterbenz_exact = true, summary = "For 4 ≤ abs(x) ≤ 16 subtracting or adding 8.0 is exact, by Sterbenz's lemma (exhaustive over the 2²⁵ values of the two binades [4, 8) and [8, 16) and two signs, on each backend)" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-792",
        section: "§35.8",
        owner: "GATE-SPARK-05",
        fixture: "num-anchored-resolution",
        tier: "G1",
        sites: &["host"],
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: false,
        truth_table_toml: r#"value = { at_100m_m = "2^-17", at_100m_um = "7.63", at_1km_m = "2^-14", at_1km_um = "61.0", centred_worst_m = "2^-22", centred_worst_um = "0.238", spacing_formula = "2^(e-23) in [2^e, 2^(e+1))", summary = "Single-precision spacing is 2^(e−23) in [2^e, 2^(e+1)): 2⁻¹⁷ m = 7.63 µm at 100 m, 2⁻¹⁴ m = 61.0 µm at 1 km; centred [−4, 4) m resolves at worst 2⁻²² m = 0.238 µm; uncentred [0, 8) m 2⁻²¹ m = 0.477 µm", uncentred_worst_m = "2^-21", uncentred_worst_um = "0.477" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-793",
        section: "§35.9, §35.14",
        owner: "GATE-SPARK-15",
        fixture: "num-addressed-streams",
        tier: "G5",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: true,
        truth_table_toml: r#"value = { control_design_a_draw = "r0", control_design_b_draw = "r1", entity_key = "disturbance_name_hash", same_push_across_designs = true, stream = "disturbance-process", summary = "Addressed streams give both designs the same push: the push is the draw at (address, physical-time tick, stream disturbance-process with the disturbance's name hash as entity; N35-23, N35-24) for both" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-794",
        section: "§35.9, §35.13",
        owner: "PO-NUM-03",
        fixture: "num-integer-uniform",
        tier: "G0",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: false,
        truth_table_toml: r#"value = { control_input_hex = "0xFFFFFFFF", control_result = "1.0", control_result_bits = "0x3F800000", exhaustive_count = 16777216, exhaustive_count_expr = "2^24", formula = "(x >> 8) * 2^-24", max_bits = "0x3F7FFFFF", max_exact = "(2^24 - 1) * 2^-24", max_value = "0.99999994", proof_obligation = "PO-NUM-03", range = "[0, 1)", summary = "u = (x ≫ 8)·2⁻²⁴ is exact and lies in [0, 1); the largest value is (2²⁴ − 1)·2⁻²⁴ = 0.99999994 (pattern 0x3F7FFFFF)" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-795",
        section: "§35.9, §35.13",
        owner: "GATE-SPARK-15",
        fixture: "num-draw-invariance",
        tier: "G5",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: false,
        truth_table_toml: r#"value = { adding_stream_preserves_others = true, invariant = "INV-NUM-04", key_tuple = ["address", "step", "stream"], summary = "A random draw is a function of (address, step, stream) alone (INV-NUM-04); adding a stream changes no draw of any other stream" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-796",
        section: "§35.10, §35.14",
        owner: "GATE-SPARK-18",
        fixture: "num-cholesky-power2-scale",
        tier: "G3",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: true,
        truth_table_toml: r#"value = { bit_identical = true, control_scale_factor = 10, matrices_per_backend = 10000, proof_obligation = "PO-NUM-02", scale_kind = "diagonal-powers-of-two", summary = "Bit-identical, absent overflow and underflow, on 10⁴ matrices per backend (PO-NUM-02, GATE-SPARK-18)" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-797",
        section: "§35.10",
        owner: "GATE-TRAC-10",
        fixture: "num-kscale-diagonal",
        tier: "G0",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: false,
        truth_table_toml: r#"value = { example_d = 8192, example_d_exp = 13, example_e = -27, example_h_ii = "1e-8", example_scaled_diagonal = "0.671", example_scaled_diagonal_exact = "0.67108864", formula = "D_ii = 2^(-ceil(e_i/2))", no_rounding = true, scaled_diagonal_range = "[0.5, 2)", summary = "D_ii = 2^(−⌈e_i/2⌉) with e_i the binary exponent of H_ii; scaled diagonal lies in [½, 2); no rounding. Example: H_ii = 10⁻⁸ has e = −27, D = 2¹³ = 8,192, scaled diagonal 0.671" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-798",
        section: "§35.10, §35.14",
        owner: "GATE-TRAC-10",
        fixture: "num-scaled-residual",
        tier: "G1",
        sites: &["host"],
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: true,
        truth_table_toml: r#"value = { control_unscaled_norm = "1e-7", control_unscaled_passes = true, h_diag = ["1", "1e-8"], illustration_d_diag = ["1", "1e4"], illustration_scaled_residual = ["0", "1e-3"], power2_d_diag = ["1", "8192"], power2_scaled_residual = ["0", "8.192e-4"], residual = ["0", "1e-7"], scaled_test_fails = true, second_unknown_error = 10, summary = "Error in second unknown is 10⁻⁷/10⁻⁸ = 10. Scaled residual is (0, 8.192·10⁻⁴) under power-of-two rule (illustration D = diag(1, 10⁴) gives (0, 10⁻³)); tolerance test at 10⁻⁶ fails", tolerance_threshold = "1e-6" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-799",
        section: "§35.10, §35.15",
        owner: "GATE-SPARK-18",
        fixture: "num-conditioning-kappa-hat",
        tier: "G1",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Gate("GATE-SPARK-18"),
        stated_control: false,
        truth_table_toml: r#"value = { contact_states_per_robot = 10000, formula = "(max L_hat_ii / min L_hat_ii)^2", kappa_hat_le_kappa2_f64 = true, newton_rel_err_bound = "10 * kappa_2 * u", open_question = "OPEN-NUM-4", stiff_profile_rel_err_bound = "1e-3", summary = "A lower bound on κ₂ of the scaled matrix: κ̂ never exceeds the κ₂ computed in f64; relative error of the f32 Newton step against f64 is at most 10·κ₂·u on 10⁴ contact states per reference robot and at most 10⁻³ on near-rigid states under stiff profile (GATE-SPARK-18)" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-800",
        section: "§35.7, §35.14",
        owner: "",
        fixture: "num-histogram-bin14",
        tier: "G5",
        sites: ALL_TIERS,
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: true,
        truth_table_toml: r#"value = { bin_0 = 0, bin_3 = 4112, bin_5 = 4136, bin_9 = 4164, bin_index_formula = "f32_bits >> 18", control_order_a = "8/3 (weight 3); 9 (weight 1)", control_order_b = "1.5 (weight 2); 7 (weight 2)", exact_max_bin_width_pct = "3.125%", input_set = [0, 3, 5, 9], merging_is_addition = true, printed_max_bin_width_pct = "3.2%", summary = "Identical histograms: bin index = pattern ≫ 18 (0 → 0, 3 → 4,112, 5 → 4,136, 9 → 4,164); bin width at most 2⁻⁵ = 3.125% (at most 3.2%); counts are integers; merging is addition" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-801",
        section: "§35.2, §35.14",
        owner: "GATE-SPARK-17",
        fixture: "num-fast-training-replay",
        tier: "G5",
        sites: ALL_TIERS,
        due: "M3",
        tolerance: ExpectedTolerance::Exact,
        stated_control: true,
        truth_table_toml: r#"value = { control_refusal = "FROB-REF-861", eval_digests_identical = true, eval_profile = "device-replay", summary = "Identical digests when a policy trained under fast-training is evaluated twice under device-replay (GATE-SPARK-17)", train_profile = "fast-training" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-802",
        section: "§35.3, §35.15",
        owner: "GATE-SPARK-17",
        fixture: "num-licence-refusals",
        tier: "G1",
        sites: &["daemon"],
        due: "M3",
        tolerance: ExpectedTolerance::Exact,
        stated_control: false,
        truth_table_toml: r#"value = { attribution_below_d2_refusal = "FROB-REF-562", cited_training_return_refusal = "FROB-REF-861", cross_family_paired_without_d1_refusal = "FROB-REF-561", d4_paired_arm_refusal = "FROB-REF-561", summary = "Class D4 arm in paired comparison and cross-family pair demanded as paired without D1 refused (FROB-REF-561); attribution below D2 refused (FROB-REF-562); cited training return refused (FROB-REF-861)" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-803",
        section: "§35.3",
        owner: "",
        fixture: "num-pairing-arithmetic",
        tier: "G1",
        sites: &["host"],
        due: "M3",
        tolerance: ExpectedTolerance::Exact,
        stated_control: false,
        truth_table_toml: r#"value = { episode_multiplier = 10, ln_2_pow_24_exact = "16.635532", ln_2_pow_24_printed = "16.64", rho_high = "0.95", rho_low = "0.50", summary = "Variance of a paired difference scales with 1 − ρ: falling from 0.95 to 0.50 needs (1 − 0.50)/(1 − 0.95) = 10 times the episodes; a 1-ulp difference reaches order one after about ln(2²⁴)/λ = 16.64/λ seconds", variance_scaling = "1 - rho" }"#,
    },
    ExpectedNumericsRow {
        id: "KA-804",
        section: "§35.1, §35.13",
        owner: "INV-NUM-06",
        fixture: "num-detclass-lattice",
        tier: "G0",
        sites: &["host"],
        due: "M1",
        tolerance: ExpectedTolerance::Exact,
        stated_control: false,
        truth_table_toml: r#"value = { classes_ordered_strongest_to_weakest = ["D0", "D1", "D2", "D3", "D4"], combine_rule = "weakest-input-wins", invariant = "INV-NUM-06", summary = "The weakest class among the kernels, placements, profile and inputs that produced it (INV-NUM-06); no conversion upward compiles", upward_conversion_compiles = false }"#,
    },
    ExpectedNumericsRow {
        id: "KA-805",
        section: "§35.6",
        owner: "",
        fixture: "num-dialect-lint",
        tier: "G0",
        sites: &["host"],
        due: "M2",
        tolerance: ExpectedTolerance::Exact,
        stated_control: false,
        truth_table_toml: r#"value = { allowed_ops = ["sqrt"], banned_ops = ["mul_add", "sin", "cos", "exp", "ln", "powf"], refusal_code = "FROB-REF-251", summary = "`mul_add`, `sin`, `cos`, `exp`, `ln`, `powf` and their kin are rejected at build time (`FROB-REF-251`); `sqrt` is correctly rounded and allowed" }"#,
    },
];

fn repo_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_N35_WORKSPACE_ROOT")
        && !ov.is_empty()
    {
        return PathBuf::from(ov);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate workspace root")
}

fn registry_root() -> PathBuf {
    for var in ["FROB_N35_KA_ROOT", "FROB_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    repo_root()
}

fn scratch_dir(tag: &str) -> PathBuf {
    let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "ka-numerics-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn numerics_ids() -> Vec<String> {
    (NUM_START..=NUM_END)
        .map(|n| format!("KA-{n:03}"))
        .collect()
}

fn numerics_rows(ka: &KnownAnswers) -> Vec<&Row> {
    numerics_ids()
        .iter()
        .map(|id| {
            let row = ka.get(id);
            assert!(row.is_some(), "missing required Numerics row `{id}`");
            row.expect("checked Some above")
        })
        .collect()
}

fn parse_expected_table(exp: &ExpectedNumericsRow) -> Table {
    let parsed = strict_toml::parse(exp.truth_table_toml.as_bytes());
    assert!(
        parsed.is_ok(),
        "compiled-in truth table for {} failed to parse: {:?}",
        exp.id,
        parsed.err()
    );
    let root = parsed.expect("checked Ok above");
    let val = root.get("value");
    assert!(
        matches!(val, Some(Value::Table(_))),
        "compiled-in truth for {} must be a table, got {val:?}",
        exp.id
    );
    val.and_then(Value::as_table)
        .expect("checked Table above")
        .clone()
}

fn verify_row_truth_matches_expected(row: &Row, exp: &ExpectedNumericsRow) -> Result<(), String> {
    if row.truth.kind != "table" {
        return Err(format!(
            "{}: expected truth.kind = \"table\", got {:?}",
            row.id, row.truth.kind
        ));
    }
    let Some(actual) = row.truth.value.as_table() else {
        return Err(format!(
            "{}: expected truth.value to be a table, got {:?}",
            row.id, row.truth.value
        ));
    };
    let expected = parse_expected_table(exp);
    if actual.eq_values(&expected) {
        return Ok(());
    }
    for (k, ev) in expected.iter() {
        match actual.get(k) {
            None => {
                return Err(format!(
                    "{}: missing key `{k}` in truth.value (expected {:?})",
                    row.id, ev.value
                ));
            }
            Some(av) if !av.eq_values(&ev.value) => {
                return Err(format!(
                    "{}: truth.value.{k} mismatch: actual={av:?} expected={:?}",
                    row.id, ev.value
                ));
            }
            Some(_) => {}
        }
    }
    for (k, av) in actual.iter() {
        if !expected.contains_key(k) {
            return Err(format!(
                "{}: unexpected extra key `{k}` in truth.value ({:?})",
                row.id, av.value
            ));
        }
    }
    Err(format!("{}: truth.value table differed", row.id))
}

/// Exact one-sided 95% Clopper-Pearson upper bound on binomial parameter `p`
/// given `k` discordant observations out of `n` trials: solves
/// `sum_{i=0}^{k} C(n, i) p^i (1 - p)^(n - i) = alpha` by bisection in log-space.
fn clopper_pearson_upper(k: u32, n: u32, alpha: f64) -> f64 {
    assert!(k <= n && n > 0);
    if k == n {
        return 1.0;
    }
    if k == 0 {
        return 1.0 - alpha.powf(1.0 / f64::from(n));
    }

    let mut log_fact = vec![0.0_f64; (n as usize) + 1];
    for i in 1..=(n as usize) {
        log_fact[i] = log_fact[i - 1] + (i as f64).ln();
    }
    let cdf = |p: f64| -> f64 {
        let lp = p.ln();
        let lq = (1.0 - p).ln();
        let mut sum = 0.0_f64;
        for i in 0..=(k as usize) {
            let log_binom = log_fact[n as usize] - log_fact[i] - log_fact[(n as usize) - i];
            let term = (log_binom + (i as f64) * lp + ((n as usize - i) as f64) * lq).exp();
            sum += term;
        }
        sum
    };

    let mut lo = f64::from(k) / f64::from(n);
    let mut hi = 1.0_f64 - 1e-12;
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if cdf(mid) > alpha {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Closest-pair two-centroid streaming sketch (`KA-800` negative control):
/// keeps at most two weighted centroids `(mean, weight)`; on inserting a third point,
/// merges the closest pair by weighted average.
fn two_centroid_sketch(order: &[f64]) -> Vec<(f64, u32)> {
    let mut centroids: Vec<(f64, u32)> = Vec::new();
    for &x in order {
        centroids.push((x, 1));
        if centroids.len() > 2 {
            let mut best_pair = (0usize, 1usize);
            let mut best_dist = f64::INFINITY;
            for i in 0..centroids.len() {
                for j in (i + 1)..centroids.len() {
                    let d = (centroids[i].0 - centroids[j].0).abs();
                    if d < best_dist {
                        best_dist = d;
                        best_pair = (i, j);
                    }
                }
            }
            let (i, j) = best_pair;
            let (mi, wi) = centroids[i];
            let (mj, wj) = centroids[j];
            let w = wi + wj;
            let m = (mi * f64::from(wi) + mj * f64::from(wj)) / f64::from(w);
            centroids[i] = (m, w);
            centroids.remove(j);
        }
    }
    centroids.sort_by(|a, b| a.0.total_cmp(&b.0));
    centroids
}

fn load_exported_bead_keys(path: &Path) -> BTreeSet<String> {
    let text = fs::read_to_string(path).expect("read idmap.json");
    let mut keys = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut expect_key = true;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                let mut s = String::new();
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        s.push(bytes[i + 1] as char);
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        s.push(bytes[i] as char);
                        i += 1;
                    }
                }
                if expect_key {
                    keys.insert(s);
                    expect_key = false;
                }
            }
            b',' => {
                expect_key = true;
                i += 1;
            }
            _ => i += 1,
        }
    }
    keys
}

fn collect_crate_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if !dir.is_dir() {
        return;
    }
    for entry in fs::read_dir(dir).expect("read crate dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            collect_crate_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

/// Extract `(crate_name, test_fn_name, bead_key)` from `"crate::mod::fn_name (BEAD)"`.
fn parse_test_binding(spec: &str) -> (&str, &str, &str) {
    let trimmed = spec.trim();
    let open_opt = trimmed.rfind('(');
    assert!(
        open_opt.is_some(),
        "test binding `{spec}` missing `(BEAD)` suffix"
    );
    let open = open_opt.expect("checked Some above");
    let close_opt = trimmed.rfind(')');
    assert!(
        close_opt.is_some(),
        "test binding `{spec}` missing closing `)`"
    );
    let close = close_opt.expect("checked Some above");
    assert!(close > open + 1, "empty bead suffix in `{spec}`");
    let bead = trimmed[open + 1..close].trim();
    let path = trimmed[..open].trim();
    let mut parts = path.split("::");
    let crate_opt = parts.next().filter(|s| !s.is_empty());
    assert!(crate_opt.is_some(), "missing crate name in `{spec}`");
    let crate_name = crate_opt.expect("checked Some above");
    let fn_opt = path.rsplit("::").next().filter(|s| !s.is_empty());
    assert!(fn_opt.is_some(), "missing test fn name in `{spec}`");
    let fn_name = fn_opt.expect("checked Some above");
    (crate_name, fn_name, bead)
}

fn workspace_test_fn_exists(
    repo: &Path,
    crate_cache: &mut BTreeMap<String, String>,
    crate_name: &str,
    fn_name: &str,
) -> bool {
    let corpus = crate_cache.entry(crate_name.to_owned()).or_insert_with(|| {
        let crate_dir = repo.join("crates").join(crate_name);
        let mut files = Vec::new();
        collect_crate_rs_files(&crate_dir.join("src"), &mut files);
        collect_crate_rs_files(&crate_dir.join("tests"), &mut files);
        files.sort();
        let mut buf = String::new();
        for f in files {
            if let Ok(content) = fs::read_to_string(&f) {
                buf.push_str(&content);
                buf.push('\n');
            }
        }
        buf
    });
    let needle_paren = format!("fn {fn_name}(");
    let needle_space = format!("fn {fn_name} (");
    corpus.contains(&needle_paren) || corpus.contains(&needle_space)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnerBindingStatus {
    Bound,
    NotDue,
    Unbound,
}

impl OwnerBindingStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Bound => "bound",
            Self::NotDue => "not due",
            Self::Unbound => "unbound",
        }
    }
}

fn evaluate_owner_bindings(
    reg_root: &Path,
    code_root: &Path,
    rows: &[&Row],
    active_ms: Milestone,
) -> BTreeMap<String, OwnerBindingStatus> {
    let idmap_keys = load_exported_bead_keys(&code_root.join(IDMAP_PATH));
    let mut crate_cache: BTreeMap<String, String> = BTreeMap::new();
    let mut statuses = BTreeMap::new();

    for row in rows {
        let parsed_res = load_derivation_file(reg_root, &row.derivation);
        assert!(
            parsed_res.is_ok(),
            "parse derivation `{}` for {}: {:?}",
            row.derivation,
            row.id,
            parsed_res.err()
        );
        let parsed_opt = parsed_res.expect("checked Ok above");
        assert!(
            parsed_opt.is_some(),
            "missing derivation `{}` for {}",
            row.derivation,
            row.id
        );
        let parsed = parsed_opt.expect("checked Some above");
        assert!(
            parsed.front_matter.serves_row(row),
            "derivation `{}` does not list {}",
            row.derivation,
            row.id
        );
        let entry_opt = parsed
            .front_matter
            .row_entries
            .iter()
            .find(|e| e.id == row.id);
        assert!(
            entry_opt.is_some(),
            "derivation `{}` missing [[row]] entry for {}",
            row.derivation,
            row.id
        );
        let entry = entry_opt.expect("checked Some above");
        assert!(
            !entry.tests.is_empty(),
            "{}: derivation front matter must name at least one owner test",
            row.id
        );
        let carrier_opt = entry.carrier.as_deref().filter(|c| !c.trim().is_empty());
        assert!(
            carrier_opt.is_some(),
            "{}: derivation front matter missing `carrier`",
            row.id
        );
        let carrier = carrier_opt.expect("checked Some above");
        for bead in carrier.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            assert!(
                idmap_keys.contains(bead),
                "{}: carrier bead `{bead}` absent from {IDMAP_PATH}",
                row.id
            );
        }
        if let Some(ref pend) = entry.pending {
            assert!(
                idmap_keys.contains(pend.as_str()),
                "{}: pending bead `{pend}` absent from {IDMAP_PATH}",
                row.id
            );
        }

        let mut all_present = true;
        for spec in &entry.tests {
            let (crate_name, fn_name, bead) = parse_test_binding(spec);
            assert!(
                idmap_keys.contains(bead),
                "{}: owner test `{spec}` references unknown bead `{bead}`",
                row.id
            );
            let exists = workspace_test_fn_exists(code_root, &mut crate_cache, crate_name, fn_name);
            if entry.pending.is_none() {
                assert!(
                    exists,
                    "{}: non-pending owner test `{crate_name}::...::{fn_name}` ({bead}) must exist in crates/{crate_name}/",
                    row.id
                );
            }
            if !exists {
                all_present = false;
            }
        }

        let due_opt = Milestone::parse(&row.due);
        assert!(
            due_opt.is_some(),
            "{}: invalid due milestone `{}`",
            row.id,
            row.due
        );
        let due_ms = due_opt.expect("checked Some above");
        let status = if all_present {
            OwnerBindingStatus::Bound
        } else if due_ms > active_ms {
            OwnerBindingStatus::NotDue
        } else {
            OwnerBindingStatus::Unbound
        };
        statuses.insert(row.id.clone(), status);
    }

    statuses
}

fn copy_dir_files(src: &Path, dst: &Path) {
    if !src.is_dir() {
        return;
    }
    fs::create_dir_all(dst).expect("mkdir scratch dir");
    for entry in fs::read_dir(src).expect("read dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_files(&path, &target);
        } else if path.is_file() {
            fs::copy(&path, &target).expect("copy scratch file");
        }
    }
}

fn stage_seed_scratch(reg_root: &Path, tag: &str) -> PathBuf {
    let dst = scratch_dir(tag);
    for rel in [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        RULE_GATES_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        PILOTS_PATH,
        "crates/frob-conformance/registry/allocations.toml",
        "crates/frob-conformance/registry/seed_map.toml",
        "crates/frob-conformance/registry/seed_findings.toml",
        "crates/frob-conformance/registry/relations.toml",
    ] {
        let from = reg_root.join(rel);
        if from.is_file() {
            let to = dst.join(rel);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).expect("mkdir scratch parent");
            }
            fs::copy(&from, &to).expect("copy scratch registry");
        }
    }
    copy_dir_files(
        &reg_root.join("docs/derivations"),
        &dst.join("docs/derivations"),
    );
    copy_dir_files(&reg_root.join("docs/pilots"), &dst.join("docs/pilots"));
    copy_dir_files(
        &reg_root.join("receipts/pilots"),
        &dst.join("receipts/pilots"),
    );
    dst
}

fn check_loader_rejects_defects(ws: &Path) {
    // 1. Duplicate ID KA-786 rejected.
    let dup_doc = "\
schema = \"frob.gauntlet.known-answers/1\"

[[ka]]
id = \"KA-786\"
section = \"§35.5, §35.14\"
owner = \"GATE-SPARK-15\"
fixture = \"num-padding-neg-zero\"
same_as = \"\"
case = \"case-a\"
truth = { kind = \"table\", value = { sum_bits = \"0x80000000\" } }
tolerance = { kind = \"exact\" }
tier = \"G5\"
sites = [\"host\"]
control = { text = \"pad with +0.0\", nc = [] }
derivation = \"docs/derivations/num-padding-neg-zero.md\"
label = \"DESIGN\"
due = \"M2\"
printed = \"\"
slug = \"\"

[[ka]]
id = \"KA-786\"
section = \"§35.5, §35.14\"
owner = \"GATE-SPARK-15\"
fixture = \"num-padding-neg-zero\"
same_as = \"\"
case = \"case-b\"
truth = { kind = \"table\", value = { sum_bits = \"0x80000000\" } }
tolerance = { kind = \"exact\" }
tier = \"G5\"
sites = [\"host\"]
control = { text = \"pad with +0.0\", nc = [] }
derivation = \"docs/derivations/num-padding-neg-zero.md\"
label = \"DESIGN\"
due = \"M2\"
printed = \"\"
slug = \"\"
";
    assert!(
        KnownAnswers::parse_str(dup_doc, "dup.toml").is_err(),
        "duplicate KA-786 must be rejected by N38a-12 loader"
    );

    // 2. Missing required field (`truth`) rejected.
    let missing_field_doc = "\
schema = \"frob.gauntlet.known-answers/1\"

[[ka]]
id = \"KA-786\"
section = \"§35.5, §35.14\"
owner = \"GATE-SPARK-15\"
fixture = \"num-padding-neg-zero\"
same_as = \"\"
case = \"missing truth\"
tolerance = { kind = \"exact\" }
tier = \"G5\"
sites = [\"host\"]
control = { text = \"pad with +0.0\", nc = [] }
derivation = \"docs/derivations/num-padding-neg-zero.md\"
label = \"DESIGN\"
due = \"M2\"
printed = \"\"
slug = \"\"
";
    assert!(
        KnownAnswers::parse_str(missing_field_doc, "missing_field.toml").is_err(),
        "row missing `truth` field must be rejected by N38a-12 loader"
    );

    // 3. Unknown tier (`G9`) rejected.
    let bad_tier_doc = "\
schema = \"frob.gauntlet.known-answers/1\"

[[ka]]
id = \"KA-786\"
section = \"§35.5, §35.14\"
owner = \"GATE-SPARK-15\"
fixture = \"num-padding-neg-zero\"
same_as = \"\"
case = \"bad tier\"
truth = { kind = \"table\", value = { sum_bits = \"0x80000000\" } }
tolerance = { kind = \"exact\" }
tier = \"G9\"
sites = [\"host\"]
control = { text = \"pad with +0.0\", nc = [] }
derivation = \"docs/derivations/num-padding-neg-zero.md\"
label = \"DESIGN\"
due = \"M2\"
printed = \"\"
slug = \"\"
";
    let mut no_scan = ValidationOptions::for_root(ws);
    no_scan.check_second_files = false;
    no_scan.check_contiguity = false;
    let tier_err = parse_and_validate(bad_tier_doc.as_bytes(), &no_scan)
        .expect_err("unknown tier G9 must be rejected");
    assert!(
        tier_err.to_string().contains("G9") || tier_err.to_string().contains("tier"),
        "expected unknown-tier diagnostic naming G9, got: {tier_err}"
    );

    // 4. Second chapter file rejected with `ka-second-file`.
    let tmp = scratch_dir("second_file");
    let dst_ka = tmp.join(KNOWN_ANSWERS_PATH);
    fs::create_dir_all(dst_ka.parent().expect("parent")).expect("mkdir");
    fs::copy(ws.join(KNOWN_ANSWERS_PATH), &dst_ka).expect("copy known_answers.toml");
    let rogue = tmp.join("crates/frob-conformance/registry/known_answers/numerics.toml");
    fs::create_dir_all(rogue.parent().expect("parent")).expect("mkdir rogue");
    fs::write(
        &rogue,
        "schema = \"frob.gauntlet.known-answers/1\"\n\n[[ka]]\nid = \"KA-785\"\n",
    )
    .expect("write rogue chapter file");
    let mut scan_opts = ValidationOptions::for_root(&tmp);
    scan_opts.check_second_files = true;
    let sf_err = load_and_validate(&tmp, &scan_opts)
        .expect_err("private chapter file known_answers/numerics.toml must be rejected");
    assert_eq!(sf_err.reason, Some(HarnessReason::KaSecondFile));
}

// ---------------------------------------------------------------------------
// 1. ka_numerics_rows_load
// ---------------------------------------------------------------------------

#[test]
fn ka_numerics_rows_load() {
    let ws = registry_root();
    let opts = ValidationOptions::for_root(&ws);
    let (ka, report) = load_and_validate(&ws, &opts).expect("load and validate known_answers.toml");

    let rows = numerics_rows(&ka);
    assert_eq!(rows.len(), 21, "expected 21 Numerics rows KA-785..=KA-805");

    // Verify identifiers are strictly consecutive from 785 to 805 in registry order.
    let positions: Vec<usize> = rows
        .iter()
        .map(|r| {
            ka.all()
                .iter()
                .position(|x| x.id == r.id)
                .expect("row present in registry")
        })
        .collect();
    for pair in positions.windows(2) {
        assert_eq!(
            pair[1],
            pair[0] + 1,
            "KA-785..=KA-805 must appear consecutively without gaps or interleaving"
        );
    }

    for (idx, row) in rows.iter().enumerate() {
        let expected_id = format!("KA-{}", NUM_START + idx as u32);
        assert_eq!(row.id, expected_id);
        assert_eq!(row.label, "DESIGN", "{expected_id} label must be DESIGN");
        assert!(
            row.same_as.is_empty(),
            "{expected_id} same_as must be empty"
        );
        assert!(
            row.printed.is_empty(),
            "{expected_id} printed must be empty"
        );
        assert!(row.slug.is_empty(), "{expected_id} slug must be empty");
        assert!(
            !matches!(row.tolerance, Tolerance::ToSet),
            "{expected_id} must not carry tolerance `to-set`"
        );
        assert!(
            !is_boundary_only(&row.control),
            "{expected_id} must not trigger boundary-only flag"
        );

        let rr = report.row(&row.id).expect("row report");
        assert!(
            !rr.has_state(&Eligibility::ObligationDerivation),
            "{expected_id} derivation must serve row: {:?}",
            rr.states
        );
        assert!(
            !rr.has_state(&Eligibility::ObligationTolerance),
            "{expected_id} must have concrete tolerance: {:?}",
            rr.states
        );
        assert!(
            !rr.has_flag(HarnessReason::BoundaryOnly),
            "{expected_id} must carry zero BoundaryOnly flags"
        );
    }

    // Printouts regenerate byte-identically (D0) and match committed files under docs/gauntlet/.
    let suite_a = render_suite_markdown(ka.all());
    let suite_b = render_suite_markdown(ka.all());
    assert_eq!(suite_a, suite_b, "suite printout must be D0 deterministic");
    assert!(
        suite_a.contains("## §35 Numerics and determinism"),
        "generated appendix printout must include §35 Numerics and determinism chapter"
    );
    let cov_a = render_coverage_markdown(ka.all(), &report);
    let cov_b = render_coverage_markdown(ka.all(), &report);
    assert_eq!(cov_a, cov_b, "coverage printout must be D0 deterministic");
    assert!(
        cov_a.contains("| §35 Numerics and determinism | 21 | KA-785 to KA-805 | 9 | 0 |"),
        "coverage table must report 21 rows, 9 no-stated-control, 0 to-set for §35"
    );
    if ws.join(SUITE_PRINTOUT_PATH).is_file() && ws.join(COVERAGE_PRINTOUT_PATH).is_file() {
        check_printouts_match(&ws, ka.all(), &report).expect(
            "committed docs/gauntlet/known_answers*.md must match generated output byte-for-byte",
        );
    }

    // Dated change audit in coverage_plan_time.toml (KA-791 control closure).
    let code_root = repo_root();
    let exp_cov = CoveragePlanTime::load(&code_root).expect("load coverage_plan_time.toml");
    let pt_seed = load_plan_time_seed(&code_root).expect("load plan_time_835.toml");
    let audit = check_changes_are_dated(&exp_cov, pt_seed.all(), ka.all())
        .expect("KA-791 control closure must be covered by dated [[change]]");
    assert!(
        audit.control_closures.iter().any(|id| id == "KA-791"),
        "expected KA-791 in dated control closures: {:?}",
        audit.control_closures
    );

    check_loader_rejects_defects(&ws);
}

// ---------------------------------------------------------------------------
// 2. ka_numerics_sections_owners_due
// ---------------------------------------------------------------------------

#[test]
fn ka_numerics_sections_owners_due() {
    let ws = registry_root();
    let (ka, _) = KnownAnswers::load(&ws).expect("load known_answers.toml");
    let gates = GateRegistry::load(&ws).expect("load registries/gates.toml");

    assert_eq!(EXPECTED_ROWS.len(), 21);
    for exp in EXPECTED_ROWS {
        let row_opt = ka.get(exp.id);
        assert!(row_opt.is_some(), "missing Numerics row {}", exp.id);
        let row = row_opt.expect("checked Some above");
        assert_eq!(row.section, exp.section, "{} section mismatch", exp.id);
        assert_eq!(row.owner, exp.owner, "{} owner mismatch", exp.id);
        assert_eq!(row.fixture, exp.fixture, "{} fixture mismatch", exp.id);
        assert_eq!(row.tier, exp.tier, "{} tier mismatch", exp.id);
        assert_eq!(row.sites, exp.sites, "{} sites mismatch", exp.id);
        assert_eq!(row.due, exp.due, "{} due mismatch", exp.id);
        assert_eq!(
            row.derivation,
            format!("docs/derivations/{}.md", exp.fixture),
            "{} derivation path mismatch",
            exp.id
        );

        let due_opt = Milestone::parse(&row.due);
        assert!(
            due_opt.is_some(),
            "{} invalid due milestone `{}`",
            exp.id,
            row.due
        );
        let due_ms = due_opt.expect("checked Some above");
        assert!(
            due_ms >= Milestone::M1,
            "{} due `{}` must not be before M1",
            exp.id,
            row.due
        );

        match exp.tolerance {
            ExpectedTolerance::Exact => {
                assert_eq!(row.tolerance, Tolerance::Exact, "{} tolerance", exp.id);
            }
            ExpectedTolerance::Gate(gid) => {
                assert_eq!(
                    row.tolerance,
                    Tolerance::Gate(gid.to_owned()),
                    "{} gate tolerance",
                    exp.id
                );
                assert!(
                    gates.get(gid).is_some(),
                    "{} gate tolerance `{gid}` missing from registries/gates.toml",
                    exp.id
                );
            }
        }

        if row.owner.starts_with("GATE-") {
            assert!(
                gates.get(&row.owner).is_some(),
                "{} owner `{}` missing from registries/gates.toml",
                exp.id,
                row.owner
            );
        }
    }

    // Explicitly pin the three empty-owner rows required by acceptance criterion 2.
    for empty_id in ["KA-800", "KA-803", "KA-805"] {
        let row = ka.get(empty_id).expect("row present");
        assert!(
            row.owner.is_empty(),
            "{empty_id} must carry an empty owner, got {:?}",
            row.owner
        );
    }
}

// ---------------------------------------------------------------------------
// 3. ka_numerics_values_match_literals
// ---------------------------------------------------------------------------

#[test]
#[allow(clippy::float_cmp)]
fn ka_numerics_values_match_literals() {
    let ws = registry_root();
    let (ka, _) = KnownAnswers::load(&ws).expect("load known_answers.toml");

    // 1. Every row's truth.value table matches the compiled-in literal table key-for-key.
    for exp in EXPECTED_ROWS {
        let row_opt = ka.get(exp.id);
        assert!(row_opt.is_some(), "missing Numerics row {}", exp.id);
        let row = row_opt.expect("checked Some above");
        let check = verify_row_truth_matches_expected(row, exp);
        assert!(check.is_ok(), "literal check failed: {:?}", check.err());
    }

    // 2. Independently recompute every mathematical and IEEE-754 truth on the host.
    // KA-786: signed-zero additive identity in binary32.
    let neg_zero_sum = (-0.0_f32) + (-0.0_f32);
    let pos_zero_sum = (-0.0_f32) + 0.0_f32;
    assert_eq!(neg_zero_sum.to_bits(), 0x8000_0000);
    assert_eq!(pos_zero_sum.to_bits(), 0x0000_0000);
    assert_eq!(neg_zero_sum, pos_zero_sum);
    assert_ne!(neg_zero_sum.to_bits(), pos_zero_sum.to_bits());

    // KA-787: running batch mean vs isolated normalizer on observations {1, 3}.
    let batch_mean = (1_i32 + 3_i32) / 2;
    assert_eq!(batch_mean, 2);
    assert_eq!([1 - batch_mean, 3 - batch_mean], [-1, 1]);
    assert_eq!(1 - 1, 0);

    // KA-788: boundary-sensitive decision discordance.
    let x_a = 1.000_000_1_f64;
    let x_b = 0.999_999_9_f64;
    assert!(x_a >= 1.0 && x_b < 1.0);
    assert!(((x_a - x_b) - 2.0e-7_f64).abs() < 1.0e-13);

    // KA-789: exact one-sided 95% Clopper-Pearson upper bounds.
    let p_298 = clopper_pearson_upper(0, 298, 0.05);
    let p_299 = clopper_pearson_upper(0, 299, 0.05);
    assert!(p_298 > 0.01 && format!("{:.4}%", p_298 * 100.0) == "1.0002%");
    assert!(p_299 <= 0.01 && format!("{:.4}%", p_299 * 100.0) == "0.9969%");
    let p_30 = clopper_pearson_upper(30, 4096, 0.05);
    let p_31 = clopper_pearson_upper(31, 4096, 0.05);
    let p_82 = clopper_pearson_upper(82, 4096, 0.05);
    assert!(p_30 <= 0.01 && format!("{:.4}%", p_30 * 100.0) == "0.9921%");
    assert!(p_31 > 0.01 && format!("{:.4}%", p_31 * 100.0) == "1.0201%");
    assert!(p_82 > 0.02 && format!("{:.2}%", p_82 * 100.0) == "2.40%");

    // KA-790: centred [-4, 4) preserves -2^-25, while uncentred [0, 8) rounds 8 - 2^-25 to 8.0.
    let off = -2.0_f32.powi(-25);
    assert!((-4.0_f32..4.0_f32).contains(&off));
    assert_eq!((8.0_f32 + off).to_bits(), 0x4100_0000);
    let spacing_below_8 = 8.0_f32 - f32::from_bits(8.0_f32.to_bits() - 1);
    assert_eq!(spacing_below_8.to_bits(), 2.0_f32.powi(-21).to_bits());

    // KA-791: Sterbenz exactness over two binades [4, 8) and [8, 16) in both signs (2^25 values).
    let binade_size: u64 = 1 << 23;
    assert_eq!(2 * 2 * binade_size, 33_554_432);
    assert_eq!(1_u64 << 25, 33_554_432);
    let start_bits = 4.0_f32.to_bits();
    let end_bits = 16.0_f32.to_bits();
    assert_eq!(u64::from(end_bits - start_bits), 2 * binade_size);
    // Check dense strided sample plus every binade boundary in both signs.
    let mut probe_bits = vec![
        start_bits,
        start_bits + 1,
        8.0_f32.to_bits() - 1,
        8.0_f32.to_bits(),
        8.0_f32.to_bits() + 1,
        end_bits - 1,
        end_bits,
    ];
    let mut cur = start_bits;
    while cur < end_bits {
        probe_bits.push(cur);
        cur += 1024;
    }
    for bits in probe_bits {
        let x = f32::from_bits(bits);
        assert_eq!(f64::from(x - 8.0_f32), f64::from(x) - 8.0_f64);
        let nx = -x;
        assert_eq!(f64::from(nx + 8.0_f32), f64::from(nx) + 8.0_f64);
    }

    // KA-792: IEEE-754 binary32 spacing at 100 m, 1 km, [-4, 4), and [0, 8).
    let ulp_100 = f32::from_bits(100.0_f32.to_bits() + 1) - 100.0_f32;
    let ulp_1km = f32::from_bits(1000.0_f32.to_bits() + 1) - 1000.0_f32;
    let ulp_centred = 4.0_f32 - f32::from_bits(4.0_f32.to_bits() - 1);
    let ulp_uncentred = 8.0_f32 - f32::from_bits(8.0_f32.to_bits() - 1);
    assert_eq!(ulp_100.to_bits(), 2.0_f32.powi(-17).to_bits());
    assert_eq!(ulp_1km.to_bits(), 2.0_f32.powi(-14).to_bits());
    assert_eq!(ulp_centred.to_bits(), 2.0_f32.powi(-22).to_bits());
    assert_eq!(ulp_uncentred.to_bits(), 2.0_f32.powi(-21).to_bits());
    assert_eq!(format!("{:.2}", f64::from(ulp_100) * 1.0e6), "7.63");
    assert_eq!(format!("{:.1}", f64::from(ulp_1km) * 1.0e6), "61.0");
    assert_eq!(format!("{:.3}", f64::from(ulp_centred) * 1.0e6), "0.238");
    assert_eq!(format!("{:.3}", f64::from(ulp_uncentred) * 1.0e6), "0.477");

    // KA-794: (x >> 8) * 2^-24 exact in [0, 1) with max 0x3F7FFFFF vs full-word 1.0.
    assert_eq!(1_u64 << 24, 16_777_216);
    let u_max = ((u32::MAX >> 8) as f32) * 2.0_f32.powi(-24);
    assert_eq!(u_max.to_bits(), 0x3F7F_FFFF);
    assert!(u_max < 1.0_f32);
    let bad_u_max = (u32::MAX as f32) * 2.0_f32.powi(-32);
    assert_eq!(bad_u_max.to_bits(), 0x3F80_0000);

    // KA-797: exact K-scale diagonal scaling on H_ii = 10^-8.
    let h_ii = 1.0e-8_f64;
    let e_i = h_ii.log2().floor() as i32;
    assert_eq!(e_i, -27);
    let ceil_half = if e_i >= 0 { (e_i + 1) / 2 } else { e_i / 2 };
    assert_eq!(ceil_half, -13);
    let d_val: u64 = 1 << (-ceil_half);
    assert_eq!(d_val, 8192);
    let scaled_diag = (d_val as f64) * (d_val as f64) * h_ii;
    assert!((0.5..2.0).contains(&scaled_diag));
    assert_eq!(format!("{scaled_diag:.3}"), "0.671");
    assert_eq!(format!("{scaled_diag:.8}"), "0.67108864");

    // KA-798: scaled residual vs unscaled test on H = diag(1, 1e-8), r = (0, 1e-7).
    let r2 = 1.0e-7_f64;
    assert!(((r2 / h_ii) - 10.0).abs() < 1.0e-12);
    let scaled_r2 = (d_val as f64) * r2;
    assert!((scaled_r2 - 8.192e-4).abs() < 1.0e-15);
    assert!(scaled_r2 > 1.0e-6 && r2 < 1.0e-6);

    // KA-800: 14-bit f32 bit-pattern histogram bins and order-dependent two-centroid sketch.
    assert_eq!(0.0_f32.to_bits() >> 18, 0);
    assert_eq!(3.0_f32.to_bits() >> 18, 4112);
    assert_eq!(5.0_f32.to_bits() >> 18, 4136);
    assert_eq!(9.0_f32.to_bits() >> 18, 4164);
    assert!((2.0_f64.powi(-5) * 100.0 - 3.125).abs() < 1.0e-12);
    let sk_a = two_centroid_sketch(&[0.0, 3.0, 5.0, 9.0]);
    let sk_b = two_centroid_sketch(&[0.0, 9.0, 5.0, 3.0]);
    assert_eq!(sk_a[0].1, 3);
    assert!((sk_a[0].0 - (8.0 / 3.0)).abs() < 1.0e-12);
    assert_eq!(sk_a[1], (9.0, 1));
    assert_eq!(sk_b[0], (1.5, 2));
    assert_eq!(sk_b[1], (7.0, 2));

    // KA-803: pairing variance multiplier and Lyapunov 1-ulp divergence horizon.
    let mult = (1.0_f64 - 0.50_f64) / (1.0_f64 - 0.95_f64);
    assert!((mult - 10.0).abs() < 1.0e-12);
    let ln_2_24 = 24.0_f64 * 2.0_f64.ln();
    assert_eq!(format!("{ln_2_24:.6}"), "16.635532");
    assert_eq!(format!("{ln_2_24:.2}"), "16.64");
}

// ---------------------------------------------------------------------------
// 4. ka_numerics_owner_tests_exist
// ---------------------------------------------------------------------------

#[test]
#[allow(clippy::print_stdout)]
fn ka_numerics_owner_tests_exist() {
    let reg_root = registry_root();
    let code_root = repo_root();
    let (ka, _) = KnownAnswers::load(&reg_root).expect("load known_answers.toml");
    let rows = numerics_rows(&ka);

    let active_ms = env::var("FROB_MILESTONE")
        .ok()
        .and_then(|s| Milestone::parse(&s))
        .unwrap_or(Milestone::M0);
    let statuses = evaluate_owner_bindings(&reg_root, &code_root, &rows, active_ms);
    assert_eq!(statuses.len(), 21);

    // KA-800 (N35-21) and KA-805 (BD-013) are already landed in this workspace and MUST be bound.
    assert_eq!(
        statuses.get("KA-800").copied(),
        Some(OwnerBindingStatus::Bound),
        "KA-800 owner tests in frob-core::hist must resolve as bound"
    );
    assert_eq!(
        statuses.get("KA-805").copied(),
        Some(OwnerBindingStatus::Bound),
        "KA-805 owner tests in frob-kir/frob-kernels must resolve as bound"
    );

    let bound = statuses
        .values()
        .filter(|&&s| s == OwnerBindingStatus::Bound)
        .count();
    let not_due = statuses
        .values()
        .filter(|&&s| s == OwnerBindingStatus::NotDue)
        .count();
    let unbound = statuses
        .values()
        .filter(|&&s| s == OwnerBindingStatus::Unbound)
        .count();
    assert_eq!(bound + not_due + unbound, 21);
    println!(
        "KA_NUMERICS_OWNERS milestone={} bound={} not_due={} unbound={}",
        active_ms.as_str(),
        bound,
        not_due,
        unbound
    );
}

// ---------------------------------------------------------------------------
// 5. ka_numerics_controls_registered
// ---------------------------------------------------------------------------

#[test]
fn ka_numerics_controls_registered() {
    let ws = registry_root();
    let opts = ValidationOptions::for_root(&ws);
    let (ka, report) = load_and_validate(&ws, &opts).expect("load known_answers.toml");

    // 1. Live known_answers.toml states controls on exactly 12 rows (11 plan-time + KA-791)
    //    and leaves the other 9 as `none stated`; none has typed an NC- number yet (`N35-KA` Scope).
    let mut stated_count = 0usize;
    let mut none_stated_count = 0usize;
    for exp in EXPECTED_ROWS {
        let row = ka.get(exp.id).expect("row present");
        let is_none = is_no_stated_control(&row.control);
        if exp.stated_control {
            assert!(
                !is_none,
                "{} must carry a stated negative control (got {:?})",
                exp.id, row.control.text
            );
            stated_count += 1;
        } else {
            assert!(
                is_none,
                "{} must carry `none stated` until owner/N38b-34 registers its control (got {:?})",
                exp.id, row.control.text
            );
            none_stated_count += 1;
            let rr = report.row(exp.id).expect("row report");
            assert_eq!(
                rr.eligibility,
                Eligibility::ObligationControl,
                "{} without registered control must be `obligation: control`, never `eligible`",
                exp.id
            );
            assert!(!rr.is_eligible());
        }
    }
    assert_eq!(stated_count, 12);
    assert_eq!(none_stated_count, 9);

    // KA-791 explicitly carries N35-KA's stated control naming GATE-SPARK-05.
    let ka791 = ka.get("KA-791").expect("KA-791");
    assert!(
        ka791.control.text.contains("KA-790") && ka791.control.text.contains("GATE-SPARK-05"),
        "KA-791 must carry the uncentred [0, 8) shift control naming KA-790 and GATE-SPARK-05: {:?}",
        ka791.control.text
    );
    // KA-801 explicitly carries removed_check so it never trips boundary-only.
    let ka801 = ka.get("KA-801").expect("KA-801");
    assert!(
        ka801
            .control
            .removed_check
            .as_deref()
            .is_some_and(|rc| !rc.trim().is_empty()),
        "KA-801 must carry `removed_check` to distinguish refusal-check removal from boundary-only"
    );

    // 2. Run N38b-05 seeding on an isolated scratch copy (two passes -> D0 idempotent).
    let seed_ws = stage_seed_scratch(&ws, "controls_seed");
    let pass1 = seed_tree(&seed_ws, None).expect("seed_tree pass 1");
    let pass2 = seed_tree(&seed_ws, None).expect("seed_tree pass 2");
    assert!(
        pass2.is_noop(),
        "second seeding pass must be a strict no-op"
    );

    let seeded_ka_by_id: BTreeMap<&str, &Row> = pass1
        .known_answers
        .iter()
        .filter(|r| !r.id.is_empty())
        .map(|r| (r.id.as_str(), r))
        .collect();
    let ctrl_by_id: BTreeMap<&str, _> = pass1.controls.iter().map(|c| (c.id.as_str(), c)).collect();
    let gates = GateRegistry::load(&seed_ws).expect("load gates.toml");

    for exp in EXPECTED_ROWS {
        let srow_opt = seeded_ka_by_id.get(exp.id).copied();
        assert!(srow_opt.is_some(), "{} missing after seeding", exp.id);
        let srow = srow_opt.expect("checked Some above");
        if exp.stated_control {
            assert!(
                !srow.control.nc.is_empty(),
                "{} stated control must receive an NC- identifier from seed_tree",
                exp.id
            );
            for nc_id in &srow.control.nc {
                let ctrl_opt = ctrl_by_id.get(nc_id.as_str()).copied();
                assert!(
                    ctrl_opt.is_some(),
                    "{} points to missing control `{nc_id}`",
                    exp.id
                );
                let ctrl = ctrl_opt.expect("checked Some above");
                let shared = match exp.id {
                    "KA-787" => Some(("CX-368", "N35-15:normalizer-in-segment")),
                    "KA-793" => Some(("CX-371", "N35-24:sequential-stream")),
                    "KA-796" => Some(("CX-372", "N35-30:chol-scale-by-ten")),
                    _ => None,
                };
                if let Some((cx, plant)) = shared {
                    assert_eq!(srow.control.nc.len(), 1, "{} duplicated", exp.id);
                    assert_eq!(ctrl.seed, cx, "{nc_id} seed mismatch");
                    assert_eq!(ctrl.kind, ControlKind::Mutation);
                    let (_, feature) = plant.split_once(':').expect("qualified plant");
                    assert_eq!(ctrl.feature.as_deref(), Some(feature));
                    assert!(ctrl.gate.iter().any(|g| g == exp.owner));
                    assert!(ctrl.gate.iter().any(|g| g == "GATE-GAUNT-03"));
                    for pass in [&pass1, &pass2] {
                        for seed in [cx, exp.id] {
                            assert_eq!(pass.seed_map.get(seed, plant), Some(nc_id.as_str()));
                        }
                        assert!(!pass.controls.iter().any(|c| c.seed == exp.id));
                        assert_eq!(
                            pass.controls.iter().filter(|c| c.seed == cx).count(),
                            1,
                            "{cx} must own the only record for {plant}"
                        );
                    }
                } else {
                    assert_eq!(ctrl.seed, exp.id, "{nc_id} seed mismatch");
                }
                assert!(
                    !ctrl.gate.is_empty() && ctrl.gate.iter().all(|g| gates.is_control_target(g)),
                    "{nc_id} for {} has invalid gates: {:?}",
                    exp.id,
                    ctrl.gate
                );
            }
        } else {
            assert!(
                srow.control.nc.is_empty(),
                "{} (`none stated`) must not be assigned an NC- record by seed_tree: {:?}",
                exp.id,
                srow.control.nc
            );
        }
    }

    // Specific checks: KA-800 links existing NC-0413, and KA-791 receives seed = "KA-791".
    let ka800_seeded = seeded_ka_by_id.get("KA-800").expect("KA-800 seeded");
    assert!(
        ka800_seeded.control.nc.iter().any(|id| id == "NC-0413"),
        "KA-800 must link existing NC-0413, got {:?}",
        ka800_seeded.control.nc
    );
    let ka791_seeded = seeded_ka_by_id.get("KA-791").expect("KA-791 seeded");
    let ka791_nc = ka791_seeded
        .control
        .nc
        .first()
        .expect("KA-791 must receive an NC- record");
    let ka791_ctrl = ctrl_by_id.get(ka791_nc.as_str()).expect("KA-791 control");
    assert_eq!(ka791_ctrl.seed, "KA-791");
    assert!(ka791_ctrl.gate.iter().any(|g| g == "GATE-SPARK-05"));

    // All seeded controls validate cleanly under BD-025's loader!
    let controls_toml = serialize_controls_file(&pass1.controls);
    let ctrl_valid =
        load_and_validate_controls(&controls_toml, CONTROLS_PATH, None, &gates, &seed_ws);
    assert!(
        ctrl_valid.is_ok(),
        "seeded controls failed BD-025 validation: {:?}",
        ctrl_valid.err()
    );

    // 3. Re-validate the seeded scratch registry and confirm the 9 none-stated rows remain
    //    `obligation: control` (never `eligible`).
    let mut seed_opts = ValidationOptions::for_root(&seed_ws);
    seed_opts.check_second_files = false;
    let (_, post_report) =
        load_and_validate(&seed_ws, &seed_opts).expect("validate post-seed scratch registry");
    for exp in EXPECTED_ROWS.iter().filter(|e| !e.stated_control) {
        let rr = post_report.row(exp.id).expect("post-seed row report");
        assert_eq!(rr.eligibility, Eligibility::ObligationControl);
        assert!(!rr.is_eligible());
    }
}

#[test]
fn ka_numerics_conflicting_shared_plant_is_rejected() {
    let ws = stage_seed_scratch(&registry_root(), "shared_plant_conflict");
    let (mut map, _) = SeedMap::load(&ws).expect("load seed map");
    let wrong = map
        .get("CX-371", "N35-24:sequential-stream")
        .expect("registered stream control")
        .to_owned();
    map.insert("KA-787", "N35-15:normalizer-in-segment", wrong);
    fs::write(ws.join(SEED_MAP_PATH), map.to_canonical_toml())
        .expect("plant conflicting link in scratch");
    let snapshot = || {
        [SEED_MAP_PATH, KNOWN_ANSWERS_PATH, CONTROLS_PATH]
            .map(|path| fs::read(ws.join(path)).expect("read scratch registry"))
    };
    let before = snapshot();
    let err = seed_tree(&ws, None).expect_err("must not silently reassign an existing link");
    assert!(
        matches!(&err, SeedError::Parse(msg) if msg.contains("KA-787 conflicts with")
            && msg.contains("N35-15:normalizer-in-segment")),
        "{err}"
    );
    for (old, new) in before.into_iter().zip(snapshot()) {
        assert!(old == new, "seeder partially published a conflicting link");
    }
}

// ---------------------------------------------------------------------------
// 6. ka_row_value_not_rewritten
// ---------------------------------------------------------------------------

#[test]
fn ka_row_value_not_rewritten() {
    let ws = registry_root();
    let (ka, _) = KnownAnswers::load(&ws).expect("load known_answers.toml");

    // 1. Planted edit of KA-786 bit pattern (0x80000000 -> 0x00000000) fails literal check.
    let exp_786 = EXPECTED_ROWS
        .iter()
        .find(|e| e.id == "KA-786")
        .expect("KA-786 expected");
    let mut bad_786 = ka.get("KA-786").expect("KA-786").clone();
    let mut entries_786 = bad_786
        .truth
        .value
        .as_table()
        .expect("KA-786 truth table")
        .clone()
        .into_inner();
    entries_786.get_mut("sum_bits").expect("sum_bits key").value =
        Value::Str("0x00000000".to_owned());
    bad_786.truth.value = Value::Table(Table::from_entries(entries_786));
    let err_786 = verify_row_truth_matches_expected(&bad_786, exp_786)
        .expect_err("rewriting KA-786 sum_bits to 0x00000000 must fail literal check");
    assert!(
        err_786.contains("KA-786")
            && err_786.contains("sum_bits")
            && err_786.contains("0x80000000"),
        "unexpected KA-786 mismatch error: {err_786}"
    );

    // 2. Planted edit of KA-789 min_admissible_n (299 -> 300) fails literal check.
    let exp_789 = EXPECTED_ROWS
        .iter()
        .find(|e| e.id == "KA-789")
        .expect("KA-789 expected");
    let mut bad_789 = ka.get("KA-789").expect("KA-789").clone();
    let mut entries_789 = bad_789
        .truth
        .value
        .as_table()
        .expect("KA-789 truth table")
        .clone()
        .into_inner();
    entries_789
        .get_mut("min_admissible_n")
        .expect("min_admissible_n key")
        .value = Value::Int(300);
    bad_789.truth.value = Value::Table(Table::from_entries(entries_789));
    let err_789 = verify_row_truth_matches_expected(&bad_789, exp_789)
        .expect_err("rewriting KA-789 min_admissible_n to 300 must fail literal check");
    assert!(
        err_789.contains("KA-789")
            && err_789.contains("min_admissible_n")
            && err_789.contains("299"),
        "unexpected KA-789 mismatch error: {err_789}"
    );

    // 3. Planted renumbering / repurposing / removal / out-of-order fails N38a-12 append-only rule.
    let num_slice: Vec<Row> = numerics_rows(&ka).into_iter().cloned().collect();

    // (a) Repurposing KA-786 to a different case -> Renumbered.
    let mut repurposed = num_slice.clone();
    repurposed[1].case = "Renumbered unrelated case".to_owned();
    let err_renum = validate_ids_and_history(Some(&num_slice), &repurposed, "next.toml", true)
        .expect_err("repurposing KA-786 case must fail Renumbered");
    assert_eq!(err_renum.reason, Some(HarnessReason::Renumbered));
    assert_eq!(err_renum.row.as_deref(), Some("KA-786"));

    // (b) Removing KA-791 -> Removed.
    let removed: Vec<Row> = num_slice
        .iter()
        .filter(|r| r.id != "KA-791")
        .cloned()
        .collect();
    let err_rem = validate_ids_and_history(Some(&num_slice), &removed, "removed.toml", false)
        .expect_err("removing KA-791 must fail Removed");
    assert_eq!(err_rem.reason, Some(HarnessReason::Removed));
    assert_eq!(err_rem.row.as_deref(), Some("KA-791"));

    // (c) Swapping KA-786 and KA-787 -> OutOfOrder.
    let mut swapped = num_slice.clone();
    swapped.swap(1, 2);
    let err_ooo = validate_ids_and_history(Some(&num_slice), &swapped, "swapped.toml", false)
        .expect_err("swapping KA-786 and KA-787 must fail OutOfOrder");
    assert_eq!(err_ooo.reason, Some(HarnessReason::OutOfOrder));

    // (d) Round-trip formatting of the 21 Numerics rows preserves every truth value identically.
    let rendered = format_registry_toml(&num_slice);
    let reparsed = KnownAnswers::parse_str(&rendered, "roundtrip.toml").expect("reparse 21 rows");
    assert_eq!(reparsed.all().len(), 21);
    for (orig, rt) in num_slice.iter().zip(reparsed.all().iter()) {
        assert!(
            orig.eq_values(rt),
            "round-trip formatting altered row {}",
            orig.id
        );
    }
}

// ---------------------------------------------------------------------------
// 7. CLI inspector invoked by scripts/e2e/numerics_ka_registry.sh (--ignored)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "CLI helper invoked by scripts/e2e/numerics_ka_registry.sh"]
#[allow(clippy::print_stdout)]
fn numerics_ka_check() {
    let ws = registry_root();
    let code_root = repo_root();
    let opts = ValidationOptions::for_root(&ws);
    let loaded = load_and_validate(&ws, &opts);
    assert!(
        loaded.is_ok(),
        "numerics_ka_check validation failed: {:?}",
        loaded.err()
    );
    let (ka, report) = loaded.expect("checked Ok above");

    let rows = numerics_rows(&ka);
    assert_eq!(rows.len(), 21, "expected 21 Numerics rows KA-785..=KA-805");

    // Enforce all literal pins (catches KA-786 0x80000000->0x00000000 and KA-789 299->300).
    for exp in EXPECTED_ROWS {
        let row = ka.get(exp.id).expect("row present");
        let check = verify_row_truth_matches_expected(row, exp);
        assert!(
            check.is_ok(),
            "numerics_ka_check literal mismatch: {:?}",
            check.err()
        );
    }

    // Enforce KA-791 stated negative control (catches KA-791 control text deleted).
    let ka791 = ka.get("KA-791").expect("KA-791");
    assert!(
        !is_no_stated_control(&ka791.control)
            && ka791.control.text.contains("KA-790")
            && ka791.control.text.contains("GATE-SPARK-05"),
        "KA-791 control text missing or altered (`obligation: control`): {:?}",
        ka791.control.text
    );

    // Run seeding on a scratch copy of `ws` to compute post-seed control.nc counts per row.
    let seed_ws = stage_seed_scratch(&ws, "cli_seed");
    let seeded = seed_tree(&seed_ws, None).expect("seed_tree on scratch copy");
    let seeded_nc_map: BTreeMap<&str, usize> = seeded
        .known_answers
        .iter()
        .filter(|r| !r.id.is_empty())
        .map(|r| (r.id.as_str(), r.control.nc.len()))
        .collect();

    // Check owner test binding status (honoring FROB_MILESTONE, default M0).
    let active_ms = env::var("FROB_MILESTONE")
        .ok()
        .and_then(|s| Milestone::parse(&s))
        .unwrap_or(Milestone::M0);
    let bindings = evaluate_owner_bindings(&ws, &code_root, &rows, active_ms);

    let mut stated = 0usize;
    let mut open_controls = 0usize;
    let mut bound = 0usize;
    let mut not_due = 0usize;
    let mut unbound = 0usize;

    // Leading newline ensures libtest's inline prefix under `--nocapture` never merges with row 1.
    println!();
    for row in &rows {
        let rr = report.row(&row.id).expect("missing row report");
        let nc_after = seeded_nc_map.get(row.id.as_str()).copied().unwrap_or(0);
        let binding = bindings.get(&row.id).copied().expect("binding status");
        if is_no_stated_control(&row.control) {
            open_controls += 1;
        } else {
            stated += 1;
        }
        match binding {
            OwnerBindingStatus::Bound => bound += 1,
            OwnerBindingStatus::NotDue => not_due += 1,
            OwnerBindingStatus::Unbound => unbound += 1,
        }
        println!(
            "NUMERICS_KA_ROW\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            row.id,
            if row.owner.is_empty() {
                "-"
            } else {
                row.owner.as_str()
            },
            row.due,
            row.tier,
            rr.eligibility.label(),
            nc_after,
            binding.as_str()
        );
    }
    println!(
        "NUMERICS_KA_SUMMARY rows={} stated={} open_controls={} bound={} not_due={} unbound={}",
        rows.len(),
        stated,
        open_controls,
        bound,
        not_due,
        unbound
    );
}
