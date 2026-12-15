//! T-27 reference checker. The optimizer lives in laws_c14.rs. Only the
//! KIR data model, canonical hash and this proof record cross that boundary.
use frob_kir::ir::{Dim, Op, OpCounts, Program, Ty};

#[derive(Clone)]
pub struct Step {
    pub rule: &'static str,
    pub site: usize,
    pub before: String,
    pub after: String,
}

fn index(word: &str) -> Option<usize> {
    let n = word.parse::<usize>().ok()?;
    (n.to_string() == word).then_some(n)
}

// Canonical ordered operands, no implicit sorting or aliases.
fn parse(line: &str) -> Option<Op> {
    let mut parts = line.split(' ');
    let tag = parts.next()?;
    let a = index(parts.next()?)?;
    let b = index(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    match tag {
        "add" => Some(Op::Add(a, b)),
        "mul" => Some(Op::Mul(a, b)),
        _ => None,
    }
}

fn renumber(p: &mut Program, map: impl Fn(usize) -> Option<usize>) -> Option<()> {
    for node in &mut p.nodes {
        match &mut node.op {
            Op::Input { .. } | Op::Const { .. } => {}
            Op::Add(a, b)
            | Op::Sub(a, b)
            | Op::Mul(a, b)
            | Op::Div(a, b)
            | Op::Min(a, b)
            | Op::Max(a, b)
            | Op::Cmp(_, a, b) => {
                *a = map(*a)?;
                *b = map(*b)?;
            }
            Op::Sqrt(a) | Op::Abs(a) | Op::Neg(a) => *a = map(*a)?,
            Op::Select(pred, a, b) => {
                *pred = map(*pred)?;
                *a = map(*a)?;
                *b = map(*b)?;
            }
        }
    }
    for (_, out) in &mut p.outputs {
        *out = map(*out)?;
    }
    Some(())
}

fn eliminate(p: &mut Program, site: usize, reuse: Option<usize>) -> Option<()> {
    if reuse.is_some_and(|i| i >= site) {
        return None;
    }
    p.nodes.remove(site);
    renumber(p, |i| match i.cmp(&site) {
        std::cmp::Ordering::Less => Some(i),
        std::cmp::Ordering::Equal => reuse,
        std::cmp::Ordering::Greater => Some(i - 1),
    })?;
    p.meta.op_counts = OpCounts::from_nodes(&p.nodes);
    Some(())
}

// Prove a restricted but non-vacuous power-of-two rule. Only a direct
// binary32 input with an independently supplied range can be eliminated.
fn scaled_input(p: &Program, i: usize, bounds: &[(f32, f32)], fault: Fault) -> Option<usize> {
    let unpack = |n: usize, k: f32| {
        let Op::Mul(a, b) = p.nodes[n].op else {
            return None;
        };
        let constant = Op::Const {
            bits: u64::from(k.to_bits()),
            ty: Ty::F32,
            dim: Dim::DIMENSIONLESS,
        };
        if p.nodes[a].op == constant {
            Some(b)
        } else if p.nodes[b].op == constant {
            Some(a)
        } else {
            None
        }
    };
    let x = unpack(unpack(i, 2.)?, 0.5)?;
    let Op::Input { port } = p.nodes[x].op else {
        return None;
    };
    let &(lo, hi) = bounds.get(port)?;
    let limit = if fault == Fault::InputOnly {
        f32::MIN_POSITIVE
    } else {
        2. * f32::MIN_POSITIVE
    };
    (lo.is_finite() && hi.is_finite() && lo <= hi && (lo >= limit || hi <= -limit)).then_some(x)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    None,
    IgnoreSource,
    OpenRules,
    DropExport,
    InputOnly,
}

fn apply(p: &mut Program, s: &Step, bounds: &[(f32, f32)], fault: Fault) -> Option<()> {
    let i = s.site;
    let op = p.nodes.get(i)?.op;
    if parse(&s.before)? != op {
        return None;
    }
    let rule = match (fault, s.rule, op) {
        (Fault::OpenRules, "distribute", Op::Add(..)) => "comm-add",
        (Fault::OpenRules, "distribute", Op::Mul(..)) => "comm-mul",
        _ => s.rule,
    };
    match (rule, op) {
        ("comm-add", Op::Add(a, b)) | ("comm-mul", Op::Mul(a, b)) => {
            let reversed = match op {
                Op::Add(..) => Op::Add(b, a),
                _ => Op::Mul(b, a),
            };
            if a == b || parse(&s.after)? != reversed {
                return None;
            }
            p.nodes[i].op = reversed;
        }
        ("dce", _) if s.after == "dead" => {
            if fault == Fault::DropExport
                && let Some(previous) = p.nodes[..i].iter().position(|n| n.op == op)
            {
                for (_, out) in &mut p.outputs {
                    if *out == i {
                        *out = previous;
                    }
                }
            }
            eliminate(p, i, None)?;
        }
        ("cse", _) => {
            let from = index(s.after.strip_prefix("reuse ")?)?;
            if p.nodes.get(from)?.op != op {
                return None;
            }
            eliminate(p, i, Some(from))?;
        }
        ("pow2-scale", Op::Mul(..)) => {
            let input = scaled_input(p, i, bounds, fault)?;
            if index(s.after.strip_prefix("reuse ")?)? != input {
                return None;
            }
            eliminate(p, i, Some(input))?;
        }
        ("schedule", _) => {
            let other = i + 1;
            if p.nodes.get(other)?.op != parse(&s.after)? {
                return None;
            }
            p.nodes.swap(i, other);
            renumber(p, |j| {
                Some(if j == i {
                    other
                } else if j == other {
                    i
                } else {
                    j
                })
            })?;
            // A dependency across the swap now points forward and fails typecheck.
        }
        _ => return None,
    }
    p.typecheck().ok()
}

pub fn replay(
    source: &Program,
    from: &str,
    steps: &[Step],
    to: &str,
    bounds: &[(f32, f32)],
) -> Option<Program> {
    check(source, from, steps, to, bounds, Fault::None)
}

pub fn check(
    source: &Program,
    from: &str,
    steps: &[Step],
    to: &str,
    bounds: &[(f32, f32)],
    fault: Fault,
) -> Option<Program> {
    source.typecheck().ok()?;
    if fault != Fault::IgnoreSource && source.content_hash().ok()?.to_hex() != from {
        return None;
    }
    let mut p = source.clone();
    for s in steps {
        apply(&mut p, s, bounds, fault)?;
    }
    (p.content_hash().ok()?.to_hex() == to).then_some(p)
}

pub fn reassociation(misclassify: bool) -> bool {
    use frob_core::evidence::DetClass;
    use frob_kir::ir::ProgramBuilder;
    let build = |left: bool| {
        let mut b = ProgramBuilder::new("sum", "C-14", DetClass::D0Exact);
        let [x, y, z] =
            ["a", "b", "c"].map(|name| b.input(name, Ty::F32, Dim::DIMENSIONLESS).unwrap());
        let (first, last) = if left { (x, z) } else { (z, x) };
        let sum = b.add(first, y, "pair").unwrap();
        let out = b.add(sum, last, "total").unwrap();
        b.output("out", Ty::F32, Dim::DIMENSIONLESS, out);
        b.build().unwrap()
    };
    let (left, right) = (build(true), build(false));
    let input = [1e8, -1e8, 1.];
    let step = Step {
        rule: "reassociate",
        site: 3,
        before: "add 0 1".into(),
        after: "add 1 2".into(),
    };
    let from = left.content_hash().unwrap().to_hex();
    let to = right.content_hash().unwrap().to_hex();
    // CX-039 substitutes an equality check over exact integers for bit equality.
    let admitted = if misclassify {
        let [a, b, c] = input.map(|v| v as i64);
        (a + b) + c == a + (b + c)
    } else {
        replay(&left, &from, &[step], &to, &[]).is_some()
    };
    left.eval_f32(&input).unwrap() == [1.] && right.eval_f32(&input).unwrap() == [0.] && !admitted
}
