-- Fixture kind: synthetic
import Mathlib.Algebra.Ring.Defs

-- Check the transitive dependencies of the theorem, including this new axiom.
axiom wrong_sign {K : Type} [CommRing K] (r e₂ f₁ : K) :
    (r * e₂) * f₁ + e₂ * (r * f₁) = 0

theorem gear_power_balance {K : Type} [CommRing K] (r e₂ f₁ : K) :
    (r * e₂) * f₁ + e₂ * (r * f₁) = 0 :=
  wrong_sign r e₂ f₁
