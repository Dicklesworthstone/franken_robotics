/-
  FrankenRobotics Formal Proof Capsule: galois_shield.lean (RCB-09B AC5, RCB-15, GATE-LEMMA-02 / GATE-LEMMA-05)
  Verified from an empty environment (zero Mathlib, zero sorry, zero admit).

  Formally proves:
  1. Galois-connection box-clamp shield soundness, monotonicity, and idempotence
     (`Proposed<TorqueCmd> -> Checked<TorqueCmd>`).
  2. Exact-rational (cleared-denominator integer) SOS `LDL^T` Gram non-negativity:
     `d1 >= 0, d2 >= 0 -> d1 * (x1 + l * x2)^2 + d2 * x2^2 >= 0` (and 3x3 diagonal extension).
  3. Discrete-time Control Barrier Function (CBF) forward invariance by induction:
     if `B(0) >= 0` and for all `k`, `scale * B(k+1) >= keep * B(k)` with `scale > 0, keep >= 0`,
     then `forall k, B(k) >= 0`.
-/

namespace FrankenRobotics.GaloisShield

/-- Deterministic symmetric torque clamp `[-limit, limit]`. -/
def clampTorque (limit u : Int) : Int :=
  if u > limit then limit
  else if u < -limit then -limit
  else u

theorem clamp_within_bounds (limit u : Int) (hlim : limit ≥ 0) :
    -limit ≤ clampTorque limit u ∧ clampTorque limit u ≤ limit := by
  unfold clampTorque
  grind

theorem clamp_monotone (limit u v : Int) (hlim : limit ≥ 0) (huv : u ≤ v) :
    clampTorque limit u ≤ clampTorque limit v := by
  unfold clampTorque
  grind

theorem clamp_idempotent (limit u : Int) (hlim : limit ≥ 0) :
    clampTorque limit (clampTorque limit u) = clampTorque limit u := by
  unfold clampTorque
  grind

/-- Every square in `Int` is nonnegative (`a * a >= 0`). -/
theorem int_sq_nonneg (a : Int) : 0 ≤ a * a := by
  by_cases h : a ≥ 0
  · exact Int.mul_nonneg h h
  · have hneg : -a ≥ 0 := by omega
    have hprod : 0 ≤ (-a) * (-a) := Int.mul_nonneg hneg hneg
    have heq : (-a) * (-a) = a * a := Int.neg_mul_neg a a
    omega

/-- Exact SOS `LDL^T` 2x2 certificate soundness (RCB-09B AC5):
    nonnegative pivots `d1 >= 0, d2 >= 0` certify `z^T (L D L^T) z >= 0` for all `x1, x2`. -/
theorem sos_ldlt_2x2_nonneg (d1 d2 l x1 x2 : Int) (hd1 : d1 ≥ 0) (hd2 : d2 ≥ 0) :
    0 ≤ d1 * ((x1 + l * x2) * (x1 + l * x2)) + d2 * (x2 * x2) := by
  have h1 : 0 ≤ d1 * ((x1 + l * x2) * (x1 + l * x2)) :=
    Int.mul_nonneg hd1 (int_sq_nonneg (x1 + l * x2))
  have h2 : 0 ≤ d2 * (x2 * x2) :=
    Int.mul_nonneg hd2 (int_sq_nonneg x2)
  omega

/-- Exact SOS `LDL^T` 3x3 certificate soundness (RCB-09B AC5):
    nonnegative pivots `d1, d2, d3 >= 0` certify `z^T (L D L^T) z >= 0` for all `x1, x2, x3`. -/
theorem sos_ldlt_3x3_nonneg (d1 d2 d3 l21 l31 l32 x1 x2 x3 : Int)
    (hd1 : d1 ≥ 0) (hd2 : d2 ≥ 0) (hd3 : d3 ≥ 0) :
    0 ≤ d1 * ((x1 + l21 * x2 + l31 * x3) * (x1 + l21 * x2 + l31 * x3)) +
        d2 * ((x2 + l32 * x3) * (x2 + l32 * x3)) +
        d3 * (x3 * x3) := by
  have h1 : 0 ≤ d1 * ((x1 + l21 * x2 + l31 * x3) * (x1 + l21 * x2 + l31 * x3)) :=
    Int.mul_nonneg hd1 (int_sq_nonneg (x1 + l21 * x2 + l31 * x3))
  have h2 : 0 ≤ d2 * ((x2 + l32 * x3) * (x2 + l32 * x3)) :=
    Int.mul_nonneg hd2 (int_sq_nonneg (x2 + l32 * x3))
  have h3 : 0 ≤ d3 * (x3 * x3) :=
    Int.mul_nonneg hd3 (int_sq_nonneg x3)
  omega

/-- Exact discrete-time Control Barrier Function (CBF) forward invariance (RCB-09B AC5):
    Given denominator `scale > 0` and decay numerator `keep >= 0` (representing `1 - gamma = keep / scale >= 0`),
    if `B(0) >= 0` and every step satisfies `scale * B(k+1) >= keep * B(k)`,
    then `B(k) >= 0` holds for all ticks `k : Nat`. -/
theorem cbf_forward_invariance (B : Nat → Int) (scale keep : Int)
    (hscale : scale > 0)
    (hkeep : keep ≥ 0)
    (h0 : B 0 ≥ 0)
    (hstep : ∀ k : Nat, scale * B (k + 1) ≥ keep * B k) :
    ∀ k : Nat, B k ≥ 0 := by
  intro k
  induction k with
  | zero => exact h0
  | succ n ih =>
      have hk : keep * B n ≥ 0 := Int.mul_nonneg hkeep ih
      have hnext : scale * B (n + 1) ≥ 0 := by
        have hs := hstep n
        omega
      by_cases hb : B (n + 1) ≥ 0
      · exact hb
      · have hneg : B (n + 1) ≤ -1 := by omega
        have hpos : -B (n + 1) ≥ 1 := by omega
        have hmul : scale * (-B (n + 1)) ≥ 1 := by
          have hs1 : scale ≥ 1 := by omega
          have := Int.mul_le_mul hs1 hpos (by omega) (by omega)
          omega
        have heq : scale * (-B (n + 1)) = -(scale * B (n + 1)) := Int.mul_neg scale (B (n + 1))
        omega

#print axioms clamp_within_bounds
#print axioms clamp_monotone
#print axioms clamp_idempotent
#print axioms sos_ldlt_2x2_nonneg
#print axioms sos_ldlt_3x3_nonneg
#print axioms cbf_forward_invariance

end FrankenRobotics.GaloisShield
