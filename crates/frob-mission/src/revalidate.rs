//! Incremental mission revalidation under design or world edits (`N25a-01`, `N25a-13`, `BD-292`).
//!
//! Alternatives establish **one** obligation. Distinct obligations on a cell are
//! all required. This module decides reuse only, never a fresh verdict.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use frob_core::id::Blake3;
pub use frob_core::proof::FieldPath as FieldRef;
use frob_core::proof::{CanonicalEncoder, CellRef, ImplicitDep, ProofRef, Support};

/// Policy controlling which cell proof obligations must be re-checked after an edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevalidationScope {
    TouchedObligationsOnly,
    FullQuery,
}

/// An antichain of sufficient read sets. No terms means false (no derivation).
/// A single empty term means true (a genuinely field-independent derivation).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Provenance(BTreeSet<BTreeSet<FieldRef>>);

impl Provenance {
    #[must_use]
    pub fn product(fields: impl IntoIterator<Item = FieldRef>) -> Self {
        Self(BTreeSet::from([fields.into_iter().collect()]))
    }

    /// Bind every implicit dependency to its identity in the diff, too.
    #[must_use]
    pub fn from_support(support: &Support, identity: impl FnMut(&ImplicitDep) -> FieldRef) -> Self {
        Self::product(
            support
                .fields()
                .iter()
                .cloned()
                .chain(support.implicit().iter().map(identity)),
        )
    }

    #[must_use]
    pub fn terms(&self) -> &BTreeSet<BTreeSet<FieldRef>> {
        &self.0
    }

    fn insert(&mut self, term: BTreeSet<FieldRef>) {
        if self.0.iter().any(|prior| prior.is_subset(&term)) {
            return;
        }
        self.0.retain(|prior| !term.is_subset(prior));
        self.0.insert(term);
    }

    #[must_use]
    pub fn or(mut self, other: Self) -> Self {
        for term in other.0 {
            self.insert(term);
        }
        self
    }

    #[must_use]
    pub fn and(&self, other: &Self) -> Self {
        let mut result = Self::default();
        for left in &self.0 {
            for right in &other.0 {
                result.insert(left.union(right).cloned().collect());
            }
        }
        result
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Amendment {
    pub from_id: Blake3,
    pub to_id: Blake3,
    pub changed_fields: BTreeSet<FieldRef>,
}

impl Amendment {
    /// Compare flattened canonical fields, including added/removed fields and version identities.
    #[must_use]
    pub fn between<V: Eq>(
        from_id: Blake3,
        to_id: Blake3,
        before: &BTreeMap<FieldRef, V>,
        after: &BTreeMap<FieldRef, V>,
    ) -> Self {
        let changed_fields = before
            .keys()
            .chain(after.keys())
            .filter(|key| before.get(*key) != after.get(*key))
            .cloned()
            .collect();
        Self {
            from_id,
            to_id,
            changed_fields,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevalidationGrade {
    Grade1Identity,
    Grade2Dependency,
    Grade4Rerun,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskRow {
    pub cell: CellRef,
    pub grade: RevalidationGrade,
    pub support: Arc<Provenance>,
    pub changed_in_support: BTreeSet<FieldRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevalidationMask {
    pub amendment: Amendment,
    pub rows: BTreeMap<ProofRef, MaskRow>,
    pub inherited: BTreeSet<CellRef>,
    pub invalidated: BTreeSet<CellRef>,
}

impl RevalidationMask {
    /// Check even the untouched rows against the original obligations, bypassing the field index.
    #[must_use]
    pub fn verifies(&self, prior: &RevalidationIndex, edit: &Amendment) -> bool {
        prior
            .revalidate(edit, RevalidationScope::FullQuery)
            .as_ref()
            == Ok(self)
    }

    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        fn fields(enc: &mut CanonicalEncoder, set: &BTreeSet<FieldRef>) {
            enc.usize(set.len());
            for field in set {
                field.encode_canonical(enc);
            }
        }
        let mut enc = CanonicalEncoder::new();
        enc.tag(b"mission_revalidation_mask_v1");
        enc.blake3(self.amendment.from_id);
        enc.blake3(self.amendment.to_id);
        fields(&mut enc, &self.amendment.changed_fields);
        enc.usize(self.rows.len());
        for (proof, row) in &self.rows {
            proof.encode_canonical(&mut enc);
            row.cell.encode_canonical(&mut enc);
            enc.i8(match row.grade {
                RevalidationGrade::Grade1Identity => 1,
                RevalidationGrade::Grade2Dependency => 2,
                RevalidationGrade::Grade4Rerun => 4,
            });
            enc.usize(row.support.0.len());
            for term in &row.support.0 {
                fields(&mut enc, term);
            }
            fields(&mut enc, &row.changed_in_support);
        }
        for cells in [&self.inherited, &self.invalidated] {
            enc.usize(cells.len());
            for cell in cells {
                cell.encode_canonical(&mut enc);
            }
        }
        enc.finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrongSource {
    pub expected: Blake3,
    pub supplied: Blake3,
}

/// Bound to one answer. The inverted map is derived, never supplied by the caller.
#[derive(Debug, Clone)]
pub struct RevalidationIndex {
    source: Blake3,
    obligations: BTreeMap<ProofRef, (CellRef, Arc<Provenance>)>,
    by_field: BTreeMap<FieldRef, BTreeSet<ProofRef>>,
}

impl RevalidationIndex {
    #[must_use]
    pub fn new(source: Blake3, obligations: BTreeMap<ProofRef, (CellRef, Provenance)>) -> Self {
        let mut by_field = BTreeMap::<_, BTreeSet<_>>::new();
        let obligations = obligations
            .into_iter()
            .map(|(proof, (cell, support))| {
                for field in support.0.iter().flatten() {
                    by_field
                        .entry(field.clone())
                        .or_default()
                        .insert(proof.clone());
                }
                (proof, (cell, Arc::new(support)))
            })
            .collect();
        Self {
            source,
            obligations,
            by_field,
        }
    }

    /// Return a complete mask for a proposed edit. Only indexed proofs need
    /// polynomial evaluation in the incremental case. Cold rows share their support.
    pub fn revalidate(
        &self,
        edit: &Amendment,
        scope: RevalidationScope,
    ) -> Result<RevalidationMask, WrongSource> {
        use RevalidationGrade::{Grade1Identity, Grade2Dependency, Grade4Rerun};
        if edit.from_id != self.source {
            return Err(WrongSource {
                expected: self.source,
                supplied: edit.from_id,
            });
        }
        let identity = edit.from_id == edit.to_id && edit.changed_fields.is_empty();
        let mut touched = BTreeSet::<&ProofRef>::new();
        if scope == RevalidationScope::TouchedObligationsOnly {
            for field in &edit.changed_fields {
                if let Some(proofs) = self.by_field.get(field) {
                    touched.extend(proofs);
                }
            }
        }
        let mut rows = BTreeMap::new();
        let mut inherited = BTreeSet::new();
        let mut invalidated = BTreeSet::new();
        for (proof, (cell, support)) in &self.obligations {
            let mut changed_in_support = BTreeSet::new();
            let survives = if scope == RevalidationScope::FullQuery || touched.contains(proof) {
                let mut intact = false;
                for term in &support.0 {
                    intact |= term.is_disjoint(&edit.changed_fields);
                    changed_in_support.extend(term.intersection(&edit.changed_fields).cloned());
                }
                intact
            } else {
                !support.0.is_empty()
            };
            let grade = if !survives {
                invalidated.insert(cell.clone());
                Grade4Rerun
            } else if identity {
                Grade1Identity
            } else {
                Grade2Dependency
            };
            inherited.insert(cell.clone());
            rows.insert(
                proof.clone(),
                MaskRow {
                    cell: cell.clone(),
                    grade,
                    support: Arc::clone(support),
                    changed_in_support,
                },
            );
        }
        inherited.retain(|cell| !invalidated.contains(cell));
        Ok(RevalidationMask {
            amendment: edit.clone(),
            rows,
            inherited,
            invalidated,
        })
    }

    /// Apply an edit. Discard *whole* struck terms, including alternatives of
    /// inherited cells. An exhausted proof stays withdrawn until re-solved.
    pub fn advance(
        &mut self,
        edit: &Amendment,
        scope: RevalidationScope,
    ) -> Result<RevalidationMask, WrongSource> {
        let mask = self.revalidate(edit, scope)?;
        for (proof, row) in &mask.rows {
            if row.changed_in_support.is_empty() {
                continue;
            }
            let (_, current) = self
                .obligations
                .get_mut(proof)
                .expect("mask covers own obligations");
            Arc::make_mut(current)
                .0
                .retain(|term| term.is_disjoint(&edit.changed_fields));
            let remaining: BTreeSet<_> = current.0.iter().flatten().collect();
            for field in row.support.0.iter().flatten() {
                if !remaining.contains(field)
                    && let Some(proofs) = self.by_field.get_mut(field)
                {
                    proofs.remove(proof);
                    if proofs.is_empty() {
                        self.by_field.remove(field);
                    }
                }
            }
        }
        self.source = edit.to_id;
        Ok(mask)
    }
}

/// Audit **one derivation**, before absorption. The callback re-derives its
/// canonical proof bytes after mutating just the supplied field. Checking the
/// union of alternative supports here would hide omissions in one alternative.
pub fn missing_dependencies(
    recorded: &BTreeSet<FieldRef>,
    fields: impl IntoIterator<Item = FieldRef>,
    baseline: &[u8],
    mut recompute: impl FnMut(&FieldRef) -> Vec<u8>,
) -> BTreeSet<FieldRef> {
    fields
        .into_iter()
        .filter(|field| !recorded.contains(field) && recompute(field) != baseline)
        .collect()
}

/// Local contract in a shared variable's exact integer ticks, or a discrete mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssumptionValue {
    Interval(i64, i64),
    Exact(String),
}

impl AssumptionValue {
    fn overlaps(&self, other: &Self, shift: i128) -> bool {
        match (self, other) {
            (Self::Interval(lo, hi), Self::Interval(left, right)) => {
                i128::from(*lo) + shift <= i128::from(*right)
                    && i128::from(*hi) + shift >= i128::from(*left)
            }
            (Self::Exact(a), Self::Exact(b)) => shift == 0 && a == b,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CechObstructionReport {
    Consistent,
    InvalidInterval {
        field: FieldRef,
        patch: CellRef,
    },
    Mismatch {
        field: FieldRef,
        patches: [CellRef; 2],
    },
    Holonomy {
        field: FieldRef,
        cycle: [CellRef; 4],
        defect: i128,
    },
}

impl CechObstructionReport {
    #[must_use]
    pub fn is_globally_consistent(&self) -> bool {
        matches!(self, Self::Consistent)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionError {
    MissingOverlap,
    ConflictingShift,
}

#[derive(Debug, Clone, Default)]
struct Interface {
    values: BTreeMap<CellRef, AssumptionValue>,
    shifts: BTreeMap<CellRef, BTreeMap<CellRef, i128>>,
}

impl Interface {
    fn shift(&self, from: &CellRef, to: &CellRef) -> i128 {
        self.shifts
            .get(from)
            .and_then(|edges| edges.get(to))
            .copied()
            .unwrap_or(0)
    }
}

/// Patches overlap wherever they declare the same field. Shared fields
/// default to the same coordinates (zero shift), including on unnamed edges.
#[derive(Debug, Clone)]
pub struct CechAssumptionAudit {
    interfaces: BTreeMap<FieldRef, Interface>,
}

impl CechAssumptionAudit {
    #[must_use]
    pub fn new(patches: BTreeMap<CellRef, BTreeMap<FieldRef, AssumptionValue>>) -> Self {
        let mut interfaces = BTreeMap::<_, Interface>::new();
        for (patch, values) in patches {
            for (field, value) in values {
                interfaces
                    .entry(field)
                    .or_default()
                    .values
                    .insert(patch.clone(), value);
            }
        }
        Self { interfaces }
    }

    /// Add the transition `value[to] = value[from] + ticks` and its inverse.
    pub fn transition(
        &mut self,
        field: &FieldRef,
        from: &CellRef,
        to: &CellRef,
        ticks: i64,
    ) -> Result<(), TransitionError> {
        let interface = self
            .interfaces
            .get_mut(field)
            .ok_or(TransitionError::MissingOverlap)?;
        if from == to || !interface.values.contains_key(from) || !interface.values.contains_key(to)
        {
            return Err(TransitionError::MissingOverlap);
        }
        let shift = i128::from(ticks);
        let edges = interface.shifts.entry(from.clone()).or_default();
        if edges.get(to).is_some_and(|prior| *prior != shift) {
            return Err(TransitionError::ConflictingShift);
        }
        edges.insert(to.clone(), shift);
        interface
            .shifts
            .entry(to.clone())
            .or_default()
            .insert(from.clone(), -shift);
        Ok(())
    }

    /// Prefer a direct contradiction to any longer witness. For a given
    /// field the overlap graph is complete. Every cycle decomposes into
    /// triangles through its least patch, so a nonzero defect implies a
    /// nonzero rooted triangle. Ordered traversal selects the least shortest
    /// witness. With zero defects, shifting into that common frame reduces
    /// feasibility to pairwise intersection of closed intervals on a line.
    #[must_use]
    pub fn check(&self) -> CechObstructionReport {
        use CechObstructionReport::{Consistent, Holonomy, InvalidInterval, Mismatch};
        for (field, interface) in &self.interfaces {
            for (patch, value) in &interface.values {
                if matches!(value, AssumptionValue::Interval(lo, hi) if lo > hi) {
                    return InvalidInterval {
                        field: field.clone(),
                        patch: patch.clone(),
                    };
                }
            }
        }
        let mut witness = Consistent;
        for (field, interface) in &self.interfaces {
            let entries: Vec<_> = interface.values.iter().collect();
            // Each interface was created by at least one declaration.
            let root = entries[0].0;
            for (i, &(a, first)) in entries.iter().enumerate() {
                for &(b, second) in &entries[i + 1..] {
                    let shift = interface.shift(a, b);
                    if !first.overlaps(second, shift) {
                        return Mismatch {
                            field: field.clone(),
                            patches: [a.clone(), b.clone()],
                        };
                    }
                    if i != 0 && witness.is_globally_consistent() {
                        let defect = interface.shift(root, a) + shift + interface.shift(b, root);
                        if defect != 0 {
                            witness = Holonomy {
                                field: field.clone(),
                                cycle: [root.clone(), a.clone(), b.clone(), root.clone()],
                                defect,
                            };
                        }
                    }
                }
            }
        }
        witness
    }
}

#[cfg(test)]
mod tests {
    use super::AssumptionValue::{Exact, Interval};
    use super::RevalidationGrade::{Grade1Identity, Grade2Dependency, Grade4Rerun};
    use super::RevalidationScope::{FullQuery, TouchedObligationsOnly};
    use super::*;
    use frob_core::id::hash_blob;

    fn field(name: &str) -> FieldRef {
        FieldRef::new(name).unwrap()
    }
    fn proof(name: &str) -> ProofRef {
        ProofRef::new(name).unwrap()
    }
    fn cell(name: &str) -> CellRef {
        CellRef::new(name).unwrap()
    }

    #[test]
    fn absorbs_supersets_and_distributes_over_alternatives() {
        let a = Provenance::product([field("a")]);
        let b = Provenance::product([field("b")]);
        let c = Provenance::product([field("c")]);
        let zero = Provenance::default();
        let one = Provenance::product([]);
        assert_eq!(a.and(&zero), zero);
        assert_eq!(a.and(&one), a);
        assert_eq!(one.clone().or(a.clone()), one);
        assert_eq!(a.and(&b).or(a.clone()).or(a.and(&c)), a);
        assert_eq!(a.clone().or(a.clone()), a);
        assert_eq!(a.and(&a), a);
        assert_eq!(a.and(&b.clone().or(c.clone())), a.and(&c).or(a.and(&b)));
        assert_eq!(a.and(&b).or(a.and(&c)).terms().len(), 2);
    }

    #[test]
    fn passive_spring_withdraws_only_primal_and_checks_all_cell_proofs() {
        let authority = field("/policy_class/authority");
        let domain = field("/domain");
        let load = field("/load/vertex");
        let version = field("/models/load/version");
        let active = hash_blob(b"independent-normal-force");
        let passive = hash_blob(b"passive-equal-spring");
        let primal = proof("lp-primal");
        let farkas = proof("lp-farkas");
        let partition = proof("partition");
        let inner = cell("[2,14/3]");
        let outer = cell("(14/3,6]");
        let support = Support::new(
            vec![domain.clone(), load.clone()],
            vec![ImplicitDep::ModelVersion("load".into())],
        )
        .unwrap();
        let index = RevalidationIndex::new(
            active,
            BTreeMap::from([
                (
                    primal.clone(),
                    (
                        inner.clone(),
                        Provenance::product([domain.clone(), authority.clone(), load]),
                    ),
                ),
                (
                    farkas.clone(),
                    (
                        outer.clone(),
                        Provenance::from_support(&support, |_| version.clone()),
                    ),
                ),
                (
                    partition.clone(),
                    (inner.clone(), Provenance::product([domain])),
                ),
            ]),
        );
        let before = BTreeMap::from([(authority.clone(), "independent-normal-force")]);
        let identity = Amendment::between(active, active, &before, &before);
        let same = index.revalidate(&identity, TouchedObligationsOnly).unwrap();
        assert!(same.rows.values().all(|r| r.grade == Grade1Identity));
        let edit = Amendment::between(
            active,
            passive,
            &before,
            &BTreeMap::from([(authority.clone(), "passive-equal-spring")]),
        );
        let mut mask = index.revalidate(&edit, TouchedObligationsOnly).unwrap();
        assert!(mask.verifies(&index, &edit));
        assert_eq!(mask.invalidated, BTreeSet::from([inner]));
        assert_eq!(mask.inherited, BTreeSet::from([outer]));
        assert_eq!(mask.rows[&primal].grade, Grade4Rerun);
        assert_eq!(
            mask.rows[&primal].changed_in_support,
            BTreeSet::from([authority])
        );
        assert_eq!(mask.rows[&farkas].grade, Grade2Dependency);
        assert_eq!(mask.rows[&partition].grade, Grade2Dependency);
        mask.rows.get_mut(&primal).unwrap().grade = Grade2Dependency;
        assert!(!mask.verifies(&index, &edit));
        // A matching mission digest alone does not license a model version change.
        let version_edit = Amendment {
            changed_fields: BTreeSet::from([version]),
            ..identity
        };
        assert_eq!(
            index
                .revalidate(&version_edit, TouchedObligationsOnly)
                .unwrap()
                .rows[&farkas]
                .grade,
            Grade4Rerun
        );
    }

    #[test]
    fn alternatives_do_not_resurrect_across_edits() {
        let a = field("a");
        let b = field("b");
        let common = field("c");
        let key = proof("p");
        let alternatives = Provenance::product([a.clone(), common.clone()])
            .or(Provenance::product([b.clone(), common]));
        let mut index = RevalidationIndex::new(
            hash_blob(b"0"),
            BTreeMap::from([(key.clone(), (cell("C"), alternatives))]),
        );
        let first = Amendment::between(
            hash_blob(b"0"),
            hash_blob(b"1"),
            &BTreeMap::from([(a, 1)]),
            &BTreeMap::new(),
        );
        let second = Amendment::between(
            hash_blob(b"1"),
            hash_blob(b"2"),
            &BTreeMap::new(),
            &BTreeMap::from([(b, 1)]),
        );
        assert!(index.advance(&second, TouchedObligationsOnly).is_err());
        let mask = index.advance(&first, TouchedObligationsOnly).unwrap();
        assert_eq!(mask.rows[&key].grade, Grade2Dependency);
        assert_eq!(mask.rows[&key].support.terms().len(), 2);
        assert_eq!(
            index.advance(&second, TouchedObligationsOnly).unwrap().rows[&key].grade,
            Grade4Rerun
        );
        let same = Amendment {
            from_id: second.to_id,
            to_id: second.to_id,
            changed_fields: BTreeSet::new(),
        };
        assert_eq!(
            index
                .revalidate(&same, TouchedObligationsOnly)
                .unwrap()
                .rows[&key]
                .grade,
            Grade4Rerun
        );
    }

    #[test]
    fn live_dependency_guard_catches_omitted_load_vertex() {
        let load = field("/load/vertex");
        let rating = field("/rating");
        let inputs = BTreeMap::from([
            (load.clone(), 175_i64),
            (rating.clone(), 160),
            (field("/name"), 1),
        ]);
        let derive =
            |doc: &BTreeMap<FieldRef, i64>| (doc[&load] - doc[&rating]).to_le_bytes().to_vec();
        let mutate = |key: &FieldRef| {
            let mut doc = inputs.clone();
            *doc.get_mut(key).unwrap() += 1;
            derive(&doc)
        };
        let full = BTreeSet::from([load.clone(), rating.clone()]);
        assert!(
            missing_dependencies(&full, inputs.keys().cloned(), &derive(&inputs), mutate)
                .is_empty()
        );
        for omitted in &full {
            let mut mutant = full.clone();
            mutant.remove(omitted);
            assert_eq!(
                missing_dependencies(&mutant, inputs.keys().cloned(), &derive(&inputs), mutate),
                BTreeSet::from([omitted.clone()])
            );
        }
    }

    #[test]
    fn incremental_matches_full_on_1024_edit_sequences() {
        let fields: Vec<_> = (0..30).map(|i| field(&format!("/input/{i}"))).collect();
        let mut state = 0x5a17_1043_u32;
        let mut pick = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            fields[state as usize % fields.len()].clone()
        };
        let original = RevalidationIndex::new(
            hash_blob(b"start"),
            (0..50)
                .map(|i| {
                    let mut p =
                        Provenance::product([fields[i % fields.len()].clone(), pick(), pick()]);
                    if i % 2 == 0 {
                        p = p.or(Provenance::product([pick(), pick()]));
                    }
                    (proof(&format!("p{i}")), (cell(&format!("c{}", i / 2)), p))
                })
                .collect(),
        );
        for seed in 0..1024 {
            let mut indexed = original.clone();
            let mut full = original.clone();
            let mut cumulative = BTreeSet::new();
            for step in 0..4 {
                let mut changed_fields = BTreeSet::new();
                while changed_fields.len() < 2 + step {
                    changed_fields.insert(pick());
                }
                cumulative.extend(changed_fields.iter().cloned());
                let edit = Amendment {
                    from_id: indexed.source,
                    to_id: hash_blob(format!("{seed}-{step}").as_bytes()),
                    changed_fields,
                };
                let fast = indexed.advance(&edit, TouchedObligationsOnly).unwrap();
                let slow = full.advance(&edit, FullQuery).unwrap();
                assert_eq!(fast.inherited, slow.inherited);
                assert_eq!(fast.invalidated, slow.invalidated);
                assert_eq!(
                    fast.canonical_bytes(),
                    slow.canonical_bytes(),
                    "sequence {seed} step {step}"
                );
                // Independent oracle over the original terms and every edit since
                // the answer, without either index's term pruning or grade logic.
                let mut withdrawn = BTreeSet::new();
                for (id, (cell, support)) in &original.obligations {
                    let lost = support
                        .terms()
                        .iter()
                        .all(|term| term.iter().any(|x| cumulative.contains(x)));
                    assert_eq!(fast.rows[id].grade == Grade4Rerun, lost);
                    if lost {
                        withdrawn.insert(cell.clone());
                    }
                }
                assert_eq!(fast.invalidated, withdrawn);
            }
        }
    }

    fn clocks() -> CechAssumptionAudit {
        CechAssumptionAudit::new(
            ["A", "B", "C"]
                .map(|name| {
                    (
                        cell(name),
                        BTreeMap::from([
                            (field("/clock"), Interval(0, 10)),
                            (field("/mode"), Exact("passive".into())),
                        ]),
                    )
                })
                .into(),
        )
    }

    #[test]
    fn exact_shifts_distinguish_consistent_cover_from_plus_three_cycle() {
        let time = field("/clock");
        let [a, b, c] = ["A", "B", "C"].map(cell);
        let mut cover = clocks();
        assert!(cover.check().is_globally_consistent());
        cover.transition(&time, &b, &c, 1).unwrap();
        cover.transition(&time, &a, &b, 1).unwrap();
        let mut consistent = cover.clone();
        consistent.transition(&time, &c, &a, -2).unwrap();
        assert!(consistent.check().is_globally_consistent());
        cover.transition(&time, &c, &a, 1).unwrap();
        assert_eq!(
            cover.transition(&time, &a, &c, 1),
            Err(TransitionError::ConflictingShift)
        );
        assert_eq!(
            cover.transition(&time, &a, &cell("D"), 1),
            Err(TransitionError::MissingOverlap)
        );
        assert_eq!(
            cover.check(),
            CechObstructionReport::Holonomy {
                field: time,
                cycle: [a.clone(), b, c, a],
                defect: 3
            }
        );
        // A later direct mismatch is a shorter witness than that triangle.
        cover
            .transition(&field("/mode"), &cell("A"), &cell("C"), 1)
            .unwrap();
        assert_eq!(
            cover.check(),
            CechObstructionReport::Mismatch {
                field: field("/mode"),
                patches: [cell("A"), cell("C")]
            }
        );
    }

    #[test]
    fn pairwise_disagreements_and_exact_boundaries() {
        let key = field("/shared");
        let pair = |left, right| {
            CechAssumptionAudit::new(BTreeMap::from([
                (cell("A"), BTreeMap::from([(key.clone(), left)])),
                (cell("B"), BTreeMap::from([(key.clone(), right)])),
            ]))
        };
        let mismatch = CechObstructionReport::Mismatch {
            field: key.clone(),
            patches: [cell("A"), cell("B")],
        };
        assert_eq!(pair(Interval(0, 2), Interval(3, 4)).check(), mismatch);
        assert_eq!(
            pair(Exact("active".into()), Exact("passive".into())).check(),
            mismatch
        );
        assert_eq!(pair(Interval(0, 1), Exact("1".into())).check(), mismatch);
        assert!(
            pair(Interval(0, 2), Interval(2, 4))
                .check()
                .is_globally_consistent()
        );
        assert_eq!(
            pair(Interval(1, 0), Interval(0, 2)).check(),
            CechObstructionReport::InvalidInterval {
                field: key.clone(),
                patch: cell("A")
            }
        );
        let mut edge = pair(Interval(i64::MIN, i64::MIN), Interval(0, 0));
        edge.transition(&key, &cell("B"), &cell("A"), i64::MIN)
            .unwrap();
        assert!(edge.check().is_globally_consistent());
    }
}
