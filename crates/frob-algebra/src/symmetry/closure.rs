//! Use the faithful regular action on isometries. Body and joint
//! permutations need not be faithful (e.g. a mirror containing a chain).

use super::{
    Element, Error, ExactIsometry, Geometry, MechGroup, Mismatch, Rejected, Result, Route,
    SignedPermOp, Source, SymmetryInput, candidates::Options, descent::verify, irreps,
    tree::Prepared,
};
use crate::field::MAX_ROTATION_ORDER;
use frob_core::evidence::EvidenceClass;

fn unsupported<T>(order: usize, generators: &[usize], elements: &[Element<T>]) -> Error {
    Error::Unsupported {
        order,
        generators: generators
            .iter()
            .map(|&i| elements[i].bodies.clone())
            .collect(),
        subgroup: "identity",
        repairs: [
            "For unsupported groups, construct the symmetry with mirror or radial",
            "Use the tolerance route labelled Tested",
            "Restrict to the supported subgroup named in the reply",
            "Use augmentation without tying",
        ],
    }
}

fn permutes(a: &[u16], b: &[u16], c: &[u16]) -> bool {
    b.iter()
        .enumerate()
        .all(|(i, &j)| a[usize::from(j)] == c[i])
}

fn composes(a: &SignedPermOp, b: &SignedPermOp, c: &SignedPermOp) -> bool {
    b.perm
        .iter()
        .enumerate()
        .all(|(i, &j)| a.perm[j] == c.perm[i] && a.signs[j] * b.signs[i] == c.signs[i])
}

fn action<T>(a: &Element<T>, b: &Element<T>, c: &Element<T>) -> bool {
    permutes(&a.bodies, &b.bodies, &c.bodies)
        && permutes(&a.joints, &b.joints, &c.joints)
        && composes(&a.coordinates, &b.coordinates, &c.coordinates)
        && composes(&a.motors, &b.motors, &c.motors)
}

fn position<T: PartialEq>(elements: &[Element<T>], g: &ExactIsometry<T>) -> Option<usize> {
    elements.iter().position(|e| e.transform == *g)
}

fn declared<T: Clone + PartialEq>(
    tree: &Prepared<'_, T>,
    elements: &[Element<T>],
) -> Result<Vec<usize>> {
    let mut indices = vec![];
    for (i, constructor) in tree.input.constructors.iter().enumerate() {
        let index = position(elements, &constructor.transform)
            .ok_or(Error::Invalid("constructor did not survive descent"))?;
        if constructor.images != elements[index].bodies {
            return Err(Error::Assertion(Mismatch {
                path: format!("constructors[{i}].images"),
                observed: format!("{:?}", constructor.images),
                required: format!("{:?}", elements[index].bodies),
                size: None,
            }));
        }
        indices.push(index);
    }
    Ok(indices)
}

fn products<T: Clone + PartialEq, F: Geometry<Element = T>>(
    f: &mut F,
    tree: &Prepared<'_, T>,
    elements: &mut Vec<Element<T>>,
) -> Result<Vec<Vec<usize>>> {
    let mut table: Vec<Vec<usize>> = vec![];
    // Each product is independently checked against the physical model.
    // If a product is new, extend both dimensions, including earlier rows.
    let mut i = 0;
    while i < elements.len() {
        table.resize_with(elements.len(), Vec::new);
        let mut j = table[i].len();
        while j < elements.len() {
            let product = elements[i].transform.compose(f, &elements[j].transform)?;
            let k = if let Some(k) = position(elements, &product) {
                k
            } else {
                if elements.len() >= irreps::MAX_ORDER {
                    return Err(unsupported(elements.len() + 1, &[i, j], elements));
                }
                let element = verify(f, tree, product)?;
                elements.push(element);
                elements.len() - 1
            };
            if !action(&elements[i], &elements[j], &elements[k]) {
                return Err(Error::Invalid(
                    "isometry and mechanical actions disagree under composition",
                ));
            }
            table[i].push(k);
            j += 1;
        }
        i += 1;
        if i == elements.len() {
            i = table
                .iter()
                .position(|row| row.len() != elements.len())
                .unwrap_or(i)
        }
    }
    Ok(table)
}

fn subgroup(table: &[Vec<usize>], gens: &[usize]) -> Vec<bool> {
    let mut included = vec![false; table.len()];
    let mut queue = vec![0];
    included[0] = true;
    while let Some(i) = queue.pop() {
        for &g in gens {
            let j = table[g][i];
            if !std::mem::replace(&mut included[j], true) {
                queue.push(j)
            }
        }
    }
    included
}

fn presentation<T>(table: &[Vec<usize>], elements: &[Element<T>]) -> Result<irreps::Group> {
    let mut gens = vec![];
    loop {
        let included = subgroup(table, &gens);
        let Some(next) = included.iter().position(|&b| !b) else {
            break;
        };
        gens.push(next);
    }
    if gens.is_empty() {
        gens.push(0)
    }
    let n = table.len();
    let ops = gens
        .iter()
        .map(|&i| SignedPermOp {
            perm: table[i].clone(),
            signs: vec![1; n],
        })
        .collect::<Vec<_>>();
    match irreps::Group::generated(&ops) {
        Err(irreps::Error::Unsupported { .. }) => Err(unsupported(n, &gens, elements)),
        Err(e) => Err(e.into()),
        Ok(g) if g.order() == n => Ok(g),
        Ok(_) => Err(Error::Invalid("incomplete regular representation")),
    }
}

pub(super) fn collect<T: Clone + PartialEq, F: Geometry<Element = T>>(
    f: &mut F,
    tree: &Prepared<'_, T>,
    options: Options<T>,
) -> Result<MechGroup<T>> {
    let mut elements = vec![];
    let mut rejected = vec![];
    for transform in options.transforms {
        match verify(f, tree, transform.clone()) {
            Ok(element) => elements.push(element),
            Err(Error::Assertion(first))
                if !elements.is_empty()
                    && !tree
                        .input
                        .constructors
                        .iter()
                        .any(|c| c.transform == transform) =>
            {
                rejected.push(Rejected { transform, first })
            }
            Err(e) => return Err(e),
        }
    }
    let constructors = declared(tree, &elements)?;
    if elements.len() > irreps::MAX_ORDER {
        let all = (1..elements.len()).collect::<Vec<_>>();
        return Err(unsupported(elements.len(), &all, &elements));
    }
    let table = products(f, tree, &mut elements)?;
    if tree.input.source == Source::Exact {
        if !constructors.is_empty() {
            for (element, constructed) in elements.iter_mut().zip(subgroup(&table, &constructors)) {
                if constructed {
                    element.route = Route::Construction
                }
            }
        }
        for (i, element) in elements.iter().enumerate() {
            if element.route == Route::ExactField
                && element.transform.determinant() > 0
                && subgroup(&table, &[i]).iter().filter(|&&x| x).count()
                    > MAX_ROTATION_ORDER as usize
            {
                return Err(unsupported(elements.len(), &[i], &elements));
            }
        }
    }
    let group = presentation(&table, &elements)?;
    let elements = group
        .elements()
        .iter()
        .map(|row| elements[row.perm[0]].clone())
        .collect::<Vec<_>>();
    let route = elements
        .iter()
        .map(|e| &e.route)
        .max()
        .expect("identity")
        .clone();
    let characters = group.characters()?;
    characters.verify()?;
    let characters = characters.rows().to_vec();
    Ok(MechGroup {
        group,
        characters,
        elements,
        rejected,
        route,
        continuous_axis: options.continuous_axis,
        candidates: options.count,
        peak_bits: f.peak(),
        canonical: tree.canonical,
        subtree_codes: tree.codes.clone(),
    })
}

impl<T: Clone + PartialEq> MechGroup<T> {
    /// Replay the complete action witness before assigning a class.
    /// Peak scratch use is a metric of this invocation, not part of
    /// the mathematical witness. Imported data can never be Certified.
    pub fn verify_against<F: Geometry<Element = T>>(
        &self,
        input: &SymmetryInput<T>,
        f: &mut F,
    ) -> Result<EvidenceClass> {
        let rebuilt = input.discover(f)?;
        if self.group.table() != rebuilt.group.table()
            || self.group.classes() != rebuilt.group.classes()
            || self.group.generators() != rebuilt.group.generators()
            || self.group.elements() != rebuilt.group.elements()
            || self.characters != rebuilt.characters
            || self.elements != rebuilt.elements
            || self.rejected != rebuilt.rejected
            || self.route != rebuilt.route
            || self.candidates != rebuilt.candidates
            || self.continuous_axis != rebuilt.continuous_axis
            || self.canonical != rebuilt.canonical
            || self.subtree_codes != rebuilt.subtree_codes
        {
            return Err(Error::Invalid("mechanical action failed replay"));
        }
        Ok(if matches!(self.route, Route::Tolerance(_)) {
            EvidenceClass::Tested
        } else {
            EvidenceClass::Certified
        })
    }
}
