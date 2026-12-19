//! At a locked reference, hold each revolute's centre fixed and solve
//! for a direction whose line screw lies in the other screws' span.
//! A one-dimensional solution determines a line. Orthogonal projection
//! gives the closest direction on it in declared-axis coordinates.

use super::{
    Cycle, Edit, Error, Graph,
    kinematics::{Generator, Vector},
    rank,
};
use frob_core::exact::{Budget, Rational as Q};

fn dot(x: &Vector, y: &Vector, b: &mut Budget) -> Result<Q, Error> {
    let mut d = Q::from(0);
    for (a, c) in x.iter().zip(y) {
        d = d.plus(&a.times(c, b)?, b)?;
    }
    Ok(d)
}

fn nearest(graph: &Graph<'_>, c: &Cycle, b: &mut Budget) -> Result<Option<Edit>, Error> {
    let home = vec![Q::from(0); graph.width()];
    let screws = graph.assemble(&home, b)?;
    let columns = super::cycle_columns(graph, c);
    if columns.len() > 6 {
        return Ok(None);
    }
    let mut best: Option<(Q, Edit)> = None;
    for &j in c.limbs.iter().flatten() {
        let joint = &graph.design().joints[j];
        let [Generator::Rotation { axis, point, pitch }] = joint.basis.as_slice() else {
            continue;
        };
        if !pitch.is_zero() {
            continue;
        }
        let k = graph.coordinates(j).start;
        let mut rows = (0..6)
            .map(|r| {
                columns
                    .iter()
                    .filter(|&&i| i != k)
                    .map(|&i| screws[i][r].clone())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        for i in 0..3 {
            let mut v = std::array::from_fn::<_, 6, _>(|_| Q::from(0));
            v[i] = Q::from(1);
            v[3 + (i + 1) % 3] = point[(i + 2) % 3].clone();
            v[3 + (i + 2) % 3] = Q::from(0).minus(&point[(i + 1) % 3], b)?;
            for (row, x) in rows.iter_mut().zip(v) {
                row.push(x);
            }
        }
        let kernel = rank::exact(&rows, columns.len() + 2, b)?;
        let [v] = kernel.basis.as_slice() else {
            continue;
        };
        let direction = std::array::from_fn(|i| v[columns.len() - 1 + i].clone());
        let norm = dot(&direction, &direction, b)?;
        if norm.is_zero() {
            continue;
        }
        let numerator = dot(&direction, axis, b)?;
        if numerator.is_zero() {
            continue;
        }
        let scale = numerator.divide(&norm, b)?;
        let distance = dot(axis, axis, b)?.minus(&numerator.times(&scale, b)?, b)?;
        if distance.is_zero() || best.as_ref().is_some_and(|(d, _)| d <= &distance) {
            continue;
        }
        let mut corrected = direction;
        for x in &mut corrected {
            *x = x.times(&scale, b)?;
        }
        best = Some((
            distance,
            Edit::RestoreAxis {
                joint: joint.name.clone(),
                axis: corrected,
            },
        ));
    }
    Ok(best.map(|(_, edit)| edit))
}

pub(super) fn ranked(graph: &Graph<'_>, c: &Cycle, b: &mut Budget) -> Result<Vec<Edit>, Error> {
    let mut edits = vec![Edit::RemoveClosure(c.name.clone())];
    if let Some(j) = c
        .limbs
        .iter()
        .flatten()
        .map(|&i| &graph.design().joints[i])
        .find(|j| j.class == "R")
    {
        edits.push(Edit::HigherFreedom(j.name.clone()));
    }
    if let Some(edit) = nearest(graph, c, b)? {
        edits.push(edit);
    }
    Ok(edits)
}
