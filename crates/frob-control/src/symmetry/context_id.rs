//! Canonical, length-delimited context and representation hashes.
//! A cache identity includes the acquisitions. A controller identity
//! includes only the declared recipe and the selected action.

use frob_algebra::group::context::{Anchor, Channel, Direction, Placement, Subgroup, Support};
use frob_algebra::{FiniteGroup, SignedPermOp};
use frob_core::id::Blake3;
use frob_core::proof::CanonicalEncoder as Encoder;
use frob_sense::symmetry::guard::Observed;

use super::Error;
use super::use_group::{Conditions, ControllerId, Gravity, Instant, Stride, UseGroupId};

fn parent(out: &mut Encoder, family: FiniteGroup) {
    match family {
        FiniteGroup::C2 => out.i8(0),
        FiniteGroup::D2 => out.i8(1),
        FiniteGroup::Dn(n) => {
            out.i8(2);
            out.usize(n);
        }
    }
}

fn indices(out: &mut Encoder, indices: &[usize]) {
    out.usize(indices.len());
    for &i in indices {
        out.usize(i);
    }
}

fn signed(out: &mut Encoder, map: &SignedPermOp) {
    indices(out, &map.perm);
    for &s in &map.signs {
        out.i8(s);
    }
}

fn tensor(out: &mut Encoder, obs: &Observed) {
    use Channel::*;
    let key = obs.group().key();
    out.usize(key.sensors.len());
    for &ch in &key.sensors {
        let (tag, i, j) = match ch {
            Position(i) => (0, i, 0),
            Velocity(i) => (1, i, 0),
            Polar(i) => (2, i, 0),
            Axial(i) => (3, i, 0),
            Contact(i) => (4, i, 0),
            Reading(i) => (5, i, 0),
            MeasuredPolar(i, j) => (6, i, j),
            MeasuredAxial(i, j) => (7, i, j),
        };
        out.i8(tag);
        out.usize(i);
        out.usize(j);
    }
    indices(out, &key.actuators);
}

pub(super) fn representation(obs: &Observed, selected: &Subgroup) -> Result<UseGroupId, Error> {
    let mut out = Encoder::new();
    out.tag(b"frob.control.selected-action/1");
    parent(&mut out, selected.parent());
    tensor(&mut out, obs);
    indices(&mut out, selected.elements());
    for &g in selected.elements() {
        let (sites, joints) = obs.group().physical(g)?;
        let (sensors, motors) = obs.group().channels(g)?;
        indices(&mut out, sites);
        for op in [joints, sensors, motors] {
            signed(&mut out, op);
        }
    }
    Ok(UseGroupId(out.finish_digest()))
}

pub(super) fn controller(recipe: Blake3, selected: UseGroupId) -> ControllerId {
    let mut out = Encoder::new();
    out.tag(b"frob.control.symmetry-recipe/1");
    out.blake3(recipe);
    out.blake3(selected.0);
    ControllerId(out.finish_digest())
}

fn vector(out: &mut Encoder, v: [i64; 3]) {
    for x in v {
        out.i128(i128::from(x));
    }
}

fn direction(out: &mut Encoder, v: Direction) {
    out.usize(v.axis);
    out.i8(v.sign);
}

fn anchor(out: &mut Encoder, at: Anchor) {
    match at {
        Anchor::Grid(v) => {
            out.i8(0);
            vector(out, v);
        }
        Anchor::Spoke {
            radius_um,
            index,
            z_um,
        } => {
            out.i8(1);
            out.u64(radius_um);
            out.usize(index);
            out.i128(i128::from(z_um));
        }
    }
}

fn placed(out: &mut Encoder, items: &[Placement]) {
    out.usize(items.len());
    for p in items {
        anchor(out, p.at);
        out.bool(p.facing.is_some());
        if let Some(d) = p.facing {
            direction(out, d);
        }
        out.blake3(p.card);
    }
}

fn acquisition(out: &mut Encoder, obs: &Observed, conditions: &Conditions) {
    let key = obs.group().key();
    let body = obs.group().mechanical().layout();
    out.str(key.model.as_str());
    out.blake3(obs.family());
    parent(out, body.candidates);
    for i in body.chassis_moments {
        out.u64(i);
    }
    out.usize(body.sites.len());
    for module in &body.sites {
        anchor(out, module.at);
        out.blake3(module.card);
        out.usize(module.joints.len());
        for joint in &module.joints {
            direction(out, joint.axis);
            for limit in joint.limits {
                out.i128(i128::from(limit));
            }
            out.i128(i128::from(joint.gear));
            out.i8(joint.motor_direction);
            out.blake3(joint.actuator_card);
        }
    }
    tensor(out, obs);
    for field in [&key.calibration, &key.payload, &key.task] {
        out.bool(field.is_some());
        if let Some(items) = field {
            placed(out, items);
        }
    }
    out.bool(key.soles.is_some());
    if let Some(soles) = &key.soles {
        out.usize(soles.len());
        for &sole in soles {
            out.blake3(sole);
        }
    }
    match conditions.gravity {
        Gravity::Exact(v) => {
            out.i8(0);
            vector(out, v);
        }
        Gravity::Measured {
            direction,
            tolerance,
        } => {
            out.i8(1);
            for x in direction {
                out.u64(x.value().to_bits());
            }
            out.u64(tolerance.value().to_bits());
        }
    }
    placed(out, &conditions.patch);
    vector(out, conditions.twist.linear);
    vector(out, conditions.twist.angular);
}

fn contacts(out: &mut Encoder, mode: &[Support]) {
    out.usize(mode.len());
    for s in mode {
        out.bool(s.loaded);
        out.bool(s.slipping);
        out.u32(s.phase);
    }
}

pub(super) fn instant(obs: &Observed, context: &Instant) -> Blake3 {
    let mut out = Encoder::new();
    out.tag(b"frob.control.instant-context/1");
    acquisition(&mut out, obs, &context.conditions);
    contacts(&mut out, &context.mode);
    out.finish_digest()
}

pub(super) fn stride(obs: &Observed, context: &Stride) -> Blake3 {
    let mut out = Encoder::new();
    out.tag(b"frob.control.stride-context/1");
    acquisition(&mut out, obs, &context.conditions);
    indices(&mut out, context.pair.h.elements());
    indices(&mut out, context.pair.k.elements());
    out.usize(context.pair.m);
    out.usize(context.pair.sigma);
    out.usize(context.sequence.len());
    for mode in &context.sequence {
        contacts(&mut out, mode);
    }
    out.finish_digest()
}
