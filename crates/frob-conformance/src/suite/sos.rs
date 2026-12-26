//! N33c-45 / WS-09 row 13. Exact arithmetic is confined to the harness.

use std::error::Error;
use std::path::Path;

use frob_cert::bigint::BigInt;
use frob_cert::rational::Rational;
use frob_core::canon::{self, CanonError, Canonical, Value};
use frob_core::id::hash_blob;
use frob_core::stack::build_identity::{GateClass, may_cite};
use frob_core::stack::{BUILD_IDENTITY_MODE, BUILT_UNDER, StackReceiptHash};
use frob_fsim::FRANKENSIM_PIN_REV;
use frob_fsim::bounds::{Recheck, recheck_univariate};
use frob_fsim::optimize::sos::LinearProbe;

use super::FloatBoundFact;
use crate::admission::probe_stack_matches;
use crate::sibling_facts::ProbeReceipt;
use crate::sibling_facts::git::RepoReader;

type Checked<T> = Result<T, Box<dyn Error>>;

/// Decode the finite dyadic exactly, including signed zero and subnormal values.
/// Neither the decimal display nor a binary64 subtraction decides the verdict.
fn exact(x: f64) -> Checked<Rational> {
    if !x.is_finite() {
        return Err("nonfinite observation".into());
    }
    let bits = x.to_bits();
    let biased = (bits >> 52) & 2047;
    let significand = (bits & ((1_u64 << 52) - 1)) | (u64::from(biased != 0) << 52);
    let mut num = BigInt::from_u64(significand);
    if x.is_sign_negative() {
        num = num.negate();
    }
    let exponent = usize::try_from(biased.max(1))?;
    let den = BigInt::one().shl_bits(1075_usize.saturating_sub(exponent))?;
    Ok(Rational::new(
        num.shl_bits(exponent.saturating_sub(1075))?,
        den,
    )?)
}

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    slope_den: i64,
    radius_num: i64,
    radius_den: i64,
    expected: f64,
}

const CASES: [Case; 2] = [
    Case {
        name: "trimmed-coefficient",
        slope_den: 1 << 50,
        radius_num: 1 << 28,
        radius_den: 1,
        expected: 1. - 1. / 4194304.,
    },
    Case {
        name: "rounded-subtraction",
        slope_den: 2,
        radius_num: 1,
        radius_den: 1 << 55,
        expected: 1_f64.next_down(),
    },
];

impl Case {
    fn slope(self) -> f64 {
        -1. / self.slope_den as f64
    }

    fn radius(self) -> f64 {
        self.radius_num as f64 / self.radius_den as f64
    }

    fn endpoints(self) -> Checked<[Rational; 2]> {
        let slope = Rational::from_i64_pair(-1, self.slope_den)?;
        let radius = Rational::from_i64_pair(self.radius_num, self.radius_den)?;
        if exact(self.slope())? != slope || exact(self.radius())? != radius {
            return Err("coefficient or domain changed in translation".into());
        }
        let delta = slope.mul(&radius)?;
        Ok([Rational::one().sub(&delta)?, Rational::one().add(&delta)?])
    }

    fn recheck(self, proposed: f64) -> Checked<Recheck> {
        let slope = self.slope();
        let radius = self.radius();
        recheck_univariate(&[(1., 1.), (slope, slope)], (-radius, radius), proposed)
            .map_err(|e| format!("{}: {e:?}", self.name).into())
    }

    fn planted(self) -> Checked<f64> {
        let Recheck::Rejected {
            enclosure_lower, ..
        } = self.recheck(1.)?
        else {
            return Err(format!("{} accepted the planted 1", self.name).into());
        };
        let lower = enclosure_lower.value();
        let [left, right] = self.endpoints()?;
        if lower.to_bits() != self.expected.to_bits() || exact(lower)? > left.min(right) {
            return Err(format!("{} invalid enclosure", self.name).into());
        }
        Ok(lower)
    }

    fn probe(self) -> Checked<Observation> {
        let [left, right] = self.endpoints()?;
        let minimum = (&left).min(&right);
        let poly = LinearProbe::new(1., self.slope()).ok_or("invalid probe polynomial")?;
        let proposed = poly
            .proposal(self.radius())
            .ok_or("fs-sos declined the probe")?;
        let returned = *proposed.inner();
        let decision = self.recheck(returned)?;
        let not_a_bound = exact(returned)? > *minimum;
        if exact(decision.checked().value())? > *minimum {
            return Err(format!("{} accepted an unsound bound", self.name).into());
        }
        Ok(Observation {
            case: self.name,
            exact_minimum: minimum.to_slash_string(),
            left: left.to_slash_string(),
            right: right.to_slash_string(),
            trimmed: !poly.retained_linear_term(),
            returned,
            not_a_bound,
            accepted: matches!(decision, Recheck::Accepted { .. }),
            checked: decision.checked().value(),
            rechecked: self.planted()?,
        })
    }
}

/// Exercise both CX-435 inputs even if upstream no longer proposes 1.
///
/// # Errors
/// Returns an error if either plant escapes or the replacement differs from
/// the greatest representable binary64 lower bound.
pub fn outward_rounded_poly_bound() -> Result<[f64; 2], String> {
    let [first, second] = CASES.map(Case::planted);
    Ok([
        first.map_err(|e| e.to_string())?,
        second.map_err(|e| e.to_string())?,
    ])
}

struct Observation {
    case: &'static str,
    exact_minimum: String,
    left: String,
    right: String,
    trimmed: bool,
    returned: f64,
    not_a_bound: bool,
    accepted: bool,
    checked: f64,
    rechecked: f64,
}

impl Observation {
    fn write(&self, w: Value<'_>, fixed: &str) -> Result<(), CanonError> {
        let state = if !self.not_a_bound {
            fixed
        } else if self.returned.to_bits() == 1_f64.to_bits() {
            "recorded"
        } else {
            "changed"
        };
        w.object(|o| {
            o.str("case", self.case)?;
            o.str("exact_at_left", &self.left)?;
            o.str("exact_at_right", &self.right)?;
            o.str("exact_minimum", &self.exact_minimum)?;
            o.bool("linear_term_trimmed", self.trimmed)?;
            o.bool("proposal_accepted", self.accepted)?;
            o.f64_shortest("proposal_checked_bound", self.checked)?;
            o.str(
                "rechecked_bits",
                &format!("0x{:016X}", self.rechecked.to_bits()),
            )?;
            o.f64_shortest("rechecked_bound", self.rechecked)?;
            o.f64_shortest("returned", self.returned)?;
            o.str(
                "returned_bits",
                &format!("0x{:016X}", self.returned.to_bits()),
            )?;
            o.str("state", state)?;
            o.str(
                "verdict",
                if self.not_a_bound {
                    "not-a-bound"
                } else {
                    "valid-bound"
                },
            )
        })
    }
}

struct Record {
    revision: String,
    dirty: bool,
    stack_matches: bool,
    probes: [Observation; 2],
}

impl Record {
    fn admissible(&self) -> bool {
        self.revision == FRANKENSIM_PIN_REV
            && !self.dirty
            && self.stack_matches
            && !BUILT_UNDER.dev
            && BUILT_UNDER.receipt != StackReceiptHash::ZERO
            && may_cite(GateClass::KnownAnswer).is_ok()
    }

    fn fact(&self) -> FloatBoundFact {
        FloatBoundFact::classify(
            self.probes.each_ref().map(|p| p.returned.to_bits()),
            self.probes.each_ref().map(|p| p.not_a_bound),
            self.admissible(),
        )
    }
}

impl Canonical for Record {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("admissible", self.admissible())?;
            o.str("build_identity", BUILD_IDENTITY_MODE)?;
            o.bool("dirty", self.dirty)?;
            o.str("fact", self.fact().label())?;
            o.str("frankensim_pin", FRANKENSIM_PIN_REV)?;
            o.str("frankensim_revision", &self.revision)?;
            o.str("gate", "GATE-WS-09")?;
            o.str("probe", "sos-bounds")?;
            o.array("probes", |a| {
                let fixed = format!("fixed upstream at {}", self.revision);
                self.probes
                    .iter()
                    .try_for_each(|p| a.push(|w| p.write(w, &fixed)))
            })?;
            o.int53("row", 13)?;
            o.member_term("stack", &BUILT_UNDER)?;
            o.bool("stack_matches", self.stack_matches)
        })
    }
}

struct Envelope<'a> {
    receipt: String,
    record: &'a Record,
}

impl Canonical for Envelope<'_> {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("receipt", &self.receipt)?;
            o.member_term("record", self.record)
        })
    }
}

fn envelope(record: &Record) -> Checked<String> {
    let bytes = canon::to_canonical(record)?;
    let receipt = format!("blake3:{}", hash_blob(bytes.as_bytes()).to_hex());
    Ok(canon::to_canonical(&Envelope { receipt, record })?
        .as_str()
        .to_owned())
}

/// Run both real probes. The receipt covers the canonical bytes of the nested
/// record, excluding the receipt itself. This function never writes a registry.
/// The independent recording session checks the stack and the two measurements.
///
/// # Errors
/// Missing sibling metadata, a refused probe or failed enclosure prevents a record.
pub fn sos_bounds() -> Result<String, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lock = ProbeReceipt::from_lock_file(&root.join("franken-stack.lock"))
        .map_err(|e| e.to_string())?;
    let pin = lock
        .pins
        .get("frankensim")
        .ok_or("missing FrankenSim lock row")?;
    if pin.fd != "FD-FSIM" || pin.pin_rev != FRANKENSIM_PIN_REV {
        return Err("FrankenSim pin disagrees with the compiled airlock".into());
    }
    let repo =
        RepoReader::open(&pin.repo, &pin.fd, &pin.dir, &pin.pin_rev).map_err(|e| e.to_string())?;
    if repo.head_rev.is_empty() {
        return Err("missing FrankenSim HEAD".into());
    }
    let stack_matches = probe_stack_matches(
        &root,
        &BUILT_UNDER.receipt.to_hex(),
        &pin.fd,
        &repo.head_rev,
    )
    .map_err(|e| e.to_string())?;
    let [first, second] = CASES.map(Case::probe);
    let record = Record {
        revision: repo.head_rev,
        dirty: repo.dirty,
        stack_matches,
        probes: [
            first.map_err(|e| e.to_string())?,
            second.map_err(|e| e.to_string())?,
        ],
    };
    envelope(&record).map_err(|e| e.to_string())
}

#[cfg(test)]
mod bounds_recheck {
    use std::fs;

    use frob_core::testkit::prop::Gen;

    use super::*;

    #[test]
    fn probe1_exact_minimum() {
        let [left, right] = CASES[0].endpoints().expect("exact endpoints");
        assert_eq!(left.to_slash_string(), "4194305/4194304");
        assert_eq!(right.to_slash_string(), "4194303/4194304");
        assert!(left > right);
    }

    fn verify_observation(case: Case, minimum: &str) {
        let obs = case.probe().expect("live fs-sos observation");
        let m = Rational::parse_slash_strict(minimum).expect("literal rational");
        assert_eq!(obs.exact_minimum, minimum);
        assert_eq!(obs.not_a_bound, exact(obs.returned).expect("bits") > m);
        assert!(exact(obs.checked).expect("checked") <= m);
        if obs.not_a_bound {
            assert!(!obs.accepted);
        }
        if obs.returned == 1. {
            assert!(obs.not_a_bound);
        }
    }

    #[test]
    fn probe1_verdict_at_pin() {
        verify_observation(CASES[0], "4194303/4194304");
    }

    #[test]
    fn probe2_verdict_at_pin() {
        verify_observation(CASES[1], "72057594037927935/72057594037927936");
    }

    #[test]
    fn recheck_degree1_exact() {
        let checked = outward_rounded_poly_bound().expect("both plants caught");
        assert_eq!(checked, [1. - 2_f64.powi(-22), 1. - 2_f64.powi(-53)]);
        for (case, value) in CASES.into_iter().zip(checked) {
            let [left, right] = case.endpoints().expect("endpoints");
            let minimum = left.min(right);
            assert!(exact(value).expect("bound") <= minimum);
            assert!(exact(value.next_up()).expect("successor") > minimum);
            assert!(matches!(case.recheck(value), Ok(Recheck::Accepted { .. })));
        }
    }

    #[test]
    fn recheck_rejects_overstated_bound() {
        for case in CASES {
            let Recheck::Rejected {
                proposed,
                enclosure_lower,
            } = case.recheck(1.).expect("planted observation")
            else {
                panic!("overstated value accepted");
            };
            assert_eq!(proposed, 1.);
            assert_eq!(enclosure_lower.value(), case.expected);
        }
        let r = CASES[0].radius();
        let trimmed = recheck_univariate(&[(1., 1.)], (-r, r), 1.).expect("trim mutant");
        assert!(matches!(trimmed, Recheck::Accepted { .. }));
        let nearest = 1. - CASES[1].radius() / 2.;
        assert_eq!(nearest, 1.);
        for (case, mutant) in CASES.into_iter().zip([trimmed.checked().value(), nearest]) {
            let [_, right] = case.endpoints().expect("endpoints");
            assert!(exact(mutant).expect("mutant") > right);
        }
    }

    #[test]
    fn exact_binary64_decoding_covers_extremes() {
        assert_eq!(exact(-0.).expect("signed zero"), Rational::zero());
        let unit = BigInt::one();
        assert_eq!(
            exact(-f64::from_bits(1)).expect("smallest negative magnitude"),
            Rational::new(unit.negate(), unit.shl_bits(1074).expect("shift")).expect("dyadic")
        );
        assert_eq!(
            exact(2_f64.powi(1000)).expect("large exponent"),
            Rational::from_bigint(unit.shl_bits(1000).expect("shift")).expect("integer")
        );
        assert!(exact(f64::NAN).is_err());
        assert!(exact(f64::INFINITY).is_err());
    }

    #[test]
    fn envelope_binds_both_measurements_and_the_revision() {
        let [first, second] = CASES.map(Case::probe);
        let mut record = Record {
            revision: FRANKENSIM_PIN_REV.to_owned(),
            dirty: true,
            stack_matches: true,
            probes: [first.expect("first"), second.expect("second")],
        };
        assert!(!record.admissible());
        assert_ne!(record.fact(), FloatBoundFact::Reproduced);
        let bytes = canon::to_canonical(&record).expect("canonical record");
        let hash = hash_blob(bytes.as_bytes()).to_hex();
        let json = envelope(&record).expect("envelope");
        assert_eq!(
            json,
            format!(
                r#"{{"receipt":"blake3:{hash}","record":{}}}"#,
                bytes.as_str()
            )
        );
        assert!(record.probes.iter().all(|p| {
            json.contains(&format!("0x{:016X}", p.returned.to_bits()))
                && json.contains(&p.exact_minimum)
        }));
        record.dirty = false;
        record.stack_matches = false;
        assert!(!record.admissible());
        record.stack_matches = true;
        record.revision = "off-pin".to_owned();
        assert!(!record.admissible());
        assert_ne!(envelope(&record).expect("changed record"), json);
    }

    #[test]
    fn recheck_outward_last_step() {
        // x = z/8192, a_j = c_j/64. Scale all Horner terms to a single
        // denominator 64*8192^d. For |z| < 2^14, d <= 6, |c_j| <= 32,
        // every intermediate has magnitude below 7*2^(5+14*6) < 2^92.
        // i128 consequently checks all 100 million grid values exactly.
        for index in 0..10_000_u64 {
            let g = Gen::new(20261223, index);
            let d = (index % 7) as usize;
            let start = (g.draw_at(0, 0) % 16385) as i32 - 13192;
            let end = start + 9999;
            let mut coeffs = Vec::with_capacity(d + 1);
            let mut scaled = Vec::with_capacity(d + 1);
            for j in 0..=d {
                let mut c = (g.draw_at(1, j as u64) % 65) as i32 - 32;
                if c == 0 && j == d {
                    c = 1;
                }
                let a = f64::from(c) / 64.;
                coeffs.push((a, a));
                scaled.push(i128::from(c) << (13 * (d - j)));
            }
            let domain = (f64::from(start) / 8192., f64::from(end) / 8192.);
            let decision = recheck_univariate(&coeffs, domain, 1e6).expect("finite interval");
            assert!(matches!(decision, Recheck::Rejected { .. }));
            let mut min_num = i128::MAX;
            for z in start..=end {
                let mut value = 0_i128;
                for &term in scaled.iter().rev() {
                    value = value * i128::from(z) + term;
                }
                min_num = min_num.min(value);
            }
            let grid_min = Rational::new(
                BigInt::from_i128(min_num),
                BigInt::from_i128(1_i128 << (6 + 13 * d)),
            )
            .expect("grid rational");
            let lower = exact(decision.checked().value()).expect("decoded result");
            assert!(lower <= grid_min, "seed 20261223 case {index} {coeffs:?}");
        }
    }

    #[test]
    fn no_sos_proposer_in_certificate_corpus() {
        fn visit(dir: &Path) -> usize {
            let mut count = 0;
            for entry in fs::read_dir(dir).expect("certificate corpus") {
                let entry = entry.expect("entry");
                let path = entry.path();
                if entry.file_type().expect("file type").is_dir() {
                    count += visit(&path);
                } else if path.extension().is_some_and(|ext| ext == "frobcert") {
                    let bytes = fs::read(&path).expect("read certificate");
                    for tag in ["fs-sos", "fs_sos", "Proposed<f64>"] {
                        assert!(
                            !bytes.windows(tag.len()).any(|w| w == tag.as_bytes()),
                            "{tag} in {}",
                            path.display()
                        );
                    }
                    count += 1;
                }
            }
            count
        }
        let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../frob-cert/tests");
        assert!(visit(&tests) > 0, "empty certificate corpus");
    }
}
