//! C-14. Dimensional typing, host emission, adjoints and replay of class E.
#![forbid(unsafe_code)]
pub mod c14;
#[path = "c14/emitted.rs"]
mod emitted;

use c14::trace::{Fault, Step};
use frob_core::evidence::DetClass;
use frob_core::refusal::{Refusal, RefusalCode};
use frob_kir::cay_step::k_cay_step_program;
use frob_kir::ir::{CmpOp, Dim, Op, OpCounts, Program, ProgramBuilder, Ty};
use fs_ad::{Dual64, Real};
use std::io::Write;

fn seed() -> u64 {
    std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().expect("decimal seed"))
}
fn builder() -> ProgramBuilder {
    ProgramBuilder::new("C14", "C-14", DetClass::D0Exact)
}
const ONE: Dim = Dim::DIMENSIONLESS;
const L: Dim = Dim::LENGTH;
const T: Dim = Dim::TIME;

trait Typing {
    fn check(p: &Program) -> Result<(), usize>;
}
struct Kir;
struct Exact;
impl Typing for Kir {
    fn check(p: &Program) -> Result<(), usize> {
        p.typecheck()
            .map_err(|e| e.pointer.rsplit('/').next().unwrap().parse().unwrap())
    }
}

// Recompute the grade in wide integers from the port declarations alone.
impl Typing for Exact {
    fn check(p: &Program) -> Result<(), usize> {
        let mut dims = Vec::<[i16; frob_kir::ir::DIM_LEN]>::new();
        for (i, node) in p.nodes.iter().enumerate() {
            let dim = match node.op {
                Op::Input { port } => p.inputs[port].dim.0.map(i16::from),
                Op::Const { .. } if frob_core::planted!(frob_kir::planted::CATALOG, "nc-0480") => {
                    node.dim.0.map(i16::from)
                }
                Op::Const { dim, .. } => dim.0.map(i16::from),
                Op::Add(a, b) | Op::Sub(a, b) if dims[a] == dims[b] => dims[a],
                Op::Mul(a, b) => std::array::from_fn(|j| dims[a][j] + dims[b][j]),
                Op::Div(a, b) => std::array::from_fn(|j| dims[a][j] - dims[b][j]),
                Op::Sqrt(a) if dims[a].iter().all(|n| n % 2 == 0) => dims[a].map(|n| n / 2),
                Op::Cmp(_, a, b) if dims[a] == dims[b] => ONE.0.map(i16::from),
                Op::Select(pred, a, b)
                    if dims[a] == dims[b]
                        && dims[pred] == ONE.0.map(i16::from)
                        && p.nodes[pred].ty == Ty::Bool =>
                {
                    dims[a]
                }
                _ => return Err(i),
            };
            if dim != node.dim.0.map(i16::from) {
                return Err(i);
            }
            dims.push(dim);
        }
        Ok(())
    }
}

fn rules<C: Typing>() {
    let mut b = builder();
    let p = b.input("p", Ty::F32, L).unwrap();
    let v = b.input("v", Ty::F32, Dim::VELOCITY).unwrap();
    let h = b.input("h", Ty::F32, T).unwrap();
    let dt = b.mul(v, h, "v h").unwrap();
    let sum = b.add(p, dt, "p + v h").unwrap();
    let diff = b.sub(p, dt, "p - v h").unwrap();
    let speed = b.div(p, h, "p / h").unwrap();
    let area = b.mul(p, p, "area").unwrap();
    let root = b.sqrt(area, "length").unwrap();
    let limit = b.const_f32(2., L).unwrap();
    let pred = b.cmp(CmpOp::Lt, p, limit, "short").unwrap();
    let select = b.select(pred, sum, diff, "position").unwrap();
    let k = b.const_f32(1., ONE).unwrap();
    b.output("y", Ty::F32, L, select);
    let program = b.build().unwrap();
    assert_eq!(C::check(&program), Ok(()));
    assert_eq!(C::check(&k_cay_step_program().unwrap()), Ok(()));
    assert_eq!(C::check(&c14::normalize()), Ok(()));
    for (index, op) in [
        (sum, Op::Add(p, v)),
        (diff, Op::Sub(p, h)),
        (dt, Op::Mul(v, p)),
        (speed, Op::Div(p, p)),
        (root, Op::Sqrt(p)),
        (pred, Op::Cmp(CmpOp::Lt, p, h)),
        (select, Op::Select(pred, sum, v)),
        (select, Op::Select(p, sum, diff)),
        (
            k,
            Op::Const {
                ty: Ty::F32,
                bits: u64::from(1_f32.to_bits()),
                dim: L,
            },
        ),
    ] {
        let mut changed = program.clone();
        changed.nodes[index].op = op;
        assert_eq!(C::check(&changed), Err(index), "{op:?}");
    }
}

#[test]
fn s1_dimension_rules() {
    rules::<Exact>();
    rules::<Kir>();
}

fn dimension_error(e: Refusal, site: usize, x: Dim, y: Dim) {
    assert_eq!(e.code, RefusalCode::FrobRef250);
    assert_eq!(e.pointer, format!("/C14/node/{site}"));
    assert!(e.message.contains(&format!("node {site}")));
    assert!(e.observed.contains(&x.to_string()), "{}", e.observed);
    assert!(e.required.contains(&y.to_string()), "{}", e.required);
}
#[test]
fn s1_seeded_violation() {
    let mut b = builder();
    let p = b.input("p", Ty::F32, L).unwrap();
    let v = b.input("v", Ty::F32, Dim::VELOCITY).unwrap();
    let h = b.input("h", Ty::F32, T).unwrap();
    let delta = b.mul(v, h, "v h").unwrap();
    let factor = if frob_core::planted!(frob_kir::planted::CATALOG, "nc-0481") {
        b.const_f32(0.5, ONE).unwrap()
    } else {
        h
    };
    let wrong = b.mul(delta, factor, "v h h").unwrap();
    dimension_error(
        b.add(p, wrong, "p + v h h").unwrap_err(),
        5,
        L,
        L.add(T).unwrap(),
    );
    let out = b.add(p, delta, "p + v h").unwrap();
    b.output("x", Ty::F32, L, out);
    assert_eq!(b.build().unwrap().eval_f32(&[3., 4., 0.5]).unwrap(), [5.]);
}
#[test]
fn s1_odd_root() {
    let mut b = builder();
    let grade = if frob_core::planted!(frob_kir::planted::CATALOG, "nc-0482") {
        L.add(L).unwrap()
    } else {
        L
    };
    let x = b.input("length", Ty::F32, grade).unwrap();
    dimension_error(b.sqrt(x, "odd").unwrap_err(), 1, L, ONE);
    let square = b.mul(x, x, "area").unwrap();
    let root = b.sqrt(square, "even").unwrap();
    b.output("out", Ty::F32, L, root);
    assert_eq!(b.build().unwrap().eval_f32(&[3.]).unwrap(), [3.]);
}

fn dual(p: &Program, x: &[f64], v: &[f64]) -> Vec<Dual64<1>> {
    let mut y = Vec::<Dual64<1>>::new();
    for node in &p.nodes {
        let value = match node.op {
            Op::Input { port } => Dual64 {
                re: x[port],
                eps: [v[port]],
            },
            Op::Const {
                bits, ty: Ty::F32, ..
            } => Dual64::constant(f64::from(f32::from_bits(bits as u32))),
            Op::Add(a, b) => y[a] + y[b],
            Op::Sub(a, b) => y[a] - y[b],
            Op::Mul(a, b) => y[a] * y[b],
            Op::Div(a, b) => y[a] / y[b],
            Op::Sqrt(a) => y[a].sqrt(),
            op => panic!("unsupported {op:?}"),
        };
        y.push(value);
    }
    p.outputs.iter().map(|(_, i)| y[*i]).collect()
}

#[test]
fn s2_emitted_rust_vs_symbolic() {
    let pose = k_cay_step_program().unwrap();
    let norm = c14::normalize();
    let mut rng = c14::Draw(seed());
    let samples: Vec<_> = (0..10_000).map(|_| c14::sample(&mut rng)).collect();
    let input: Vec<_> = samples
        .iter()
        .flat_map(|s| s.input.into_iter().chain(s.raw))
        .flat_map(f64::to_le_bytes)
        .collect();
    let outputs = emitted::rational(&input);
    let mut peaks = [0; 2];
    for (k, (s, row)) in samples.iter().zip(outputs.as_chunks::<12>().0).enumerate() {
        for (j, (program, x, truth, words)) in [
            (&pose, s.input.as_slice(), s.pose.as_slice(), &row[..8]),
            (&norm, s.raw.as_slice(), s.unit.as_slice(), &row[8..]),
        ]
        .into_iter()
        .enumerate()
        {
            let directions: Vec<_> = x.iter().map(|_| rng.signed()).collect();
            let forward = dual(program, x, &directions);
            let (jv, _) =
                c14::products(program, x, &directions, &vec![1.; truth.len()], false).unwrap();
            for i in 0..truth.len() {
                let error = if words[i] == truth[i] {
                    0
                } else {
                    words[i].to_bits().abs_diff(truth[i].to_bits())
                };
                assert!(
                    error <= 4 && words[i] == forward[i].re,
                    "{} case={k} x={x:?} output={i} word={} exact={} dual={:?}",
                    program.name,
                    words[i],
                    truth[i],
                    forward[i]
                );
                assert!(
                    (forward[i].eps[0] - jv[i]).abs() <= 64. * f64::EPSILON * jv[i].abs().max(1.)
                );
                peaks[j] = peaks[j].max(error);
            }
        }
    }
    let single = c14::parity(seed(), false).unwrap();
    // A control failure must leave libtest's failure line intact.
    write!(std::io::stdout(), "{}", emitted::artifacts()).unwrap();
    writeln!(
        std::io::stdout(),
        "C14_EXACT cases={} pose={} norm={} single={single}",
        samples.len(),
        peaks[0],
        peaks[1]
    )
    .unwrap();
}

#[test]
fn s3_adjoint_duality_exact() {
    assert!(c14::exact_pair(
        seed(),
        frob_core::planted!(frob_kir::planted::CATALOG, "nc-0483")
    ));
}
#[test]
fn s3_adjoint_duality_float() {
    let bad = frob_core::planted!(frob_kir::planted::CATALOG, "nc-0478");
    let d = c14::duality::<f64>(seed(), 64., bad).unwrap();
    let f = c14::duality::<f32>(seed(), 1e-5, bad).unwrap();
    writeln!(std::io::stdout(), "C14_DUAL double={d} single={f}").unwrap();
}

fn rewrite(source: &Program) -> (Program, Vec<Step>) {
    let mut p = source.clone();
    let mut steps = Vec::new();
    for (i, n) in p.nodes.iter_mut().enumerate() {
        let (verb, tag, x, y, op) = match n.op {
            Op::Add(a, b) if a != b => ("comm-add", "add", a, b, Op::Add(b, a)),
            Op::Mul(a, b) if a != b => ("comm-mul", "mul", a, b, Op::Mul(b, a)),
            _ => continue,
        };
        steps.push(Step {
            rule: verb,
            site: i,
            before: format!("{tag} {x} {y}"),
            after: format!("{tag} {y} {x}"),
        });
        n.op = op;
    }
    (p, steps)
}
fn id(p: &Program) -> String {
    p.content_hash().unwrap().to_hex()
}

fn replay(
    p: &Program,
    from: &str,
    trace: &[Step],
    to: &str,
    bounds: &[(f32, f32)],
) -> Option<Program> {
    let fault = if frob_core::planted!(frob_kir::planted::CATALOG, "nc-0484") {
        Fault::IgnoreSource
    } else if frob_core::planted!(frob_kir::planted::CATALOG, "nc-0485") {
        Fault::OpenRules
    } else if frob_core::planted!(frob_kir::planted::CATALOG, "nc-0486") {
        Fault::DropExport
    } else if frob_core::planted!(frob_kir::planted::CATALOG, "nc-0487") {
        Fault::InputOnly
    } else {
        Fault::None
    };
    c14::trace::check(p, from, trace, to, bounds, fault)
}

#[test]
fn s4_trace_replay() {
    let p = k_cay_step_program().unwrap();
    let (q, mut trace) = rewrite(&p);
    assert!(trace.len() >= 20);
    let (a, b) = (id(&p), id(&q));
    assert_ne!(a, b);
    assert_eq!(replay(&p, &a, &trace, &b, &[]), Some(q));
    assert!(replay(&p, &b, &trace, &b, &[]).is_none());
    assert!(replay(&p, &a, &trace, &a, &[]).is_none());
    writeln!(
        std::io::stdout(),
        "C14_TRACE steps={} from={a} to={b}",
        trace.len()
    )
    .unwrap();
    trace[0].before.push(' ');
    assert!(replay(&p, &a, &trace, &b, &[]).is_none());
    trace[0].before.pop();
    trace[0].after = trace[0].before.clone();
    assert!(replay(&p, &a, &trace, &b, &[]).is_none());
}
#[test]
fn s4_unknown_rule_rejected() {
    let p = k_cay_step_program().unwrap();
    let (q, mut trace) = rewrite(&p);
    trace[0].rule = "distribute";
    assert!(replay(&p, &id(&p), &trace, &id(&q), &[]).is_none());
}
#[test]
fn s4_liveness_and_schedule() {
    let mut b = builder();
    let a = b.input("a", Ty::F32, ONE).unwrap();
    let c = b.input("c", Ty::F32, ONE).unwrap();
    let x = b.add(a, c, "x").unwrap();
    let y = b.mul(a, c, "y").unwrap();
    b.output("sum", Ty::F32, ONE, x);
    b.output("product", Ty::F32, ONE, y);
    let p = b.build().unwrap();
    let mut extra = p.clone();
    extra.nodes.push(p.nodes[x].clone());
    extra.meta.op_counts = OpCounts::from_nodes(&extra.nodes);
    let mut step = Step {
        site: 4,
        rule: "dce",
        before: "add 0 1".into(),
        after: "dead".into(),
    };
    let check = |src: &Program, t: &Step, end: &Program| {
        replay(src, &id(src), std::slice::from_ref(t), &id(end), &[])
    };
    assert_eq!(check(&extra, &step, &p), Some(p.clone()));
    extra.outputs[0].1 = 4;
    assert!(check(&extra, &step, &p).is_none());
    step.rule = "cse";
    step.after = "reuse 2".into();
    assert_eq!(check(&extra, &step, &p), Some(p.clone()));
    step.after = "reuse 3".into();
    assert!(check(&extra, &step, &p).is_none());
    let mut swapped = p.clone();
    swapped.nodes.swap(x, y);
    swapped.outputs[0].1 = y;
    swapped.outputs[1].1 = x;
    step.site = x;
    step.rule = "schedule";
    step.after = "mul 0 1".into();
    assert_eq!(check(&p, &step, &swapped), Some(swapped));
    extra.nodes[y].op = Op::Mul(a, x);
    step.after = "mul 0 2".into();
    assert!(check(&extra, &step, &extra).is_none());
}
#[test]
fn s4_side_condition_rejected() {
    let mut b = builder();
    let x = b.input("x", Ty::F32, ONE).unwrap();
    let half = b.const_f32(0.5, ONE).unwrap();
    let two = b.const_f32(2., ONE).unwrap();
    let m = b.mul(x, half, "half").unwrap();
    let n = b.mul(m, two, "recover").unwrap();
    b.output("value", Ty::F32, ONE, n);
    let p = b.build().unwrap();
    let mut q = p.clone();
    q.outputs[0].1 = x;
    q.nodes.pop();
    q.meta.op_counts = OpCounts::from_nodes(&q.nodes);
    let trace = [Step {
        site: n,
        rule: "pow2-scale",
        before: "mul 2 3".into(),
        after: "reuse 0".into(),
    }];
    let check = |bounds: &[(f32, f32)]| replay(&p, &id(&p), &trace, &id(&q), bounds);
    assert_eq!(
        check(&[(2. * f32::MIN_POSITIVE, f32::MAX)]),
        Some(q.clone())
    );
    let tiny = f32::from_bits(f32::MIN_POSITIVE.to_bits() + 1);
    assert_eq!(p.eval_f32(&[tiny]).unwrap(), [f32::MIN_POSITIVE]);
    assert_eq!(q.eval_f32(&[tiny]).unwrap(), [tiny]);
    assert!(check(&[(tiny, 1.)]).is_none() && check(&[]).is_none());
}
#[test]
fn s5_class_e_bit_equal() {
    emitted::million(seed());
    writeln!(
        std::io::stdout(),
        "C14_BITS count=1000000 kernels=2 formats=2"
    )
    .unwrap();
}
#[test]
fn s6_reassociation_rejected() {
    assert!(c14::trace::reassociation(frob_core::planted!(
        frob_kir::planted::CATALOG,
        "cx-039"
    )));
}

// Polynomial witness for the denominator output of this particular kernel.
// Store four times the rational coefficients, keyed by sorted input numbers.
type Polynomial = std::collections::BTreeMap<Vec<usize>, i64>;
fn denominator() -> Polynomial {
    Polynomial::from([
        (vec![], 4),
        (vec![7, 7, 13, 13], 1),
        (vec![8, 8, 13, 13], 1),
        (vec![9, 9, 13, 13], 1),
    ])
}
fn expand(p: &Program, i: usize) -> Option<Polynomial> {
    match p.nodes[i].op {
        Op::Input { port } => Some(Polynomial::from([(vec![port], 4)])),
        Op::Const {
            bits, ty: Ty::F32, ..
        } => {
            let n = match f32::from_bits(bits as u32) {
                1. => 4,
                0.5 => 2,
                0.25 => 1,
                _ => return None,
            };
            Some(Polynomial::from([(vec![], n)]))
        }
        Op::Add(a, b) => {
            let mut value = expand(p, a)?;
            for (key, x) in expand(p, b)? {
                *value.entry(key).or_default() += x;
            }
            Some(value)
        }
        Op::Mul(a, b) => {
            let mut terms = Polynomial::new();
            let rhs = expand(p, b)?;
            for (key, x) in expand(p, a)? {
                for (other, y) in &rhs {
                    let product = x * y;
                    if product % 4 != 0 {
                        return None;
                    }
                    let mut vars = key.clone();
                    vars.extend_from_slice(other);
                    vars.sort_unstable();
                    *terms.entry(vars).or_default() += product / 4;
                }
            }
            Some(terms)
        }
        _ => None,
    }
}
fn verifies(p: &Program, hash: &str, proof: &Polynomial) -> bool {
    p.typecheck().is_ok()
        && (frob_core::planted!(frob_kir::planted::CATALOG, "nc-0489") || id(p) == hash)
        && proof == &denominator()
        && p.outputs
            .get(4)
            .is_some_and(|(port, i)| port.name == "d" && expand(p, *i).as_ref() == Some(proof))
}
#[test]
fn s7_certificate_binding() {
    let mut program = k_cay_step_program().unwrap();
    let hash = id(&program);
    let proof = denominator();
    assert!(verifies(&program, &hash, &proof));
    let mut edited = proof.clone();
    *edited.get_mut(&vec![7, 7, 13, 13]).unwrap() = 2;
    assert!(!verifies(&program, &hash, &edited));
    c14::corrupt_half(&mut program);
    // Half does not occur in d. The polynomial still holds, so only the
    // binding to the entire graph can detect this coefficient change.
    assert_eq!(expand(&program, program.outputs[4].1), Some(proof.clone()));
    assert!(!verifies(&program, &hash, &proof));
    let mut invalid = k_cay_step_program().unwrap();
    for node in &mut invalid.nodes {
        if let Op::Const { bits, .. } = &mut node.op
            && *bits == u64::from(0.25_f32.to_bits())
        {
            *bits = u64::from(0.5_f32.to_bits());
        }
    }
    assert!(!verifies(&invalid, &id(&invalid), &proof));
}

// Fixed schedule, scalar registers, one spill slot per value over the
// register budget. These are derivation estimates, not device counters.
fn admit(
    p: &Program,
    registers: usize,
    stack: usize,
    fuel: usize,
    steps: usize,
) -> Result<(), &'static str> {
    if steps > fuel {
        return Err("rewrite fuel");
    }
    let mut last: Vec<_> = (0..p.nodes.len()).collect();
    let mut operations = 0;
    for (i, n) in p.nodes.iter().enumerate() {
        match n.op {
            Op::Input { .. } | Op::Const { .. } => continue,
            Op::Add(a, b) | Op::Sub(a, b) | Op::Mul(a, b) | Op::Div(a, b) => {
                last[a] = i;
                last[b] = i;
            }
            Op::Sqrt(a) => last[a] = i,
            _ => return Err("outside arithmetic profile"),
        }
        operations += 1;
        if operations
            > 8192 + usize::from(frob_core::planted!(frob_kir::planted::CATALOG, "nc-0490"))
        {
            return Err("expression size 8192");
        }
    }
    for (_, i) in &p.outputs {
        last[*i] = p.nodes.len();
    }
    let mut dying = vec![0; last.len() + 1];
    for i in last {
        dying[i] += 1_usize;
    }
    let mut live = 0_usize;
    for count in dying.into_iter().take(p.nodes.len()) {
        live += 1;
        if live > registers && stack == 0 {
            return Err("register pressure");
        }
        if live.saturating_sub(registers) * 4 > stack {
            return Err("stack bytes");
        }
        live -= count;
    }
    Ok(())
}
#[test]
fn s8_caps() {
    let chain = |n| {
        let mut b = builder();
        let x = b.input("x", Ty::F32, ONE).unwrap();
        let mut out = x;
        for _ in 0..n {
            out = b.add(out, x, "accumulate").unwrap();
        }
        b.output("sum", Ty::F32, ONE, out);
        b.build().unwrap()
    };
    assert_eq!(admit(&chain(8192), 3, 0, 0, 0), Ok(()));
    assert_eq!(admit(&chain(8193), 3, 0, 0, 0), Err("expression size 8192"));
    for p in [k_cay_step_program().unwrap(), c14::normalize()] {
        let steps = rewrite(&p).1.len();
        assert_eq!(admit(&p, 64, 0, steps, steps), Ok(()));
        assert_eq!(admit(&p, 1, 0, steps, steps), Err("register pressure"));
        assert_eq!(admit(&p, 1, 4, steps, steps), Err("stack bytes"));
        assert_eq!(admit(&p, 64, 0, steps - 1, steps), Err("rewrite fuel"));
    }
}

struct Manifest {
    derivative_of: Option<String>,
    exception: Option<(&'static str, &'static str)>,
}
impl Manifest {
    fn covers(&self, p: &Program) -> bool {
        match (&self.derivative_of, self.exception) {
            (Some(key), None) => {
                key == &id(p)
                    && p.nodes.iter().all(|n| {
                        matches!(
                            n.op,
                            Op::Input { .. }
                                | Op::Const { .. }
                                | Op::Add(..)
                                | Op::Sub(..)
                                | Op::Mul(..)
                                | Op::Div(..)
                                | Op::Sqrt(..)
                        )
                    })
            }
            (None, Some((reason, estimator))) => {
                !reason.trim().is_empty()
                    && (frob_core::planted!(frob_kir::planted::CATALOG, "nc-0491")
                        || !estimator.trim().is_empty())
            }
            _ => false,
        }
    }
}
#[test]
fn s9_adjoint_or_excuse() {
    let step = k_cay_step_program().unwrap();
    let norm = c14::normalize();
    for p in [&step, &norm] {
        let mut entry = Manifest {
            derivative_of: Some(id(p)),
            exception: None,
        };
        assert!(entry.covers(p));
        assert!(!entry.covers(if p == &step { &norm } else { &step }));
        entry.derivative_of = None;
        assert!(!entry.covers(p));
        entry.exception = Some(("discontinuous regime", ""));
        assert!(!entry.covers(p));
        entry.exception = Some(("discontinuous regime", "score function"));
        assert!(entry.covers(p));
    }
}
