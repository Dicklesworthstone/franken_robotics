/-
  FrankenRobotics Formal Proof Capsule: farkas_exact_rat.lean (RCB-09B, BD-026, GATE-LEMMA-02 / GATE-LEMMA-05)
  Verified from an empty environment (zero Mathlib, zero sorry, zero admit).

  Proves exact Farkas infeasibility certificate soundness over `Int` (cleared denominators
  of exact rational certificates audited by zero-dep `frob-cert` / `frob-verify`):
  If `y >= 0`, `y^T A = 0`, and `y^T b < 0`, then NO `x` satisfies `A x <= b`.
-/

namespace FrankenRobotics.FarkasExact

/-- Exact dot product of equal-length integer vectors. -/
def dot : List Int → List Int → Int
  | [], _ => 0
  | _, [] => 0
  | a :: as, b :: bs => a * b + dot as bs

/-- Every entry of `v` is nonnegative (`v >= 0`). -/
def allNonneg : List Int → Prop
  | [] => True
  | a :: as => a ≥ 0 ∧ allNonneg as

/-- Componentwise inequality `u <= v` on matching prefixes. -/
def vecLe : List Int → List Int → Prop
  | [], _ => True
  | _, [] => True
  | a :: as, b :: bs => a ≤ b ∧ vecLe as bs

/-- Nonnegative linear combination preserves inequality: `y >= 0 ∧ u <= v -> dot y u <= dot y v`. -/
theorem dot_le_of_nonneg : ∀ (y u v : List Int),
    allNonneg y → vecLe u v → u.length = v.length → y.length = u.length →
    dot y u ≤ dot y v
  | [], _, _, _, _, _, _ => by simp [dot]
  | _ :: _, [], _, _, _, _, hlen => by simp at hlen
  | _ :: _, _ :: _, [], _, _, hlen, _ => by simp at hlen
  | y0 :: ys, u0 :: us, v0 :: vs, ⟨hy0, hys⟩, ⟨huv0, huvs⟩, hlen_uv, hlen_yu => by
      simp only [dot]
      have htail : dot ys us ≤ dot ys vs :=
        dot_le_of_nonneg ys us vs hys huvs (by simpa using hlen_uv) (by simpa using hlen_yu)
      have hhead : y0 * u0 ≤ y0 * v0 := by
        have hdiff : 0 ≤ y0 * (v0 - u0) := Int.mul_nonneg hy0 (by omega)
        have hmul : y0 * (v0 - u0) = y0 * v0 - y0 * u0 := Int.mul_sub y0 v0 u0
        omega
      omega

/-- Exact Farkas certificate soundness (cleared-denominator exact arithmetic):
    If `y >= 0`, `Ax <= b`, `dot y Ax = 0` (the dual annihilates `A`), and `dot y b < 0`,
    then the system `Ax <= b` has no solution (contradiction). -/
theorem farkas_certificate_sound (y Ax b : List Int)
    (hy : allNonneg y)
    (hfeas : vecLe Ax b)
    (hlen_ab : Ax.length = b.length)
    (hlen_ya : y.length = Ax.length)
    (hannih : dot y Ax = 0)
    (hneg : dot y b < 0) : False := by
  have hle : dot y Ax ≤ dot y b := dot_le_of_nonneg y Ax b hy hfeas hlen_ab hlen_ya
  omega

#print axioms dot_le_of_nonneg
#print axioms farkas_certificate_sound

end FrankenRobotics.FarkasExact
