//! Simultaneous normal contact, on a floating plate with four independent
//! telescoping legs. Coordinates: heave, roll, pitch, four slider heights,
//! then the seven speeds. Horizontal speed is passive on a frictionless
//! plane. There is no sequential choice of which sole gets its impulse first.

use crate::symmetry::event::{Error, Map};
use frob_algebra::{DenseMatrix, solve_dense};
use frob_contact::event::derivative::{Crossing, DerivativeConfig};
use frob_core::id::Blake3;
use frob_core::proof::CanonicalEncoder;

pub(super) const DOF: usize = 7;
pub(super) const DIM: usize = 2 * DOF;
const H: f64 = 0.0025;
const MASS: [f64; DOF] = [8., 0.08, 0.25, 0.5, 0.5, 0.5, 0.5];
pub(super) const G: f64 = 9.81;
type Normal = [f64; DOF];
type State = [f64; DIM];

#[derive(Clone, Copy, Debug)]
pub(super) struct Sole {
    pub stiffness: f64,
    pub damping: f64,
}

impl Sole {
    pub fn id(self) -> Blake3 {
        let mut card = CanonicalEncoder::new();
        card.str("frob.normal-sole/1");
        card.u64(self.stiffness.to_bits());
        card.u64(self.damping.to_bits());
        card.finish_digest()
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Plant {
    pub hips: [[f64; 2]; 4],
    pub soles: [Sole; 4],
    pub incoming: f64,
}

fn dot(a: Normal, v: &[f64]) -> f64 {
    a.into_iter().zip(v).map(|(x, y)| x * y).sum()
}

impl Plant {
    pub fn scale() -> State {
        std::array::from_fn(|i| MASS[i % DOF].sqrt())
    }

    /// At the central touchdown the flat sole gaps vanish. Propagate
    /// back half a tick in free fall for the compliant transition.
    pub fn initial(&self) -> State {
        let mut x = [0.; DIM];
        x[0] = -self.incoming * H * 0.5 - G * H * H / 8.;
        x[DOF] = self.incoming + G * H * 0.5;
        x
    }

    /// Exact gap and tangent for R_y(pitch) R_x(roll) of each hip.
    fn guard(&self, i: usize, q: &[f64]) -> (f64, Normal) {
        let [x, y] = self.hips[i];
        let (sr, cr) = q[1].sin_cos();
        let (sp, cp) = q[2].sin_cos();
        let gap = q[0] + y * sr * cp - x * sp + q[3 + i];
        let mut n = [0.; DOF];
        n[0] = 1.;
        n[1] = y * cr * cp;
        n[2] = -y * sr * sp - x * cp;
        n[3 + i] = 1.;
        (gap, n)
    }

    pub fn crossing(&self, i: usize) -> Result<Crossing, Error> {
        let (_, n) = self.guard(i, &[0.; DOF]);
        let mut flow = [0.; DOF];
        flow[0] = self.incoming;
        DerivativeConfig::default()
            .crossing(0., &n, &flow, 1., 1.)
            .map_err(|_| Error::Invalid("invalid touchdown crossing"))
    }

    /// Backward Euler in the frozen normal chart. Eliminate v+ using
    /// v+ = v_free + h M⁻¹ Nᵀ F. With D = h K + C the force equation is
    /// (D⁻¹ + h N M⁻¹ Nᵀ) F = -D⁻¹ K gap - N v_free.
    /// Refuse perturbations outside this simultaneous active set.
    fn step(&self, state: State, permit: &dyn Fn() -> bool) -> Result<State, Error> {
        if !permit() {
            return Err(Error::Invalid("landing step budget exhausted or cancelled"));
        }
        let mut out = state;
        out[DOF] -= H * G;
        let mut rhs = [0.; 4];
        let mut normals = [[0.; DOF]; 4];
        let mut system = DenseMatrix::zeros(4, 4);
        for (i, sole) in self.soles.iter().enumerate() {
            let (gap, n) = self.guard(i, &state);
            let closing = dot(n, &out[DOF..]);
            if gap <= 0. || gap + H * closing >= 0. {
                return Err(Error::Invalid("perturbed event set changed"));
            }
            normals[i] = n;
            let d = H * sole.stiffness + sole.damping;
            rhs[i] = -gap * sole.stiffness / d - closing;
            system.set(i, i, 1. / d);
        }
        for (i, row) in normals.iter().enumerate() {
            for (j, col) in normals.iter().enumerate() {
                let compliance: f64 = (0..DOF).map(|k| row[k] * col[k] / MASS[k]).sum();
                system.set(i, j, system.get(i, j) + H * compliance);
            }
        }
        let forces = solve_dense(&system, &rhs)?;
        if forces.iter().any(|&f| !f.is_finite() || f <= 0.) {
            return Err(Error::Invalid("landing lost a compressive contact"));
        }
        for k in 0..DOF {
            let wrench: f64 = normals.iter().zip(&forces).map(|(n, f)| n[k] * f).sum();
            out[DOF + k] += H * wrench / MASS[k];
            out[k] += H * out[DOF + k];
        }
        if out.iter().any(|x| !x.is_finite()) || (0..4).any(|i| self.guard(i, &out).0 >= 0.) {
            return Err(Error::Invalid("invalid compliant landing solution"));
        }
        Ok(out)
    }

    fn central(&self, x: State, h: f64, permit: &dyn Fn() -> bool) -> Result<DenseMatrix, Error> {
        let mut derivative = DenseMatrix::zeros(DIM, DIM);
        for column in 0..DIM {
            let (mut plus, mut minus) = (x, x);
            plus[column] += h;
            minus[column] -= h;
            let (a, b) = (self.step(plus, permit)?, self.step(minus, permit)?);
            for row in 0..DIM {
                derivative.set(row, column, (a[row] - b[row]) / (2. * h));
            }
        }
        Ok(derivative)
    }

    pub fn derivative(&self, x: State, permit: &dyn Fn() -> bool) -> Result<Map, Error> {
        let h = 1. / 8192.;
        let coarse = self.central(x, h, permit)?;
        let jacobian = self.central(x, h / 2., permit)?;
        let correction = Some(jacobian.sub(&coarse)?.scale(1. / 3.));
        Ok(Map {
            jacobian,
            correction,
        })
    }

    pub fn change(
        &self,
        x: State,
        delta: &[f64],
        permit: &dyn Fn() -> bool,
    ) -> Result<Vec<f64>, Error> {
        if delta.len() != DIM {
            return Err(Error::Invalid("landing direction dimension"));
        }
        let base = self.step(x, permit)?;
        let offset = self.step(std::array::from_fn(|i| x[i] + delta[i]), permit)?;
        Ok(offset.iter().zip(base).map(|(a, b)| a - b).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Landing;
    use super::*;
    use crate::symmetry::event::matrix_norm;

    /// At the upright state dN=0, so we can eliminate contact forces
    /// instead of velocities and differentiate the resulting seven
    /// velocity equations exactly. No call to the stepper in this oracle.
    #[test]
    fn coupled_velocity_oracle_checks_all_fourteen_columns() {
        for design in ["quad-sym", "quad-odd-soles"] {
            let p = Landing::load(design, "drop-landing").unwrap().plant;
            let mut a = DenseMatrix::zeros(DOF, DOF);
            let mut b = DenseMatrix::zeros(DOF, DIM);
            for (i, m) in MASS.into_iter().enumerate() {
                a.set(i, i, m);
                b.set(i, i + DOF, m);
            }
            for (i, [x, y]) in p.hips.into_iter().enumerate() {
                let mut row = [1., y, -x, 0., 0., 0., 0.];
                row[3 + i] = 1.;
                let k = p.soles[i].stiffness;
                let c = p.soles[i].damping;
                for r in 0..DOF {
                    for j in 0..DOF {
                        let n = H * row[r] * row[j];
                        a.set(r, j, a.get(r, j) + (c + H * k) * n);
                        b.set(r, j, b.get(r, j) - k * n);
                    }
                }
            }
            let mut exact = DenseMatrix::zeros(DIM, DIM);
            for j in 0..DIM {
                let rhs: Vec<_> = (0..DOF).map(|i| b.get(i, j)).collect();
                let speed = solve_dense(&a, &rhs).unwrap();
                for (i, &d) in speed.iter().enumerate() {
                    exact.set(i + DOF, j, d);
                    exact.set(i, j, if i == j { 1. + H * d } else { H * d });
                }
            }
            let measured = p.derivative(p.initial(), &|| true).unwrap();
            let s = Plant::scale();
            let error = matrix_norm(&measured.jacobian.sub(&exact).unwrap(), &s).unwrap();
            let correction = matrix_norm(&measured.correction.unwrap(), &s).unwrap();
            assert!(error / matrix_norm(&exact, &s).unwrap() < 1e-9);
            // The two-map identity uses both Richardson corrections.
            assert!(error < 2. * correction);
        }
    }
}
