//! C-02. Production actions, an independent exact implementation and
//! convention mutants. See docs/math/C-02.md for the error scales.
#![forbid(unsafe_code)]
#[path = "support/c02.rs"]
mod c02;
#[path = "support/c02_exact.rs"]
mod exact;
#[path = "support/c02_frames.rs"]
pub mod frames;
#[path = "support/marrow.rs"]
mod marrow;
use c02::{Maps, components, fixtures, pose};
use frob_core::json::{Limits, admit};
use frob_lie::{
    LieAlgebra, LieError, RotationChart, Se3, Se3Ops, Twist, Vec3, Wrench, reference as r, twist,
};
use marrow::TestF32 as F;
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

fn push(g: Se3, w: Wrench) -> Wrench {
    if frob_core::planted!(frob_lie::planted::CATALOG, "cx-020") {
        c02::wrong_map(g, w)
    } else if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0459") {
        g.pullback_wrench(w).unwrap()
    } else {
        g.load(w)
    }
}
fn coad(x: Twist, w: Wrench) -> Wrench {
    let u = x.coad(w);
    if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0457") {
        Wrench::new(u.torque.scale(-1.), u.force.scale(-1.))
    } else {
        u
    }
}
fn reflect([a, b, c, x, y, z]: [f64; 6]) -> [f64; 6] {
    if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0462") {
        [a, -b, c, x, -y, z]
    } else {
        [-a, b, -c, x, -y, z]
    }
}
fn vector([a, b, c]: [f64; 3]) -> Vec3 {
    Vec3::new(a, b, c)
}
fn motion([a, b, c, x, y, z]: [f64; 6]) -> Twist {
    twist(vector([a, b, c]), vector([x, y, z]))
}
fn load([a, b, c, x, y, z]: [f64; 6]) -> Wrench {
    Wrench::new(vector([a, b, c]), vector([x, y, z]))
}
fn max<const N: usize>(a: [f64; N]) -> f64 {
    a.into_iter().map(f64::abs).fold(0., f64::max)
}
fn f(v: f64) -> F {
    F(v as f32)
}

#[test]
fn s1_ad_functor_exact() {
    exact::laws()
}

#[test]
fn s1_ad_functor_float() {
    assert!(c02::functor(Se3::motion));
    let source = marrow::load_fixture();
    assert_eq!(source.records_blake3.len(), 64);
    let seed =
        std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse::<u64>().expect("decimal seed"));
    let mut state = seed;
    let mut random = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 32) as u32 as f64 / 2147483648.) - 1.
    };
    let mut peak = [0.0_f64; 2];
    for i in 0..1_000_000 {
        // Replay the complete oracle first. Then pair poses in a Cartesian
        // grid, varying twists and loads independently on each pass.
        let a = &source.records[i % 1000];
        let b = &source.records[(i % 1000 + i / 1000) % 1000];
        let mut q = std::array::from_fn(|k| f64::from_bits(a[k]));
        let p = std::array::from_fn(|k| f64::from_bits(a[4 + k]));
        let u = std::array::from_fn(|k| f64::from_bits(b[7 + k]));
        let t = std::array::from_fn(|k| f64::from_bits(b[11 + k]));
        if i == 1000 {
            q = [1., f64::MIN_POSITIVE, 0., 0.];
        }
        if i == 1001 {
            q = [1., f64::from(f32::MIN_POSITIVE), 0., 0.];
        }
        let mut sample = |offset: usize| {
            std::array::from_fn(|k| {
                if i < 1000 {
                    f64::from_bits(a[offset + k])
                } else {
                    random()
                }
            })
        };
        let x = sample(38);
        let y = sample(44);
        let w = sample(50);
        let (g, h) = (pose(q, p), pose(u, t));
        let (xi, eta, mu) = (motion(x), motion(y), load(w));
        let ax = g.motion(xi);
        let wx = push(g, mu);
        let pair = mu.pairing(xi);
        let (q32, p32, u32, t32) = (q.map(f), p.map(f), u.map(f), t.map(f));
        let (x32, y32, w32) = (x.map(f), y.map(f), w.map(f));
        let (qu, pt) = r::se3_compose(q32, p32, u32, t32);
        let ax32 = r::se3_adjoint_twist(q32, p32, x32);
        let wx32 = r::se3_coadjoint_wrench(q32, p32, w32);
        // Scale by the inputs to the operation, including the two terms
        // that cancel for power at a remote origin (PO-MARROW-01).
        let (sx, sy, sw) = (max(x).max(1.), max(y).max(1.), max(w).max(1.));
        let mut check = |law: &str,
                         component: usize,
                         precision: usize,
                         a: f64,
                         b: f64,
                         scale: f64| {
            let eps = [f64::EPSILON, f64::from(f32::EPSILON)][precision];
            let error = (a - b).abs() / (eps * scale.max(a.abs()).max(b.abs()));
            assert!(
                error <= [64., 16.][precision],
                "{law} seed={seed} i={i} component={component} precision={precision} lhs={a} rhs={b} ulp={error} q={q:?} p={p:?} u={u:?} t={t:?} xi={x:?} eta={y:?} w={w:?}"
            );
            peak[precision] = peak[precision].max(error);
        };
        let mut compare =
            |law: &str, a: [f64; 6], b: [f64; 6], c: [F; 6], d: [F; 6], scale: f64| {
                for j in 0..6 {
                    check(law, j, 0, a[j], b[j], scale);
                    check(law, j, 1, c[j].0.into(), d[j].0.into(), scale);
                }
            };
        compare(
            "S1",
            g.compose(h).unwrap().motion(xi).to_array(),
            g.motion(h.motion(xi)).to_array(),
            r::se3_adjoint_twist(qu, pt, x32),
            r::se3_adjoint_twist(q32, p32, r::se3_adjoint_twist(u32, t32, x32)),
            (1. + max(p) + max(t)) * sx,
        );
        compare(
            "S1 bracket",
            g.motion(LieAlgebra::bracket(xi, eta)).to_array(),
            LieAlgebra::bracket(ax, g.motion(eta)).to_array(),
            r::se3_adjoint_twist(q32, p32, r::se3_bracket(x32, y32)),
            r::se3_bracket(ax32, r::se3_adjoint_twist(q32, p32, y32)),
            (1. + max(p)) * sx * sy,
        );
        let ad32 = r::se3_adjoint_matrix(q32, p32);
        let transpose32 = std::array::from_fn(|i| std::array::from_fn(|j| ad32[j][i]));
        compare(
            "S1 transpose",
            g.adjoint().transpose().apply_wrench(wx).to_array(),
            w,
            r::mat6_apply(transpose32, wx32),
            w32,
            (1. + max(p)) * sw,
        );
        let rx = reflect(x);
        let ry = reflect(y);
        compare(
            "S4 bracket",
            reflect(LieAlgebra::bracket(xi, eta).to_array()),
            LieAlgebra::bracket(motion(rx), motion(ry)).to_array(),
            reflect(r::se3_bracket(x32, y32).map(|v| v.0 as f64)).map(f),
            r::se3_bracket(rx.map(f), ry.map(f)),
            sx * sy,
        );
        let power_scale = (1. + max(p)) * sx * sw;
        check("S2", 0, 0, wx.pairing(ax), pair, power_scale);
        check(
            "S2",
            0,
            1,
            r::se3_pair(ax32, wx32).0.into(),
            r::se3_pair(x32, w32).0.into(),
            power_scale,
        );
        check(
            "S3",
            0,
            0,
            coad(xi, mu).pairing(eta),
            mu.pairing(LieAlgebra::bracket(xi, eta)),
            sx * sy * sw,
        );
        check(
            "S3",
            0,
            1,
            r::se3_pair(y32, r::se3_coad(x32, w32)).0.into(),
            r::se3_pair(r::se3_bracket(x32, y32), w32).0.into(),
            sx * sy * sw,
        );
        check(
            "S4",
            0,
            0,
            load(reflect(w)).pairing(motion(rx)),
            pair,
            sx * sw,
        );
        check(
            "S4",
            0,
            1,
            r::se3_pair(rx.map(f), reflect(w).map(f)).0.into(),
            r::se3_pair(x32, w32).0.into(),
            sx * sw,
        );
    }
    writeln!(
        std::io::stdout(),
        "C02_FLOAT seed={seed} count=1000000 f64_ulp={} f32_ulp={} source={}",
        peak[0],
        peak[1],
        source.path.display()
    )
    .unwrap();
}

#[test]
fn s1_coadjoint_is_inverse_transpose() {
    let (g, h, _, _) = fixtures();
    for a in [g, h, g.compose(h).unwrap()] {
        for j in 0..6 {
            let w = load(std::array::from_fn(|i| if i == j { 1. } else { 0. }));
            let y = push(a, w);
            // Derive the transpose independently. Pullback is implemented
            // using inverse push, so mutating both could cancel the defect.
            let transpose = a.adjoint().transpose();
            assert_eq!(transpose.apply_wrench(y).to_array(), w.to_array());
            assert_eq!(push(a, transpose.apply_wrench(w)).to_array(), w.to_array());
            assert_eq!(
                a.pullback_wrench(w).unwrap().to_array(),
                transpose.apply_wrench(w).to_array()
            );
        }
    }
}
#[test]
fn s2_pairing_invariant() {
    assert!(c02::power(Se3::motion, push));
    let (g, _, x, w) = fixtures();
    assert_eq!(push(g, w).pairing(g.motion(x)), 5.);
}
#[test]
fn planar_two_link() {
    let force = load([0., 0., 0., 10., 0., 0.]);
    let mut power = 0.;
    let mut tool = Twist::zero();
    for (x, rate) in [(0.4, 0.2), (0., -0.1)] {
        let point = pose([1., 0., 0., 0.], [-x, -0.3, 0.]);
        let axis = motion([0., 0., 1., 0., 0., 0.]);
        let v = point.motion(axis);
        let tau = push(point.inverse().unwrap(), force).pairing(axis);
        assert!((tau + 3.).abs() < 1e-12 && (force.pairing(v) + 3.).abs() < 1e-12);
        power += rate * tau;
        tool = tool.plus(v.scale(rate));
    }
    assert!((power + 0.3).abs() < 1e-12 && (force.pairing(tool) + 0.3).abs() < 1e-12);
}
#[test]
fn s3_coad_dual() {
    let (_, _, x, w) = fixtures();
    let y = motion([0., 1., 0., 1., 0., 0.]);
    assert_eq!(coad(x, w).pairing(y), w.pairing(LieAlgebra::bracket(x, y)));
}
#[test]
fn free_body_momentum() {
    let x = motion([1., 1., 0., 0., 0., 0.]);
    let mu = load([1., 2., 0., 0., 0., 0.]);
    let rate = coad(x, mu).torque;
    assert_eq!(x.angular.dot(rate), 0.);
    assert_eq!(rate.z, -1.);
    assert_eq!((rate + x.angular.cross(mu.torque)).norm(), 0.);
    assert_eq!((rate.scale(-1.) + x.angular.cross(mu.torque)).z, 2.);
}
#[test]
fn moving_body_energy() {
    // Unit mass, principal moments 1, 2, 3 at the centre of mass.
    let (g, h, x, _) = fixtures();
    let momentum = load([0., 2., 6., 3., 4., 5.]);
    let twice_energy = momentum.pairing(x);
    assert_eq!(twice_energy, 64.);
    for frame in [g, h, g.compose(h).unwrap()] {
        assert_eq!(push(frame, momentum).pairing(frame.motion(x)), twice_energy);
    }
}
#[test]
fn s4_parity_preserves() {
    let (_, _, x, w) = fixtures();
    let y = motion([1., 0., 0., 2., 0., 0.]);
    let tx = motion(reflect(x.to_array()));
    assert_eq!(load(reflect(w.to_array())).pairing(tx), w.pairing(x));
    assert_eq!(
        LieAlgebra::bracket(tx, motion(reflect(y.to_array()))).to_array(),
        reflect(LieAlgebra::bracket(x, y).to_array())
    );
}
#[test]
fn reflected_moment_arm() {
    // Reflect the force and its point separately, then recompute the moment.
    // The point on +x and force along +z are both fixed by this reflection.
    let (g, _, _, w) = fixtures();
    assert_eq!(
        reflect(push(g, w).to_array()),
        push(g, load(reflect(w.to_array()))).to_array()
    );
}
#[test]
fn reflected_hinge() {
    // Conjugating a quarter turn about z by the y mirror sends +x to -y.
    let quarter = std::f64::consts::FRAC_PI_2;
    let axis = motion(reflect([0., 0., quarter, 0., 0., 0.]));
    let p = Se3::exp(axis)
        .unwrap()
        .transform_point(Vec3::new(1., 0., 0.))
        .unwrap();
    assert!((p - Vec3::new(0., -1., 0.)).norm() < 1e-12);
}
#[test]
fn s5_generator_sign() {
    let (_, _, x, w) = fixtures();
    let t = 1.0 / 65536.;
    let up = push(Se3::exp(x.scale(t)).unwrap(), w);
    let down = push(Se3::exp(x.scale(-t)).unwrap(), w);
    for ((a, b), c) in up
        .to_array()
        .into_iter()
        .zip(down.to_array())
        .zip(coad(x, w).to_array())
    {
        assert!(((a - b) / (2. * t) + c).abs() < 1e-7);
    }
}
#[test]
fn bracket_basis() {
    let ex = motion([1., 0., 0., 0., 0., 0.]);
    let ey = motion([0., 1., 0., 0., 0., 0.]);
    assert_eq!(LieAlgebra::bracket(ex, ey).angular.z, 1.);
}
#[test]
fn bracket_tangent() {
    let (_, _, x, _) = fixtures();
    let y = motion([1., 0., 0., 2., 0., 0.]);
    let t = 1.0 / 65536.;
    let shifted = |s| Se3::exp(x.scale(s)).unwrap().motion(y);
    let d = shifted(t).minus(shifted(-t)).scale(0.5 / t);
    assert!(max(d.minus(LieAlgebra::bracket(x, y)).to_array()) < 1e-7);
}

#[test]
fn s6_chart_loop() {
    let query: fn(RotationChart, Se3) -> Result<Twist, LieError> =
        if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0456") {
            RotationChart::log_pose
        } else {
            RotationChart::transition_pose
        };
    assert!(c02::refuses_cut(query));
    for a in [-1., 1.] {
        let g = pose([0., 0., a, 0.], [1., -2., 0.25]);
        let e = RotationChart::Identity
            .transition_rotation(g.rotation())
            .unwrap_err();
        assert_eq!(e.refusal_code(), Some("FROB-REF-213"));
        let LieError::ChartCut(cut) = e else {
            panic!("wrong refusal")
        };
        assert_eq!(cut.suggested_chart, RotationChart::HalfTurnY);
        assert!(
            cut.suggested_chart
                .transition_rotation(g.rotation())
                .is_ok()
        );
    }
    // On either side, just outside the margin, the identity chart itself
    // must be admissible. Include antipodal lifts of each element.
    let mut peak = 0.0_f64;
    for a in [-1., 1.] {
        for sign in [-1., 1.] {
            let s = 0.00051_f64;
            let g = pose(
                [a * s, sign * (1. - s * s).sqrt(), 0., 0.],
                [1.0e6, -1., 0.],
            );
            assert!(RotationChart::Identity.transition_pose(g).is_ok());
            let error = c02::chart_loop(g).unwrap().expect("overlap at margin");
            assert!(error <= 128., "S6 near cut ulp={error}");
            peak = peak.max(error);
        }
    }
    for i in 1..=100_000 {
        let k = f64::from(i);
        let v = [(k % 131.) - 65., (k % 113.) - 56., (k % 97.) - 48.];
        let mut q = [19., v[0], v[1], v[2]];
        let n = q.iter().map(|a| a * a).sum::<f64>().sqrt();
        q = q.map(|x| x / n);
        let g = pose(q, [k / 10., -v[1], v[2]]);
        let error = c02::chart_loop(g).unwrap().expect("two covering charts");
        assert!(
            error <= 128.,
            "S6 i={i} q={:?} ulp={error}",
            components(g.rotation())
        );
        peak = peak.max(error);
    }
    writeln!(
        std::io::stdout(),
        "C02_CHART loops=100000 boundary=4 peak_ulp={peak} refusal=FROB-REF-213"
    )
    .unwrap();
}

// A nightly build can put each unit in build/<crate>/<hash>/out, separate
// from the test executable. Only Cargo knows which units belong to this
// build, especially after the suite has run several mutation features.
#[derive(Debug)]
struct WitnessInputs {
    lib: PathBuf,
    metadata: Option<PathBuf>,
    deps: BTreeSet<PathBuf>,
}

impl WitnessInputs {
    // The witness emits IR, never a linked artifact. On pipelined builds
    // the rlib contains a stub and only its rmeta carries the full types.
    fn extern_arg(&self) -> String {
        let path = self.metadata.as_ref().unwrap_or(&self.lib);
        format!("frob_lie={}", path.display())
    }
}

fn witness_inputs(messages: &[u8]) -> Result<WitnessInputs, String> {
    let mut libs = BTreeSet::new();
    let mut metadata = BTreeSet::new();
    let mut deps = BTreeSet::new();
    for line in messages
        .split(|&byte| byte == b'\n')
        .filter(|l| !l.is_empty())
    {
        let doc = admit(line, &Limits::default()).map_err(|e| format!("Cargo JSON: {e}"))?;
        let msg = doc.value();
        if msg.get("reason").and_then(|v| v.as_str()) != Some("compiler-artifact") {
            continue;
        }
        let name = msg
            .get("target")
            .and_then(|t| t.get("name"))
            .and_then(|n| n.as_str());
        let files = msg
            .get("filenames")
            .and_then(|v| v.as_array())
            .ok_or("artifact lacks filenames")?;
        for file in files {
            let path = Path::new(file.as_str().ok_or("non-string artifact path")?);
            let ext = path.extension().and_then(|s| s.to_str());
            if matches!(ext, Some("rlib" | "rmeta" | "so" | "dylib" | "dll")) {
                deps.insert(
                    path.parent()
                        .ok_or("artifact without directory")?
                        .to_owned(),
                );
            }
            if name == Some("frob_lie") {
                match ext {
                    Some("rlib") => {
                        libs.insert(path.to_owned());
                    }
                    Some("rmeta") => {
                        metadata.insert(path.to_owned());
                    }
                    _ => {}
                }
            }
        }
    }
    if libs.len() != 1 {
        return Err(format!(
            "expected one frob_lie rlib from Cargo, got {libs:?}"
        ));
    }
    let lib = libs.pop_first().expect("one rlib");
    let sidecar = lib.with_extension("rmeta");
    if metadata.iter().any(|p| p != &sidecar) {
        return Err(format!(
            "unmatched frob_lie metadata {metadata:?} for {lib:?}"
        ));
    }
    // Some Cargo versions omit the sidecar from the artifact message.
    // Never search adjacent units or choose another feature build by age.
    let metadata = (metadata.contains(&sidecar) || sidecar.is_file()).then_some(sidecar);
    Ok(WitnessInputs {
        lib,
        metadata,
        deps,
    })
}

fn build_witness_inputs() -> WitnessInputs {
    let mut cargo = Command::new("cargo");
    // Ask for the test's build graph without running it. With --lib Cargo
    // can report the top-level copy of the rlib without its unit's rmeta.
    cargo.current_dir(env!("CARGO_MANIFEST_DIR")).args([
        "build",
        "--test",
        "laws_c02",
        "-p",
        "frob-lie",
        "--offline",
        "--locked",
        "-j",
        "1",
        "--message-format=json-render-diagnostics",
    ]);
    if !cfg!(debug_assertions) {
        cargo.arg("--release");
    }
    // Preserve the planted feature so unit hashes match the running test (RC2-43).
    if cfg!(feature = "planted") {
        cargo.args(["--features", "planted"]);
    }
    let output = cargo
        .output()
        .expect("resolve C-02 compiler inputs with Cargo");
    assert!(
        output.status.success(),
        "C-02 dependency build failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    witness_inputs(&output.stdout).expect("resolve C-02 witness artifacts")
}

fn compile_witness(case: Option<&str>) -> std::process::Output {
    static INPUTS: OnceLock<WitnessInputs> = OnceLock::new();
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let inputs = INPUTS.get_or_init(build_witness_inputs);
    // With `-o -`, rustc writes the IR to `stdout.c02_witness.<hash>-cgu.0.rcgu.ll` in the
    // working directory and then copies it to stdout. The product runner starts each test as
    // its own process in this crate's directory, so two compiles could share that file, and
    // one failed with "could not copy ... to stdout". Each compile now writes into a
    // directory of its own. The working directory stays: rustup picks the toolchain from it.
    let out_dir = std::env::temp_dir().join(format!(
        "frob-lie-c02-witness-{}-{}",
        std::process::id(),
        CALLS.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&out_dir).expect("create the C-02 witness output directory");
    let ir_path = out_dir.join("c02_witness.ll");
    let mut cmd = Command::new("rustc");
    cmd.args([
        "--edition=2024",
        "--crate-type=lib",
        "--crate-name=c02_witness",
        "-O",
        "--emit=llvm-ir",
    ]);
    cmd.arg("-o").arg(&ir_path);
    for dir in &inputs.deps {
        cmd.arg("-L").arg(format!("dependency={}", dir.display()));
    }
    cmd.arg("--extern")
        .arg(inputs.extern_arg())
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/c02_frames.rs"));
    if let Some(name) = case {
        cmd.arg("--cfg").arg(name);
    }
    let mut out = cmd.output().expect("run the worker compiler");
    if out.status.success() {
        out.stdout = std::fs::read(&ir_path).expect("read the C-02 witness IR");
    }
    let _ = std::fs::remove_dir_all(&out_dir);
    out
}

fn positive_ir() -> &'static str {
    static IR: OnceLock<String> = OnceLock::new();
    IR.get_or_init(|| {
        let out = compile_witness(None);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    })
}

fn rejected(case: &str, expected: &str, found: &str) {
    positive_ir();
    let out = compile_witness(Some(case));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        !out.status.success()
            && err.contains("error[E0308]")
            && err.contains(expected)
            && err.contains(found),
        "{case} did not give the expected mismatch: {err}"
    );
}

#[test]
fn s7_compiler_artifact_layouts() {
    let nightly = br#"{"reason":"compiler-artifact","target":{"name":"fs_ga"},"filenames":["debug/build/fs-ga/14/out/libfs_ga-14.rlib","debug/build/fs-ga/14/out/libfs_ga-14.rmeta"]}
{"reason":"compiler-artifact","target":{"name":"frob_lie"},"filenames":["debug/build/frob-lie/93/out/libfrob_lie-93.rlib","debug/build/frob-lie/93/out/libfrob_lie-93.rmeta"],"fresh":true}
{"reason":"compiler-message","filenames":["stale/libfrob_lie-other.rlib","stale/libfrob_lie-other.rmeta"]}
{"reason":"build-finished","success":true}"#;
    let split = witness_inputs(nightly).unwrap();
    assert_eq!(
        split.lib,
        Path::new("debug/build/frob-lie/93/out/libfrob_lie-93.rlib")
    );
    assert_eq!(
        split.extern_arg(),
        "frob_lie=debug/build/frob-lie/93/out/libfrob_lie-93.rmeta"
    );
    assert_eq!(
        split.deps,
        BTreeSet::from([
            PathBuf::from("debug/build/frob-lie/93/out"),
            PathBuf::from("debug/build/fs-ga/14/out"),
        ])
    );
    let classic = br#"{"reason":"compiler-artifact","target":{"name":"frob_lie"},"filenames":["debug/deps/libfrob_lie-1.rlib"]}"#;
    let flat = witness_inputs(classic).unwrap();
    assert_eq!(flat.lib, Path::new("debug/deps/libfrob_lie-1.rlib"));
    assert_eq!(flat.extern_arg(), "frob_lie=debug/deps/libfrob_lie-1.rlib");
    assert_eq!(flat.deps, BTreeSet::from([PathBuf::from("debug/deps")]));
    let both = [nightly.as_slice(), classic.as_slice()].join(&b'\n');
    assert!(witness_inputs(&both).unwrap_err().contains("expected one"));
    let metadata = br#"{"reason":"compiler-artifact","target":{"name":"frob_lie"},"filenames":["debug/libfrob_lie.rmeta"]}"#;
    assert!(
        witness_inputs(metadata)
            .unwrap_err()
            .contains("expected one")
    );
    let unmatched = br#"{"reason":"compiler-artifact","target":{"name":"frob_lie"},"filenames":["debug/deps/libfrob_lie-1.rlib","debug/deps/libfrob_lie-2.rmeta"]}"#;
    assert!(witness_inputs(unmatched).unwrap_err().contains("unmatched"));
}

#[test]
fn s7_matching_frames() {
    let (g, h, x, w) = fixtures();
    assert_eq!(
        frames::matching(g, h, x, x).to_array(),
        g.motion(h.motion(x)).plus(x).to_array()
    );
    let mut loads = [w, push(h, w)];
    let expected = loads.map(|v| push(g, v).to_array());
    frames::batch(g, &mut loads);
    assert_eq!(loads.map(Wrench::to_array), expected);
}
#[test]
fn s7_compile_fail_compose() {
    rejected("bad_compose", "LinkFrame", "ToolFrame")
}
#[test]
fn s7_compile_fail_add() {
    rejected("bad_add", "LinkFrame", "ToolFrame")
}
#[test]
fn s7_compile_fail_motion() {
    rejected("bad_motion", "WrenchPushforward", "TwistMap")
}
#[test]
fn s7_compile_fail_pullback() {
    rejected("bad_pull", "WrenchPushforward", "WrenchPullback")
}
#[test]
fn s7_compile_fail_reflection() {
    rejected("bad_reflection", "Se3", "Reflection")
}

#[test]
fn s8_no_frames_in_kernels() {
    let ir = positive_ir();
    let kernel = ir
        .split("\n}")
        .find_map(|f| {
            let (_, body) = f.rsplit_once("\ndefine ")?;
            body.lines().next()?.contains("batch").then_some(body)
        })
        .expect("no emitted batch kernel");
    assert!(
        kernel.contains("call ") || kernel.contains("fmul "),
        "missing load action"
    );
    for tag in [
        "BaseFrame",
        "ToolFrame",
        "LinkFrame",
        "WrenchPushforward",
        "PhantomData",
    ] {
        assert!(
            !kernel.contains(tag),
            "frame leaked into batch kernel: {tag}"
        );
    }
}
