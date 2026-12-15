//! C-14 host rows. No device or derivation-engine result is inferred here.
#[path = "../../../frob-kir/tests/c14/mod.rs"]
pub mod law;
use frob_cert::json::JsonValue as J;
use frob_cert::kinds::poly_identity::verify_identity;
use frob_cert::limits::COMPILED_LIMITS;
use frob_conformance::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, Measured, Milestone, Outcome, Site,
    TableError, Tier, TierTable,
};
use frob_core::testkit::CmpOp;
const FIDELITY: &str = "GATE-SPARK-02";
const IDENTITY: &str = "GATE-LEMMA-01";

// Independently normalize both scalar polynomials for a symbolic 3x3 map.
// This is stronger than testing the equality for a single rational rotation.
fn polynomial(transpose_error: bool) -> bool {
    fn obj<const N: usize>(fields: [(&str, J); N]) -> J {
        J::Obj(
            fields
                .into_iter()
                .map(|(s, v)| (s.to_string(), v))
                .collect(),
        )
    }
    let variables: Vec<_> = (0..15).map(|i| J::Str(format!("x{i}"))).collect();
    let side = |transpose: bool| {
        let mut nodes: Vec<_> = variables
            .iter()
            .map(|x| obj([("op", J::Str("var".into())), ("name", x.clone())]))
            .collect();
        let mut combine = |name: &str, args: Vec<J>| {
            let index = nodes.len();
            nodes.push(obj([("op", J::Str(name.into())), ("args", J::Arr(args))]));
            if transpose && transpose_error && index == 15 {
                nodes.push(obj([
                    ("op", J::Str("neg".into())),
                    ("arg", J::Int(index as i64)),
                ]));
                J::Int(index as i64 + 1)
            } else {
                J::Int(index as i64)
            }
        };
        let mut terms = Vec::new();
        for i in 0..3 {
            let mut row = Vec::new();
            for j in 0..3 {
                let matrix = if transpose { 3 * j + i } else { 3 * i + j };
                let vector = if transpose { 12 + j } else { 9 + j };
                row.push(combine("product", vec![J::Int(matrix), J::Int(vector)]));
            }
            let sum = combine("sum", row);
            let outer = if transpose { 9 + i } else { 12 + i };
            terms.push(combine("product", vec![sum, J::Int(outer)]));
        }
        let root = combine("sum", terms);
        obj([("nodes", J::Arr(nodes)), ("root", root)])
    };
    let payload = obj([
        ("lhs", side(false)),
        ("rhs", side(true)),
        ("variables", J::Arr(variables)),
    ]);
    verify_identity(&payload, &COMPILED_LIMITS).is_ok()
}

fn parity(ctx: &mut Ctx) -> Outcome {
    use frob_conformance::parity::{Comparison, ParityResult, ParityStatus};
    let source = Comparison::new(
        ParityStatus::Synthetic,
        "symbolic Cayley evaluation",
        "C-14.S2",
        "KA-085",
    )
    .expect("static comparison");
    match law::parity(ctx.seed, false) {
        Ok(peak) => ParityResult::new(
            source,
            Measured::bounded(
                "host_cayley",
                peak.to_string(),
                "ulp",
                CmpOp::Le,
                "4",
                peak <= 4,
            ),
        )
        .into_outcome(),
        Err(e) => Outcome::fail(e),
    }
}
fn pair(ctx: &mut Ctx) -> Outcome {
    if !law::exact_pair(ctx.seed, false) || !polynomial(false) {
        return Outcome::fail("KA-086 exact adjoint identity");
    }
    let single = law::duality::<f32>(ctx.seed, 1e-5, false);
    let double = law::duality::<f64>(ctx.seed, 64., false);
    match (single, double) {
        (Ok(f), Ok(d)) => {
            let ratio = (f / 1e-5).max(d / 64.);
            Outcome::pass(Measured::bounded(
                "adjoint_budget",
                ratio.to_string(),
                "ratio",
                CmpOp::Le,
                "1",
                ratio <= 1.,
            ))
        }
        (Err(e), _) | (_, Err(e)) => Outcome::fail(e),
    }
}
fn regroup(_: &mut Ctx) -> Outcome {
    if !law::trace::reassociation(false) {
        return Outcome::fail("KA-087 accepted class R as class E");
    }
    Outcome::pass(Measured::exact(
        "reassociation",
        "rejected",
        "verdict",
        "rejected",
    ))
}
fn detect(caught: bool) -> ControlRunOutcome {
    if caught {
        ControlRunOutcome::Caught
    } else {
        ControlRunOutcome::Missed
    }
}
const CONTROLS: &[ControlSpec] = &[
    ControlSpec {
        id: "NC-0477",
        gate: FIDELITY,
        run: |_| detect(law::parity(0, true).is_err_and(|e| e.starts_with("word mismatch"))),
    },
    ControlSpec {
        id: "NC-0478",
        gate: IDENTITY,
        run: |_| {
            detect(
                !polynomial(true)
                    && law::duality::<f64>(0, 64., true).is_err_and(|e| e.starts_with("duality ")),
            )
        },
    },
    ControlSpec {
        id: "NC-0479",
        gate: IDENTITY,
        run: |_| detect(law::trace::reassociation(false) && !law::trace::reassociation(true)),
    },
];
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let tier = base.tier();
    let mut rows = base.entries().to_vec();
    let controls = match tier {
        Tier::G2Parity => {
            rows.push(Entry {
                id: "ka:KA-085@host",
                tier,
                site: Site::Host,
                gates: &[FIDELITY],
                controls: &["NC-0477"],
                milestone: Milestone::M2,
                budget: Budget::DEFAULT,
                target_count: None,
                run: parity,
            });
            &CONTROLS[..1]
        }
        Tier::G0Laws => {
            rows.push(Entry {
                id: "ka:KA-086@host",
                tier,
                site: Site::Host,
                gates: &[IDENTITY],
                controls: &["NC-0478"],
                milestone: Milestone::M0,
                budget: Budget::DEFAULT,
                target_count: None,
                run: pair,
            });
            rows.push(Entry {
                id: "ka:KA-087@host",
                tier,
                site: Site::Host,
                gates: &[IDENTITY],
                controls: &["NC-0479"],
                milestone: Milestone::M0,
                budget: Budget::DEFAULT,
                target_count: None,
                run: regroup,
            });
            &CONTROLS[1..]
        }
        _ => return Ok(base),
    };
    TierTable::new(tier, &rows)?
        .with_controls(base.controls())
        .with_controls(controls)
        .with_extensions(base.extensions())
}
