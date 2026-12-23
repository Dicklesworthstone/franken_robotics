-- Fixture kind: synthetic
import Mathlib.Data.ZMod.Defs

-- The wrong sign disappears in characteristic two. This proof cannot justify T-15.
theorem gear_power_balance :
    ∀ r e₂ f₁ : ZMod 2, (r * e₂) * f₁ + e₂ * (r * f₁) = 0 := by
  native_decide
