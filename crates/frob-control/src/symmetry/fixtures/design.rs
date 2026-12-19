//! Small embedded synthetic design and task constructors. Verify the
//! measured positions, screw axes and actuator names from the files.
//! No arbitrary path lookup or general imported-model support here.

use super::Error;
use frob_algebra::group::context::{
    Anchor, BodyLayout, Channel, Direction, Joint, Module, ObsGroup, Observation,
};
use frob_algebra::{FiniteGroup, SignedPermOp};
use frob_core::id::hash_blob;
use frob_core::json::{Admitted, Json, Limits, admit};
use frob_core::m1_contracts::ModelId;

const PAIR: &[u8] = include_bytes!("../../../../../fixtures/symmetry/mirrored-leg.fbot");
pub(super) const QUAD: &[u8] = include_bytes!("../../../../../fixtures/symmetry/quad-sym.fbot");
pub(super) const RAIL: &[u8] = include_bytes!("../../../../../fixtures/symmetry/two-latch.fbot");
pub(super) const TASK: &[u8] = include_bytes!("../../../../../fixtures/symmetry/two-latch.ftask");
pub(super) const STRIP_TASK: &[u8] =
    include_bytes!("../../../../../fixtures/symmetry/slippery-strip.ftask");
pub(in crate::symmetry) const SCENE: &[u8] =
    include_bytes!("../../../../../fixtures/symmetry/slippery-strip.fscene");

pub(in crate::symmetry) fn document(
    bytes: &'static [u8],
    schema: &str,
    name: &str,
) -> Result<Admitted<'static>, Error> {
    let doc =
        admit(bytes, &Limits::default()).map_err(|_| Error::Invalid("invalid fixture JSON"))?;
    let root = doc.root();
    if root.get("schema").and_then(|x| x.as_str()) != Some(schema)
        || root.get("name").and_then(|x| x.as_str()) != Some(name)
        || root.get("synthetic").and_then(|x| x.as_bool()) != Some(true)
    {
        return Err(Error::Invalid("expected registered synthetic fixture"));
    }
    Ok(doc)
}

pub(in crate::symmetry) fn numbers<const N: usize>(value: &Json<'_>) -> Option<[i64; N]> {
    let row = value.as_array()?;
    if row.len() != N {
        return None;
    }
    let mut out = [0; N];
    for (x, item) in out.iter_mut().zip(row) {
        *x = item.as_int53().ok()?;
    }
    Some(out)
}

fn joints(leg: &Json<'_>) -> Option<Vec<Joint>> {
    let limits = numbers(leg.get("limits_urad")?)?;
    let gear = i32::try_from(leg.get("gear")?.as_int53().ok()?).ok()?;
    let axes = leg.get("revolute_axes")?.as_array()?;
    if axes.len() != 3 {
        return None;
    }
    axes.iter()
        .map(|row| {
            let v = numbers::<3>(row)?;
            if v.iter().filter(|&&x| x != 0).count() != 1 {
                return None;
            }
            let axis = v.iter().position(|&x| x == 1 || x == -1)?;
            Some(Joint {
                axis: Direction {
                    axis,
                    sign: i8::try_from(v[axis]).ok()?,
                },
                limits,
                gear,
                motor_direction: 1,
                actuator_card: hash_blob(b"synthetic-rotary-motor/1"),
            })
        })
        .collect()
}

/// Both examples and the native step control use the same design parser.
pub fn leg_design(name: &str) -> Result<ObsGroup, Error> {
    let (bytes, candidates, expected) = match name {
        "mirrored-leg" => (PAIR, FiniteGroup::C2, 2),
        "quad-sym" => (QUAD, FiniteGroup::D2, 4),
        _ => return Err(Error::Invalid("unregistered symmetry design")),
    };
    let doc = document(bytes, "frob.design/1", name)?;
    let root = doc.root();
    let chain = root
        .get("leg")
        .and_then(|v| joints(v))
        .ok_or(Error::Invalid("invalid revolute leg"))?;
    let hips = root
        .get("hips_um")
        .and_then(|x| x.as_array())
        .ok_or(Error::Invalid("missing hips"))?;
    if hips.len() != expected {
        return Err(Error::Invalid("incorrect number of legs"));
    }
    let mut sites = Vec::with_capacity(expected);
    for hip in hips {
        sites.push(Module {
            at: Anchor::Grid(numbers(hip).ok_or(Error::Invalid("invalid hip position"))?),
            card: hash_blob(b"synthetic-stance-leg/1"),
            joints: chain.clone(),
        });
    }
    // Embedded fixture files are human-readable. Their identity belongs to
    // the admitted value, independent of indentation and member ordering.
    let canonical = frob_core::canon::write_json(doc.value())
        .map_err(|_| Error::Invalid("invalid design identity"))?;
    let model = ModelId::from_canonical_bytes(canonical.as_bytes());
    let n = expected * chain.len();
    let body = BodyLayout {
        model: model.clone(),
        candidates,
        chassis_moments: [8, 25, 28],
        sites,
    };
    let key = Observation {
        model,
        sensors: (0..n)
            .map(Channel::Position)
            .chain((0..n).map(Channel::Velocity))
            .collect(),
        actuators: (0..n).collect(),
        calibration: Some(vec![]),
        soles: Some(vec![hash_blob(b"rubber"); expected]),
        payload: Some(vec![]),
        task: Some(vec![]),
    };
    Ok(body.discover_checked_grid()?.observe(key)?)
}

/// Binary actuators are polar scalar channels. Geometry fixes their
/// exchange and the task fixes the initial observations and verdict.
pub fn latch_mirror() -> Result<SignedPermOp, Error> {
    let doc = document(RAIL, "frob.design/1", "two-latch")?;
    let [left, right] = doc
        .root()
        .get("actuators")
        .and_then(|v| v.as_array())
        .unwrap_or_default()
    else {
        return Err(Error::Invalid("expected two latch actuators"));
    };
    let mut sites = Vec::new();
    for (item, name) in [(left, "latch_L"), (right, "latch_R")] {
        if item.get("id").and_then(|v| v.as_str()) != Some(name)
            || item.get("card").and_then(|v| v.as_str()) != Some("binary-latch")
        {
            return Err(Error::Invalid("unknown latch channel or card"));
        }
        sites.push(
            item.get("xyz_um")
                .and_then(|v| numbers::<3>(v))
                .ok_or(Error::Invalid("missing latch site"))?,
        );
    }
    let p = super::super::parity::isometry(frob_algebra::group::context::Frame::new(
        FiniteGroup::C2,
        1,
    )?)?;
    if sites[0][1] <= 0 || p.polar_exact(sites[0]) != Some(sites[1]) {
        return Err(Error::Invalid("latches are not mirror partners"));
    }
    let task = document(TASK, "frob.task/1", "two-latch")?;
    let task = task.root();
    if task.get("design").and_then(|x| x.as_str()) != Some("two-latch")
        || task.get("initial").and_then(|x| numbers::<2>(x)) != Some([0, 0])
        || task
            .get("success")
            .and_then(|x| x.get("closed_count"))
            .and_then(|v| v.as_int53().ok())
            != Some(1)
    {
        return Err(Error::Invalid("wrong latch task"));
    }
    Ok(SignedPermOp::new(vec![1, 0], vec![1, 1])?)
}
