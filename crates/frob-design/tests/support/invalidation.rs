//! C-12.B6–B8. A four-leg design with signed lateral offsets in mm.
//! The shadow compiler reads the design directly, never the influence table.
use frob_core::id::{Blake3, hash_blob};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug)]
pub struct Quad {
    pub offsets: [i64; 4],
    pub bus: i64,
    pub sink: i64,
    pub linkage: i64,
    pub contact: i64,
    pub label: u64,
    pub orientations: [i8; 2],
}

pub const QUAD: Quad = Quad {
    offsets: [120, -120, 130, -130],
    bus: 48,
    sink: 36,
    linkage: 2,
    contact: 7,
    label: 0,
    orientations: [1, -1],
};

#[derive(Debug, Copy, Clone, Eq, Ord, PartialEq, PartialOrd)]
pub enum Product {
    Leg(usize),
    Electrical,
    Thermal,
    Support,
}

use Product::{Electrical, Leg, Support, Thermal};
pub const GLOBALS: [Product; 3] = [Electrical, Thermal, Support];
const PRODUCTS: [Product; 7] = [Leg(0), Leg(1), Leg(2), Leg(3), Electrical, Thermal, Support];
pub type Bytes = BTreeMap<Product, Vec<u8>>;

impl Quad {
    fn influences(&self, product: Product) -> Vec<i64> {
        match product {
            Leg(i) => vec![self.offsets[i]],
            _ => {
                let mut fields = self.offsets.to_vec();
                fields.extend([self.bus, self.sink, self.linkage, self.contact]);
                fields
            }
        }
    }

    // Small integer observables, not a physical quadruped simulator.
    fn evaluate(&self, product: Product) -> Vec<u8> {
        let moment = self.offsets.iter().sum::<i64>();
        let span = self.offsets.iter().map(|x| x.abs()).sum::<i64>();
        let words = match product {
            Leg(i) => [self.offsets[i], self.offsets[i].pow(2)],
            Electrical => [self.bus, span * self.linkage],
            Thermal => [self.bus * self.bus, self.sink],
            Support => [moment * self.contact, self.linkage * span],
        };
        words.into_iter().flat_map(i64::to_le_bytes).collect()
    }

    pub fn full(&self) -> Bytes {
        PRODUCTS
            .into_iter()
            .map(|p| (p, self.evaluate(p)))
            .collect()
    }
}

pub struct Edit {
    pub bytes: Bytes,
    pub invalidated: BTreeSet<Product>,
    pub evaluated: BTreeSet<Product>,
}

pub trait EditSubject: Default {
    fn compile(&mut self, design: Quad) -> Result<Edit, &'static str>;
    /// CX-037 fault injection. Preserve the cache key and dependency bytes.
    fn forget_implication(&mut self, product: Product);
    fn authorize(
        record: Option<&str>,
        digest: Option<Blake3>,
        old: &[i64],
        new: &[i64],
    ) -> Result<(), &'static str>;
}

pub fn digest(fields: &[i64]) -> Blake3 {
    let bytes: Vec<_> = fields.iter().copied().flat_map(i64::to_le_bytes).collect();
    hash_blob(&bytes)
}

struct Entry {
    fields: Vec<i64>,
    rule: Option<&'static str>,
    bytes: Vec<u8>,
}

#[derive(Default)]
pub struct Memo {
    last: Option<Quad>,
    history: BTreeMap<(Product, Blake3), Entry>,
}

impl EditSubject for Memo {
    fn forget_implication(&mut self, product: Product) {
        let key = digest(&self.last.unwrap().influences(product));
        self.history.get_mut(&(product, key)).unwrap().rule = None;
    }

    fn authorize(
        record: Option<&str>,
        key: Option<Blake3>,
        old: &[i64],
        new: &[i64],
    ) -> Result<(), &'static str> {
        if key != Some(digest(old)) {
            return Err("FROB-REF-162");
        }
        // This compiler carries only exact dependency-equality witnesses.
        // No monotonicity, polarity or stabilizer proof may be inferred
        // from a rule name or a successful lookup.
        if frob_core::planted!(frob_design::planted::CATALOG, "cx-037")
            || (record == Some("equality") && old == new)
        {
            Ok(())
        } else {
            Err("FROB-REF-835")
        }
    }

    fn compile(&mut self, design: Quad) -> Result<Edit, &'static str> {
        if !matches!(design.orientations, [1, -1] | [-1, 1]) {
            return Err("FROB-REF-108");
        }
        let mut bytes = Bytes::new();
        let mut invalidated = BTreeSet::new();
        let mut evaluated = BTreeSet::new();
        for product in PRODUCTS {
            let mut fields = design.influences(product);
            if let Some(prev) = self.last {
                let old = prev.influences(product);
                if frob_core::planted!(frob_design::planted::CATALOG, "ka-079")
                    && product == Thermal
                    && prev.bus != design.bus
                {
                    fields = old;
                } else if old != fields {
                    invalidated.insert(product);
                }
            }
            // Preserve historical entries so an inverse edit can invalidate
            // the current result and still cost zero new evaluations.
            let key = digest(&fields);
            let entry = self.history.entry((product, key)).or_insert_with(|| {
                evaluated.insert(product);
                Entry {
                    fields: fields.clone(),
                    rule: Some("equality"),
                    bytes: design.evaluate(product),
                }
            });
            if !evaluated.contains(&product) {
                Self::authorize(entry.rule, Some(key), &entry.fields, &fields)?;
            }
            bytes.insert(product, entry.bytes.clone());
        }
        self.last = Some(design);
        Ok(Edit {
            bytes,
            invalidated,
            evaluated,
        })
    }
}
