//! `frob eval rank-agreement` wired directly to `frob-opt::selecting_rung` (`BD-328`,
//! `GATE-CORTEX-21`, `N23b-35:cx-511`).
//!
//! Measures exact Kendall rank correlation `tau-a`, deterministic paired bootstrap 95% intervals,
//! true-top-`B` band agreement including cutoff ties, top-`m`-in-top-`k` recall, finalist
//! containment rank, and retained regret via `frob_opt::selecting_rung::{kendall_tau, finalist_check}`.
//!
//! Supports:
//! - Named diagnostic fixtures (`--fixture forty-design-winner-third`, `forty-design-selective`,
//!   `forty-design-uninformative`), always labelled `synthetic: true`.
//! - Real paired score JSON files inside the workspace path jail (`--designs <rel.json> --pair <a,b>`),
//!   labelled `synthetic: false`.
//! - Live multi-tier GPU/referee rollout specs (`@set:*`) are honestly refused with `FROB-REF-724`
//!   until the cross-tier batch rollout runner is linked.

#![allow(clippy::result_large_err)]

use std::fs::{self, File, Metadata};
use std::io::Read as _;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;
use std::path::{Component, Path};
use std::sync::Arc;

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::refusal::{Repair, RetryPolicy};
use frob_opt::selecting_rung::{finalist_check, kendall_tau};

use crate::dispatch::in_process::CheckedHandler;
use crate::dispatch::{HandlerContext, HandlerTable, Preflight, ResolvedRequest};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, Tree};
use crate::operator::argument_fields;

const MIN_SELECTIVE_TAU: f64 = 0.70;
const MIN_BAND_SELECTIVE_TAU: f64 = 0.50;
const MIN_DISCARD_TAU: f64 = 0.30;
const MAX_SELECTIVE_REGRET: f64 = 0.0;
const BOOTSTRAP_RESAMPLES: usize = 200;
const MAX_PATH_BYTES: usize = 512;
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

const KNOWN_FIXTURES: &[&str] = &[
    "forty-design-winner-third",
    "forty-design-selective",
    "forty-design-uninformative",
];

pub(super) fn register(table: &mut HandlerTable) {
    table.register("eval.rank-agreement", Arc::new(CheckedHandler(prepare)));
}

fn text(s: impl ToString) -> Tree {
    Tree::Str(s.to_string())
}

fn num_i64(n: impl ToString) -> Tree {
    Tree::Num(n.to_string())
}

// Only the bounded correlations, intervals and recall use six decimal places.
fn rounded_fraction(v: f64) -> Tree {
    let rounded = (v * 1_000_000.0).round() / 1_000_000.0;
    let final_v = if rounded == 0.0 { 0.0 } else { rounded };
    Tree::Num(format!("{final_v}"))
}

fn obj<const N: usize>(members: [(&str, Tree); N]) -> Tree {
    Tree::Obj(
        members
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
    )
}

fn unmapped(error: impl ToString) -> HandlerFault {
    HandlerFault::Unmapped(error.to_string())
}

fn bad_input(parameter: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(parameter, required);
    fields.observed = observed.to_owned();
    fields.required = required.to_owned();
    HandlerFault::Refused {
        code: "FROB-REF-802".to_owned(),
        fields,
    }
}

fn unavailable(parameter: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(
        parameter,
        "live multi-tier rollout execution is not linked in this build",
    );
    fields.observed = observed.to_owned();
    fields.required = required.to_owned();
    fields.retry = RetryPolicy::Never;
    fields.repairs = vec![
        Repair::with_detail(
            "frob eval rank-agreement --fixture forty-design-winner-third --k 2 --m 1 --band true-top-10 --key ra-1 --json",
            "Run the selecting-rung winner-containment check on a named fixture.",
        ),
        Repair::with_detail(
            "frob eval rank-agreement --designs <scores.json> --pair surrogate,referee --key ra-1 --json",
            "Pass a workspace-relative JSON file of paired true/predicted scores.",
        ),
    ];
    HandlerFault::Refused {
        code: "FROB-REF-724".to_owned(),
        fields,
    }
}

struct StratumScores {
    stratum: String,
    true_scores: Vec<f64>,
    predicted_scores: Vec<f64>,
}

struct PreparedAgreement {
    synthetic: bool,
    k: Option<usize>,
    m: Option<usize>,
    band_top_n: Option<usize>,
    strata: Vec<StratumScores>,
    input_digest_hex: String,
}

fn parse_band(raw: &str) -> Result<usize, HandlerFault> {
    let Some(suffix) = raw.strip_prefix("true-top-") else {
        return Err(bad_input(
            "band",
            raw,
            "a band specification of the form `true-top-<N>` with N >= 2",
        ));
    };
    let n = suffix.parse::<usize>().map_err(|_| {
        bad_input(
            "band",
            raw,
            "a band specification of the form `true-top-<N>` with integer N >= 2",
        )
    })?;
    if n < 2 {
        return Err(bad_input(
            "band",
            raw,
            "band size N must be at least 2 so Kendall tau is defined",
        ));
    }
    Ok(n)
}

fn fixture_strata(
    fixture: &str,
    stratum_override: Option<&str>,
) -> Result<Vec<StratumScores>, HandlerFault> {
    match fixture {
        "forty-design-winner-third" => {
            // 40 designs where true #1 (100.0) is predicted #3 behind true #2 (96.0) and true #3 (94.0),
            // while all 37 remaining designs are strictly concordant:
            // overall Kendall tau-a = 776 / 780 ≈ 0.994872 (>= 0.85), yet at k=2 the true winner is lost
            // with regret = 4.0 and containment_rank = 3 (GATE-CORTEX-21 / N23b-35:cx-511).
            let mut true_scores = Vec::with_capacity(40);
            let mut predicted_scores = Vec::with_capacity(40);
            true_scores.push(100.0);
            predicted_scores.push(94.0);
            true_scores.push(96.0);
            predicted_scores.push(98.0);
            true_scores.push(94.0);
            predicted_scores.push(96.0);
            for idx in 3..40 {
                let s = 92.0 - 2.0 * (idx - 3) as f64;
                true_scores.push(s);
                predicted_scores.push(s);
            }
            Ok(vec![StratumScores {
                stratum: stratum_override
                    .unwrap_or("fixture:forty-design-winner-third")
                    .to_owned(),
                true_scores,
                predicted_scores,
            }])
        }
        "forty-design-selective" => {
            let mut true_scores = Vec::with_capacity(40);
            let mut predicted_scores = Vec::with_capacity(40);
            for idx in 0..40 {
                let s = 100.0 - 2.0 * idx as f64;
                true_scores.push(s);
                // Preserve true #1 at rank 1; swap one low-ranking pair (indices 20 and 21) so tau is
                // realistic (< 1.0) while winner containment and regret remain exact.
                let pred = match idx {
                    20 => 100.0 - 2.0 * 21.0,
                    21 => 100.0 - 2.0 * 20.0,
                    _ => s,
                };
                predicted_scores.push(pred);
            }
            Ok(vec![StratumScores {
                stratum: stratum_override
                    .unwrap_or("fixture:forty-design-selective")
                    .to_owned(),
                true_scores,
                predicted_scores,
            }])
        }
        "forty-design-uninformative" => {
            let mut true_scores = Vec::with_capacity(40);
            let mut predicted_scores = Vec::with_capacity(40);
            for idx in 0..40 {
                true_scores.push(100.0 - 2.0 * idx as f64);
                // Deterministic sawtooth permutation with near-zero / negative rank correlation.
                let rev = ((idx * 17 + 13) % 40) as f64;
                predicted_scores.push(rev);
            }
            Ok(vec![StratumScores {
                stratum: stratum_override
                    .unwrap_or("fixture:forty-design-uninformative")
                    .to_owned(),
                true_scores,
                predicted_scores,
            }])
        }
        other => Err(bad_input(
            "fixture",
            other,
            &format!("one of: {}", KNOWN_FIXTURES.join(", ")),
        )),
    }
}

fn read_jailed_json(root: &Path, rel: &str) -> Result<Vec<u8>, HandlerFault> {
    if rel.len() > MAX_PATH_BYTES {
        return Err(bad_input(
            "designs",
            "too-long",
            "a workspace-relative .json score file",
        ));
    }
    if rel.chars().any(char::is_control) || rel.contains('\\') {
        return Err(bad_input(
            "designs",
            rel,
            "a workspace-relative .json score file without control characters or backslashes",
        ));
    }
    let mut path = root.to_path_buf();
    let mut checked: Option<Metadata> = None;
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(part) => path.push(part),
            Component::CurDir => continue,
            Component::ParentDir => {
                return Err(bad_input(
                    "designs",
                    rel,
                    "a workspace-relative path (parent traversal `..` is forbidden)",
                ));
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(bad_input(
                    "designs",
                    rel,
                    "a workspace-relative path (absolute paths are forbidden)",
                ));
            }
        }
        let meta = fs::symlink_metadata(&path).map_err(|e| {
            bad_input(
                "designs",
                &format!("{rel}: {}", e.kind()),
                "a readable workspace-relative .json score file",
            )
        })?;
        if meta.is_symlink() {
            return Err(bad_input(
                "designs",
                rel,
                "a non-symlink workspace-relative .json score file",
            ));
        }
        checked = Some(meta);
    }
    let checked = checked.filter(Metadata::is_file).ok_or_else(|| {
        bad_input(
            "designs",
            rel,
            "a regular workspace-relative .json score file",
        )
    })?;
    let file = File::open(&path).map_err(|e| {
        bad_input(
            "designs",
            &format!("{rel}: {}", e.kind()),
            "a readable workspace-relative .json score file",
        )
    })?;
    #[cfg(unix)]
    {
        let opened = file.metadata().map_err(|e| {
            bad_input(
                "designs",
                &format!("{rel}: {}", e.kind()),
                "a readable workspace-relative .json score file",
            )
        })?;
        if (opened.dev(), opened.ino()) != (checked.dev(), checked.ino()) {
            return Err(bad_input("designs", rel, "a non-symlink regular file"));
        }
    }
    #[cfg(not(unix))]
    let _ = checked;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| bad_input("designs", &e.to_string(), "readable JSON score file"))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(bad_input(
            "designs",
            "file-too-large",
            &format!("a JSON score file of at most {MAX_FILE_BYTES} bytes"),
        ));
    }
    Ok(bytes)
}

fn parse_score_array(tree: &Tree, label: &str) -> Result<Vec<f64>, HandlerFault> {
    let arr = tree
        .as_array()
        .ok_or_else(|| bad_input("designs", label, "an array of finite numeric scores"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(v) = item.as_f64() else {
            return Err(bad_input("designs", label, "finite numeric scores"));
        };
        if !v.is_finite() {
            return Err(bad_input("designs", label, "finite numeric scores"));
        }
        out.push(v);
    }
    Ok(out)
}

fn parse_stratum_object(node: &Tree, default_name: &str) -> Result<StratumScores, HandlerFault> {
    let stratum = node
        .get("stratum")
        .and_then(Tree::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_name)
        .to_owned();

    let (true_scores, predicted_scores) = if let (Some(t), Some(p)) =
        (node.get("true_scores"), node.get("predicted_scores"))
    {
        (
            parse_score_array(t, "true_scores")?,
            parse_score_array(p, "predicted_scores")?,
        )
    } else if let Some(rows) = node.get("designs").and_then(Tree::as_array) {
        let mut ts = Vec::with_capacity(rows.len());
        let mut ps = Vec::with_capacity(rows.len());
        for row in rows {
            let t = row
                .get("true")
                .and_then(Tree::as_f64)
                .filter(|v| v.is_finite())
                .ok_or_else(|| {
                    bad_input("designs", "designs[*].true", "finite numeric true score")
                })?;
            let p = row
                .get("predicted")
                .and_then(Tree::as_f64)
                .filter(|v| v.is_finite())
                .ok_or_else(|| {
                    bad_input(
                        "designs",
                        "designs[*].predicted",
                        "finite numeric predicted score",
                    )
                })?;
            ts.push(t);
            ps.push(p);
        }
        (ts, ps)
    } else {
        return Err(bad_input(
            "designs",
            "missing scores",
            "object with `true_scores`/`predicted_scores`, `designs: [{true, predicted}]`, or `strata: [...]`",
        ));
    };

    if true_scores.len() < 2 || true_scores.len() != predicted_scores.len() {
        return Err(bad_input(
            "designs",
            &format!(
                "len(true)={}, len(predicted)={}",
                true_scores.len(),
                predicted_scores.len()
            ),
            "equal-length score arrays with at least 2 designs",
        ));
    }

    Ok(StratumScores {
        stratum,
        true_scores,
        predicted_scores,
    })
}

fn load_score_file(
    root: &Path,
    rel: &str,
    default_stratum: &str,
) -> Result<(Vec<StratumScores>, String), HandlerFault> {
    let bytes = read_jailed_json(root, rel)?;
    let digest = hash_blob(&bytes).to_hex();
    let doc = Tree::parse(&bytes).map_err(|e| {
        bad_input(
            "designs",
            &format!("{rel}: {}", e.message),
            "valid JSON score document",
        )
    })?;
    if let Some(arr) = doc.get("strata").and_then(Tree::as_array) {
        if arr.is_empty() {
            return Err(bad_input(
                "designs",
                "empty strata",
                "non-empty `strata` array",
            ));
        }
        let mut out = Vec::with_capacity(arr.len());
        for (idx, item) in arr.iter().enumerate() {
            let fallback = format!("{default_stratum}#{idx}");
            out.push(parse_stratum_object(item, &fallback)?);
        }
        Ok((out, digest))
    } else {
        Ok((vec![parse_stratum_object(&doc, default_stratum)?], digest))
    }
}

fn validate_pair(pair: &str) -> Result<(), HandlerFault> {
    let Some((lhs, rhs)) = pair.split_once(',') else {
        return Err(bad_input(
            "pair",
            pair,
            "two comma-separated rung/tier labels (e.g. `surrogate,referee` or `tier:gpu-cuda,referee`)",
        ));
    };
    if lhs.trim().is_empty() || rhs.trim().is_empty() || rhs.contains(',') {
        return Err(bad_input(
            "pair",
            pair,
            "exactly two non-empty comma-separated rung/tier labels",
        ));
    }
    Ok(())
}

fn prepare(req: &ResolvedRequest, _ctx: &HandlerContext<'_>) -> Result<Preflight, HandlerFault> {
    prepare_in(req, Path::new("."))
}

fn prepare_in(req: &ResolvedRequest, root: &Path) -> Result<Preflight, HandlerFault> {
    let prepared = check_request(req, root)?;
    Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
        cx.checkpoint().map_err(unmapped)?;
        execute(&req.verb, &prepared)
    })))
}

fn check_request(req: &ResolvedRequest, root: &Path) -> Result<PreparedAgreement, HandlerFault> {
    let str_arg = |key: &str| req.args.get(key).and_then(Tree::as_str);
    let usize_arg = |key: &str| -> Result<Option<usize>, HandlerFault> {
        match req.args.get(key).and_then(Tree::as_int53) {
            Some(v) if v >= 1 => usize::try_from(v)
                .map(Some)
                .map_err(|_| bad_input(key, &v.to_string(), "positive integer")),
            Some(v) => Err(bad_input(key, &v.to_string(), "integer >= 1")),
            None => Ok(None),
        }
    };

    let k = usize_arg("k")?;
    let m = usize_arg("m")?;
    let band_top_n = match str_arg("band") {
        Some(b) => Some(parse_band(b)?),
        None => None,
    };
    let stratum_override = str_arg("stratum");

    let (synthetic, strata, input_digest_hex) = if let Some(fixture) = str_arg("fixture") {
        let strata = fixture_strata(fixture, stratum_override)?;
        let digest = hash_blob(format!("fixture:{fixture}").as_bytes()).to_hex();
        (true, strata, digest)
    } else if let (Some(designs), Some(pair)) = (str_arg("designs"), str_arg("pair")) {
        validate_pair(pair)?;
        if !designs.ends_with(".json") {
            return Err(unavailable(
                "designs",
                designs,
                "a workspace-relative `.json` paired score file, or use `--fixture <name>`",
            ));
        }
        let default_stratum = stratum_override.unwrap_or(pair);
        let (strata, digest) = load_score_file(root, designs, default_stratum)?;
        (false, strata, digest)
    } else {
        return Err(bad_input(
            "fixture",
            "missing",
            "either `fixture` or both `designs` and `pair`",
        ));
    };

    for s in &strata {
        let n = s.true_scores.len();
        if let Some(kv) = k
            && kv > n
        {
            return Err(bad_input(
                "k",
                &kv.to_string(),
                &format!(
                    "retention cut k <= design count ({n}) in stratum `{}`",
                    s.stratum
                ),
            ));
        }
        if let Some(mv) = m
            && mv > n
        {
            return Err(bad_input(
                "m",
                &mv.to_string(),
                &format!(
                    "target top-m <= design count ({n}) in stratum `{}`",
                    s.stratum
                ),
            ));
        }
        if let Some(bn) = band_top_n
            && bn > n
        {
            return Err(bad_input(
                "band",
                &format!("true-top-{bn}"),
                &format!("band size <= design count ({n}) in stratum `{}`", s.stratum),
            ));
        }
    }

    Ok(PreparedAgreement {
        synthetic,
        k,
        m,
        band_top_n,
        strata,
        input_digest_hex,
    })
}

/// Deterministic SplitMix64 paired bootstrap 95% confidence interval for Kendall `tau-a`.
///
/// Seeded solely from the BLAKE3 hash of the exact input scores so identical scores always
/// produce byte-identical bounds (`D0`).
fn bootstrap_tau_ci(true_scores: &[f64], predicted_scores: &[f64], point_tau: f64) -> (f64, f64) {
    let n = true_scores.len();
    if n < 2 {
        return (point_tau.clamp(-1.0, 1.0), point_tau.clamp(-1.0, 1.0));
    }
    let mut seed_buf = Vec::with_capacity(32 + n * 16);
    seed_buf.extend_from_slice(b"frob.eval.rank-agreement.ci/1\0");
    for (&t, &p) in true_scores.iter().zip(predicted_scores) {
        seed_buf.extend_from_slice(&t.to_bits().to_le_bytes());
        seed_buf.extend_from_slice(&p.to_bits().to_le_bytes());
    }
    let digest = hash_blob(&seed_buf);
    let b = digest.as_bytes();
    let mut state = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);

    let mut next_u64 = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };

    let mut samples = Vec::with_capacity(BOOTSTRAP_RESAMPLES);
    let mut boot_t = Vec::with_capacity(n);
    let mut boot_p = Vec::with_capacity(n);
    for _ in 0..BOOTSTRAP_RESAMPLES {
        boot_t.clear();
        boot_p.clear();
        for _ in 0..n {
            let idx = (next_u64() as usize) % n;
            boot_t.push(true_scores[idx]);
            boot_p.push(predicted_scores[idx]);
        }
        if let Some(tau) = kendall_tau(&boot_t, &boot_p) {
            samples.push(tau.clamp(-1.0, 1.0));
        }
    }
    if samples.is_empty() {
        let clamped = point_tau.clamp(-1.0, 1.0);
        return (clamped, clamped);
    }
    samples.sort_by(f64::total_cmp);
    let lo_idx = (samples.len() * 25) / 1000;
    let hi_idx = ((samples.len() * 975) / 1000).min(samples.len() - 1);
    let lo = samples[lo_idx].min(point_tau).clamp(-1.0, 1.0);
    let hi = samples[hi_idx].max(point_tau).clamp(-1.0, 1.0);
    (lo, hi)
}

fn evaluate_stratum(
    s: &StratumScores,
    k_opt: Option<usize>,
    m_opt: Option<usize>,
    band_top_n: Option<usize>,
) -> Result<(Tree, bool), HandlerFault> {
    let n = s.true_scores.len();
    let k = k_opt.unwrap_or_else(|| (n / 10).clamp(1, n));
    let m = m_opt.unwrap_or(1);

    let cut = finalist_check(
        &s.true_scores,
        &s.predicted_scores,
        k,
        m,
        MIN_SELECTIVE_TAU,
        MAX_SELECTIVE_REGRET,
    )
    .ok_or_else(|| {
        // check_request has validated each score and the cut bounds. The difference
        // between the winner and the best retained score can still overflow.
        bad_input(
            "designs",
            "retained regret exceeds the finite numeric range",
            "scores with finite regret at the requested cut",
        )
    })?;
    let verdict = &cut.winner;

    let (ci_lo, ci_hi) = bootstrap_tau_ci(&s.true_scores, &s.predicted_scores, verdict.kendall_tau);

    let band_stats = if let Some(bn) = band_top_n {
        // The band contains every design tied at the true cutoff. The bootstrap hashes
        // the pairs in order, so give equal scores a consistent order and zero sign.
        let score = |&x: &f64| if x == 0.0 { 0.0 } else { x };
        let mut pairs: Vec<_> = s
            .true_scores
            .iter()
            .map(score)
            .zip(s.predicted_scores.iter().map(score))
            .collect();
        pairs.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
        let cutoff = pairs[bn - 1].0;
        let (band_true, band_pred): (Vec<_>, Vec<_>) = pairs
            .into_iter()
            .take_while(|&(truth, _)| truth >= cutoff)
            .unzip();
        let tau_band = kendall_tau(&band_true, &band_pred)
            .ok_or_else(|| unmapped("band kendall_tau failed on validated top-N subset"))?;
        let (b_lo, b_hi) = bootstrap_tau_ci(&band_true, &band_pred, tau_band);
        Some((tau_band, b_lo, b_hi))
    } else {
        None
    };

    let band_ok = band_stats.is_none_or(|(tb, _, _)| tb >= MIN_BAND_SELECTIVE_TAU);
    let (mode, mode_reason, permitted_use, admissible) = if cut.admissible && band_ok {
        ("selective", "measured", "select", true)
    } else if !verdict.winner_contained && verdict.kendall_tau >= MIN_DISCARD_TAU {
        ("discard-only", "winner-lost", "discard", false)
    } else if verdict.kendall_tau >= MIN_DISCARD_TAU {
        ("discard-only", "measured", "discard", false)
    } else {
        ("uninformative", "measured", "none", false)
    };

    let mut fields = vec![
        ("stratum".to_owned(), text(&s.stratum)),
        ("mode".to_owned(), text(mode)),
        ("mode_reason".to_owned(), text(mode_reason)),
        ("tau".to_owned(), rounded_fraction(verdict.kendall_tau)),
        (
            "interval".to_owned(),
            Tree::Arr(vec![rounded_fraction(ci_lo), rounded_fraction(ci_hi)]),
        ),
        ("permitted_use".to_owned(), text(permitted_use)),
        (
            "top_k_recall".to_owned(),
            rounded_fraction(cut.top_k_recall),
        ),
        ("containment_rank".to_owned(), num_i64(cut.containment_rank)),
        // Regret has the units of the input scores. Preserve its round-trip digits.
        (
            "regret".to_owned(),
            Tree::Num(format!("{:e}", verdict.retained_regret)),
        ),
        ("admissible".to_owned(), Tree::Bool(admissible)),
    ];

    if let Some((tau_band, b_lo, b_hi)) = band_stats {
        fields.push(("tau_band".to_owned(), rounded_fraction(tau_band)));
        fields.push((
            "band_interval".to_owned(),
            Tree::Arr(vec![rounded_fraction(b_lo), rounded_fraction(b_hi)]),
        ));
    }

    Ok((Tree::Obj(fields), admissible))
}

fn execute(verb: &str, prepared: &PreparedAgreement) -> Result<Envelope, HandlerFault> {
    let mut rows = Vec::with_capacity(prepared.strata.len());
    let mut all_admissible = true;
    for stratum in &prepared.strata {
        let (row, admissible) =
            evaluate_stratum(stratum, prepared.k, prepared.m, prepared.band_top_n)?;
        all_admissible &= admissible;
        rows.push(row);
    }

    let body_tree = obj([
        ("synthetic", Tree::Bool(prepared.synthetic)),
        ("strata", Tree::Arr(rows)),
    ]);
    let body = JsonBody::from_term(&body_tree).map_err(unmapped)?;

    let product = ClaimProduct::estimated(
        ClaimKind::KnownAnswer,
        InputRef::new(hash_blob(prepared.input_digest_hex.as_bytes()), "/result"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence =
        EvidenceBlock::from_claim_product(&product, &format!("m:{}", prepared.input_digest_hex))
            .map_err(unmapped)?;

    let build = if all_admissible {
        Envelope::completed
    } else {
        Envelope::completed_with_findings
    };
    build(verb, body, evidence, Cost::ZERO).map_err(unmapped)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Write as _;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use frob_opt::selecting_rung::kendall_tau;

    use crate::dispatch::in_process::CheckedHandler;
    use crate::dispatch::{
        CommonArgs, Dispatch, DispatchCx, HandlerContext, InProcess, InputSchema, Pipeline,
        Request, ResolvedRequest, WireEnvelope,
    };
    use crate::envelope::{Schema, Tree, embedded_registry};
    use crate::handlers::handler_table;
    use crate::registry::{VERBS, lookup, lookup_input_schema, lookup_schema};

    fn run_eval_rank_agreement(body: &str, key: &str) -> WireEnvelope {
        run_in(body, key, None)
    }

    fn run_score_file(payload: &str, k: usize) -> WireEnvelope {
        let body =
            format!(r#"{{"designs":"scores.json","pair":"surrogate,referee","k":{k},"m":1}}"#);
        run_in(&body, "ra-json", Some(payload))
    }

    fn run_in(body: &str, key: &str, scores: Option<&str>) -> WireEnvelope {
        let entry = *lookup("eval.rank-agreement").expect("eval.rank-agreement registered");
        let reg = embedded_registry().expect("embedded refusals");
        let raw = lookup_input_schema(entry.name).expect("input schema");
        let merged = entry
            .input_schema_with_common_fields_json(raw)
            .expect("merge common fields");
        let mut schemas = BTreeMap::new();
        schemas.insert(
            entry.name.to_owned(),
            InputSchema::compile_for(&entry, &merged, reg).expect("compile input schema"),
        );
        let pipeline = Pipeline::new(VERBS.to_vec(), schemas, reg.clone());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("frob_eval_ra_test_{}_{nanos}", std::process::id()));
        let store = dir.join("ledger.db");
        let mut table = handler_table();
        if let Some(payload) = scores {
            // Use the real preflight and dispatch without changing the process working directory.
            fs::create_dir(&dir).expect("create temp test dir");
            fs::File::create_new(dir.join("scores.json"))
                .expect("create score file")
                .write_all(payload.as_bytes())
                .expect("write score json");
            table.register(
                entry.name,
                Arc::new(CheckedHandler(
                    move |req: &ResolvedRequest, _: &HandlerContext<'_>| {
                        super::prepare_in(req, &dir)
                    },
                )),
            );
        }
        let runner = InProcess::new(pipeline, table).with_store_path(store);
        let req = Request::new(
            entry.name,
            Tree::parse(body.as_bytes()).expect("parse args"),
        )
        .with_common(CommonArgs {
            idempotency_key: Some(key.to_owned()),
            ..Default::default()
        });
        let (_, env) = runner
            .submit(&DispatchCx::new(), &req)
            .expect("submit")
            .into_parts()
            .expect("terminal envelope");
        env
    }

    fn validate_output_schema(result: &Tree) {
        let raw = lookup_schema("frob.eval.rank-agreement.out/1").expect("output schema");
        let doc = Tree::parse(raw.as_bytes()).expect("parse output schema");
        Schema::compile(doc)
            .expect("compile output schema")
            .validate(result)
            .expect("handler result must validate against frob.eval.rank-agreement.out/1");
    }

    #[test]
    fn forty_design_winner_third_catches_winner_loss_at_k2_and_passes_at_k3() {
        let env_k2 = run_eval_rank_agreement(
            r#"{"fixture":"forty-design-winner-third","k":2,"m":1,"band":"true-top-10"}"#,
            "ra-k2",
        );
        assert_eq!(env_k2.exit().code(), 2, "{}", env_k2.as_str());
        assert_eq!(env_k2.tree().get("ok"), Some(&Tree::Bool(true)));
        let res_k2 = env_k2.tree().get("result").expect("result");
        validate_output_schema(res_k2);
        assert_eq!(res_k2.get("synthetic"), Some(&Tree::Bool(true)));
        let s0 = &res_k2.get("strata").and_then(Tree::as_array).unwrap()[0];
        let tau = s0.get("tau").and_then(Tree::as_f64).unwrap();
        assert!(tau > 0.99, "expected tau > 0.99, got {tau}");
        assert_eq!(s0.get("mode").and_then(Tree::as_str), Some("discard-only"));
        assert_eq!(
            s0.get("mode_reason").and_then(Tree::as_str),
            Some("winner-lost")
        );
        assert_eq!(
            s0.get("permitted_use").and_then(Tree::as_str),
            Some("discard")
        );
        assert_eq!(s0.get("admissible"), Some(&Tree::Bool(false)));
        assert_eq!(s0.get("containment_rank").and_then(Tree::as_int53), Some(3));
        assert_eq!(s0.get("regret").and_then(Tree::as_f64), Some(4.0));
        assert_eq!(s0.get("top_k_recall").and_then(Tree::as_f64), Some(0.0));
        assert!(s0.get("tau_band").and_then(Tree::as_f64).is_some());
        assert!(s0.get("band_interval").and_then(Tree::as_array).is_some());

        // Planted negative control: a naive tau-only gate (>= 0.70) would falsely admit k=2.
        let naive_tau_only_admissible = tau >= 0.70;
        assert!(
            naive_tau_only_admissible,
            "negative control requires tau >= 0.70 so winner_check is the load-bearing gate"
        );
        assert_ne!(
            s0.get("admissible").and_then(Tree::as_bool),
            Some(naive_tau_only_admissible),
            "winner containment must reject forty-design-winner-third at k=2 despite high tau"
        );

        // At k=3, true winner (predicted rank 3) is retained -> selective & admissible (exit 0).
        let env_k3 = run_eval_rank_agreement(
            r#"{"fixture":"forty-design-winner-third","k":3,"m":1,"band":"true-top-10"}"#,
            "ra-k3",
        );
        assert_eq!(env_k3.exit().code(), 0, "{}", env_k3.as_str());
        let res_k3 = env_k3.tree().get("result").expect("result");
        validate_output_schema(res_k3);
        let s3 = &res_k3.get("strata").and_then(Tree::as_array).unwrap()[0];
        assert_eq!(s3.get("mode").and_then(Tree::as_str), Some("selective"));
        assert_eq!(s3.get("admissible"), Some(&Tree::Bool(true)));
        assert_eq!(s3.get("regret").and_then(Tree::as_f64), Some(0.0));
        assert_eq!(s3.get("top_k_recall").and_then(Tree::as_f64), Some(1.0));
    }

    #[test]
    fn rank_agreement_rejects_a_short_cut_even_when_the_winner_survives() {
        let env = run_eval_rank_agreement(
            r#"{"fixture":"forty-design-winner-third","k":3,"m":4,"band":"true-top-10"}"#,
            "ra-short-cut",
        );
        assert_eq!(env.exit().code(), 2, "{}", env.as_str());
        let result = env.tree().get("result").unwrap();
        validate_output_schema(result);
        let row = &result.get("strata").and_then(Tree::as_array).unwrap()[0];
        assert_eq!(
            row.get("containment_rank").and_then(Tree::as_int53),
            Some(4)
        );
        assert_eq!(row.get("top_k_recall").and_then(Tree::as_f64), Some(0.75));
        assert_eq!(row.get("admissible"), Some(&Tree::Bool(false)));
        assert_eq!(row.get("mode").and_then(Tree::as_str), Some("discard-only"));
        assert_eq!(
            row.get("mode_reason").and_then(Tree::as_str),
            Some("measured")
        );
        assert_eq!(
            row.get("permitted_use").and_then(Tree::as_str),
            Some("discard")
        );
        assert_eq!(row.get("regret").and_then(Tree::as_f64), Some(0.0));
    }

    #[test]
    fn selective_and_uninformative_fixtures_classify_honestly() {
        let sel =
            run_eval_rank_agreement(r#"{"fixture":"forty-design-selective","k":1}"#, "ra-sel");
        assert_eq!(sel.exit().code(), 0, "{}", sel.as_str());
        let res = sel.tree().get("result").unwrap();
        validate_output_schema(res);
        let row = &res.get("strata").and_then(Tree::as_array).unwrap()[0];
        assert_eq!(row.get("mode").and_then(Tree::as_str), Some("selective"));
        assert_eq!(
            row.get("containment_rank").and_then(Tree::as_int53),
            Some(1)
        );
        assert_eq!(row.get("admissible"), Some(&Tree::Bool(true)));

        let uninf = run_eval_rank_agreement(
            r#"{"fixture":"forty-design-uninformative","k":5}"#,
            "ra-uninf",
        );
        assert_eq!(uninf.exit().code(), 2, "{}", uninf.as_str());
        let ures = uninf.tree().get("result").unwrap();
        validate_output_schema(ures);
        let urow = &ures.get("strata").and_then(Tree::as_array).unwrap()[0];
        assert_eq!(
            urow.get("mode").and_then(Tree::as_str),
            Some("uninformative")
        );
        assert_eq!(
            urow.get("permitted_use").and_then(Tree::as_str),
            Some("none")
        );
        assert_eq!(urow.get("admissible"), Some(&Tree::Bool(false)));
    }

    fn run_top_two_band(scores: &str) -> WireEnvelope {
        run_in(
            r#"{"designs":"scores.json","pair":"surrogate,referee","k":3,"m":1,"band":"true-top-2"}"#,
            "ra-band",
            Some(scores),
        )
    }

    #[test]
    fn true_band_includes_cutoff_ties_in_both_score_file_orders() {
        for truth in ["9,8,8,7,6,5", "9,0,-0.0,-1,-2,-3"] {
            // The two designs tied for second disagree on which side of the winner
            // they belong. Taking either one alone yields +1 or -1 from the same set.
            let scores = format!(
                r#"{{"strata":[
                    {{"true_scores":[{truth}],"predicted_scores":[8,7,9,6,5,4]}},
                    {{"true_scores":[{truth}],"predicted_scores":[8,9,7,6,5,4]}}
                ]}}"#
            );
            let wire = run_top_two_band(&scores);
            assert_eq!(wire.exit().code(), 2, "{}", wire.as_str());
            let result = wire.tree().get("result").unwrap();
            validate_output_schema(result);
            let rows = result.get("strata").and_then(Tree::as_array).unwrap();
            assert_eq!(rows.len(), 2);
            for row in rows {
                assert_eq!(row.get("tau").and_then(Tree::as_f64), Some(0.8));
                assert_eq!(row.get("tau_band").and_then(Tree::as_f64), Some(0.0));
                assert_eq!(row.get("mode").and_then(Tree::as_str), Some("discard-only"));
                assert_eq!(row.get("admissible"), Some(&Tree::Bool(false)));
                assert_eq!(
                    row.get("containment_rank").and_then(Tree::as_int53),
                    Some(2)
                );
                assert_eq!(row.get("regret").and_then(Tree::as_f64), Some(0.0));
            }
            let interval = rows[0].get("band_interval").unwrap();
            assert_eq!(rows[1].get("band_interval"), Some(interval));
            let limits = interval.as_array().unwrap();
            assert!(limits[0].as_f64().unwrap() < 0.0);
            assert!(limits[1].as_f64().unwrap() > 0.0);
        }
    }

    #[test]
    fn true_band_uses_only_the_requested_ranks_and_the_whole_boundary_group() {
        for (truth, tau_band) in [("9,8,7,6,4,5", 1.0), ("9,8,8,8,5,4", 0.5)] {
            let scores = format!(r#"{{"true_scores":[{truth}],"predicted_scores":[9,8,7,6,5,4]}}"#);
            let wire = run_top_two_band(&scores);
            assert_eq!(wire.exit().code(), 0, "{}", wire.as_str());
            let result = wire.tree().get("result").unwrap();
            validate_output_schema(result);
            let row = &result.get("strata").and_then(Tree::as_array).unwrap()[0];
            assert_eq!(row.get("tau_band").and_then(Tree::as_f64), Some(tau_band));
            assert_eq!(row.get("admissible"), Some(&Tree::Bool(true)));
        }
    }

    #[test]
    fn real_scores_preserve_finite_regret_and_refuse_overflow() {
        let wide = "1e308,-9.9e307,-1e308,-1.01e308,-1.1e308,-1.2e308";
        let run = |truth: &str, k| {
            let payload =
                format!(r#"{{"true_scores":[{truth}],"predicted_scores":[7,9,8,6,5,4]}}"#);
            run_score_file(&payload, k)
        };
        for (truth, k, exit, loss) in [
            ("1e-9,0,-1,-2,-3,-4", 2, 2, 1e-9),
            ("1e308,0,-1,-2,-3,-4", 2, 2, 1e308),
            (wide, 3, 0, 0.0),
        ] {
            let wire = run(truth, k);
            assert_eq!(wire.exit().code(), exit, "{}", wire.as_str());
            let result = wire.tree().get("result").unwrap();
            validate_output_schema(result);
            assert_eq!(result.get("synthetic"), Some(&Tree::Bool(false)));
            let row = &result.get("strata").and_then(Tree::as_array).unwrap()[0];
            assert_eq!(row.get("regret").and_then(Tree::as_f64), Some(loss));
            assert_eq!(row.get("admissible"), Some(&Tree::Bool(exit == 0)));
        }
        let refused = run(wide, 2);
        assert_eq!(refused.exit().code(), 3, "{}", refused.as_str());
        assert_eq!(refused.refusal_code(), Some("FROB-REF-802"));
        let refusal = refused.tree().get("refusal").unwrap();
        assert_eq!(
            refusal.get("pointer").and_then(Tree::as_str),
            Some("/designs")
        );
    }

    #[test]
    fn real_json_score_file_runs_non_synthetic_multi_stratum_evaluation() {
        let payload = r#"{
            "strata": [
                {"stratum": "flat-walk", "true_scores": [10.0, 8.0, 6.0, 4.0, 2.0], "predicted_scores": [10.0, 8.0, 6.0, 4.0, 2.0]},
                {"stratum": "stairs", "true_scores": [10.0, 8.0, 6.0, 4.0, 2.0], "predicted_scores": [6.0, 10.0, 8.0, 4.0, 2.0]}
            ]
        }"#;
        let wire = run_score_file(payload, 2);

        assert_eq!(wire.exit().code(), 2, "{}", wire.as_str());
        let res = wire.tree().get("result").unwrap();
        validate_output_schema(res);
        assert_eq!(res.get("synthetic"), Some(&Tree::Bool(false)));
        let strata = res.get("strata").and_then(Tree::as_array).unwrap();
        assert_eq!(strata.len(), 2);
        assert_eq!(
            strata[0].get("mode").and_then(Tree::as_str),
            Some("selective")
        );
        assert_eq!(strata[0].get("admissible"), Some(&Tree::Bool(true)));
        assert_eq!(
            strata[1].get("mode").and_then(Tree::as_str),
            Some("discard-only")
        );
        assert_eq!(
            strata[1].get("mode_reason").and_then(Tree::as_str),
            Some("winner-lost")
        );
        assert_eq!(
            strata[1].get("containment_rank").and_then(Tree::as_int53),
            Some(3)
        );
        // Exact tau matches frob_opt::selecting_rung::kendall_tau directly.
        let expected_tau =
            kendall_tau(&[10.0, 8.0, 6.0, 4.0, 2.0], &[6.0, 10.0, 8.0, 4.0, 2.0]).unwrap();
        let reported_tau = strata[1].get("tau").and_then(Tree::as_f64).unwrap();
        assert!((reported_tau - expected_tau).abs() < 1e-5);
    }

    #[test]
    fn refuses_unknown_fixture_bad_bounds_path_escape_and_unlinked_live_set() {
        let unknown = run_eval_rank_agreement(r#"{"fixture":"does-not-exist"}"#, "ra-bad-fx");
        assert_eq!(unknown.refusal_code(), Some("FROB-REF-802"));

        let bad_k =
            run_eval_rank_agreement(r#"{"fixture":"forty-design-selective","k":41}"#, "ra-bad-k");
        assert_eq!(bad_k.refusal_code(), Some("FROB-REF-802"));

        for band in ["top-10", "true-top-1", "true-top-41"] {
            let body = format!(r#"{{"fixture":"forty-design-selective","band":"{band}"}}"#);
            let bad_band = run_eval_rank_agreement(&body, "ra-bad-band");
            assert_eq!(bad_band.refusal_code(), Some("FROB-REF-802"));
            let refusal = bad_band.tree().get("refusal").unwrap();
            assert_eq!(refusal.get("pointer").and_then(Tree::as_str), Some("/band"));
        }

        let escape = run_eval_rank_agreement(
            r#"{"designs":"../outside.json","pair":"surrogate,referee"}"#,
            "ra-escape",
        );
        assert_eq!(escape.refusal_code(), Some("FROB-REF-802"));

        let live_set = run_eval_rank_agreement(
            r#"{"designs":"@set:40","pair":"tier:gpu-cuda,referee"}"#,
            "ra-live",
        );
        assert_eq!(live_set.exit().code(), 5);
        assert_eq!(live_set.refusal_code(), Some("FROB-REF-724"));
    }
}
