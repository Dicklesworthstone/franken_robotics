-- Fixture kind: synthetic
import Mathlib.Algebra.Ring.Defs

-- Deliberately admitted by the compiler. The capsule policy must catch sorryAx.
theorem gear_power_balance {K : Type} [CommRing K] (r e₂ f₁ : K) :
    (r * e₂) * f₁ + e₂ * (r * f₁) = 0 := by
  sorry
