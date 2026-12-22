//! Exact instantaneous and spatio-temporal stabilizers of an observed
//! robot. This module alone can construct use tokens (INV-REFLEX-04).
//!
//! A generic subgroup, a symmetry of the distribution, or a stride
//! token is insufficient for an instantaneous reduction.
//!
//! ```compile_fail
//! use frob_control::symmetry::use_group::UseGroup;
//! use frob_algebra::group::context::Subgroup;
//! fn needs_instant(_: &UseGroup) {}
//! fn token_required(h: &Subgroup) { needs_instant(h); }
//! ```
//! ```compile_fail
//! use frob_control::symmetry::use_group::{UseGroup, StrideGroup};
//! fn needs_instant(_: &UseGroup) {}
//! fn stride_token_not_for_instant(h: &StrideGroup) { needs_instant(h); }
//! ```

use frob_algebra::group::context::{Frame, Placement, Subgroup, Support};
use frob_core::id::Blake3;
use frob_core::qty::{Angle, Ratio};
use frob_sense::symmetry::guard::{Current, Observed};

use super::{Error, context_id, refused};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gravity {
    /// Nonzero body-frame vector in a common fixed-point unit.
    Exact([i64; 3]),
    /// Measured body-frame direction. The angular tolerance bounds the
    /// angle between g and P g, twice the side tilt for a single mirror.
    Measured {
        direction: [Ratio; 3],
        tolerance: Angle,
    },
}

impl Gravity {
    #[must_use]
    pub fn measured(direction: [Ratio; 3]) -> Self {
        Self::Measured {
            direction,
            tolerance: Angle::new(0.1_f64.to_radians()),
        }
    }

    fn unit(self) -> Result<[f64; 3], Error> {
        match self {
            Self::Exact(v) => normalized(v.map(|n| n as f64)),
            Self::Measured {
                direction,
                tolerance,
            } => {
                if !(0.0..=std::f64::consts::PI).contains(&tolerance.value()) {
                    return Err(Error::Invalid("invalid gravity tolerance"));
                }
                normalized(direction.map(Ratio::value))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Twist {
    /// Polar velocity in micrometres per second.
    pub linear: [i64; 3],
    /// Axial angular velocity in microradians per second.
    pub angular: [i64; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conditions {
    pub gravity: Gravity,
    /// Exact scene cells and guards. The card of each cell binds its
    /// scalar height, material and guard attributes. Empty means a
    /// declared uniform patch. Missing evidence cannot form a token.
    pub patch: Vec<Placement>,
    pub twist: Twist,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Instant {
    pub conditions: Conditions,
    /// Exactly one acquired support state per mechanical site.
    pub mode: Vec<Support>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    pub h: Subgroup,
    pub k: Subgroup,
    pub m: usize,
    pub sigma: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stride {
    pub conditions: Conditions,
    pub sequence: Vec<Vec<Support>>,
    pub pair: Pair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stabilizer {
    Gravity,
    Boundary,
    Contact,
    ContactSequence,
    Twist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Witness {
    Gravity(usize),
    GravityAmbiguous,
    PatchCell(usize),
    Role(usize),
    Sequence { tick: usize, role: usize },
    Twist { axial: bool, component: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stage {
    pub stabilizer: Stabilizer,
    /// Independently computed stabilizer, before intersection.
    pub fixed: Subgroup,
    pub removed: Vec<(usize, Witness)>,
    pub remaining: Subgroup,
    pub generators: Vec<usize>,
}

/// Gravity projection report emitted only by [`UseGroup::compute`] and [`StrideGroup::compute`].
///
/// External callers cannot fabricate a `GravityReport` with invented tolerance data (`RC2-06`):
/// ```compile_fail,E0451
/// use frob_control::symmetry::use_group::GravityReport;
/// use frob_core::qty::{Angle, Ratio};
/// let _ = GravityReport {
///     input: [Ratio::new(0.0); 3],
///     applied: [Ratio::new(0.0); 3],
///     tolerance: Some(Angle::new(0.0)),
///     replacement: Angle::new(0.0),
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GravityReport {
    pub input: [Ratio; 3],
    pub applied: [Ratio; 3],
    pub tolerance: Option<Angle>,
    pub replacement: Angle,
    _sealed: (),
}

impl GravityReport {
    /// Measured attitudes are always Tested. The exact grid calculation
    /// emits a stabilizer, leaving certification to its certificate owner.
    #[must_use]
    pub fn evidence(&self) -> Option<frob_core::evidence::EvidenceClass> {
        self.tolerance
            .map(|_| frob_core::evidence::EvidenceClass::Tested)
    }
}

/// Identifies exactly the selected representation, independently of the
/// physical body's identity. A context digest binds the body separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UseGroupId(pub Blake3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControllerId(pub Blake3);

/// Symmetry of a distribution of worlds. This carries no permission to
/// reduce an operator in a particular world.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistributionSymmetry(pub Subgroup);

#[derive(Debug, Clone, PartialEq)]
struct Proof {
    observed: Observed,
    stages: Vec<Stage>,
    selected: Subgroup,
    gravity: GravityReport,
    id: UseGroupId,
    context_id: Blake3,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UseGroup {
    proof: Proof,
    context: Instant,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StrideGroup {
    proof: Proof,
    context: Stride,
}

fn normalized(v: [f64; 3]) -> Result<[f64; 3], Error> {
    let norm = v[0].hypot(v[1]).hypot(v[2]);
    if !norm.is_finite() || norm < f64::MIN_POSITIVE {
        return Err(Error::Invalid("nonfinite or degenerate gravity direction"));
    }
    Ok(v.map(|x| x / norm))
}

fn angle(a: [f64; 3], b: [f64; 3]) -> f64 {
    // Chord length gives resolution even for sub-microradian tilts.
    2.0 * (0.5 * (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2]))
        .min(1.0)
        .asin()
}

fn component(expected: [i64; 3], actual: Option<[i64; 3]>) -> Option<usize> {
    match actual {
        Some(v) => (0..3).find(|&i| expected[i] != v[i]),
        None => expected.iter().position(|&v| v != 0).or(Some(0)),
    }
}

fn gravity_mismatch(frame: Frame, gravity: Gravity, input: [f64; 3]) -> Option<Witness> {
    match gravity {
        Gravity::Exact(v) => component(v, frame.grid_vector(v, false)).map(Witness::Gravity),
        Gravity::Measured { tolerance, .. } => {
            let image = frame.vector(input, false);
            if angle(input, image) <= tolerance.value() {
                None
            } else {
                let largest = (0..3)
                    .max_by(|&i, &j| {
                        (image[i] - input[i])
                            .abs()
                            .total_cmp(&(image[j] - input[j]).abs())
                    })
                    .unwrap_or(0);
                Some(Witness::Gravity(largest))
            }
        }
    }
}

fn projection(
    gravity: Gravity,
    input: [f64; 3],
    selected: &Subgroup,
) -> Result<GravityReport, Error> {
    let (applied, tolerance) = match gravity {
        Gravity::Exact(_) => (input, None),
        Gravity::Measured { tolerance, .. } => {
            // All supported rotations fix exactly the z-axis. Their
            // transverse sum vanishes in exact arithmetic, but normalizing
            // the round-off left by a trigonometric sum invents a direction.
            // Without a rotation a nontrivial subgroup has just one mirror.
            let mut projected = input;
            for &g in &selected.elements()[1..] {
                let frame = Frame::new(selected.parent(), g)?;
                if frame.determinant() == 1 {
                    projected = [0., 0., input[2]];
                    break;
                }
                let reflected = frame.vector(input, false);
                projected = std::array::from_fn(|i| 0.5 * (input[i] + reflected[i]));
            }
            // Bounds on the unit-sphere projection are independent of the
            // user tolerance, which may be as large as π.
            const ROUND_OFF: f64 = 128.0 * f64::EPSILON;
            if projected[0].hypot(projected[1]).hypot(projected[2]) <= ROUND_OFF {
                return Err(Error::Invalid("degenerate gravity projection"));
            }
            let applied = if projected == input {
                input
            } else {
                normalized(projected)?
            };
            for &g in selected.elements() {
                let image = Frame::new(selected.parent(), g)?.vector(applied, false);
                if angle(applied, image) > ROUND_OFF {
                    return Err(Error::Invalid("projected gravity is not fixed"));
                }
            }
            (applied, Some(tolerance))
        }
    };
    Ok(GravityReport {
        input: input.map(Ratio::new),
        applied: applied.map(Ratio::new),
        tolerance,
        replacement: Angle::new(angle(input, applied)),
        _sealed: (),
    })
}

// Greedily extend the generated closure. The surviving element need
// not have been an original generator (e.g. the product of two lost mirrors).
pub(super) fn generators(group: &Subgroup) -> Result<Vec<usize>, Error> {
    let mut out = Vec::new();
    let mut seen = vec![0];
    for &g in group.elements() {
        if seen.contains(&g) {
            continue;
        }
        out.push(g);
        let mut next = 0;
        while next < seen.len() {
            for &h in &out {
                let value = group.compose(seen[next], h)?;
                if !seen.contains(&value) {
                    seen.push(value);
                }
            }
            next += 1;
        }
    }
    Ok(out)
}

fn stage(
    observed: &Subgroup,
    previous: &Subgroup,
    stabilizer: Stabilizer,
    mut mismatch: impl FnMut(usize, Frame) -> Result<Option<Witness>, Error>,
) -> Result<Stage, Error> {
    let mut rejected = Vec::new();
    for &g in observed.elements() {
        if let Some(reason) = mismatch(g, Frame::new(observed.parent(), g)?)? {
            rejected.push((g, reason));
        }
    }
    let fixed = match observed.restrict(|g| !rejected.iter().any(|&(h, _)| h == g)) {
        Ok(s) => s,
        // A tolerance ball need not be closed under products. Never
        // complete it by adding elements that did not pass the test.
        Err(_) if stabilizer == Stabilizer::Gravity => {
            rejected = observed
                .elements()
                .iter()
                .copied()
                .skip(1)
                .map(|g| (g, Witness::GravityAmbiguous))
                .collect();
            observed.restrict(|g| g == 0)?
        }
        Err(err) => return Err(err.into()),
    };
    let remaining = previous.intersection(&fixed)?;
    let generators = generators(&remaining)?;
    rejected.retain(|&(g, _)| previous.contains(g));
    Ok(Stage {
        stabilizer,
        fixed,
        removed: rejected,
        remaining,
        generators,
    })
}

fn mismatch_role(mapping: &[usize], a: &[Support], b: &[Support]) -> Option<usize> {
    mapping.iter().enumerate().position(|(i, &j)| a[i] != b[j])
}

fn valid_mode(mode: &[Support], sites: usize) -> bool {
    mode.len() == sites && mode.iter().all(|role| role.loaded || !role.slipping)
}

fn relation(pair: &Pair) -> Result<(), Error> {
    let Pair { h, k, sigma, m } = pair;
    if h.parent() != k.parent()
        || !h.contains(*sigma)
        || k.elements().iter().any(|&g| !h.contains(g))
        || *m == 0
        || k.elements().len().checked_mul(*m) != Some(h.elements().len())
    {
        return Err(Error::Invalid("invalid stride pair order or inclusion"));
    }
    let inverse = h.inverse(*sigma)?;
    for &g in k.elements() {
        if !k.contains(h.compose(h.compose(*sigma, g)?, inverse)?) {
            return Err(Error::Invalid("stride kernel not normal"));
        }
    }
    let mut power = 0;
    for i in 1..=*m {
        power = h.compose(power, *sigma)?;
        if k.contains(power) != (i == *m) {
            return Err(Error::Invalid("stride generator has wrong quotient order"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum SupportForm<'a> {
    Instant(&'a Instant),
    Stride(&'a Stride),
}

impl Proof {
    fn compute(
        observed: &Observed,
        current: Current<'_>,
        form: SupportForm<'_>,
    ) -> Result<Self, Error> {
        let all = observed.group().elements();
        let (requested, conditions) = match form {
            SupportForm::Instant(context) => (all, &context.conditions),
            SupportForm::Stride(s) => (&s.pair.h, &s.conditions),
        };
        // The sensing error takes precedence over every context rejection.
        let granted = observed.license(current, requested)?;
        if let SupportForm::Stride(s) = form {
            observed.license(current, &s.pair.k)?;
        }
        let h = granted.requested();
        let obs = granted.observation().group();
        let n = obs.mechanical().layout().sites.len();
        let input = conditions.gravity.unit()?;
        let gravity = stage(h, h, Stabilizer::Gravity, |_, frame| {
            Ok(gravity_mismatch(frame, conditions.gravity, input))
        })?;
        let cells = &conditions.patch;
        if cells.len() > 8192 || !Frame::new(h.parent(), 0)?.fixes(cells) {
            return Err(Error::Invalid(
                "invalid, duplicate or excessive patch cells",
            ));
        }
        let index = cells
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        let boundary = stage(h, &gravity.remaining, Stabilizer::Boundary, |_, frame| {
            Ok(cells
                .iter()
                .position(|cell| {
                    !frame
                        .placement(cell)
                        .is_some_and(|other| index.contains(&other))
                })
                .map(Witness::PatchCell))
        })?;
        let support = match form {
            SupportForm::Instant(context) => {
                let mode = &context.mode;
                if !valid_mode(mode, n) {
                    return Err(Error::Invalid("missing or inconsistent contact roles"));
                }
                stage(h, &boundary.remaining, Stabilizer::Contact, |g, _| {
                    let map = obs.physical(g)?.0;
                    Ok(mismatch_role(map, mode, mode).map(Witness::Role))
                })?
            }
            SupportForm::Stride(stride) => {
                // Each coset σ^j K must transport every mode to that
                // j/m phase. This also checks σ^0 K (the kernel).
                let pair = &stride.pair;
                let sequence = &stride.sequence;
                let ticks = sequence.len();
                if ticks == 0
                    || ticks > 65536
                    || n.checked_mul(ticks).is_none_or(|len| len > 1 << 20)
                    || sequence.iter().any(|m| !valid_mode(m, n))
                {
                    return Err(Error::Invalid("invalid stride sequence"));
                }
                for &g in pair.k.elements() {
                    let map = obs.physical(g)?.0;
                    for (tick, mode) in sequence.iter().enumerate() {
                        if let Some(role) = mismatch_role(map, mode, mode) {
                            return Err(refused(
                                format!("/group/{g}/ContactSequence"),
                                format!("kernel moves contact role {role} at tick {tick}"),
                                "the kernel must fix every contact mode".into(),
                            ));
                        }
                    }
                }
                relation(pair)?;
                if !ticks.is_multiple_of(pair.m) {
                    return Err(Error::Invalid(
                        "stride period is not divisible by phase count",
                    ));
                }
                let mut shifts = vec![0; h.parent().order()?];
                let mut power = 0;
                for phase in 0..pair.m {
                    for &k in pair.k.elements() {
                        shifts[h.compose(power, k)?] = phase * (ticks / pair.m);
                    }
                    power = h.compose(power, pair.sigma)?;
                }
                stage(
                    h,
                    &boundary.remaining,
                    Stabilizer::ContactSequence,
                    |g, _| {
                        let map = obs.physical(g)?.0;
                        Ok(sequence.iter().enumerate().find_map(|(tick, mode)| {
                            let next = &sequence[(tick + shifts[g]) % ticks];
                            mismatch_role(map, mode, next)
                                .map(|role| Witness::Sequence { tick, role })
                        }))
                    },
                )?
            }
        };
        let command = conditions.twist;
        let twist = stage(h, &support.remaining, Stabilizer::Twist, |_, frame| {
            Ok([(false, command.linear), (true, command.angular)]
                .into_iter()
                .find_map(|(axial, v)| {
                    component(v, frame.grid_vector(v, axial))
                        .map(|component| Witness::Twist { axial, component })
                }))
        })?;
        let selected = twist.remaining.clone();
        let id = context_id::representation(observed, &selected)?;
        let report = projection(conditions.gravity, input, &selected)?;
        // Bound and validate every variable-size input before serialization.
        let context_id = match form {
            SupportForm::Instant(context) => context_id::instant(observed, context),
            SupportForm::Stride(stride) => context_id::stride(observed, stride),
        };
        let proof = Self {
            observed: observed.clone(),
            stages: vec![gravity, boundary, support, twist],
            selected,
            gravity: report,
            id,
            context_id,
        };
        if matches!(form, SupportForm::Stride(_)) {
            proof.require(current, h)?;
        }
        Ok(proof)
    }

    fn require(&self, current: Current<'_>, h: &Subgroup) -> Result<(), Error> {
        self.observed.license(current, h)?;
        if let Some(&g) = h.elements().iter().find(|&&g| !self.selected.contains(g)) {
            for stage in &self.stages {
                if let Some((_, witness)) = stage.removed.iter().find(|&&(i, _)| i == g) {
                    return Err(refused(
                        format!("/group/{g}/{:?}", stage.stabilizer),
                        format!(
                            "requested {:?}, element {g} excluded by {witness:?}",
                            h.elements()
                        ),
                        format!("subgroup of Γ_use = {:?}", self.selected.elements()),
                    ));
                }
            }
            return Err(refused(
                format!("/group/{g}/Restriction"),
                format!("unlicensed extension by element {g}"),
                format!("subgroup of {:?}", self.selected.elements()),
            ));
        }
        Ok(())
    }
}

impl UseGroup {
    pub fn compute(
        observed: &Observed,
        current: Current<'_>,
        context: &Instant,
    ) -> Result<Self, Error> {
        let proof = Proof::compute(observed, current, SupportForm::Instant(context))?;
        Ok(Self {
            proof,
            context: context.clone(),
        })
    }

    /// Request a (possibly smaller) subgroup. A failed observation check
    /// always returns 443 before any per-stabilizer 461 can be raised.
    pub fn restrict(&self, current: Current<'_>, requested: &Subgroup) -> Result<Self, Error> {
        self.proof.require(current, requested)?;
        let mut restricted = self.clone();
        let proof = &mut restricted.proof;
        proof.selected = requested.clone();
        proof.id = context_id::representation(&proof.observed, requested)?;
        let gravity = self.context.conditions.gravity;
        proof.gravity = projection(gravity, gravity.unit()?, requested)?;
        Ok(restricted)
    }

    #[must_use]
    pub const fn id(&self) -> UseGroupId {
        self.proof.id
    }

    #[must_use]
    pub const fn context_id(&self) -> Blake3 {
        self.proof.context_id
    }

    #[must_use]
    pub const fn context(&self) -> &Instant {
        &self.context
    }

    #[must_use]
    pub const fn observed(&self) -> &Observed {
        &self.proof.observed
    }

    #[must_use]
    pub const fn selected(&self) -> &Subgroup {
        &self.proof.selected
    }

    #[must_use]
    pub fn stages(&self) -> &[Stage] {
        &self.proof.stages
    }

    #[must_use]
    pub const fn gravity(&self) -> GravityReport {
        self.proof.gravity
    }

    /// Bind the canonical controller recipe (including the algorithm and
    /// numerical settings) to this particular signed representation.
    #[must_use]
    pub fn controller_id(&self, recipe: Blake3) -> ControllerId {
        context_id::controller(recipe, self.id())
    }
}

impl StrideGroup {
    pub fn compute(
        observed: &Observed,
        current: Current<'_>,
        stride: &Stride,
    ) -> Result<Self, Error> {
        let proof = Proof::compute(observed, current, SupportForm::Stride(stride))?;
        Ok(Self {
            proof,
            context: stride.clone(),
        })
    }

    #[must_use]
    pub const fn context(&self) -> &Stride {
        &self.context
    }

    #[must_use]
    pub const fn context_id(&self) -> Blake3 {
        self.proof.context_id
    }

    #[must_use]
    pub const fn selected(&self) -> &Subgroup {
        &self.proof.selected
    }

    #[must_use]
    pub fn stages(&self) -> &[Stage] {
        &self.proof.stages
    }

    #[must_use]
    pub const fn gravity(&self) -> GravityReport {
        self.proof.gravity
    }
}

/// A single-entry cache. A rejected request cannot leave an old decision
/// accessible under a stale or newly malformed acquisition.
#[derive(Debug, Default)]
pub struct UseGroupCache(Option<UseGroup>);

impl UseGroupCache {
    pub fn update(
        &mut self,
        observed: &Observed,
        current: Current<'_>,
        context: &Instant,
    ) -> Result<&UseGroup, Error> {
        let previous = self.0.take();
        observed.license(current, observed.group().elements())?;
        let computed = match previous {
            Some(old)
                if old.observed() == observed
                    && old.context() == context
                    && old.context_id() == context_id::instant(observed, context) =>
            {
                old
            }
            _ => UseGroup::compute(observed, current, context)?,
        };
        Ok(self.0.insert(computed))
    }
}
