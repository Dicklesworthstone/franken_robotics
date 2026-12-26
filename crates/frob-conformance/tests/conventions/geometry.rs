//! Hand calculations use exactly representable coordinates. Captured
//! floating-point operations compare all their bits with the fs-ga oracle.
use super::{Check, Subject, root};
use frob_conformance::oracles::{
    OracleRegister, parse_and_verify_fixture, verify_fixture_against_workspace,
};
use frob_core::{id::hash_blob, registry::toml::Value};
use frob_lie::{
    Frame, LieAlgebra, PointIn, Quat, Se3, Se3Ops, So2, So3, So3Ops, Transform, Twist, Vec3,
    Wrench, WrenchIn, reference, wrench,
};
use std::{
    fmt::{Debug, Display},
    fs,
    sync::OnceLock,
};

fn equal<T: Debug + PartialEq>(where_: impl Display, got: T, expected: T) -> Check {
    if got == expected {
        Ok(())
    } else {
        Err(format!("{where_}: expected {expected:?}, observed {got:?}"))
    }
}

type Record = [u64; 135];

fn read_capture() -> Result<Vec<Record>, String> {
    let path = "tests/fixtures/oracle/marrow/po_marrow_01.frobfix";
    let text = fs::read_to_string(root().join(path)).map_err(|e| e.to_string())?;
    let fixture = parse_and_verify_fixture(&text, path).map_err(|e| e.to_string())?;
    let registry = OracleRegister::load(&root()).map_err(|e| e.to_string())?;
    verify_fixture_against_workspace(&root(), &registry, &fixture).map_err(|e| e.to_string())?;
    equal("oracle", fixture.oracle.as_str(), "frankensim-referee")?;
    let data = &fixture.payload;
    for (field, n) in [
        ("record_count", 1000),
        ("fields_per_record", 135),
        ("boundary_count", 64),
    ] {
        equal(field, data.get(field).and_then(Value::as_int), Some(n))?;
    }
    let lines = data
        .get("records")
        .and_then(Value::as_array)
        .ok_or("missing records")?;
    equal("record count", lines.len(), 1000)?;
    let mut section = String::new();
    let mut rows = Vec::with_capacity(lines.len());
    for (idx, value) in lines.iter().enumerate() {
        let line = value.value.as_str().ok_or("expected a capture line")?;
        section.push_str(line);
        section.push('\n');
        let (prefix, hex) = line.split_once(':').ok_or("missing record index")?;
        if prefix.parse::<usize>() != Ok(idx) || !hex.is_ascii() || hex.len() != 135 * 16 {
            return Err(format!("bad capture layout at record {idx}"));
        }
        let mut words = [0; 135];
        for (i, slot) in words.iter_mut().enumerate() {
            *slot = u64::from_str_radix(&hex[16 * i..16 * (i + 1)], 16)
                .map_err(|e| format!("record {idx} word {i}: {e}"))?;
        }
        rows.push(words);
    }
    let digest = hash_blob(section.as_bytes()).to_hex();
    equal(
        "records_blake3",
        data.get("records_blake3").and_then(Value::as_str),
        Some(digest.as_str()),
    )?;
    Ok(rows)
}

fn capture() -> Result<&'static [Record], String> {
    static RECORDS: OnceLock<Result<Vec<Record>, String>> = OnceLock::new();
    RECORDS
        .get_or_init(read_capture)
        .as_deref()
        .map_err(Clone::clone)
}

fn vec(row: &Record, i: usize) -> Vec3 {
    Vec3::new(
        f64::from_bits(row[i]),
        f64::from_bits(row[i + 1]),
        f64::from_bits(row[i + 2]),
    )
}

fn rotation([w, x, y, z]: [f64; 4]) -> Result<So3, String> {
    So3::try_from_quat_lie(Quat { w, x, y, z }).map_err(|e| e.to_string())
}

fn cyclic() -> Result<Se3, String> {
    // A 120 degree right-handed rotation about (1,1,1) sends x to y.
    Se3::from_parts_lie(rotation([0.5; 4])?, Vec3::new(2., -3., 4.)).map_err(|e| e.to_string())
}

enum A {}
enum B {}
enum C {}
impl Frame for A {}
impl Frame for B {}
impl Frame for C {}

pub(super) fn transform_names(s: Subject) -> Check {
    let ab = (s.read_pose)(cyclic()?).map_err(|e| format!("{e:?}"))?;
    let bc = Se3::from_parts_lie(rotation([0., 1., 0., 0.])?, Vec3::new(-1., 2., -3.))
        .map_err(|e| e.to_string())?;
    let a_from_b = Transform::<A, B>::new(ab);
    let b_from_c = Transform::<B, C>::new(bc);
    let a_from_c = a_from_b.compose(b_from_c).map_err(|e| e.to_string())?;
    for i in 0..1000 {
        let x = f64::from(i % 10 - 5);
        let y = f64::from(i / 10 % 10 - 5);
        let z = f64::from(i / 100 - 5);
        let point = PointIn::<C>::new(Vec3::new(x, y, z));
        let in_b = b_from_c.act(point).map_err(|e| e.to_string())?;
        let in_a = a_from_b.act(in_b).map_err(|e| e.to_string())?;
        // b = (x-1, 2-y, -3-z), a = (b.z+2, b.x-3, b.y+4).
        equal(
            format_args!("point {i} R x + p"),
            in_a.raw(),
            Vec3::new(-1. - z, x - 4., 6. - y),
        )?;
        equal(
            format_args!("point {i} composed"),
            a_from_c.act(point).map_err(|e| e.to_string())?.raw(),
            in_a.raw(),
        )?;
    }
    let dx =
        Se3::from_parts_lie(So3::identity(), Vec3::new(1., 0., 0.)).map_err(|e| e.to_string())?;
    let moved = ab.compose(dx).map_err(|e| format!("{e:?}"))?;
    equal(
        "right body increment",
        moved.translation() - ab.translation(),
        Vec3::new(0., 1., 0.),
    )
}

pub(super) fn twist_order(s: Subject) -> Check {
    for (i, row) in capture()?.iter().enumerate() {
        for j in [38, 44] {
            let xi = (s.ops.twist)(vec(row, j), vec(row, j + 3));
            equal(
                format_args!("record {i} twist at {j}"),
                &xi.to_array().map(f64::to_bits)[..],
                &row[j..j + 6],
            )?;
        }
        let xi = (s.ops.twist)(vec(row, 38), vec(row, 41));
        let load = Wrench::new(vec(row, 50), vec(row, 53));
        equal(
            format_args!("record {i} power"),
            xi.pair(load).value().to_bits(),
            row[134],
        )?;
    }
    let xi = (s.ops.twist)(Vec3::new(0., 0., 5.), Vec3::new(7., 0., 0.));
    equal("angular-first power in W", hand_load().pairing(xi), 31.)
}

fn hand_load() -> Wrench {
    wrench(Vec3::new(0., 0., 2.), Vec3::new(3., 0., 0.))
}

pub(super) fn wrench_order(_: Subject) -> Check {
    for (i, row) in capture()?.iter().enumerate() {
        let w = wrench(vec(row, 50), vec(row, 53));
        equal(
            format_args!("record {i} wrench"),
            &w.to_array().map(f64::to_bits)[..],
            &row[50..56],
        )?;
        // Use the independent host constructor here so that planting the
        // twist decoder cannot accidentally change the wrench test too.
        let xi = Twist::new(vec(row, 38), vec(row, 41));
        equal(
            format_args!("record {i} power"),
            w.pairing(xi).to_bits(),
            row[134],
        )?;
    }
    let xi = Twist::new(Vec3::new(0., 0., 5.), Vec3::new(7., 0., 0.));
    equal("torque-first power in W", hand_load().pairing(xi), 31.)
}

pub(super) fn adjoint_coadjoint(s: Subject) -> Check {
    let op = s.ops;
    let zero = Vec3::default();
    let ex = Vec3::new(1., 0., 0.);
    let ez = Vec3::new(0., 0., 1.);
    let omega = Vec3::new(1., 1., 0.);
    let pi = Vec3::new(1., 2., 0.);
    let xi = (op.twist)(omega, ez);
    let free = (op.coad)(xi, wrench(pi, ez));
    equal(
        "free-body angular momentum rate",
        free.torque,
        ez.scale(-1.),
    )?;
    equal("force-free d(Rv)/dt", omega.cross(ez) + free.force, zero)?;

    let eta = Twist::new(Vec3::new(-1., 0., 2.), Vec3::new(2., 0., 1.));
    let mu = wrench(pi, Vec3::new(3., -1., 1.));
    let bracket = (op.bracket)(xi, eta);
    let hand = Twist::new(
        omega.cross(eta.angular),
        omega.cross(eta.linear) + ez.cross(eta.angular),
    );
    equal("bracket", bracket, hand)?;
    equal("ad matrix", xi.ad().apply_twist(eta), hand)?;
    let dual = (op.coad)(xi, mu);
    equal(
        "algebra dual",
        dual,
        wrench(pi.cross(omega) + mu.force.cross(ez), mu.force.cross(omega)),
    )?;
    equal("transpose", dual, xi.ad().transpose().apply_wrench(mu))?;
    equal("dual pairing", dual.pairing(eta), mu.pairing(bracket))?;
    let external = hand_load();
    equal(
        "momentum rate with load",
        (dual.torque + external.torque, dual.force + external.force),
        (Vec3::new(-1., -3., 1.), Vec3::new(2., 1., 4.)),
    )?;

    let g = cyclic()?;
    let rotate = |v: Vec3| Vec3::new(v.z, v.x, v.y);
    let p = Vec3::new(2., -3., 4.);
    let pushed = g.adjoint_twist(xi);
    equal(
        "Ad motion",
        pushed,
        Twist::new(rotate(omega), rotate(ez) + p.cross(rotate(omega))),
    )?;
    equal("Ad matrix", g.adjoint().apply_twist(xi), pushed)?;
    let load = (op.coadjoint)(g, mu);
    equal(
        "inverse transpose",
        load,
        wrench(rotate(pi) + p.cross(rotate(mu.force)), rotate(mu.force)),
    )?;
    equal(
        "coadjoint matrix",
        g.coadjoint_matrix().apply_wrench(mu),
        load,
    )?;
    equal(
        "power after transport",
        load.pairing(pushed),
        mu.pairing(xi),
    )?;
    let frame = Transform::<A, B>::new(g);
    let pulled = frame
        .wrench_pullback()
        .apply(WrenchIn::new(load))
        .map_err(|e| e.to_string())?;
    equal("pullback", pulled.raw(), mu)?;

    let arm = Se3::from_parts_lie(So3::identity(), ex).map_err(|e| e.to_string())?;
    let moved = (op.move_load)(arm, wrench(zero, ez)).map_err(|e| e.to_string())?;
    equal(
        "moment arm p cross f",
        moved,
        wrench(Vec3::new(0., -1., 0.), ez),
    )
}

fn same_rotation(a: So3, b: So3) -> bool {
    a.matrix() == b.matrix()
}

fn compare_sign(q: [f64; 4], expected: [u64; 4]) -> Check {
    let positive = rotation(q)?;
    let negative = rotation(q.map(|v| -v))?;
    equal("double cover", same_rotation(positive, negative), true)?;
    for host in [positive, negative] {
        let q = host.as_quat();
        equal(
            "host representative",
            [q.w, q.x, q.y, q.z].map(f64::to_bits),
            expected,
        )?;
    }
    equal(
        "comparison representative",
        reference::quat_canonicalize(q).map(f64::to_bits),
        expected,
    )
}

pub(super) fn rotation_storage(_: Subject) -> Check {
    compare_sign([0., -1., 0., -0.], [0., 1., 0., 0.].map(f64::to_bits))?;
    compare_sign(
        [-0.5, 0.5, 0.5, 0.5],
        [0.5, -0.5, -0.5, -0.5].map(f64::to_bits),
    )?;
    for (i, record) in capture()?.iter().enumerate() {
        for (raw, stored) in [(0, 14), (7, 26)] {
            let q = std::array::from_fn(|j| f64::from_bits(record[raw + j]));
            compare_sign(q, std::array::from_fn(|j| record[stored + j]))
                .map_err(|e| format!("record {i} column {raw}: {e}"))?;
        }
    }
    Ok(())
}

pub(super) fn revolute_coordinate(s: Subject) -> Check {
    use std::f64::consts::{PI, TAU};
    super::source::state_api(s.extra_source)?;
    for (value, turns) in [
        (0., 0),
        (PI, 0),
        (-PI, -1),
        (TAU, 1),
        (7.5, 1),
        (-100.25, -16),
    ] {
        let state = So2::from_angle(value).map_err(|e| e.to_string())?;
        equal(format_args!("turn count at {value}"), state.turns(), turns)?;
        if value.abs() == PI {
            equal("branch cut", (state.cos(), state.sin()), (-1., 0.))?;
        }
        let recovered = state.lifted_angle();
        if !recovered.is_finite() || recovered.to_bits().abs_diff(value.to_bits()) > 4 {
            return Err(format!(
                "angle {value} rad lifted to {recovered} rad, allowed 4 ULP"
            ));
        }
    }
    Ok(())
}

// These two independent controls may be exercised before their owning
// battery rows are due. They do not change either row's milestone.
#[cfg(feature = "planted")]
pub(super) fn sagittal(s: Subject) -> Check {
    use frob_lie::Isometry;
    let p = Isometry::from_signed_axes([[1, 0, 0], [0, -1, 0], [0, 0, 1]])
        .map_err(|e| format!("{e:?}"))?;
    let ey = Vec3::new(0., 1., 0.);
    let ez = Vec3::new(0., 0., 1.);
    equal("polar y", p.polar(ey), ey.scale(-1.))?;
    equal("axial yaw", (s.ops.axis)(p, ez), ez.scale(-1.))?;
    equal("axial pitch", (s.ops.axis)(p, ey), ey)
}

#[cfg(feature = "planted")]
pub(super) fn curvature(s: Subject) -> Check {
    use frob_lie::{So3Tangent, connection::curvature_form_with_ops};
    let x = So3Tangent::new(Vec3::new(1., 0., 0.));
    let y = So3Tangent::new(Vec3::new(0., 1., 0.));
    let zero = So3Tangent::new(Vec3::default());
    let k = curvature_form_with_ops(x, y, zero, zero, s.ops);
    equal(
        "constant-connection curvature",
        k.angular,
        Vec3::new(0., 0., -1.),
    )
}
