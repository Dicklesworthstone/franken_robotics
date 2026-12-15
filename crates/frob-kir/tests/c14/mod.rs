//! C-14 host reference, shared with the G0 and G2 selectors.
use frob_core::evidence::DetClass;
use frob_kir::ir::{Dim, Op, Program, ProgramBuilder, Ty};
use std::ops::{Add, Div, Mul, Sub};

pub mod trace;

pub fn normalize() -> Program {
    let mut b = ProgramBuilder::new("K-normalize", "C-14", DetClass::D2PerBackend);
    let q = ["w", "x", "y", "z"].map(|s| b.input(s, Ty::F32, Dim::DIMENSIONLESS).unwrap());
    let [ww, xx, yy, zz] = q.map(|i| b.mul(i, i, "square").unwrap());
    let mut n = ww;
    for i in [xx, yy, zz] {
        n = b.add(n, i, "partial norm").unwrap();
    }
    let root = b.sqrt(n, "norm").unwrap();
    for (name, i) in ["qw", "qx", "qy", "qz"].into_iter().zip(q) {
        let out = b.div(i, root, name).unwrap();
        b.output(name, Ty::F32, Dim::DIMENSIONLESS, out);
    }
    b.build().unwrap()
}

pub fn double(mut p: Program) -> Program {
    for port in p
        .inputs
        .iter_mut()
        .chain(p.outputs.iter_mut().map(|(o, _)| o))
    {
        assert_eq!(port.ty, Ty::F32);
        port.ty = Ty::F64;
    }
    for node in &mut p.nodes {
        assert_eq!(node.ty, Ty::F32);
        node.ty = Ty::F64;
        if let Op::Const { bits, ty, .. } = &mut node.op {
            *bits = f64::from(f32::from_bits(*bits as u32)).to_bits();
            *ty = Ty::F64;
        }
    }
    p.typecheck().unwrap();
    p
}

pub struct Draw(pub u64);
impl Draw {
    pub fn next_word(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 32) as u32
    }

    pub fn integer(&mut self) -> i64 {
        i64::from(self.next_word() % 9) - 4
    }

    pub fn signed(&mut self) -> f64 {
        f64::from(self.next_word() as i32) / 2147483648.
    }
}

fn cross([a, b, c]: [i64; 3], [x, y, z]: [i64; 3]) -> [i64; 3] {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}
fn dot(a: [i64; 3], b: [i64; 3]) -> i64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

// Quaternion sandwich with denominators cleared. R(q) x = rotate(q,x) / |q|².
fn rotate([s, i, j, k]: [i64; 4], x: [i64; 3]) -> [i64; 3] {
    let u = [i, j, k];
    let c = cross(u, x);
    std::array::from_fn(|t| (s * s - dot(u, u)) * x[t] + 2 * (u[t] * dot(u, x) + s * c[t]))
}

pub fn exact_pair(seed: u64, omit_conjugate: bool) -> bool {
    let mut rng = Draw(seed);
    (0..1000).all(|_| {
        let q = [5, rng.integer(), rng.integer(), rng.integer()];
        let v = std::array::from_fn(|_| rng.integer());
        let w = std::array::from_fn(|_| rng.integer());
        let [s, i, j, k] = q;
        let adjoint = if omit_conjugate { q } else { [s, -i, -j, -k] };
        dot(rotate(q, v), w) == dot(v, rotate(adjoint, w))
    })
}

// Binary rationals q=Q/2, h=1/8, w and v integral. For Q with four
// unit entries the rotation is a signed permutation. The exact final
// division is the only rounding in the reference. Positions stay away
// from cancellation so the comparison is in actual output ulps.
pub struct Sample {
    pub input: [f64; 14],
    pub pose: [f64; 8],
    pub raw: [f64; 4],
    pub unit: [f64; 4],
}

pub fn sample(rng: &mut Draw) -> Sample {
    let sign = |r: &mut Draw| if r.next_word() & 1 == 0 { 1_i64 } else { -1 };
    let q = std::array::from_fn(|_| sign(rng));
    let p: [i64; 3] = std::array::from_fn(|_| sign(rng) * (8 + rng.integer()));
    let w: [i64; 3] = std::array::from_fn(|_| rng.integer());
    let v: [i64; 3] = std::array::from_fn(|_| rng.integer());
    let [s, i, j, k] = q;
    let t = [i, j, k];
    let r = cross(t, w);
    let d = 256 + dot(w, w);
    let c = cross(w, v);
    let u = std::array::from_fn(|a| 256 * v[a] + 16 * c[a] + w[a] * dot(w, v));
    let displacement = rotate(q, u);
    let mut pose = [0.; 8];
    pose[0] = (16 * s - dot(t, w)) as f64 / 32.;
    pose[4] = d as f64 / 256.;
    for a in 0..3 {
        pose[a + 1] = (16 * t[a] + s * w[a] + r[a]) as f64 / 32.;
        pose[a + 5] = (32 * d * p[a] + displacement[a]) as f64 / (32 * d) as f64;
    }
    let mut input = [0.; 14];
    input[..4].copy_from_slice(&q.map(|x| x as f64 / 2.));
    for (offset, x) in [(4, p), (7, w), (10, v)] {
        input[offset..offset + 3].copy_from_slice(&x.map(|z| z as f64));
    }
    input[13] = 0.125;
    // 1² + 2² + 2² + 4² = 25. Vary the order, signs and binary scale.
    let mut base = [1., 2., 2., 4.];
    base.rotate_left((rng.next_word() % 4) as usize);
    let scale = 2_f64.powi(rng.integer() as i32);
    let signed = base.map(|a| a * sign(rng) as f64);
    Sample {
        input,
        pose,
        raw: signed.map(|x| x * scale),
        unit: signed.map(|x| x / 5.),
    }
}

pub fn corrupt_half(p: &mut Program) {
    let node = p.nodes.iter_mut().find(|n| matches!(n.op, Op::Const {bits,ty:Ty::F32,..} if bits==u64::from(0.5_f32.to_bits()))).unwrap();
    if let Op::Const { bits, .. } = &mut node.op {
        *bits = u64::from(0.25_f32.to_bits());
    }
}

pub fn host_step(input: [f32; 14]) -> [f32; 8] {
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n] = input;
    let (s, x, y, z, r, px, py, pz) =
        frob_kir::cay_step::k_cay_step_body(a, b, c, d, e, f, g, h, i, j, k, l, m, n);
    [s, x, y, z, r, px, py, pz]
}

pub fn parity(seed: u64, mutate: bool) -> Result<u32, String> {
    let mut program = frob_kir::cay_step::k_cay_step_program().unwrap();
    if mutate {
        corrupt_half(&mut program);
    }
    let mut rng = Draw(seed);
    let mut peak = 0;
    for index in 0..10_000 {
        let s = sample(&mut rng);
        let inputs = s.input.map(|v| v as f32);
        let computed = program.eval_f32(&inputs)?;
        for (j, (a, b)) in host_step(inputs).into_iter().zip(s.pose).enumerate() {
            if a.to_bits() != computed[j].to_bits() {
                return Err(format!(
                    "word mismatch case={index} output={j} inputs={inputs:?} emitted={a:?} IR={:?}",
                    computed[j]
                ));
            }
            let reference = b as f32;
            let error = if a == reference {
                0
            } else {
                a.to_bits().abs_diff(reference.to_bits())
            };
            if error > 4 {
                return Err(format!(
                    "rational mismatch case={index} output={j} inputs={inputs:?} observed={a} expected={reference}"
                ));
            }
            peak = peak.max(error);
        }
    }
    Ok(peak)
}

pub trait Scalar:
    Copy + Into<f64> + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self>
{
    fn cast(x: f64) -> Self;
    fn root(self) -> Self;
    fn error_unit(scale: f64) -> f64;
}
impl Scalar for f64 {
    fn error_unit(scale: f64) -> f64 {
        // EPSILON * scale can allow almost twice the specified 64 ulp.
        scale.next_up() - scale
    }
    fn cast(x: f64) -> Self {
        x
    }
    fn root(self) -> Self {
        self.sqrt()
    }
}
impl Scalar for f32 {
    fn error_unit(scale: f64) -> f64 {
        scale
    }
    fn cast(x: f64) -> Self {
        x as Self
    }
    fn root(self) -> Self {
        self.sqrt()
    }
}

// Differentiate the graph in program order, then propagate the covector
// backwards without materializing the Jacobian. Accumulate repeated uses.
pub fn products<T: Scalar>(
    p: &Program,
    x: &[T],
    v: &[T],
    w: &[T],
    bad: bool,
) -> Result<(Vec<T>, Vec<T>), String> {
    if x.len() != p.inputs.len() || v.len() != x.len() || w.len() != p.outputs.len() {
        return Err(format!("{} derivative port count mismatch", p.name));
    }
    let z = T::cast(0.);
    let mut y = vec![z; p.nodes.len()];
    let mut tangent = y.clone();
    let mut covector = y.clone();
    let mut pullback = vec![z; x.len()];
    for (i, node) in p.nodes.iter().enumerate() {
        let (value, delta) = match node.op {
            Op::Input { port } => (x[port], v[port]),
            Op::Const {
                bits, ty: Ty::F32, ..
            } => (T::cast(f64::from(f32::from_bits(bits as u32))), z),
            Op::Add(a, b) => (y[a] + y[b], tangent[a] + tangent[b]),
            Op::Sub(a, b) => (y[a] - y[b], tangent[a] - tangent[b]),
            Op::Mul(a, b) => (y[a] * y[b], tangent[a] * y[b] + y[a] * tangent[b]),
            Op::Div(a, b) => {
                let f = y[a] / y[b];
                (f, (tangent[a] - f * tangent[b]) / y[b])
            }
            Op::Sqrt(a) => {
                let f = y[a].root();
                (f, tangent[a] / (T::cast(2.) * f))
            }
            other => {
                return Err(format!(
                    "{} node {i} has no derivative for {other:?}",
                    p.name
                ));
            }
        };
        y[i] = value;
        tangent[i] = delta;
    }
    for ((_, i), weight) in p.outputs.iter().zip(w) {
        covector[*i] = covector[*i] + *weight;
    }
    let mut flipped = false;
    for (i, node) in p.nodes.iter().enumerate().rev() {
        let g = covector[i];
        match node.op {
            Op::Input { port } => pullback[port] = pullback[port] + g,
            Op::Const { .. } => {}
            Op::Add(a, b) => {
                covector[a] = covector[a] + g;
                if bad && !flipped {
                    covector[b] = covector[b] - g;
                    flipped = true;
                } else {
                    covector[b] = covector[b] + g;
                }
            }
            Op::Sub(a, b) => {
                covector[a] = covector[a] + g;
                covector[b] = covector[b] - g;
            }
            Op::Mul(a, b) => {
                covector[a] = covector[a] + g * y[b];
                covector[b] = covector[b] + g * y[a];
            }
            Op::Div(a, b) => {
                covector[a] = covector[a] + g / y[b];
                covector[b] = covector[b] - (g / y[b]) * y[i];
            }
            Op::Sqrt(a) => covector[a] = covector[a] + g / (T::cast(2.) * y[i]),
            other => return Err(format!("{} node {i} has no pullback for {other:?}", p.name)),
        }
    }
    Ok((
        p.outputs.iter().map(|(_, i)| tangent[*i]).collect(),
        pullback,
    ))
}

pub fn duality<T: Scalar>(seed: u64, tol: f64, bad: bool) -> Result<f64, String> {
    let mut rng = Draw(seed);
    let mut peak = 0_f64;
    for program in [
        frob_kir::cay_step::k_cay_step_program().unwrap(),
        normalize(),
    ] {
        for k in 0..1000 {
            let s = sample(&mut rng);
            let inputs = if program.inputs.len() == 4 {
                s.raw.as_slice()
            } else {
                s.input.as_slice()
            };
            let x: Vec<_> = inputs.iter().copied().map(T::cast).collect();
            let mut directions = |n| (0..n).map(|_| T::cast(rng.signed())).collect::<Vec<_>>();
            let v = directions(x.len());
            let w = directions(program.outputs.len());
            let (jv, jtw) = products(&program, &x, &v, &w, bad)?;
            let dot = |a: &[T], b: &[T]| {
                a.iter()
                    .zip(b)
                    .fold((T::cast(0.), 0.), |(sum, abs), (a, b)| {
                        let term = *a * *b;
                        (sum + term, abs + Into::<f64>::into(term).abs())
                    })
            };
            let (left, l) = dot(&jv, &w);
            let (right, r) = dot(&v, &jtw);
            let scale = l + r;
            let error = (left.into() - right.into()).abs();
            let unit = T::error_unit(scale);
            if !error.is_finite() || !unit.is_finite() || error > tol * unit {
                return Err(format!(
                    "duality {} case={k} x={inputs:?} error={error} scale={scale}",
                    program.name
                ));
            }
            if unit > 0. {
                peak = peak.max(error / unit);
            }
        }
    }
    Ok(peak)
}
