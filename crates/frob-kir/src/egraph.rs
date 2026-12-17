//! Dimension-typed, budgeted E-Graph equality saturation and proof-carrying rewrite
//! witness engine for `frob.kir/1` straight-line physics kernels (`AU-04`).
//!
//! Determinism class `D0`; `#![forbid(unsafe_code)]`; std + `frob-core` only; prints nothing (L-7).
//!
//! Two strictly separated rewrite tiers preserve `PO-SPARK-01` (physical dimension homogeneity)
//! and `KI-01..KI-09` (no unsafe fast-math):
//! - [`SaturationTier::D0BitExact`]: strictly IEEE-754 bit-exact identities valid across
//!   `+0.0`, `-0.0`, `±inf`, canonical quiet `NaN`, subnormals, and normal values
//!   (explicitly forbids `x * 0.0 -> 0.0`, `x + 0.0 -> x`, and `-(a - b) -> b - a`).
//! - [`SaturationTier::D2AlgebraicCertified`]: finite-domain algebraic rewrites (distributivity
//!   factoring, zero-identity cancellation, exact power-of-two reciprocal strength reduction,
//!   constant re-association) emitting a canonical D0 [`RewriteProofWitness`]
//!   (`frob.kir.rewrite_witness/1`) recording every dimension-preserving step.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use frob_core::canon::{CanonError, CanonWriter, CanonicalBytes};
use frob_core::evidence::DetClass;
use frob_core::id::Blake3;

use crate::ir::{
    CmpOp, DEFAULT_CSE_LIMIT, Dim, Node, NodeId, Op, OpCounts, Program, ProgramMeta, Ty,
    ieee_max_f32, ieee_min_f32,
};

/// Canonical schema tag for serialized e-graph rewrite proof witnesses.
pub const REWRITE_WITNESS_SCHEMA: &str = "frob.kir.rewrite_witness/1";

/// Rewrite soundness tier controlling which equivalences are admitted into the e-graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaturationTier {
    /// Strictly IEEE-754 bit-identical for all inputs (including signed zeros, infinities, NaN).
    D0BitExact,
    /// Finite-domain algebraic identities producing a structured proof-carrying rewrite witness.
    D2AlgebraicCertified,
}

impl SaturationTier {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::D0BitExact => "D0BitExact",
            Self::D2AlgebraicCertified => "D2AlgebraicCertified",
        }
    }
}

/// Hard resource budget bounding equality saturation (`AU-04`).
///
/// Exhausting any limit terminates saturation cleanly without panic and falls back safely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EGraphBudget {
    pub max_iters: usize,
    pub max_enodes: usize,
    pub max_eclasses: usize,
}

impl Default for EGraphBudget {
    fn default() -> Self {
        Self {
            max_iters: 16,
            max_enodes: 8_192,
            max_eclasses: 4_096,
        }
    }
}

/// Typed errors returned by e-graph construction or invariant checking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EGraphError {
    InvalidInputProgram(String),
    DimensionOrTypeMismatch {
        rule: &'static str,
        lhs_ty: Ty,
        lhs_dim: Dim,
        rhs_ty: Ty,
        rhs_dim: Dim,
    },
    InvalidBudget(&'static str),
}

impl fmt::Display for EGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInputProgram(msg) => write!(f, "invalid input kir program: {msg}"),
            Self::DimensionOrTypeMismatch {
                rule,
                lhs_ty,
                lhs_dim,
                rhs_ty,
                rhs_dim,
            } => write!(
                f,
                "e-graph rule `{rule}` attempted to merge ({lhs_ty:?}, {lhs_dim}) with ({rhs_ty:?}, {rhs_dim})"
            ),
            Self::InvalidBudget(msg) => write!(f, "invalid e-graph budget: {msg}"),
        }
    }
}

impl std::error::Error for EGraphError {}

/// Canonical e-class handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EClassId(pub usize);

/// E-node mirroring [`Op`] over e-class children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ENode {
    Input { port: usize },
    Const { bits: u64, ty: Ty, dim: Dim },
    Add(EClassId, EClassId),
    Sub(EClassId, EClassId),
    Mul(EClassId, EClassId),
    Div(EClassId, EClassId),
    Sqrt(EClassId),
    Neg(EClassId),
    Abs(EClassId),
    Min(EClassId, EClassId),
    Max(EClassId, EClassId),
    Cmp(CmpOp, EClassId, EClassId),
    Select(EClassId, EClassId, EClassId),
}

impl ENode {
    #[inline]
    fn canonicalize(self, uf: &mut UnionFind) -> Self {
        let f = |id: EClassId, uf: &mut UnionFind| uf.find(id);
        match self {
            Self::Input { port } => Self::Input { port },
            Self::Const { bits, ty, dim } => Self::Const { bits, ty, dim },
            Self::Add(a, b) => {
                let (x, y) = sort_ec(f(a, uf), f(b, uf));
                Self::Add(x, y)
            }
            Self::Sub(a, b) => Self::Sub(f(a, uf), f(b, uf)),
            Self::Mul(a, b) => {
                let (x, y) = sort_ec(f(a, uf), f(b, uf));
                Self::Mul(x, y)
            }
            Self::Div(a, b) => Self::Div(f(a, uf), f(b, uf)),
            Self::Sqrt(a) => Self::Sqrt(f(a, uf)),
            Self::Neg(a) => Self::Neg(f(a, uf)),
            Self::Abs(a) => Self::Abs(f(a, uf)),
            Self::Min(a, b) => {
                let (x, y) = sort_ec(f(a, uf), f(b, uf));
                Self::Min(x, y)
            }
            Self::Max(a, b) => {
                let (x, y) = sort_ec(f(a, uf), f(b, uf));
                Self::Max(x, y)
            }
            Self::Cmp(op, a, b) => Self::Cmp(op, f(a, uf), f(b, uf)),
            Self::Select(p, a, b) => Self::Select(f(p, uf), f(a, uf), f(b, uf)),
        }
    }

    fn children(self) -> [Option<EClassId>; 3] {
        match self {
            Self::Input { .. } | Self::Const { .. } => [None, None, None],
            Self::Sqrt(a) | Self::Neg(a) | Self::Abs(a) => [Some(a), None, None],
            Self::Add(a, b)
            | Self::Sub(a, b)
            | Self::Mul(a, b)
            | Self::Div(a, b)
            | Self::Min(a, b)
            | Self::Max(a, b)
            | Self::Cmp(_, a, b) => [Some(a), Some(b), None],
            Self::Select(p, a, b) => [Some(p), Some(a), Some(b)],
        }
    }

    #[must_use]
    const fn op_cost(self) -> u64 {
        match self {
            Self::Input { .. } => 0,
            Self::Const { .. } => 1,
            Self::Neg(_) | Self::Abs(_) => 2,
            Self::Add(..)
            | Self::Sub(..)
            | Self::Min(..)
            | Self::Max(..)
            | Self::Cmp(..)
            | Self::Select(..) => 3,
            Self::Mul(..) => 4,
            Self::Div(..) | Self::Sqrt(_) => 16,
        }
    }

    fn summary(self) -> String {
        match self {
            Self::Input { port } => format!("in({port})"),
            Self::Const { bits, ty, .. } => format!("const({}:0x{bits:x})", ty.as_str()),
            Self::Add(a, b) => format!("add(e{},e{})", a.0, b.0),
            Self::Sub(a, b) => format!("sub(e{},e{})", a.0, b.0),
            Self::Mul(a, b) => format!("mul(e{},e{})", a.0, b.0),
            Self::Div(a, b) => format!("div(e{},e{})", a.0, b.0),
            Self::Sqrt(a) => format!("sqrt(e{})", a.0),
            Self::Neg(a) => format!("neg(e{})", a.0),
            Self::Abs(a) => format!("abs(e{})", a.0),
            Self::Min(a, b) => format!("min(e{},e{})", a.0, b.0),
            Self::Max(a, b) => format!("max(e{},e{})", a.0, b.0),
            Self::Cmp(op, a, b) => format!("cmp({},e{},e{})", op.as_str(), a.0, b.0),
            Self::Select(p, a, b) => format!("select(e{},e{},e{})", p.0, a.0, b.0),
        }
    }
}

#[inline]
const fn sort_ec(a: EClassId, b: EClassId) -> (EClassId, EClassId) {
    if a.0 <= b.0 { (a, b) } else { (b, a) }
}

/// Deterministic union-find choosing the smaller e-class id as canonical representative.
#[derive(Debug, Clone)]
struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new() -> Self {
        Self { parent: Vec::new() }
    }

    fn make_set(&mut self) -> EClassId {
        let id = self.parent.len();
        self.parent.push(id);
        EClassId(id)
    }

    fn find(&mut self, id: EClassId) -> EClassId {
        let mut root = id.0;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        let mut cur = id.0;
        while self.parent[cur] != root {
            let next = self.parent[cur];
            self.parent[cur] = root;
            cur = next;
        }
        EClassId(root)
    }

    fn find_const(&self, id: EClassId) -> EClassId {
        let mut root = id.0;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        EClassId(root)
    }

    fn union(&mut self, a: EClassId, b: EClassId) -> (EClassId, EClassId) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return (ra, rb);
        }
        let (keep, drop) = if ra.0 < rb.0 { (ra, rb) } else { (rb, ra) };
        self.parent[drop.0] = keep.0;
        (keep, drop)
    }
}

#[derive(Debug, Clone)]
struct EClass {
    ty: Ty,
    dim: Dim,
    nodes: BTreeSet<ENode>,
    expr_name: String,
}

/// One recorded dimension-preserving rewrite step in a [`RewriteProofWitness`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewriteWitnessStep {
    pub step_index: usize,
    pub rule_name: &'static str,
    pub tier: SaturationTier,
    pub eclass_id: usize,
    pub ty: Ty,
    pub dim: Dim,
    pub from_summary: String,
    pub to_summary: String,
}

/// Proof-carrying rewrite witness documenting every equality-saturation transformation,
/// resource budget outcome, op-cost reduction, and live-register profile (`AU-04`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewriteProofWitness {
    pub program_name: String,
    pub tier: SaturationTier,
    pub input_hash: Blake3,
    pub output_hash: Blake3,
    pub iterations_run: usize,
    pub budget_exhausted: bool,
    pub fell_back_to_input: bool,
    pub nodes_before: usize,
    pub nodes_after: usize,
    pub weighted_cost_before: u64,
    pub weighted_cost_after: u64,
    pub peak_live_before: usize,
    pub peak_live_after: usize,
    pub steps: Vec<RewriteWitnessStep>,
}

impl RewriteProofWitness {
    /// Serialize this witness into canonical D0 JSON (`frob.kir.rewrite_witness/1`) with all
    /// three authorization flags fixed to `false` and `reality_scope = "no-claim"`.
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, CanonError> {
        let mut w = CanonWriter::new();
        w.value()?.object(|o| {
            o.bool("budget_exhausted", self.budget_exhausted)?;
            o.bool("execution_authorized", false)?;
            o.bool("fell_back_to_input", self.fell_back_to_input)?;
            o.bool("hardware_safety_signoff", false)?;
            o.str("input_hash", &self.input_hash.to_hex())?;
            o.int53("iterations_run", self.iterations_run as i64)?;
            o.int53("nodes_after", self.nodes_after as i64)?;
            o.int53("nodes_before", self.nodes_before as i64)?;
            o.str("output_hash", &self.output_hash.to_hex())?;
            o.int53("peak_live_after", self.peak_live_after as i64)?;
            o.int53("peak_live_before", self.peak_live_before as i64)?;
            o.str("program_name", &self.program_name)?;
            o.str("reality_scope", "no-claim")?;
            o.str("schema", REWRITE_WITNESS_SCHEMA)?;
            o.bool("sim_to_real_certified", false)?;
            o.member("steps", |sv| {
                sv.array(|sa| {
                    for s in &self.steps {
                        sa.push(|ev| {
                            ev.object(|so| {
                                so.member("dim", |dv| {
                                    dv.array(|da| {
                                        for d in s.dim.0 {
                                            da.push_int53(i64::from(d))?;
                                        }
                                        Ok(())
                                    })
                                })?;
                                so.int53("eclass_id", s.eclass_id as i64)?;
                                so.str("from", &s.from_summary)?;
                                so.str("rule_name", s.rule_name)?;
                                so.int53("step_index", s.step_index as i64)?;
                                so.str("tier", s.tier.as_str())?;
                                so.str("to", &s.to_summary)?;
                                so.str("ty", s.ty.as_str())?;
                                Ok(())
                            })
                        })?;
                    }
                    Ok(())
                })
            })?;
            o.str("tier", self.tier.as_str())?;
            o.u64str("weighted_cost_after", self.weighted_cost_after)?;
            o.u64str("weighted_cost_before", self.weighted_cost_before)?;
            Ok(())
        })?;
        w.finish()
    }
}

/// Complete output of budgeted e-graph optimization over a [`Program`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaturationResult {
    pub program: Program,
    pub witness: RewriteProofWitness,
}

/// Dimension-typed e-graph enforcing `(Ty, Dim)` compatibility on every union (`PO-SPARK-01`).
#[derive(Debug, Clone)]
pub struct KirEGraph {
    uf: UnionFind,
    classes: BTreeMap<EClassId, EClass>,
    memo: BTreeMap<(ENode, Ty, Dim), EClassId>,
    total_enodes: usize,
    budget: EGraphBudget,
    budget_exhausted: bool,
    witness_steps: Vec<RewriteWitnessStep>,
}

impl KirEGraph {
    pub fn new(budget: EGraphBudget) -> Result<Self, EGraphError> {
        if budget.max_enodes == 0 || budget.max_eclasses == 0 {
            return Err(EGraphError::InvalidBudget(
                "max_enodes and max_eclasses must both be > 0",
            ));
        }
        Ok(Self {
            uf: UnionFind::new(),
            classes: BTreeMap::new(),
            memo: BTreeMap::new(),
            total_enodes: 0,
            budget,
            budget_exhausted: false,
            witness_steps: Vec::new(),
        })
    }

    #[must_use]
    pub const fn budget_exhausted(&self) -> bool {
        self.budget_exhausted
    }

    #[must_use]
    pub fn eclass_count(&self) -> usize {
        self.classes.len()
    }

    #[must_use]
    pub const fn enode_count(&self) -> usize {
        self.total_enodes
    }

    /// Add one dimension-typed e-node, returning `None` if the resource budget is exhausted.
    pub fn add_node(
        &mut self,
        node: ENode,
        ty: Ty,
        dim: Dim,
        expr_name: String,
    ) -> Option<EClassId> {
        let canon = node.canonicalize(&mut self.uf);
        if let Some(&existing) = self.memo.get(&(canon, ty, dim)) {
            return Some(self.uf.find(existing));
        }
        if self.total_enodes >= self.budget.max_enodes
            || self.classes.len() >= self.budget.max_eclasses
        {
            self.budget_exhausted = true;
            return None;
        }
        let id = self.uf.make_set();
        let mut nodes = BTreeSet::new();
        nodes.insert(canon);
        self.classes.insert(
            id,
            EClass {
                ty,
                dim,
                nodes,
                expr_name,
            },
        );
        self.memo.insert((canon, ty, dim), id);
        self.total_enodes += 1;
        Some(id)
    }

    /// Merge two e-classes after verifying exact `(Ty, Dim)` equality (`PO-SPARK-01`).
    pub fn union_checked(
        &mut self,
        a: EClassId,
        b: EClassId,
        rule_name: &'static str,
        tier: SaturationTier,
        from_summary: String,
        to_summary: String,
    ) -> Result<bool, EGraphError> {
        let ra = self.uf.find(a);
        let rb = self.uf.find(b);
        if ra == rb {
            return Ok(false);
        }
        let (lhs_ty, lhs_dim) = {
            let ca = &self.classes[&ra];
            (ca.ty, ca.dim)
        };
        let (rhs_ty, rhs_dim) = {
            let cb = &self.classes[&rb];
            (cb.ty, cb.dim)
        };
        if lhs_ty != rhs_ty || lhs_dim != rhs_dim {
            return Err(EGraphError::DimensionOrTypeMismatch {
                rule: rule_name,
                lhs_ty,
                lhs_dim,
                rhs_ty,
                rhs_dim,
            });
        }
        let (keep, drop) = self.uf.union(ra, rb);
        if let Some(dropped) = self.classes.remove(&drop)
            && let Some(kept) = self.classes.get_mut(&keep)
        {
            for n in dropped.nodes {
                kept.nodes.insert(n);
            }
        }
        let step_index = self.witness_steps.len();
        self.witness_steps.push(RewriteWitnessStep {
            step_index,
            rule_name,
            tier,
            eclass_id: keep.0,
            ty: lhs_ty,
            dim: lhs_dim,
            from_summary,
            to_summary,
        });
        Ok(true)
    }

    /// Restore hash-consing and congruence invariants deterministically until fixed point.
    fn rebuild(&mut self) -> Result<(), EGraphError> {
        loop {
            let mut new_memo: BTreeMap<(ENode, Ty, Dim), EClassId> = BTreeMap::new();
            let mut merges: Vec<(EClassId, EClassId, String, String)> = Vec::new();
            let class_ids: Vec<EClassId> = self.classes.keys().copied().collect();

            for cid in class_ids {
                let root = self.uf.find(cid);
                let Some(mut cls) = self.classes.remove(&cid) else {
                    continue;
                };
                let mut rebuilt_nodes = BTreeSet::new();
                for n in cls.nodes {
                    let cn = n.canonicalize(&mut self.uf);
                    if let Some(&other) = new_memo.get(&(cn, cls.ty, cls.dim)) {
                        let r_other = self.uf.find(other);
                        if r_other != root {
                            merges.push((r_other, root, cn.summary(), cn.summary()));
                        }
                    } else {
                        new_memo.insert((cn, cls.ty, cls.dim), root);
                    }
                    rebuilt_nodes.insert(cn);
                }
                cls.nodes = rebuilt_nodes;
                match self.classes.get_mut(&root) {
                    Some(existing) => {
                        existing.nodes.extend(cls.nodes);
                    }
                    None => {
                        self.classes.insert(root, cls);
                    }
                }
            }

            self.memo = new_memo;
            self.total_enodes = self.classes.values().map(|c| c.nodes.len()).sum();

            if merges.is_empty() {
                break;
            }
            let mut changed = false;
            for (x, y, from_s, to_s) in merges {
                if self.union_checked(
                    x,
                    y,
                    "congruence",
                    SaturationTier::D0BitExact,
                    from_s,
                    to_s,
                )? {
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        Ok(())
    }

    fn class_const(&self, id: EClassId) -> Option<(u64, Ty, Dim)> {
        let root = self.uf.find_const(id);
        let cls = self.classes.get(&root)?;
        for &n in &cls.nodes {
            if let ENode::Const { bits, ty, dim } = n {
                return Some((bits, ty, dim));
            }
        }
        None
    }

    fn is_exact_one(&self, id: EClassId) -> bool {
        match self.class_const(id) {
            Some((bits, Ty::F32, dim)) => {
                dim == Dim::DIMENSIONLESS && bits == u64::from(1.0_f32.to_bits())
            }
            Some((bits, Ty::F64, dim)) => dim == Dim::DIMENSIONLESS && bits == 1.0_f64.to_bits(),
            _ => false,
        }
    }

    fn is_exact_neg_one(&self, id: EClassId) -> bool {
        match self.class_const(id) {
            Some((bits, Ty::F32, dim)) => {
                dim == Dim::DIMENSIONLESS && bits == u64::from((-1.0_f32).to_bits())
            }
            Some((bits, Ty::F64, dim)) => dim == Dim::DIMENSIONLESS && bits == (-1.0_f64).to_bits(),
            _ => false,
        }
    }

    fn is_zero_const(&self, id: EClassId) -> bool {
        match self.class_const(id) {
            Some((bits, Ty::F32, _)) => f32::from_bits(bits as u32) == 0.0,
            Some((bits, Ty::F64, _)) => f64::from_bits(bits) == 0.0,
            _ => false,
        }
    }

    fn exact_pow2_reciprocal(&self, id: EClassId) -> Option<(u64, Ty, Dim)> {
        let (bits, ty, dim) = self.class_const(id)?;
        let inv_dim = Dim::DIMENSIONLESS.sub(dim)?;
        match ty {
            Ty::F32 => {
                let v = f32::from_bits(bits as u32);
                if v.is_normal() && v.abs() != 1.0 && (bits as u32 & 0x007f_ffff) == 0 {
                    let inv = 1.0_f32 / v;
                    if inv.is_normal() && (inv.to_bits() & 0x007f_ffff) == 0 {
                        return Some((u64::from(inv.to_bits()), Ty::F32, inv_dim));
                    }
                }
                None
            }
            Ty::F64 => {
                let v = f64::from_bits(bits);
                if v.is_normal() && v.abs() != 1.0 && (bits & 0x000f_ffff_ffff_ffff) == 0 {
                    let inv = 1.0_f64 / v;
                    if inv.is_normal() && (inv.to_bits() & 0x000f_ffff_ffff_ffff) == 0 {
                        return Some((inv.to_bits(), Ty::F64, inv_dim));
                    }
                }
                None
            }
            Ty::Bool => None,
        }
    }

    /// Returns true if every non-NaN or NaN value produced by `id` is guaranteed to never
    /// carry a negative-NaN bit pattern (so `ieee_min_f32(x, x) == x` is strictly bit-exact).
    fn has_canonical_nan_output(&self, id: EClassId) -> bool {
        let root = self.uf.find_const(id);
        let Some(cls) = self.classes.get(&root) else {
            return false;
        };
        cls.nodes.iter().any(|&n| match n {
            ENode::Abs(_) | ENode::Min(..) | ENode::Max(..) => true,
            ENode::Const {
                bits, ty: Ty::F32, ..
            } => {
                let v = f32::from_bits(bits as u32);
                !v.is_nan() || bits == u64::from(0x7fc0_0000_u32)
            }
            ENode::Const {
                bits, ty: Ty::F64, ..
            } => {
                let v = f64::from_bits(bits);
                !v.is_nan() || bits == 0x7ff8_0000_0000_0000_u64
            }
            _ => false,
        })
    }

    /// Run one deterministic saturation iteration for the selected tier.
    fn run_iteration(&mut self, tier: SaturationTier) -> Result<bool, EGraphError> {
        enum PendingAction {
            UnionExisting {
                target: EClassId,
                existing: EClassId,
                rule: &'static str,
                tier: SaturationTier,
                from: String,
                to: String,
            },
            AddAndUnion {
                target: EClassId,
                node: ENode,
                ty: Ty,
                dim: Dim,
                rule: &'static str,
                tier: SaturationTier,
                from: String,
            },
            /// Factor `op(Mul(a, b), Mul(a, c)) -> Mul(a, op(b, c))` (creates inner op then outer mul).
            FactorDistributive {
                target: EClassId,
                common: EClassId,
                b: EClassId,
                c: EClassId,
                is_sub: bool,
                ty: Ty,
                target_dim: Dim,
                inner_dim: Dim,
                from: String,
            },
            /// Strength-reduce `Div(num, 2^k) -> Mul(num, 2^-k)` in D2.
            DivPow2Recip {
                target: EClassId,
                numerator: EClassId,
                inv_bits: u64,
                ty: Ty,
                target_dim: Dim,
                inv_dim: Dim,
                from: String,
            },
        }

        let mut actions: Vec<PendingAction> = Vec::new();
        let snapshot: Vec<(EClassId, Ty, Dim, Vec<ENode>)> = self
            .classes
            .iter()
            .map(|(&id, c)| (id, c.ty, c.dim, c.nodes.iter().copied().collect()))
            .collect();

        for &(cid, ty, dim, ref nodes) in &snapshot {
            for &node in nodes {
                // --- Tier D0: Strictly IEEE-754 bit-exact identities ---
                match node {
                    ENode::Neg(inner) => {
                        if let Some(ic) = self.classes.get(&inner) {
                            for &in_node in &ic.nodes {
                                // --x == x (bit-exact IEEE-754 sign-bit double flip)
                                if let ENode::Neg(x) = in_node {
                                    actions.push(PendingAction::UnionExisting {
                                        target: cid,
                                        existing: x,
                                        rule: "d0_double_neg",
                                        tier: SaturationTier::D0BitExact,
                                        from: node.summary(),
                                        to: format!("e{}", x.0),
                                    });
                                }
                                // D2 only: -(a - b) == b - a (not bit-exact when a == b == +0.0)
                                if tier == SaturationTier::D2AlgebraicCertified
                                    && let ENode::Sub(a, b) = in_node
                                {
                                    actions.push(PendingAction::AddAndUnion {
                                        target: cid,
                                        node: ENode::Sub(b, a),
                                        ty,
                                        dim,
                                        rule: "d2_neg_sub_flip",
                                        tier: SaturationTier::D2AlgebraicCertified,
                                        from: node.summary(),
                                    });
                                }
                            }
                        }
                        if let Some((bits, cty, cdim)) = self.class_const(inner)
                            && let Some(folded) = fold_unary_const(node, bits, cty, cdim)
                        {
                            actions.push(PendingAction::AddAndUnion {
                                target: cid,
                                node: folded,
                                ty,
                                dim,
                                rule: "d0_const_fold_unary",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                            });
                        }
                    }
                    ENode::Abs(inner) => {
                        if let Some(ic) = self.classes.get(&inner) {
                            for &in_node in &ic.nodes {
                                // abs(abs(x)) == abs(x)
                                if let ENode::Abs(_) = in_node {
                                    actions.push(PendingAction::UnionExisting {
                                        target: cid,
                                        existing: inner,
                                        rule: "d0_abs_idempotent",
                                        tier: SaturationTier::D0BitExact,
                                        from: node.summary(),
                                        to: format!("e{}", inner.0),
                                    });
                                }
                                // abs(-x) == abs(x)
                                if let ENode::Neg(x) = in_node {
                                    actions.push(PendingAction::AddAndUnion {
                                        target: cid,
                                        node: ENode::Abs(x),
                                        ty,
                                        dim,
                                        rule: "d0_abs_neg",
                                        tier: SaturationTier::D0BitExact,
                                        from: node.summary(),
                                    });
                                }
                            }
                        }
                        if let Some((bits, cty, cdim)) = self.class_const(inner)
                            && let Some(folded) = fold_unary_const(node, bits, cty, cdim)
                        {
                            actions.push(PendingAction::AddAndUnion {
                                target: cid,
                                node: folded,
                                ty,
                                dim,
                                rule: "d0_const_fold_unary",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                            });
                        }
                    }
                    ENode::Sqrt(inner) => {
                        if let Some((bits, cty, cdim)) = self.class_const(inner)
                            && let Some(folded) = fold_unary_const(node, bits, cty, cdim)
                        {
                            actions.push(PendingAction::AddAndUnion {
                                target: cid,
                                node: folded,
                                ty,
                                dim,
                                rule: "d0_const_fold_unary",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                            });
                        }
                    }
                    ENode::Select(p, a, b) => {
                        if a == b {
                            actions.push(PendingAction::UnionExisting {
                                target: cid,
                                existing: a,
                                rule: "d0_select_same_arms",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                                to: format!("e{}", a.0),
                            });
                        }
                        if let Some((bits, Ty::Bool, _)) = self.class_const(p) {
                            let chosen = if bits != 0 { a } else { b };
                            actions.push(PendingAction::UnionExisting {
                                target: cid,
                                existing: chosen,
                                rule: "d0_select_const_pred",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                                to: format!("e{}", chosen.0),
                            });
                        }
                    }
                    ENode::Min(a, b) | ENode::Max(a, b) => {
                        if a == b {
                            if self.has_canonical_nan_output(a) {
                                actions.push(PendingAction::UnionExisting {
                                    target: cid,
                                    existing: a,
                                    rule: "d0_minmax_idempotent",
                                    tier: SaturationTier::D0BitExact,
                                    from: node.summary(),
                                    to: format!("e{}", a.0),
                                });
                            } else if tier == SaturationTier::D2AlgebraicCertified {
                                actions.push(PendingAction::UnionExisting {
                                    target: cid,
                                    existing: a,
                                    rule: "d2_minmax_idempotent",
                                    tier: SaturationTier::D2AlgebraicCertified,
                                    from: node.summary(),
                                    to: format!("e{}", a.0),
                                });
                            }
                        }
                        if let (Some((ba, ta, _)), Some((bb, tb, _))) =
                            (self.class_const(a), self.class_const(b))
                            && ta == tb
                            && let Some(folded) = fold_binary_const(node, ba, bb, ty, dim)
                        {
                            actions.push(PendingAction::AddAndUnion {
                                target: cid,
                                node: folded,
                                ty,
                                dim,
                                rule: "d0_const_fold_binary",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                            });
                        }
                    }
                    ENode::Sub(a, b) => {
                        if let (Some((ba, ta, _)), Some((bb, tb, _))) =
                            (self.class_const(a), self.class_const(b))
                            && ta == tb
                            && let Some(folded) = fold_binary_const(node, ba, bb, ty, dim)
                        {
                            actions.push(PendingAction::AddAndUnion {
                                target: cid,
                                node: folded,
                                ty,
                                dim,
                                rule: "d0_const_fold_binary",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                            });
                        }
                        if tier == SaturationTier::D2AlgebraicCertified {
                            // x - (-y) == x + y (exact on all non-NaN IEEE-754 values incl. ±0.0;
                            // gated to D2 because negating a qNaN flips its sign bit).
                            if let Some(bc) = self.classes.get(&b) {
                                for &bn in &bc.nodes {
                                    if let ENode::Neg(y) = bn {
                                        actions.push(PendingAction::AddAndUnion {
                                            target: cid,
                                            node: ENode::Add(a, y),
                                            ty,
                                            dim,
                                            rule: "d2_sub_neg_to_add",
                                            tier: SaturationTier::D2AlgebraicCertified,
                                            from: node.summary(),
                                        });
                                    }
                                }
                            }
                            if a == b {
                                actions.push(PendingAction::AddAndUnion {
                                    target: cid,
                                    node: ENode::Const { bits: 0, ty, dim },
                                    ty,
                                    dim,
                                    rule: "d2_sub_self_zero",
                                    tier: SaturationTier::D2AlgebraicCertified,
                                    from: node.summary(),
                                });
                            }
                            if self.is_zero_const(b) {
                                actions.push(PendingAction::UnionExisting {
                                    target: cid,
                                    existing: a,
                                    rule: "d2_sub_zero",
                                    tier: SaturationTier::D2AlgebraicCertified,
                                    from: node.summary(),
                                    to: format!("e{}", a.0),
                                });
                            }
                            if self.is_zero_const(a) {
                                actions.push(PendingAction::AddAndUnion {
                                    target: cid,
                                    node: ENode::Neg(b),
                                    ty,
                                    dim,
                                    rule: "d2_zero_sub_to_neg",
                                    tier: SaturationTier::D2AlgebraicCertified,
                                    from: node.summary(),
                                });
                            }
                            // Distributivity factoring: a*b - a*c -> a * (b - c)
                            for (common, lhs_other, rhs_other, inner_dim) in
                                self.find_common_mul_factors(a, b)
                            {
                                actions.push(PendingAction::FactorDistributive {
                                    target: cid,
                                    common,
                                    b: lhs_other,
                                    c: rhs_other,
                                    is_sub: true,
                                    ty,
                                    target_dim: dim,
                                    inner_dim,
                                    from: node.summary(),
                                });
                            }
                        }
                    }
                    ENode::Add(a, b) => {
                        if let (Some((ba, ta, _)), Some((bb, tb, _))) =
                            (self.class_const(a), self.class_const(b))
                            && ta == tb
                            && let Some(folded) = fold_binary_const(node, ba, bb, ty, dim)
                        {
                            actions.push(PendingAction::AddAndUnion {
                                target: cid,
                                node: folded,
                                ty,
                                dim,
                                rule: "d0_const_fold_binary",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                            });
                        }
                        if tier == SaturationTier::D2AlgebraicCertified {
                            // x + (-y) == x - y (gated to D2 due to qNaN sign-bit preservation).
                            if let Some(bc) = self.classes.get(&b) {
                                for &bn in &bc.nodes {
                                    if let ENode::Neg(y) = bn {
                                        actions.push(PendingAction::AddAndUnion {
                                            target: cid,
                                            node: ENode::Sub(a, y),
                                            ty,
                                            dim,
                                            rule: "d2_add_neg_to_sub",
                                            tier: SaturationTier::D2AlgebraicCertified,
                                            from: node.summary(),
                                        });
                                    }
                                }
                            }
                            if let Some(ac) = self.classes.get(&a) {
                                for &an in &ac.nodes {
                                    if let ENode::Neg(y) = an {
                                        actions.push(PendingAction::AddAndUnion {
                                            target: cid,
                                            node: ENode::Sub(b, y),
                                            ty,
                                            dim,
                                            rule: "d2_add_neg_to_sub",
                                            tier: SaturationTier::D2AlgebraicCertified,
                                            from: node.summary(),
                                        });
                                    }
                                }
                            }
                            if self.is_zero_const(a) {
                                actions.push(PendingAction::UnionExisting {
                                    target: cid,
                                    existing: b,
                                    rule: "d2_add_zero",
                                    tier: SaturationTier::D2AlgebraicCertified,
                                    from: node.summary(),
                                    to: format!("e{}", b.0),
                                });
                            }
                            if self.is_zero_const(b) {
                                actions.push(PendingAction::UnionExisting {
                                    target: cid,
                                    existing: a,
                                    rule: "d2_add_zero",
                                    tier: SaturationTier::D2AlgebraicCertified,
                                    from: node.summary(),
                                    to: format!("e{}", a.0),
                                });
                            }
                            // Distributivity factoring: a*b + a*c -> a * (b + c)
                            for (common, lhs_other, rhs_other, inner_dim) in
                                self.find_common_mul_factors(a, b)
                            {
                                actions.push(PendingAction::FactorDistributive {
                                    target: cid,
                                    common,
                                    b: lhs_other,
                                    c: rhs_other,
                                    is_sub: false,
                                    ty,
                                    target_dim: dim,
                                    inner_dim,
                                    from: node.summary(),
                                });
                            }
                        }
                    }
                    ENode::Mul(a, b) => {
                        // Exact x * 1.0 == x (dimensionless factor; preserves ±0, ±inf, ±qNaN bits).
                        if self.is_exact_one(a) {
                            actions.push(PendingAction::UnionExisting {
                                target: cid,
                                existing: b,
                                rule: "d0_mul_one",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                                to: format!("e{}", b.0),
                            });
                        } else if self.is_exact_one(b) {
                            actions.push(PendingAction::UnionExisting {
                                target: cid,
                                existing: a,
                                rule: "d0_mul_one",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                                to: format!("e{}", a.0),
                            });
                        }
                        if let (Some((ba, ta, _)), Some((bb, tb, _))) =
                            (self.class_const(a), self.class_const(b))
                            && ta == tb
                            && let Some(folded) = fold_binary_const(node, ba, bb, ty, dim)
                        {
                            actions.push(PendingAction::AddAndUnion {
                                target: cid,
                                node: folded,
                                ty,
                                dim,
                                rule: "d0_const_fold_binary",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                            });
                        }
                        // D2-only: x * -1.0 -> -x (flips qNaN sign bit) and x * 0.0 -> 0.0.
                        if tier == SaturationTier::D2AlgebraicCertified {
                            if self.is_exact_neg_one(a) {
                                actions.push(PendingAction::AddAndUnion {
                                    target: cid,
                                    node: ENode::Neg(b),
                                    ty,
                                    dim,
                                    rule: "d2_mul_neg_one",
                                    tier: SaturationTier::D2AlgebraicCertified,
                                    from: node.summary(),
                                });
                            } else if self.is_exact_neg_one(b) {
                                actions.push(PendingAction::AddAndUnion {
                                    target: cid,
                                    node: ENode::Neg(a),
                                    ty,
                                    dim,
                                    rule: "d2_mul_neg_one",
                                    tier: SaturationTier::D2AlgebraicCertified,
                                    from: node.summary(),
                                });
                            }
                            if self.is_zero_const(a) || self.is_zero_const(b) {
                                actions.push(PendingAction::AddAndUnion {
                                    target: cid,
                                    node: ENode::Const { bits: 0, ty, dim },
                                    ty,
                                    dim,
                                    rule: "d2_mul_zero",
                                    tier: SaturationTier::D2AlgebraicCertified,
                                    from: node.summary(),
                                });
                            }
                        }
                    }
                    ENode::Div(a, b) => {
                        if self.is_exact_one(b) {
                            actions.push(PendingAction::UnionExisting {
                                target: cid,
                                existing: a,
                                rule: "d0_div_one",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                                to: format!("e{}", a.0),
                            });
                        }
                        if let (Some((ba, ta, _)), Some((bb, tb, _))) =
                            (self.class_const(a), self.class_const(b))
                            && ta == tb
                            && let Some(folded) = fold_binary_const(node, ba, bb, ty, dim)
                        {
                            actions.push(PendingAction::AddAndUnion {
                                target: cid,
                                node: folded,
                                ty,
                                dim,
                                rule: "d0_const_fold_binary",
                                tier: SaturationTier::D0BitExact,
                                from: node.summary(),
                            });
                        }
                        if tier == SaturationTier::D2AlgebraicCertified {
                            if self.is_exact_neg_one(b) {
                                actions.push(PendingAction::AddAndUnion {
                                    target: cid,
                                    node: ENode::Neg(a),
                                    ty,
                                    dim,
                                    rule: "d2_div_neg_one",
                                    tier: SaturationTier::D2AlgebraicCertified,
                                    from: node.summary(),
                                });
                            }
                            // Exact power-of-two reciprocal strength reduction: x / 2^k -> x * 2^-k
                            if let Some((inv_bits, inv_ty, inv_dim)) = self.exact_pow2_reciprocal(b)
                            {
                                actions.push(PendingAction::DivPow2Recip {
                                    target: cid,
                                    numerator: a,
                                    inv_bits,
                                    ty: inv_ty,
                                    target_dim: dim,
                                    inv_dim,
                                    from: node.summary(),
                                });
                            }
                        }
                    }
                    ENode::Input { .. } | ENode::Const { .. } | ENode::Cmp(..) => {}
                }
            }
        }

        let mut changed = false;
        for action in actions {
            if self.budget_exhausted {
                break;
            }
            match action {
                PendingAction::UnionExisting {
                    target,
                    existing,
                    rule,
                    tier: rtier,
                    from,
                    to,
                } => {
                    if self.union_checked(target, existing, rule, rtier, from, to)? {
                        changed = true;
                    }
                }
                PendingAction::AddAndUnion {
                    target,
                    node,
                    ty,
                    dim,
                    rule,
                    tier: rtier,
                    from,
                } => {
                    let to_s = node.summary();
                    let Some(new_id) = self.add_node(node, ty, dim, rule.to_owned()) else {
                        break;
                    };
                    if self.union_checked(target, new_id, rule, rtier, from, to_s)? {
                        changed = true;
                    }
                }
                PendingAction::DivPow2Recip {
                    target,
                    numerator,
                    inv_bits,
                    ty,
                    target_dim,
                    inv_dim,
                    from,
                } => {
                    let Some(inv_id) = self.add_node(
                        ENode::Const {
                            bits: inv_bits,
                            ty,
                            dim: inv_dim,
                        },
                        ty,
                        inv_dim,
                        "d2_pow2_recip_const".to_owned(),
                    ) else {
                        break;
                    };
                    let mul_node = ENode::Mul(numerator, inv_id);
                    let to_s = mul_node.summary();
                    let Some(mul_id) =
                        self.add_node(mul_node, ty, target_dim, "d2_div_pow2_to_mul".to_owned())
                    else {
                        break;
                    };
                    if self.union_checked(
                        target,
                        mul_id,
                        "d2_div_pow2_to_mul",
                        SaturationTier::D2AlgebraicCertified,
                        from,
                        to_s,
                    )? {
                        changed = true;
                    }
                }
                PendingAction::FactorDistributive {
                    target,
                    common,
                    b,
                    c,
                    is_sub,
                    ty,
                    target_dim,
                    inner_dim,
                    from,
                } => {
                    let inner_node = if is_sub {
                        ENode::Sub(b, c)
                    } else {
                        ENode::Add(b, c)
                    };
                    let Some(inner_id) =
                        self.add_node(inner_node, ty, inner_dim, "d2_factored_sum".to_owned())
                    else {
                        break;
                    };
                    let outer_node = ENode::Mul(common, inner_id);
                    let to_s = outer_node.summary();
                    let Some(outer_id) =
                        self.add_node(outer_node, ty, target_dim, "d2_factored_mul".to_owned())
                    else {
                        break;
                    };
                    let rule = if is_sub {
                        "d2_factor_mul_sub"
                    } else {
                        "d2_factor_mul_add"
                    };
                    if self.union_checked(
                        target,
                        outer_id,
                        rule,
                        SaturationTier::D2AlgebraicCertified,
                        from,
                        to_s,
                    )? {
                        changed = true;
                    }
                }
            }
        }

        if changed {
            self.rebuild()?;
        }
        Ok(changed)
    }

    fn find_common_mul_factors(
        &self,
        lhs: EClassId,
        rhs: EClassId,
    ) -> Vec<(EClassId, EClassId, EClassId, Dim)> {
        let mut out = Vec::new();
        let (Some(lc), Some(rc)) = (self.classes.get(&lhs), self.classes.get(&rhs)) else {
            return out;
        };
        let mut seen = BTreeSet::new();
        for &ln in &lc.nodes {
            let ENode::Mul(la, lb) = ln else {
                continue;
            };
            for &rn in &rc.nodes {
                let ENode::Mul(ra, rb) = rn else {
                    continue;
                };
                for (common, b, c) in [
                    (
                        la,
                        lb,
                        if ra == la {
                            rb
                        } else if rb == la {
                            ra
                        } else {
                            EClassId(usize::MAX)
                        },
                    ),
                    (
                        lb,
                        la,
                        if ra == lb {
                            rb
                        } else if rb == lb {
                            ra
                        } else {
                            EClassId(usize::MAX)
                        },
                    ),
                ] {
                    if c.0 == usize::MAX {
                        continue;
                    }
                    let (Some(bc), Some(cc)) = (self.classes.get(&b), self.classes.get(&c)) else {
                        continue;
                    };
                    if bc.ty == cc.ty && bc.dim == cc.dim && seen.insert((common, b, c)) {
                        out.push((common, b, c, bc.dim));
                    }
                }
            }
        }
        out
    }

    /// Compute minimum weighted op cost per e-class via deterministic Bellman-Ford relaxation.
    ///
    /// Tracks `(cost, height, node)` so lexicographic comparison strictly descends on `(cost, height)`
    /// along every selected child edge, preventing cycles even when tree cost saturates at `u64::MAX`.
    fn compute_best_nodes(&self) -> BTreeMap<EClassId, (u64, usize, ENode)> {
        let mut best: BTreeMap<EClassId, (u64, usize, ENode)> = BTreeMap::new();
        let max_height = self.classes.len();
        let max_passes = self.classes.len().saturating_add(1);
        for _ in 0..max_passes {
            let mut updated = false;
            for (&cid, cls) in &self.classes {
                for &node in &cls.nodes {
                    let mut cost = node.op_cost();
                    let mut max_child_height = 0usize;
                    let mut has_child = false;
                    let mut valid = true;
                    for ch in node.children().into_iter().flatten() {
                        has_child = true;
                        let r = self.uf.find_const(ch);
                        if r == cid {
                            valid = false;
                            break;
                        }
                        if let Some(&(cc, ch_h, _)) = best.get(&r) {
                            cost = cost.saturating_add(cc);
                            max_child_height = max_child_height.max(ch_h);
                        } else {
                            valid = false;
                            break;
                        }
                    }
                    if !valid {
                        continue;
                    }
                    let height = if has_child {
                        max_child_height.saturating_add(1)
                    } else {
                        0
                    };
                    if height >= max_height {
                        continue;
                    }
                    let replace = match best.get(&cid) {
                        None => true,
                        Some(&(prev_cost, prev_height, prev_node)) => {
                            (cost, height, node) < (prev_cost, prev_height, prev_node)
                        }
                    };
                    if replace {
                        best.insert(cid, (cost, height, node));
                        updated = true;
                    }
                }
            }
            if !updated {
                break;
            }
        }
        best
    }
}

fn fold_unary_const(op: ENode, bits: u64, ty: Ty, dim: Dim) -> Option<ENode> {
    match (op, ty) {
        (ENode::Neg(_), Ty::F32) => {
            let v = -f32::from_bits(bits as u32);
            Some(ENode::Const {
                bits: u64::from(v.to_bits()),
                ty,
                dim,
            })
        }
        (ENode::Neg(_), Ty::F64) => {
            let v = -f64::from_bits(bits);
            Some(ENode::Const {
                bits: v.to_bits(),
                ty,
                dim,
            })
        }
        (ENode::Abs(_), Ty::F32) => {
            let x = f32::from_bits(bits as u32);
            let v = if x.is_nan() {
                f32::from_bits(0x7fc0_0000)
            } else {
                x.abs()
            };
            Some(ENode::Const {
                bits: u64::from(v.to_bits()),
                ty,
                dim,
            })
        }
        (ENode::Abs(_), Ty::F64) => {
            let x = f64::from_bits(bits);
            let v = if x.is_nan() {
                f64::from_bits(0x7ff8_0000_0000_0000)
            } else {
                x.abs()
            };
            Some(ENode::Const {
                bits: v.to_bits(),
                ty,
                dim,
            })
        }
        (ENode::Sqrt(_), Ty::F32) => {
            let x = f32::from_bits(bits as u32);
            if x.is_finite() && x >= 0.0 {
                let v = x.sqrt();
                let out_dim = dim.halve_even()?;
                Some(ENode::Const {
                    bits: u64::from(v.to_bits()),
                    ty,
                    dim: out_dim,
                })
            } else {
                None
            }
        }
        (ENode::Sqrt(_), Ty::F64) => {
            let x = f64::from_bits(bits);
            if x.is_finite() && x >= 0.0 {
                let v = x.sqrt();
                let out_dim = dim.halve_even()?;
                Some(ENode::Const {
                    bits: v.to_bits(),
                    ty,
                    dim: out_dim,
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

fn fold_binary_const(op: ENode, ba: u64, bb: u64, ty: Ty, dim: Dim) -> Option<ENode> {
    match ty {
        Ty::F32 => {
            let a = f32::from_bits(ba as u32);
            let b = f32::from_bits(bb as u32);
            let res = match op {
                ENode::Add(..) => a + b,
                ENode::Sub(..) => a - b,
                ENode::Mul(..) => a * b,
                ENode::Div(..) => a / b,
                ENode::Min(..) => ieee_min_f32(a, b),
                ENode::Max(..) => ieee_max_f32(a, b),
                _ => return None,
            };
            if res.is_finite() {
                Some(ENode::Const {
                    bits: u64::from(res.to_bits()),
                    ty,
                    dim,
                })
            } else {
                None
            }
        }
        Ty::F64 => {
            let a = f64::from_bits(ba);
            let b = f64::from_bits(bb);
            let res = match op {
                ENode::Add(..) => a + b,
                ENode::Sub(..) => a - b,
                ENode::Mul(..) => a * b,
                ENode::Div(..) => a / b,
                ENode::Min(..) => {
                    if a.is_nan() || b.is_nan() {
                        f64::from_bits(0x7ff8_0000_0000_0000)
                    } else if a < b || (a == 0.0 && b == 0.0 && a.is_sign_negative()) {
                        a
                    } else {
                        b
                    }
                }
                ENode::Max(..) => {
                    if a.is_nan() || b.is_nan() {
                        f64::from_bits(0x7ff8_0000_0000_0000)
                    } else if a > b || (a == 0.0 && b == 0.0 && a.is_sign_positive()) {
                        a
                    } else {
                        b
                    }
                }
                _ => return None,
            };
            if res.is_finite() {
                Some(ENode::Const {
                    bits: res.to_bits(),
                    ty,
                    dim,
                })
            } else {
                None
            }
        }
        Ty::Bool => None,
    }
}

/// Compute total weighted op cost of a straight-line [`Program`].
#[must_use]
pub fn program_weighted_cost(prog: &Program) -> u64 {
    prog.nodes
        .iter()
        .map(|n| match n.op {
            Op::Input { .. } => 0,
            Op::Const { .. } => 1,
            Op::Neg(_) | Op::Abs(_) => 2,
            Op::Add(..)
            | Op::Sub(..)
            | Op::Min(..)
            | Op::Max(..)
            | Op::Cmp(..)
            | Op::Select(..) => 3,
            Op::Mul(..) => 4,
            Op::Div(..) | Op::Sqrt(_) => 16,
        })
        .sum()
}

/// Compute peak simultaneous live SSA values across a straight-line [`Program`] (register pressure).
#[must_use]
pub fn program_peak_live_values(prog: &Program) -> usize {
    let n = prog.nodes.len();
    if n == 0 {
        return 0;
    }
    let mut last_use = vec![0usize; n];
    for (idx, node) in prog.nodes.iter().enumerate() {
        last_use[idx] = idx;
        let mark = |dep: NodeId, lu: &mut [usize]| {
            if dep < lu.len() && idx > lu[dep] {
                lu[dep] = idx;
            }
        };
        match node.op {
            Op::Input { .. } | Op::Const { .. } => {}
            Op::Sqrt(a) | Op::Neg(a) | Op::Abs(a) => mark(a, &mut last_use),
            Op::Add(a, b)
            | Op::Sub(a, b)
            | Op::Mul(a, b)
            | Op::Div(a, b)
            | Op::Min(a, b)
            | Op::Max(a, b)
            | Op::Cmp(_, a, b) => {
                mark(a, &mut last_use);
                mark(b, &mut last_use);
            }
            Op::Select(p, a, b) => {
                mark(p, &mut last_use);
                mark(a, &mut last_use);
                mark(b, &mut last_use);
            }
        }
    }
    for &(_, out_id) in &prog.outputs {
        if out_id < n {
            last_use[out_id] = n;
        }
    }
    let mut peak = 0usize;
    let mut live: BTreeSet<usize> = BTreeSet::new();
    for step in 0..n {
        live.insert(step);
        if live.len() > peak {
            peak = live.len();
        }
        live.retain(|&id| last_use[id] > step);
    }
    peak
}

/// Optimize a typechecked `frob.kir/1` [`Program`] via dimension-typed, budgeted e-graph
/// equality saturation, returning the optimized program and a canonical proof-carrying
/// [`RewriteProofWitness`].
///
/// Safe fallback: if saturation exhausts `budget` and cannot improve cost, or if extraction
/// would fail typecheck/CSE limits, returns the original `program` intact with
/// `witness.fell_back_to_input == true`.
pub fn saturate_program(
    program: &Program,
    tier: SaturationTier,
    budget: EGraphBudget,
) -> Result<SaturationResult, EGraphError> {
    program
        .typecheck()
        .map_err(|r| EGraphError::InvalidInputProgram(r.message))?;
    let input_hash = program
        .content_hash()
        .map_err(|e| EGraphError::InvalidInputProgram(e.to_string()))?;
    let cost_before = program_weighted_cost(program);
    let peak_before = program_peak_live_values(program);
    let nodes_before = program.nodes.len();

    let mut eg = KirEGraph::new(budget)?;
    let mut node_to_eclass: Vec<EClassId> = Vec::with_capacity(program.nodes.len());

    // Ingest every SSA node in topological order.
    let mut ingest_exhausted = false;
    for node in &program.nodes {
        let enode = match node.op {
            Op::Input { port } => ENode::Input { port },
            Op::Const { bits, ty, dim } => ENode::Const { bits, ty, dim },
            Op::Add(a, b) => ENode::Add(node_to_eclass[a], node_to_eclass[b]),
            Op::Sub(a, b) => ENode::Sub(node_to_eclass[a], node_to_eclass[b]),
            Op::Mul(a, b) => ENode::Mul(node_to_eclass[a], node_to_eclass[b]),
            Op::Div(a, b) => ENode::Div(node_to_eclass[a], node_to_eclass[b]),
            Op::Sqrt(a) => ENode::Sqrt(node_to_eclass[a]),
            Op::Neg(a) => ENode::Neg(node_to_eclass[a]),
            Op::Abs(a) => ENode::Abs(node_to_eclass[a]),
            Op::Min(a, b) => ENode::Min(node_to_eclass[a], node_to_eclass[b]),
            Op::Max(a, b) => ENode::Max(node_to_eclass[a], node_to_eclass[b]),
            Op::Cmp(op, a, b) => ENode::Cmp(op, node_to_eclass[a], node_to_eclass[b]),
            Op::Select(p, a, b) => {
                ENode::Select(node_to_eclass[p], node_to_eclass[a], node_to_eclass[b])
            }
        };
        let Some(cid) = eg.add_node(enode, node.ty, node.dim, node.expr_name.clone()) else {
            ingest_exhausted = true;
            break;
        };
        node_to_eclass.push(cid);
    }

    if ingest_exhausted {
        return Ok(SaturationResult {
            program: program.clone(),
            witness: RewriteProofWitness {
                program_name: program.name.clone(),
                tier,
                input_hash,
                output_hash: input_hash,
                iterations_run: 0,
                budget_exhausted: true,
                fell_back_to_input: true,
                nodes_before,
                nodes_after: nodes_before,
                weighted_cost_before: cost_before,
                weighted_cost_after: cost_before,
                peak_live_before: peak_before,
                peak_live_after: peak_before,
                steps: Vec::new(),
            },
        });
    }

    let mut iterations_run = 0usize;
    for _ in 0..budget.max_iters {
        if eg.budget_exhausted() {
            break;
        }
        iterations_run += 1;
        if !eg.run_iteration(tier)? {
            break;
        }
    }

    let best = eg.compute_best_nodes();
    let extracted_opt = extract_program(program, &mut eg, &node_to_eclass, &best, tier);

    if let Some(candidate) = extracted_opt {
        let cost_after = program_weighted_cost(&candidate);
        let peak_after = program_peak_live_values(&candidate);
        let improves_or_equal = cost_after < cost_before
            || (cost_after == cost_before && candidate.nodes.len() < nodes_before)
            || (cost_after == cost_before
                && candidate.nodes.len() == nodes_before
                && peak_after < peak_before);
        if improves_or_equal && candidate.typecheck().is_ok() {
            let output_hash = candidate
                .content_hash()
                .map_err(|e| EGraphError::InvalidInputProgram(e.to_string()))?;
            let nodes_after = candidate.nodes.len();
            return Ok(SaturationResult {
                program: candidate,
                witness: RewriteProofWitness {
                    program_name: program.name.clone(),
                    tier,
                    input_hash,
                    output_hash,
                    iterations_run,
                    budget_exhausted: eg.budget_exhausted(),
                    fell_back_to_input: false,
                    nodes_before,
                    nodes_after,
                    weighted_cost_before: cost_before,
                    weighted_cost_after: cost_after,
                    peak_live_before: peak_before,
                    peak_live_after: peak_after,
                    steps: eg.witness_steps,
                },
            });
        }
    }

    // Safe fallback to original CSE-only Program.
    Ok(SaturationResult {
        program: program.clone(),
        witness: RewriteProofWitness {
            program_name: program.name.clone(),
            tier,
            input_hash,
            output_hash: input_hash,
            iterations_run,
            budget_exhausted: eg.budget_exhausted(),
            fell_back_to_input: true,
            nodes_before,
            nodes_after: nodes_before,
            weighted_cost_before: cost_before,
            weighted_cost_after: cost_before,
            peak_live_before: peak_before,
            peak_live_after: peak_before,
            steps: eg.witness_steps,
        },
    })
}

fn extract_program(
    orig: &Program,
    eg: &mut KirEGraph,
    node_to_eclass: &[EClassId],
    best: &BTreeMap<EClassId, (u64, usize, ENode)>,
    tier: SaturationTier,
) -> Option<Program> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut emitted: BTreeMap<EClassId, NodeId> = BTreeMap::new();
    let mut cse: BTreeMap<(Op, Ty, Dim), NodeId> = BTreeMap::new();

    // Always preserve original input ports verbatim (same port ordering and count).
    let mut visiting: BTreeSet<EClassId> = BTreeSet::new();

    #[allow(clippy::too_many_arguments)]
    fn emit_class(
        cid: EClassId,
        eg: &KirEGraph,
        best: &BTreeMap<EClassId, (u64, usize, ENode)>,
        emitted: &mut BTreeMap<EClassId, NodeId>,
        visiting: &mut BTreeSet<EClassId>,
        nodes: &mut Vec<Node>,
        cse: &mut BTreeMap<(Op, Ty, Dim), NodeId>,
    ) -> Option<NodeId> {
        let root = eg.uf.find_const(cid);
        if let Some(&nid) = emitted.get(&root) {
            return Some(nid);
        }
        if !visiting.insert(root) {
            return None; // cycle guard
        }
        let &(_, _, enode) = best.get(&root)?;
        let cls = eg.classes.get(&root)?;
        let op = match enode {
            ENode::Input { port } => Op::Input { port },
            ENode::Const { bits, ty, dim } => Op::Const { bits, ty, dim },
            ENode::Add(a, b) => {
                let na = emit_class(a, eg, best, emitted, visiting, nodes, cse)?;
                let nb = emit_class(b, eg, best, emitted, visiting, nodes, cse)?;
                let (x, y) = if na <= nb { (na, nb) } else { (nb, na) };
                Op::Add(x, y)
            }
            ENode::Sub(a, b) => {
                let na = emit_class(a, eg, best, emitted, visiting, nodes, cse)?;
                let nb = emit_class(b, eg, best, emitted, visiting, nodes, cse)?;
                Op::Sub(na, nb)
            }
            ENode::Mul(a, b) => {
                let na = emit_class(a, eg, best, emitted, visiting, nodes, cse)?;
                let nb = emit_class(b, eg, best, emitted, visiting, nodes, cse)?;
                let (x, y) = if na <= nb { (na, nb) } else { (nb, na) };
                Op::Mul(x, y)
            }
            ENode::Div(a, b) => {
                let na = emit_class(a, eg, best, emitted, visiting, nodes, cse)?;
                let nb = emit_class(b, eg, best, emitted, visiting, nodes, cse)?;
                Op::Div(na, nb)
            }
            ENode::Sqrt(a) => {
                let na = emit_class(a, eg, best, emitted, visiting, nodes, cse)?;
                Op::Sqrt(na)
            }
            ENode::Neg(a) => {
                let na = emit_class(a, eg, best, emitted, visiting, nodes, cse)?;
                Op::Neg(na)
            }
            ENode::Abs(a) => {
                let na = emit_class(a, eg, best, emitted, visiting, nodes, cse)?;
                Op::Abs(na)
            }
            ENode::Min(a, b) => {
                let na = emit_class(a, eg, best, emitted, visiting, nodes, cse)?;
                let nb = emit_class(b, eg, best, emitted, visiting, nodes, cse)?;
                let (x, y) = if na <= nb { (na, nb) } else { (nb, na) };
                Op::Min(x, y)
            }
            ENode::Max(a, b) => {
                let na = emit_class(a, eg, best, emitted, visiting, nodes, cse)?;
                let nb = emit_class(b, eg, best, emitted, visiting, nodes, cse)?;
                let (x, y) = if na <= nb { (na, nb) } else { (nb, na) };
                Op::Max(x, y)
            }
            ENode::Cmp(cop, a, b) => {
                let na = emit_class(a, eg, best, emitted, visiting, nodes, cse)?;
                let nb = emit_class(b, eg, best, emitted, visiting, nodes, cse)?;
                Op::Cmp(cop, na, nb)
            }
            ENode::Select(p, a, b) => {
                let np = emit_class(p, eg, best, emitted, visiting, nodes, cse)?;
                let na = emit_class(a, eg, best, emitted, visiting, nodes, cse)?;
                let nb = emit_class(b, eg, best, emitted, visiting, nodes, cse)?;
                Op::Select(np, na, nb)
            }
        };
        visiting.remove(&root);

        if let Some(&existing) = cse.get(&(op, cls.ty, cls.dim)) {
            emitted.insert(root, existing);
            return Some(existing);
        }
        if nodes.len() >= DEFAULT_CSE_LIMIT {
            return None;
        }
        let nid = nodes.len();
        nodes.push(Node {
            op,
            ty: cls.ty,
            dim: cls.dim,
            expr_name: cls.expr_name.clone(),
        });
        cse.insert((op, cls.ty, cls.dim), nid);
        emitted.insert(root, nid);
        Some(nid)
    }

    let mut outputs = Vec::with_capacity(orig.outputs.len());
    for (port, old_nid) in &orig.outputs {
        let root = eg.uf.find(node_to_eclass[*old_nid]);
        let new_nid = emit_class(
            root,
            eg,
            best,
            &mut emitted,
            &mut visiting,
            &mut nodes,
            &mut cse,
        )?;
        outputs.push((port.clone(), new_nid));
    }

    let op_counts = OpCounts::from_nodes(&nodes);
    let determinism = match tier {
        SaturationTier::D0BitExact => orig.meta.determinism,
        SaturationTier::D2AlgebraicCertified => orig.meta.determinism.meet(DetClass::D2PerBackend),
    };
    let candidate = Program {
        name: orig.name.clone(),
        inputs: orig.inputs.clone(),
        outputs,
        nodes,
        meta: ProgramMeta {
            math_mode: orig.meta.math_mode.clone(),
            op_counts,
            cpu_reference: orig.meta.cpu_reference.clone(),
            determinism,
        },
    };
    candidate.typecheck().ok()?;
    Some(candidate)
}

/// Convenience helper checking whether two `F32` programs agree bit-for-bit across `samples`.
pub fn verify_bit_exact_f32(a: &Program, b: &Program, samples: &[Vec<f32>]) -> Result<(), String> {
    for (idx, inp) in samples.iter().enumerate() {
        let oa = a.eval_f32(inp)?;
        let ob = b.eval_f32(inp)?;
        if oa.len() != ob.len() {
            return Err(format!("sample {idx}: output length mismatch"));
        }
        for (o_idx, (&va, &vb)) in oa.iter().zip(ob.iter()).enumerate() {
            if va.to_bits() != vb.to_bits() {
                return Err(format!(
                    "sample {idx} out {o_idx}: bit mismatch 0x{:08x} ({va}) != 0x{:08x} ({vb})",
                    va.to_bits(),
                    vb.to_bits()
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cay_step::k_cay_step_program;
    use crate::ir::ProgramBuilder;

    #[test]
    fn d0_bit_exact_simplifies_redundant_ops_with_exact_ieee754_parity() {
        let mut b = ProgramBuilder::new("redundant_d0", "ref_d0", DetClass::D0Exact);
        let x = b.input("x", Ty::F32, Dim::LENGTH).unwrap();
        let y = b.input("y", Ty::F32, Dim::LENGTH).unwrap();
        let p = b.input("p", Ty::Bool, Dim::DIMENSIONLESS).unwrap();
        let one = b.const_f32(1.0, Dim::DIMENSIONLESS).unwrap();

        let nx = b.neg(x, "neg_x").unwrap();
        let nnx = b.neg(nx, "neg_neg_x").unwrap();
        let m1 = b.mul(nnx, one, "mul_one").unwrap();
        let d1 = b.div(m1, one, "div_one").unwrap();
        let sum = b.add(d1, y, "x_plus_y").unwrap();
        let sel = b.select(p, sum, sum, "same_arm_select").unwrap();
        let abs1 = b.abs(sel, "abs1").unwrap();
        let abs2 = b.abs(abs1, "abs2").unwrap();
        let out_abs = b.min(abs2, abs2, "min_self").unwrap();
        // Also output raw d1 directly (no outer abs!) to verify ±qNaN sign preservation!
        b.output("out_abs", Ty::F32, Dim::LENGTH, out_abs);
        b.output("out_raw", Ty::F32, Dim::LENGTH, d1);
        let prog = b.build().unwrap();

        let sat = saturate_program(&prog, SaturationTier::D0BitExact, EGraphBudget::default())
            .expect("d0 saturation");
        assert!(!sat.witness.fell_back_to_input);
        assert!(
            sat.witness.weighted_cost_after < sat.witness.weighted_cost_before,
            "expected strict cost reduction: {} -> {}",
            sat.witness.weighted_cost_before,
            sat.witness.weighted_cost_after
        );
        assert!(sat.program.nodes.len() < prog.nodes.len());

        // Exhaustive IEEE-754 edge-case matrix: +0, -0, +inf, -inf, +qNaN, -qNaN, subnormals, normals.
        let edge_vals = [
            0.0_f32,
            -0.0_f32,
            1.0,
            -1.0,
            f32::from_bits(1),           // smallest positive subnormal
            f32::from_bits(0x8000_0001), // smallest negative subnormal
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::from_bits(0x7fc0_0000), // canonical +qNaN
            f32::from_bits(0xffc0_0000), // negative -qNaN
            3.25,
            -17.125,
        ];
        let mut samples = Vec::new();
        for &vx in &edge_vals {
            for &vy in &edge_vals {
                for &vp in &[0.0_f32, 1.0_f32] {
                    samples.push(vec![vx, vy, vp]);
                }
            }
        }
        verify_bit_exact_f32(&prog, &sat.program, &samples)
            .expect("D0 saturation must be 100% IEEE-754 bit-exact across all edge cases");

        // Witness serializes deterministically with all auth flags false.
        let w1 = sat.witness.to_canonical_json().unwrap();
        let w2 = sat.witness.to_canonical_json().unwrap();
        assert_eq!(w1.as_bytes(), w2.as_bytes());
        let txt = std::str::from_utf8(w1.as_bytes()).unwrap();
        assert!(txt.contains("\"execution_authorized\":false"));
        assert!(txt.contains("\"reality_scope\":\"no-claim\""));
        assert!(txt.contains("\"schema\":\"frob.kir.rewrite_witness/1\""));
    }

    #[test]
    fn k_normalize_d0_and_d2_saturation_preserve_semantics_and_reduce_cost() {
        // K-normalize: normalize a 3D length vector with redundant D0 wrappers + /2.0 scaling.
        let mut b = ProgramBuilder::new("K-normalize", "ref_k_normalize", DetClass::D0Exact);
        let vx = b.input("vx", Ty::F32, Dim::LENGTH).unwrap();
        let vy = b.input("vy", Ty::F32, Dim::LENGTH).unwrap();
        let vz = b.input("vz", Ty::F32, Dim::LENGTH).unwrap();
        let one = b.const_f32(1.0, Dim::DIMENSIONLESS).unwrap();
        let two = b.const_f32(2.0, Dim::DIMENSIONLESS).unwrap();

        let vx1 = b.mul(vx, one, "vx*1").unwrap();
        let xx = b.mul(vx1, vx1, "vx^2").unwrap();
        let yy = b.mul(vy, vy, "vy^2").unwrap();
        let zz = b.mul(vz, vz, "vz^2").unwrap();
        let s1 = b.add(xx, yy, "xx+yy").unwrap();
        let n2 = b.add(s1, zz, "norm2").unwrap();
        let norm = b.sqrt(n2, "norm").unwrap();
        let nx = b.div(vx1, norm, "nx").unwrap();
        let ny = b.div(vy, norm, "ny").unwrap();
        let nz = b.div(vz, norm, "nz").unwrap();
        let half_nx = b.div(nx, two, "nx/2").unwrap();
        b.output("half_nx", Ty::F32, Dim::DIMENSIONLESS, half_nx);
        b.output("ny", Ty::F32, Dim::DIMENSIONLESS, ny);
        b.output("nz", Ty::F32, Dim::DIMENSIONLESS, nz);
        let prog = b.build().unwrap();

        // D0 eliminates vx * 1.0 bit-exactly without touching /2.0.
        let d0 = saturate_program(&prog, SaturationTier::D0BitExact, EGraphBudget::default())
            .expect("K-normalize D0");
        assert!(d0.witness.weighted_cost_after < d0.witness.weighted_cost_before);
        assert_eq!(d0.program.meta.op_counts.div, 4);
        verify_bit_exact_f32(
            &prog,
            &d0.program,
            &[
                vec![3.0, 4.0, 0.0],
                vec![-0.0, 0.0, -1.0],
                vec![f32::from_bits(0x7fc0_0000), 1.0, 2.0],
            ],
        )
        .expect("K-normalize D0 bit-exact");

        // D2 additionally strength-reduces `nx / 2.0 -> nx * 0.5`.
        let d2 = saturate_program(
            &prog,
            SaturationTier::D2AlgebraicCertified,
            EGraphBudget::default(),
        )
        .expect("K-normalize D2");
        assert_eq!(d2.program.meta.op_counts.div, 3);
        assert!(d2.witness.weighted_cost_after < d0.witness.weighted_cost_after);
        let orig = prog.eval_f32(&[3.0, 4.0, 12.0]).unwrap();
        let opt = d2.program.eval_f32(&[3.0, 4.0, 12.0]).unwrap();
        for (a, c) in orig.iter().zip(opt.iter()) {
            assert!((a - c).abs() <= 1e-6);
        }
    }

    #[test]
    fn d0_negative_control_never_folds_mul_zero_or_add_zero() {
        let mut b = ProgramBuilder::new("neg_ctrl_zero", "ref_zero", DetClass::D0Exact);
        let x = b.input("x", Ty::F32, Dim::LENGTH).unwrap();
        let zero_dl = b.const_f32(0.0, Dim::DIMENSIONLESS).unwrap();
        let zero_len = b.const_f32(0.0, Dim::LENGTH).unwrap();
        let mul0 = b.mul(x, zero_dl, "x_mul_0").unwrap();
        let add0 = b.add(x, zero_len, "x_add_0").unwrap();
        b.output("mul0", Ty::F32, Dim::LENGTH, mul0);
        b.output("add0", Ty::F32, Dim::LENGTH, add0);
        let prog = b.build().unwrap();

        let sat = saturate_program(&prog, SaturationTier::D0BitExact, EGraphBudget::default())
            .expect("d0 saturation");
        // Verify (-1.0 * 0.0 == -0.0), (NaN * 0.0 == NaN), (inf * 0.0 == NaN), and (-0.0 + +0.0 == +0.0).
        let samples = vec![
            vec![-1.0_f32],
            vec![-0.0_f32],
            vec![f32::INFINITY],
            vec![f32::from_bits(0x7fc0_0000)],
        ];
        verify_bit_exact_f32(&prog, &sat.program, &samples)
            .expect("D0 must never apply unsafe x*0->0 or x+0->x");
        assert!(sat.program.meta.op_counts.mul >= 1);
    }

    #[test]
    fn d2_algebraic_factors_distributivity_and_strength_reduces_pow2_div_with_witness() {
        // Compute (a * b + a * c) / 4.0  ->  a * (b + c) * 0.25 (eliminates 1 mul AND 1 div!)
        let mut b = ProgramBuilder::new("factor_and_div", "ref_d2", DetClass::D2PerBackend);
        let a = b.input("a", Ty::F32, Dim::TIME).unwrap();
        let bv = b.input("b", Ty::F32, Dim::VELOCITY).unwrap();
        let cv = b.input("c", Ty::F32, Dim::VELOCITY).unwrap();
        let c4 = b.const_f32(4.0, Dim::DIMENSIONLESS).unwrap();
        let ab = b.mul(a, bv, "a*b").unwrap();
        let ac = b.mul(a, cv, "a*c").unwrap();
        let sum = b.add(ab, ac, "ab+ac").unwrap();
        let out = b.div(sum, c4, "div4").unwrap();
        b.output("out", Ty::F32, Dim::LENGTH, out);
        let prog = b.build().unwrap();

        let sat = saturate_program(
            &prog,
            SaturationTier::D2AlgebraicCertified,
            EGraphBudget::default(),
        )
        .expect("d2 saturation");
        assert!(!sat.witness.fell_back_to_input);
        assert_eq!(
            sat.program.meta.op_counts.div, 0,
            "div by 4.0 must strength-reduce to mul 0.25"
        );
        assert_eq!(
            sat.program.meta.op_counts.mul, 2,
            "a*b + a*c -> a*(b+c) + *0.25 uses 2 muls"
        );
        assert!(sat.witness.weighted_cost_after < sat.witness.weighted_cost_before);
        assert!(
            sat.witness
                .steps
                .iter()
                .any(|s| s.rule_name == "d2_factor_mul_add")
        );
        assert!(
            sat.witness
                .steps
                .iter()
                .any(|s| s.rule_name == "d2_div_pow2_to_mul")
        );
        // Verify numerical agreement on finite domain box.
        for &(va, vb, vc) in &[(0.5_f32, 2.0, 3.0), (1.25, -4.5, 6.25), (0.01, 10.0, -3.5)] {
            let orig = prog.eval_f32(&[va, vb, vc]).unwrap()[0];
            let opt = sat.program.eval_f32(&[va, vb, vc]).unwrap()[0];
            assert!((orig - opt).abs() <= 1e-6 * orig.abs().max(1.0));
        }
    }

    #[test]
    fn k_cay_step_d0_saturation_is_bit_exact_and_budget_exhaustion_falls_back_cleanly() {
        let cay = k_cay_step_program().expect("K-cay-step");
        let sat = saturate_program(&cay, SaturationTier::D0BitExact, EGraphBudget::default())
            .expect("K-cay-step D0 saturation");
        let sample = vec![
            0.96_f32, 0.12, -0.18, 0.17435596, // unit-ish q
            1.2, -0.5, 0.8, // p
            0.3, -0.4, 0.25, // omega
            1.5, -0.2, 0.1,  // v
            0.01, // h
        ];
        verify_bit_exact_f32(&cay, &sat.program, &[sample]).expect("K-cay-step bit-exact");

        // Tiny budget exhausts cleanly and falls back to the input CSE program without panic.
        let tiny = EGraphBudget {
            max_iters: 4,
            max_enodes: 4,
            max_eclasses: 4,
        };
        let fallback =
            saturate_program(&cay, SaturationTier::D0BitExact, tiny).expect("budget fallback");
        assert!(fallback.witness.budget_exhausted);
        assert!(fallback.witness.fell_back_to_input);
        assert_eq!(fallback.program, cay);
    }

    #[test]
    fn dimension_typed_union_refuses_incompatible_physical_dimensions() {
        let mut eg = KirEGraph::new(EGraphBudget::default()).unwrap();
        let len_id = eg
            .add_node(ENode::Input { port: 0 }, Ty::F32, Dim::LENGTH, "x".into())
            .unwrap();
        let time_id = eg
            .add_node(ENode::Input { port: 1 }, Ty::F32, Dim::TIME, "t".into())
            .unwrap();
        let err = eg
            .union_checked(
                len_id,
                time_id,
                "illegal_rule",
                SaturationTier::D0BitExact,
                "len".into(),
                "time".into(),
            )
            .unwrap_err();
        assert!(matches!(err, EGraphError::DimensionOrTypeMismatch { .. }));
    }

    #[test]
    fn saturating_tree_cost_dag_extracts_acyclically_without_cycle_fallback() {
        // 63-step doubling DAG saturates tree cost at u64::MAX while staying small (~68 SSA nodes).
        // Abs(v62) and Neg(Neg(Abs(v62))) land in the same e-class at u64::MAX; without height
        // tie-breaking, ENode::Neg < ENode::Abs created a 2-cycle and aborted extraction.
        let mut b = ProgramBuilder::new("sat_cost_dag", "ref_sat_cost", DetClass::D0Exact);
        let mut cur = b.input("x", Ty::F32, Dim::DIMENSIONLESS).unwrap();
        for i in 0..63 {
            cur = b.add(cur, cur, &format!("d{i}")).unwrap();
        }
        let abs_v = b.abs(cur, "abs_v").unwrap();
        let neg1 = b.neg(abs_v, "neg1").unwrap();
        let neg2 = b.neg(neg1, "neg2").unwrap();
        let one = b.const_f32(1.0, Dim::DIMENSIONLESS).unwrap();
        let out = b.mul(neg2, one, "out").unwrap();
        b.output("y", Ty::F32, Dim::DIMENSIONLESS, out);
        let prog = b.build().unwrap();

        let sat = saturate_program(&prog, SaturationTier::D0BitExact, EGraphBudget::default())
            .expect("saturation on saturated-cost DAG");
        assert!(
            !sat.witness.fell_back_to_input,
            "extraction must remain acyclic at u64::MAX cost and simplify Neg(Neg(Abs(..))) * 1.0"
        );
        assert!(sat.witness.weighted_cost_after < sat.witness.weighted_cost_before);
        assert_eq!(sat.program.meta.op_counts.unary, 1);
        assert_eq!(sat.program.meta.op_counts.mul, 0);
    }
}
