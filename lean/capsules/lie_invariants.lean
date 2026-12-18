/-
  FrankenRobotics Formal Proof Capsule: lie_invariants.lean (RCB-09B, GATE-LEMMA-02 / GATE-LEMMA-05)
  Verified from an empty environment (zero Mathlib, zero sorry, zero admit).

  Proves exact algebraic identities underlying `frob-lie` SO(2) (`BD-012`):
  1. Brahmagupta–Fibonacci complex norm multiplicativity (SO(2) composition preserves unit circle).
  2. Half-angle tangent Cayley parameterization identity: (1 - t^2)^2 + (2*t)^2 = (1 + t^2)^2.
  3. Abelian Lie algebra so(2) bracket antisymmetry and Jacobi identity.
-/

namespace FrankenRobotics.LieInvariants

/-- Exact Brahmagupta–Fibonacci identity over `Int`:
    if `(c1, s1)` and `(c2, s2)` satisfy unit norms, their complex product
    `(c1*c2 - s1*s2, s1*c2 + c1*s2)` has norm equal to the product of norms. -/
theorem complex_norm_mul (c1 s1 c2 s2 : Int) :
    (c1 * c2 - s1 * s2) * (c1 * c2 - s1 * s2) +
    (s1 * c2 + c1 * s2) * (s1 * c2 + c1 * s2) =
    (c1 * c1 + s1 * s1) * (c2 * c2 + s2 * s2) := by
  grind

/-- If two integer-scaled rotations lie on the circle of radius-squared `R`,
    their complex product lies on the circle of radius-squared `R * R`. -/
theorem so2_unit_closure (c1 s1 c2 s2 R : Int)
    (h1 : c1 * c1 + s1 * s1 = R)
    (h2 : c2 * c2 + s2 * s2 = R) :
    (c1 * c2 - s1 * s2) * (c1 * c2 - s1 * s2) +
    (s1 * c2 + c1 * s2) * (s1 * c2 + c1 * s2) = R * R := by
  rw [complex_norm_mul, h1, h2]

/-- Exact rational Cayley half-angle tangent identity (cleared of denominators):
    `(d^2 - n^2)^2 + (2*n*d)^2 = (d^2 + n^2)^2` for `t = n / d`. -/
theorem cayley_half_angle_unit (n d : Int) :
    (d * d - n * n) * (d * d - n * n) + (2 * n * d) * (2 * n * d) =
    (d * d + n * n) * (d * d + n * n) := by
  grind

/-- Abelian Lie bracket on `so(2) ≅ Int`. -/
def so2Bracket (_x _y : Int) : Int := 0

theorem so2_bracket_antisymm (x y : Int) :
    so2Bracket x y + so2Bracket y x = 0 := by
  rfl

theorem so2_bracket_jacobi (x y z : Int) :
    so2Bracket x (so2Bracket y z) +
    so2Bracket y (so2Bracket z x) +
    so2Bracket z (so2Bracket x y) = 0 := by
  rfl

#print axioms complex_norm_mul
#print axioms so2_unit_closure
#print axioms cayley_half_angle_unit
#print axioms so2_bracket_jacobi

end FrankenRobotics.LieInvariants
