import Mathlib.Tactic.Ring.RingNF

/-- T-15. With f₂ = r · f₁ and e₁ = −r · e₂, an ideal gear exchanges no net power. -/
theorem gear_power_balance {K : Type} [CommRing K] (r e₂ f₁ : K) :
    (-(r * e₂)) * f₁ + e₂ * (r * f₁) = 0 := by
  ring
