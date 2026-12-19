//! Deterministic reduction of contiguous case ranges. The calling thread
//! runs the boundary first and then takes one random shard itself.

use super::{Boundary, Case, FULL_CASES, LawSpec, Residual, Scalar, boundaries};
use crate::{GaError, LieError};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusalKind {
    IdealPoint,
    ZeroWeight,
    NonFinite,
    DegenerateNorm,
    NotUnit,
    InvalidRepresentation,
    IllConditioned,
    SeriesDidNotConverge,
    ChartCut,
    CayleyBound,
    InvalidStep,
    CayleySubdivisionLimit,
    ProductShape,
    Deferred,
}

impl From<LieError> for RefusalKind {
    fn from(error: LieError) -> Self {
        match error {
            LieError::Component { cause, .. } => {
                cause.original().map_or(Self::ProductShape, Self::from)
            }
            LieError::Host(e) => match e {
                GaError::IdealPoint => Self::IdealPoint,
                GaError::ZeroWeight { .. } => Self::ZeroWeight,
                GaError::NonFinite { .. } => Self::NonFinite,
                GaError::DegenerateNorm { .. } => Self::DegenerateNorm,
                GaError::NotUnit { .. } => Self::NotUnit,
                GaError::InvalidRepresentation { .. } => Self::InvalidRepresentation,
                GaError::IllConditioned { .. } => Self::IllConditioned,
                GaError::SeriesDidNotConverge { .. } => Self::SeriesDidNotConverge,
            },
            LieError::ChartCut(_) => Self::ChartCut,
            LieError::CayleyBound(_) => Self::CayleyBound,
            LieError::CayleySubdivisionLimit(_) => Self::CayleySubdivisionLimit,
            LieError::InvalidStep { .. } => Self::InvalidStep,
            LieError::DeferredOperation { .. } => Self::Deferred,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure {
    Discrepancy(Residual),
    Unexpected(LieError),
    ExpectedButMissing(RefusalKind),
    WrongRefusal(RefusalKind, LieError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunError {
    Environment(&'static str),
    Empty,
    Threads,
    Tolerance,
    ExpectedBoundary(Boundary),
}

#[derive(Clone, Copy, Debug)]
pub struct LawReport {
    pub spec: LawSpec,
    pub cases: u32,
    pub boundary: u32,
    pub refused_expected: u32,
    pub worst: Option<(u32, Residual)>,
    pub first_failure: Option<(u32, Failure)>,
    pub wall: Duration,
}

impl LawReport {
    fn empty(spec: LawSpec) -> Self {
        Self {
            spec,
            cases: 0,
            boundary: 0,
            refused_expected: 0,
            worst: None,
            first_failure: None,
            wall: Duration::ZERO,
        }
    }

    pub fn passed(&self) -> bool {
        self.cases == self.spec.cases && self.cases > 0 && self.first_failure.is_none()
    }
    pub fn partial(&self) -> bool {
        self.cases < FULL_CASES
    }

    fn observe(&mut self, index: u32, value: Residual) {
        // A NaN is just as serious as an infinite residual. It must not
        // disappear in a floating-point max, nor become a JSON number.
        if self
            .worst
            .is_none_or(|(_, w)| w.ulp.is_finite() && (!value.ulp.is_finite() || value.ulp > w.ulp))
        {
            self.worst = Some((index, value));
        }
    }

    fn run(&mut self, range: Range<u32>, f: &impl Fn(Case) -> Result<Residual, LieError>) {
        for index in range {
            let case = Case::at(self.spec, index);
            self.cases += 1;
            let expected = case.boundary.and_then(|b| {
                self.boundary += 1;
                self.spec
                    .expected_refusals
                    .iter()
                    .find(|(v, _)| *v == b)
                    .map(|(_, k)| *k)
            });
            let failure = match (f(case), expected) {
                (Ok(r), expected) => {
                    self.observe(index, r);
                    if let Some(k) = expected {
                        Failure::ExpectedButMissing(k)
                    } else if !r.ulp.is_finite()
                        || r.ulp < 0.
                        || r.ulp > f64::from(self.spec.tol_ulp)
                    {
                        Failure::Discrepancy(r)
                    } else {
                        continue;
                    }
                }
                (Err(e), Some(kind)) if RefusalKind::from(e) == kind => {
                    self.refused_expected += 1;
                    continue;
                }
                (Err(e), Some(k)) => Failure::WrongRefusal(k, e),
                (Err(e), None) => Failure::Unexpected(e),
            };
            self.first_failure.get_or_insert((index, failure));
        }
    }

    /// Merge in increasing index order so equal maxima keep the earliest case.
    fn merge(&mut self, right: Self) {
        self.cases += right.cases;
        self.boundary += right.boundary;
        self.refused_expected += right.refused_expected;
        self.first_failure = self.first_failure.or(right.first_failure);
        if let Some((index, worst)) = right.worst {
            self.observe(index, worst);
        }
    }
}

pub fn run_law(
    spec: LawSpec,
    evaluate: impl Fn(Case) -> Result<Residual, LieError> + Sync,
) -> Result<LawReport, RunError> {
    let start = Instant::now();
    if spec.cases == 0 {
        return Err(RunError::Empty);
    }
    if !(1..=8).contains(&spec.threads) {
        return Err(RunError::Threads);
    }
    let cap = match spec.scalar {
        Scalar::Exact => 0,
        Scalar::F32 => 16,
        Scalar::F64 => 64,
    };
    if spec.tol_ulp > cap || (spec.id.exact() && spec.tol_ulp != 0) {
        return Err(RunError::Tolerance);
    }
    let n = (boundaries(spec.group).count() as u32).min(spec.cases);
    for (j, &(b, kind)) in spec.expected_refusals.iter().enumerate() {
        if kind == RefusalKind::Deferred
            || !boundaries(spec.group).take(n as usize).any(|v| v == b)
            || spec.expected_refusals[..j].iter().any(|(v, _)| *v == b)
        {
            return Err(RunError::ExpectedBoundary(b));
        }
    }

    let mut report = LawReport::empty(spec);
    report.run(0..n, &evaluate);
    let width = (spec.cases - n).div_ceil(u32::from(spec.threads));
    if width != 0 {
        let f = &evaluate;
        std::thread::scope(|scope| {
            let handles = (n + width..spec.cases)
                .step_by(width as usize)
                .map(|first| {
                    scope.spawn(move || {
                        let mut shard = LawReport::empty(spec);
                        shard.run(first..first.saturating_add(width).min(spec.cases), f);
                        shard
                    })
                })
                .collect::<Vec<_>>();
            report.run(n..n + width, f);
            for handle in handles {
                report.merge(
                    handle
                        .join()
                        .expect("Marrow law panicked on a random shard"),
                );
            }
        });
    }
    report.wall = start.elapsed();
    Ok(report)
}

fn number(v: f64) -> String {
    if v.is_finite() {
        v.to_string()
    } else {
        String::from("null")
    }
}
fn sides(r: Residual) -> String {
    format!(
        r#""component":{},"left":"{:016x}","right":"{:016x}","ulp":{}"#,
        r.component,
        r.left,
        r.right,
        number(r.ulp)
    )
}

/// The raw inputs to g, h and k, including quaternion sign and signed
/// zero before construction. Arbitrary further streams can be replayed
/// by index and component. Only the two recorded examples allocate.
fn inputs(case: Case) -> String {
    use super::Group;
    // Each additional column or joint uses another triple of streams.
    // Retain all measured BD-045 coordinates in failure receipts.
    let n = match case.group {
        Group::Product => 6,
        Group::DynProduct => 39,
        Group::Extended(n @ 1..=6) => 3 * n,
        _ => 3,
    };
    let mut rows = Vec::with_capacity(usize::from(n));
    for i in 0..n {
        let q = case.raw_quat(i);
        let t = case.translation(i);
        let mut bits = vec![q.w, q.x, q.y, q.z, t.x, t.y, t.z];
        let joint = i >= 3 && matches!(case.group, Group::Product | Group::DynProduct);
        if (joint || matches!(case.group, Group::So2 | Group::Se2))
            && let Ok(z) = case.so2(i)
        {
            bits.extend([z.cos(), z.sin()]);
            if joint {
                bits.push(case.stream(i, 8).next_f64());
            }
        }
        if let Ok(v) = case.twist(i) {
            bits.extend(v.to_array());
        }
        bits.extend(case.dual(i).to_array());
        rows.push(format!(
            "[{}]",
            bits.iter()
                .map(|v| format!(r#""{:016x}""#, v.to_bits()))
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    format!(
        r#""index":{},"boundary":"{:?}","inputs":[{}]"#,
        case.index,
        case.boundary,
        rows.join(",")
    )
}

impl LawReport {
    /// A transport-safe JSON line. Only source-defined enums, numeric
    /// fields, and hex words are formatted. Commit and toolchain labels
    /// are checked before opening the destination.
    pub fn line(&self, commit: &str, toolchain: &str) -> io::Result<String> {
        if [commit, toolchain].iter().any(|s| {
            s.is_empty()
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid build label",
            ));
        }
        let spec = self.spec;
        let (worst, worst_case) = self.worst.map_or_else(
            || (String::from("null"), String::from("null")),
            |(i, r)| {
                (
                    number(r.ulp),
                    format!("{{{},{}}}", inputs(Case::at(spec, i)), sides(r)),
                )
            },
        );
        let failure = self.first_failure.map_or_else(
            || String::from("null"),
            |(i, f)| {
                let why = match f {
                    Failure::Discrepancy(r) => format!(r#""kind":"discrepancy",{}"#, sides(r)),
                    Failure::Unexpected(e) => format!(
                        r#""kind":"unexpected","actual":"{:?}""#,
                        RefusalKind::from(e)
                    ),
                    Failure::ExpectedButMissing(k) => {
                        format!(r#""kind":"missing","expected":"{k:?}""#)
                    }
                    Failure::WrongRefusal(k, e) => format!(
                        r#""kind":"wrong","expected":"{k:?}","actual":"{:?}""#,
                        RefusalKind::from(e)
                    ),
                };
                format!("{{{},{why}}}", inputs(Case::at(spec, i)))
            },
        );
        let mutation = spec
            .ops
            .mutation()
            .map_or_else(|| String::from("null"), |m| format!(r#""{m:?}""#));
        Ok(format!(
            r#"{{"law":"{:?}","known_answer":{},"group":"{:?}","scalar":"{}","cases":{},"boundary":{},"refused_expected":{},"worst_ulp":{worst},"worst_case":{worst_case},"tol_ulp":{},"passed":{},"partial":{},"first_failure":{failure},"mutation":{mutation},"seed":{},"thread_limit":{},"commit":"{commit}","toolchain":"{toolchain}","wall_ns":{}}}"#,
            spec.id,
            spec.id.known_answer(),
            spec.group,
            match spec.scalar {
                Scalar::F64 => "f64",
                Scalar::F32 => "f32",
                Scalar::Exact => "exact",
            },
            self.cases,
            self.boundary,
            self.refused_expected,
            spec.tol_ulp,
            self.passed(),
            self.partial(),
            spec.seed,
            spec.threads,
            self.wall.as_nanos()
        ))
    }
    pub fn append(&self, path: &Path, commit: &str, toolchain: &str) -> io::Result<()> {
        let mut line = self.line(commit, toolchain)?;
        line.push('\n');
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?
            .write_all(line.as_bytes())
    }
}
