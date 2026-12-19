//! A-01, stage 3. Mobility is the nullity of the stacked constraint
//! Jacobian, minimized over admitted assemblies. The spatial count is
//! included as a comparison and never used as the verdict.

mod interval;
mod rank;
mod repair;

use frob_core::{
    canon,
    exact::{Budget, Error as Arithmetic, HOST_BITS, Rational as Q},
    id::hash_blob,
    json::{Limits, admit},
};
pub use frob_design::kinematics::{self, Design};
use frob_model::kinematics::{self as model, Cycle, Graph, Screw};
use rank::Kernel;

pub const STAGE: u8 = 3;
pub const LOCKED: &str = "FROB-REF-110";
pub const COUNT_NOTE: &str =
    "Spatial Grübler–Kutzbach count only. It is wrong for over-constrained linkages.";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Include six additional unconstrained base directions on a floating design.
    pub unconstrained: bool,
    /// A positive, explicit assembly and rank tolerance permits the
    /// interval fallback on a near-assembly. Exact samples always win.
    pub numeric_tolerance: Option<Q>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Design(kinematics::Error),
    Model(model::Error),
    Exact(Arithmetic),
    InsufficientSamples(String),
    NoNumericRank,
    InvalidTolerance,
}

impl From<Arithmetic> for Error {
    fn from(value: Arithmetic) -> Self {
        Self::Exact(value)
    }
}
impl From<model::Error> for Error {
    fn from(value: model::Error) -> Self {
        Self::Model(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lattice {
    NotRun,
    Decided(usize),
    Undecided(String),
}

impl Lattice {
    #[must_use]
    pub fn field(&self) -> String {
        match self {
            Self::NotRun => "not-run".to_owned(),
            Self::Decided(n) => format!("decided({n})"),
            Self::Undecided(s) => format!("undecided({s})"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Motion {
    pub coordinates: Vec<String>,
    pub count: i64,
    pub mobility: usize,
    pub rank: usize,
    pub sample_ranks: Vec<usize>,
    /// Index of the first sample attaining maximal rank.
    pub sample: usize,
    pub redundant: Vec<String>,
    /// Velocities in coordinate order at that assembly.
    pub basis: Vec<Vec<Q>>,
    pub first_order: bool,
}

impl Motion {
    #[must_use]
    pub fn singular_sample(&self) -> bool {
        self.sample_ranks.iter().any(|r| *r != self.rank)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loop {
    pub name: String,
    pub motion: Motion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    RemoveClosure(String),
    HigherFreedom(String),
    RestoreAxis {
        joint: String,
        axis: kinematics::Vector,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Severity {
    Info,
    Refusing(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub code: String,
    pub severity: Severity,
    pub repairs: Vec<Edit>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub memo_key: String,
    pub total: Motion,
    pub loops: Vec<Loop>,
    pub samples: Vec<Vec<Q>>,
    pub numeric_tolerance: Option<Q>,
    pub findings: Vec<Finding>,
    pub lattice: Lattice,
}

impl Report {
    /// The analysis verb reports the finding with exit 2. A stage runner
    /// may stop and surface the underlying refusal after consuming it.
    #[must_use]
    pub fn stage_refusal(&self) -> Option<&'static str> {
        self.findings.iter().find_map(|f| match f.severity {
            Severity::Refusing(code) => Some(code),
            Severity::Info => None,
        })
    }
}

const LABELS: [&str; 6] = [
    "angular.x",
    "angular.y",
    "angular.z",
    "linear.x",
    "linear.y",
    "linear.z",
];

struct Accumulator {
    coordinates: Vec<String>,
    constraints: Vec<String>,
    ranks: Vec<usize>,
    best: Option<(usize, Kernel)>,
}

impl Accumulator {
    fn new(coordinates: Vec<String>, cycles: &[Cycle]) -> Self {
        let constraints = cycles
            .iter()
            .flat_map(|c| LABELS.map(|axis| format!("{}.{}", c.name, axis)))
            .collect();
        Self {
            coordinates,
            constraints,
            ranks: Vec::new(),
            best: None,
        }
    }
    fn push(&mut self, rows: &[Vec<Q>], numeric: Option<&Q>, b: &mut Budget) -> Result<(), Error> {
        let width = self.coordinates.len();
        let kernel = if let Some(tol) = numeric {
            interval::tested(rows, width, tol, b)?
        } else {
            rank::exact(rows, width, b)?
        };
        let rank = width - kernel.basis.len();
        if self
            .best
            .as_ref()
            .is_none_or(|(_, old)| old.basis.len() > kernel.basis.len())
        {
            self.best = Some((self.ranks.len(), kernel));
        }
        self.ranks.push(rank);
        Ok(())
    }
    fn finish(self) -> Result<Motion, Error> {
        let (sample, kernel) = self.best.ok_or(Error::NoNumericRank)?;
        let mobility = kernel.basis.len();
        let rank = self.coordinates.len() - mobility;
        let count = i64::try_from(self.coordinates.len()).map_err(|_| Arithmetic::InvalidShape)?
            - i64::try_from(self.constraints.len()).map_err(|_| Arithmetic::InvalidShape)?;
        let redundant = kernel
            .redundant
            .iter()
            .map(|&i| self.constraints[i].clone())
            .collect();
        Ok(Motion {
            coordinates: self.coordinates,
            count,
            mobility,
            rank,
            sample_ranks: self.ranks,
            sample,
            redundant,
            basis: kernel.basis,
            first_order: true,
        })
    }
}

fn cycle_columns(graph: &Graph<'_>, c: &Cycle) -> Vec<usize> {
    let mut cols = c
        .limbs
        .iter()
        .flatten()
        .flat_map(|&i| graph.coordinates(i))
        .collect::<Vec<_>>();
    cols.sort_unstable();
    cols
}

fn block(
    graph: &Graph<'_>,
    c: &Cycle,
    screws: &[Screw],
    width: usize,
    b: &mut Budget,
) -> Result<Vec<Vec<Q>>, Error> {
    let mut rows = vec![vec![Q::from(0); width]; 6];
    for (side, limb) in c.limbs.iter().enumerate() {
        for &joint in limb {
            for k in graph.coordinates(joint) {
                for (row, x) in rows.iter_mut().zip(&screws[k]) {
                    row[k] = if side == 0 {
                        x.clone()
                    } else {
                        Q::from(0).minus(x, b)?
                    };
                }
            }
        }
    }
    Ok(rows)
}

fn names(graph: &Graph<'_>, free: bool) -> Vec<String> {
    let mut cols = graph
        .design()
        .joints
        .iter()
        .flat_map(|j| (0..j.basis.len()).map(|i| format!("{}[{i}]", j.name)))
        .collect::<Vec<_>>();
    if free {
        cols.extend(LABELS.map(|s| format!("base.{s}")));
    }
    cols
}

/// Canonical bytes, sampling options, algorithm version and compiled
/// structural route determine the memo key. Whitespace is immaterial.
pub fn analyze(bytes: &[u8], options: &Options) -> Result<Report, Error> {
    let design = Design::read(bytes).map_err(Error::Design)?;
    let doc =
        admit(bytes, &Limits::default()).map_err(|_| Error::Design(kinematics::Error::Syntax))?;
    let encoded =
        canon::write_json(doc.value()).map_err(|_| Error::Design(kinematics::Error::Syntax))?;
    let mut pre = format!(
        "frob.A-01/1\0{}\0{}\0rank\0",
        options.unconstrained,
        options
            .numeric_tolerance
            .as_ref()
            .map_or_else(|| "exact".to_owned(), Q::to_string)
    )
    .into_bytes();
    pre.extend_from_slice(encoded.as_bytes());
    let memo_key = hash_blob(&pre).to_hex();
    let mut b = Budget::new(
        "A-01 stacked constraint Jacobian",
        "SI and rational half-angle coordinates",
        HOST_BITS,
    );
    let graph = Graph::compile(&design, &mut b)?;
    evaluate(&graph, options, memo_key, &mut b)
}

fn evaluate(
    graph: &Graph<'_>,
    options: &Options,
    memo_key: String,
    b: &mut Budget,
) -> Result<Report, Error> {
    let design = graph.design();
    if let Some(tol) = &options.numeric_tolerance {
        if tol <= &Q::from(0) || tol > &"1/1000".parse::<Q>()? {
            return Err(Error::InvalidTolerance);
        }
    }
    let columns = names(graph, design.floating && options.unconstrained);
    let width = columns.len();
    let index = graph
        .cycles()
        .iter()
        .map(|c| cycle_columns(graph, c))
        .collect::<Vec<_>>();
    let mut local = graph
        .cycles()
        .iter()
        .zip(&index)
        .map(|(c, cols)| {
            Accumulator::new(
                cols.iter().map(|&k| columns[k].clone()).collect(),
                std::slice::from_ref(c),
            )
        })
        .collect::<Vec<_>>();
    let mut total = Accumulator::new(columns, graph.cycles());
    let mut numeric_tolerance = None;
    let mut samples = vec![vec![Q::from(0); graph.width()]];
    samples.extend_from_slice(&design.samples);
    for q in &samples {
        let (screws, tolerance) = match graph.assemble(q, b) {
            Ok(s) => (s, None),
            Err(model::Error::Unassembled(_)) if options.numeric_tolerance.is_some() => {
                let tol = options
                    .numeric_tolerance
                    .as_ref()
                    .ok_or(Error::InvalidTolerance)?;
                let s = graph.assemble_at(q, tol, b)?;
                numeric_tolerance = Some(tol.clone());
                (s, Some(tol))
            }
            Err(e) => return Err(e.into()),
        };
        let mut stack = Vec::with_capacity(6 * local.len());
        for ((c, current), cols) in graph.cycles().iter().zip(&mut local).zip(&index) {
            let rows = block(graph, c, &screws, width, b)?;
            let selected = rows
                .iter()
                .map(|r| cols.iter().map(|&i| r[i].clone()).collect())
                .collect::<Vec<_>>();
            current.push(&selected, tolerance, b)?;
            stack.extend(rows);
        }
        total.push(&stack, tolerance, b)?;
    }
    let total = total.finish()?;
    let mut loops = Vec::new();
    let mut findings = Vec::new();
    for ((c, acc), cols) in graph.cycles().iter().zip(local).zip(index) {
        let motion = acc.finish()?;
        // Full column rank at home already proves the maximal rank.
        if motion.mobility > 0 {
            let poses = samples
                .iter()
                .map(|q| cols.iter().map(|&i| &q[i]).collect::<Vec<_>>())
                .collect::<std::collections::BTreeSet<_>>();
            if poses.len() < 3 {
                return Err(Error::InsufficientSamples(c.name.clone()));
            }
        }
        if c.moving && motion.mobility == 0 {
            findings.push(Finding {
                code: format!("A-01.{}.locked", c.name),
                severity: Severity::Refusing(LOCKED),
                repairs: repair::ranked(graph, c, b)?,
            });
        } else if motion.mobility > 0 && !motion.redundant.is_empty() {
            findings.push(Finding {
                code: format!("A-01.{}.over-constrained", c.name),
                severity: Severity::Info,
                repairs: vec![],
            });
        }
        loops.push(Loop {
            name: c.name.clone(),
            motion,
        });
    }
    let actuated = design.joints.iter().map(|j| j.actuated).sum::<usize>();
    if total.mobility > actuated {
        findings.push(Finding {
            code: "A-01.under-actuated".to_owned(),
            severity: Severity::Info,
            repairs: vec![],
        });
    }
    Ok(Report {
        memo_key,
        total,
        loops,
        samples,
        numeric_tolerance,
        findings,
        lattice: Lattice::NotRun,
    })
}
