//! Read normal forms from the unique reduced basis. In particular the
//! angular pivots precede every pure translation pivot. A spherical
//! algebra therefore has angular block I, and its linear block records
//! the three cross products of a common centre with the coordinate axes.

use super::{
    Arithmetic, Blake3, Budget, ClassifyError, Direction, HerveClass, NormalForm, Q, Screw,
    closure::{cross, dot},
};
use frob_core::{
    canon::{CanonError, CanonWriter},
    id::{SchemaName, identity},
};

fn normalize(mut direction: Direction, budget: &mut Budget) -> Result<Direction, Arithmetic> {
    let scale = direction
        .iter()
        .find(|q| !q.is_zero())
        .ok_or(Arithmetic::InvalidShape)?
        .clone();
    for q in &mut direction {
        *q = q.divide(&scale, budget)?;
    }
    Ok(direction)
}

fn axial(row: &Screw, planar: bool, budget: &mut Budget) -> Result<HerveClass, Arithmetic> {
    let (w, v) = row.split_at(3);
    let square = dot(w, w, budget)?;
    let pitch = dot(w, v, budget)?.divide(&square, budget)?;
    Ok(match (planar, pitch.is_zero()) {
        (false, true) => HerveClass::Rotation,
        (false, false) => HerveClass::Helical { pitch },
        (true, true) => HerveClass::PlanarGliding,
        (true, false) => HerveClass::TranslatingScrew { pitch },
    })
}

pub(super) fn factor(row: &Screw, budget: &mut Budget) -> Result<HerveClass, Arithmetic> {
    if row[..3].iter().all(Q::is_zero) {
        Ok(HerveClass::LineTranslation)
    } else {
        axial(row, false, budget)
    }
}

pub(super) fn normal_form(
    basis: &[Screw],
    r: usize,
    budget: &mut Budget,
) -> Result<(HerveClass, NormalForm), ClassifyError> {
    let d = basis.len();
    let angular = || std::array::from_fn(|k| basis[0][k].clone());
    Ok(match (d, r) {
        (0, 0) => (HerveClass::Identity, NormalForm::None),
        (1, 0) => (
            HerveClass::LineTranslation,
            NormalForm::Direction(std::array::from_fn(|k| basis[0][k + 3].clone())),
        ),
        (2, 0) => {
            let n = cross(&basis[0][3..], &basis[1][3..], budget)?;
            (
                HerveClass::PlanarTranslation,
                NormalForm::Plane {
                    normal: normalize(n, budget)?,
                },
            )
        }
        (3, 0) => (HerveClass::SpatialTranslation, NormalForm::None),
        (1 | 2, 1) => {
            let (w, v) = basis[0].split_at(3);
            let square = dot(w, w, budget)?;
            let mut point = cross(w, v, budget)?;
            for q in &mut point {
                *q = q.divide(&square, budget)?;
            }
            let class = if d == 1 {
                axial(&basis[0], false, budget)?
            } else {
                HerveClass::Cylindrical
            };
            (
                class,
                NormalForm::Axis {
                    direction: angular(),
                    point,
                },
            )
        }
        (3, 1) => (
            axial(&basis[0], true, budget)?,
            NormalForm::Plane { normal: angular() },
        ),
        (3, 3) => {
            let c = [
                basis[1][5].clone(),
                basis[2][3].clone(),
                basis[0][4].clone(),
            ];
            for row in basis {
                if cross(&c, row, budget)?[..] != row[3..] {
                    return Err(ClassifyError::Inconsistent {
                        dimension: d,
                        angular_rank: r,
                    });
                }
            }
            (HerveClass::Spherical, NormalForm::Centre(c))
        }
        (4, 1) => (HerveClass::Schoenflies, NormalForm::Direction(angular())),
        (6, 3) => (HerveClass::Se3, NormalForm::None),
        _ => {
            return Err(ClassifyError::Inconsistent {
                dimension: d,
                angular_rank: r,
            });
        }
    })
}

// Rotate the distinguished line or plane normal to z and place the axis
// or centre at the origin. The resulting basis is already reduced. Using
// this representative avoids introducing an irrational unit normalization.
fn representative(class: &HerveClass) -> Vec<Screw> {
    let indices: &[usize] = match class {
        HerveClass::Identity => &[],
        HerveClass::LineTranslation => &[5],
        HerveClass::Rotation | HerveClass::Helical { .. } => &[2],
        HerveClass::PlanarTranslation => &[3, 4],
        HerveClass::Cylindrical => &[2, 5],
        HerveClass::SpatialTranslation => &[3, 4, 5],
        HerveClass::PlanarGliding | HerveClass::TranslatingScrew { .. } => &[2, 3, 4],
        HerveClass::Spherical => &[0, 1, 2],
        HerveClass::Schoenflies => &[2, 3, 4, 5],
        HerveClass::Se3 => &[0, 1, 2, 3, 4, 5],
    };
    let mut rows = indices
        .iter()
        .map(|i| std::array::from_fn(|j| Q::from(i64::from(*i == j))))
        .collect::<Vec<Screw>>();
    if let Some(p) = class.pitch() {
        rows[0][5] = p;
    }
    rows
}

fn encode(class: &HerveClass, rows: &[Screw]) -> Result<Blake3, CanonError> {
    let mut writer = CanonWriter::new();
    writer.value()?.object(|o| {
        o.str("class", class.label())?;
        o.array("reduced", |a| {
            for screw in rows {
                a.push_array(|row| {
                    for q in screw {
                        row.push_str(&q.to_string());
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })
    })?;
    let schema = SchemaName::new("screw-algebra", 1).expect("fixed schema identifier");
    Ok(identity(&schema, &writer.finish()?))
}

/// Preserve separate identities for reuse under conjugacy and for an
/// actual algebra in the caller's frame. Only the former may ignore placement.
pub(super) fn digests(
    class: &HerveClass,
    reduced: &[Screw],
) -> Result<(Blake3, Blake3), ClassifyError> {
    let emit = |rows: &[Screw]| encode(class, rows).map_err(|_| Arithmetic::InvalidShape);
    Ok((emit(&representative(class))?, emit(reduced)?))
}
