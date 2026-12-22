//! Exact finite symmetries on the read-only CLI and MCP surfaces (N13-14).
//! Both obtain the same canonical answer through the installed handler.
#![allow(clippy::result_large_err)]

#[path = "algebra/error.rs"]
mod error;
#[path = "algebra/spaces.rs"]
mod spaces;
#[cfg(test)]
#[path = "algebra/tests.rs"]
mod tests;

use crate::dispatch::{
    DispatchCx, HandlerContext, HandlerTable, ProgressEmit, ResolvedRequest, in_process::FnHandler,
};
use crate::envelope::{
    Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, NextAction, Tree, Warning,
};
use frob_algebra::{
    SignedPermOp,
    blocks::COEFFICIENT_BITS,
    irreps::{Characters, Constituent, Error, Group, Result as Exact},
};
use frob_core::{
    evidence::{ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, Scope, TierMeet},
    id::{Blake3, hash_blob},
    proof::CanonicalEncoder,
};
use spaces::Source;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

pub(super) fn register(table: &mut HandlerTable) {
    table.register("algebra.irreps", Arc::new(FnHandler(irreps)));
}

fn unmapped(e: impl ToString) -> HandlerFault {
    HandlerFault::Unmapped(e.to_string())
}
fn num(n: impl ToString) -> Tree {
    Tree::Num(n.to_string())
}
fn text(s: impl ToString) -> Tree {
    Tree::Str(s.to_string())
}
fn object<const N: usize>(entries: [(&str, Tree); N]) -> Tree {
    Tree::Obj(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}
fn numbers<T: ToString>(values: impl IntoIterator<Item = T>) -> Tree {
    Tree::Arr(values.into_iter().map(num).collect())
}

fn generator(op: &SignedPermOp) -> Tree {
    object([("images", numbers(&op.perm)), ("signs", numbers(&op.signs))])
}

fn component(c: &Constituent) -> Tree {
    object([
        ("character", num(c.character)),
        ("conjugate", num(c.conjugate)),
        ("degree", num(c.degree)),
        (
            "type",
            text(if c.complex_pair() { "complex" } else { "real" }),
        ),
        ("multiplicity", num(c.multiplicity)),
        ("real_dimension", num(c.real_dimension)),
    ])
}

fn report(
    group: &Group,
    table: &Characters<'_>,
    action: &[SignedPermOp],
    parts: &[Constituent],
) -> Exact<Tree> {
    let mut multiplicities = vec![0; table.rows().len()];
    for c in parts {
        multiplicities[c.character] = c.multiplicity;
        multiplicities[c.conjugate] = c.multiplicity;
    }
    let mut ranks = vec![];
    let mut traces = Vec::with_capacity(multiplicities.len());
    for (i, (row, &m)) in table.rows().iter().zip(&multiplicities).enumerate() {
        #[cfg(not(feature = "planted"))]
        let projector = table.projector(action, i)?;
        #[cfg(feature = "planted")]
        let projector = if frob_core::planted!(crate::planted::CATALOG, "nc-algebra-irreps")
            && group.order() == 3
        {
            table.projector_without_conjugate(action, i)?
        } else {
            table.projector(action, i)?
        };
        let rank = projector.rank()?;
        if rank != m * row.degree {
            return Err(Error::Inconsistent("wrong exact projector rank"));
        }
        ranks.push(rank);
        // Equal-rank conjugate summands can be exchanged undetected by
        // rank and idempotence. Measure |G| tr(rho(g) P_i) on the actual
        // projector, independently of the character values we report.
        let trace = group
            .classes()
            .iter()
            .map(|class| {
                let g = usize::from(class.members[0]);
                projector.trace_numerator(&action[g]).map(text)
            })
            .collect::<Exact<Vec<_>>>()?;
        traces.push(Tree::Arr(trace));
    }
    Ok(object([
        ("dimension", num(action[0].perm.len())),
        (
            "constituents",
            Tree::Arr(parts.iter().map(component).collect()),
        ),
        ("multiplicities", numbers(multiplicities)),
        ("projector_ranks", numbers(ranks)),
        ("projector_trace_numerators", Tree::Arr(traces)),
    ]))
}

fn calculate(source: &Source, args: &Tree, table: &Characters<'_>) -> Exact<Tree> {
    let g = &source.group;
    let input = source.channels(args, "in")?;
    let output = source.channels(args, "out")?;
    let count = table.count(&input, &output)?;
    let a = report(g, table, &input, &count.input)?;
    let b = if input == output {
        a.clone()
    } else {
        report(g, table, &output, &count.output)?
    };
    let rows = table.rows();
    let products: Vec<_> = g.table().iter().map(numbers).collect();
    let characters: Vec<_> = rows
        .iter()
        .map(|r| Tree::Arr(r.values.iter().map(text).collect()))
        .collect();
    let (products, characters) =
        if frob_core::planted!(crate::planted::CATALOG, "nc-algebra-irreps") {
            let (mut products, mut characters) = (products, characters);
            match args.get("family").and_then(Tree::as_str) {
                Some("S4") => {
                    if let Tree::Arr(row) = &mut products[0] {
                        row[1] = num(g.table()[0][1] ^ 1);
                    }
                }
                Some("D5") => {
                    if let Some(i) = rows.iter().position(|r| r.degree == 2)
                        && let Tree::Arr(row) = &mut characters[i]
                    {
                        let identity = g.class_map()[0];
                        row[identity] = text(format!("-{}", rows[i].values[identity]));
                    }
                }
                _ => {}
            }
            (products, characters)
        } else {
            (products, characters)
        };
    Ok(object([
        ("group_kind", text(source.kind)),
        ("order", num(g.order())),
        ("exponent", num(g.exponent())),
        (
            "generators",
            Tree::Arr(
                g.generators()
                    .iter()
                    .map(|&i| generator(&g.elements()[i]))
                    .collect(),
            ),
        ),
        ("generator_indices", numbers(g.generators())),
        ("products", Tree::Arr(products)),
        (
            "class_sizes",
            numbers(g.classes().iter().map(|c| c.members.len())),
        ),
        ("class_map", numbers(g.class_map())),
        ("character_table", Tree::Arr(characters)),
        ("degrees", numbers(rows.iter().map(|r| r.degree))),
        ("indicators", numbers(rows.iter().map(|r| r.indicator))),
        ("conjugates", numbers(rows.iter().map(|r| r.conjugate))),
        ("input", a),
        ("output", b),
        ("free_parameters", num(count.free_parameters)),
        (
            "parameter_ratio",
            text(format!(
                "{}/{}",
                count.free_parameters, count.unconstrained_parameters
            )),
        ),
        (
            "unconstrained_parameters",
            num(count.unconstrained_parameters),
        ),
        ("bias_parameters", num(count.bias_parameters)),
        ("reynolds_rank", num(count.reynolds_rank)),
        ("splitting_prime", num(table.splitting_prime())),
        ("peak_bits", num(table.peak_coefficient_bits())),
        ("cap_bits", num(COEFFICIENT_BITS)),
    ]))
}

fn irreps(
    _: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    inspect(&req.args)
}

// The same chassis may have different calibration or payload. Include
// the complete resolved arguments (design, task, spaces and group kind)
// alongside ModelId. Cache successful answers only, with no job state.
static CACHE: Mutex<VecDeque<(Blake3, Envelope)>> = Mutex::new(VecDeque::new());
fn inspect(args: &Tree) -> Result<Envelope, HandlerFault> {
    let source = Source::resolve(args).map_err(|e| error::fault(e, args, None, None))?;
    let mut key = CanonicalEncoder::new();
    key.tag(b"frob.algebra.irreps/1");
    key.tag(source.model.as_deref().unwrap_or_default().as_bytes());
    key.blake3(hash_blob(args.to_canonical().map_err(unmapped)?.as_bytes()));
    let key = key.finish_digest();
    if let Ok(cache) = CACHE.lock()
        && let Some((_, answer)) = cache.iter().find(|(k, _)| *k == key)
    {
        return Ok(answer.clone());
    }
    let table = source
        .group
        .characters()
        .map_err(|e| error::fault(e, args, Some(&source.group), None))?;
    let result = calculate(&source, args, &table)
        .map_err(|e| error::fault(e, args, Some(&source.group), Some(&table)))?;
    let canonical = result.to_canonical().map_err(unmapped)?;
    let digest = hash_blob(canonical.as_bytes());
    let claims = ClaimProduct::synthetic_leaf(
        ClaimKind::KnownAnswer,
        InputRef::new(digest, "/result"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        FlagSet::new(),
    );
    let model = source.model.unwrap_or_else(|| key.to_hex());
    let evidence = EvidenceBlock::from_claim_product(&claims, &model).map_err(unmapped)?;
    let mut answer = Envelope::completed(
        "algebra.irreps",
        JsonBody::from_term(&result).map_err(unmapped)?,
        evidence,
        Cost::ZERO,
    )
    .map_err(unmapped)?;
    if source.kind == "mech"
        && let Some(design) = source.design
    {
        let warning = Warning::new(
            "mechanical-only",
            "The mechanical group does not license weight tying. Check observation and task symmetries.",
        ).map_err(unmapped)?;
        let action = NextAction::new(
            &format!(
                "frob analyze symmetry --design {} --task flat-velocity --json",
                design.name()
            ),
            "Inspect the subgroup preserving the sensors, actuators and task.",
        )
        .map_err(unmapped)?;
        answer = answer.with_warning(warning).with_next_action(action);
    }
    if canonical.as_bytes().len() <= 65536
        && let Ok(mut cache) = CACHE.lock()
    {
        if cache.len() >= 16 {
            cache.pop_front();
        }
        cache.push_back((key, answer.clone()));
    }
    Ok(answer)
}
