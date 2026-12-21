+++
[[row]]
id = "KA-085"
tests = ["frob-kir::laws_c14::s2_emitted_rust_vs_symbolic"]
carrier = "SPEC-C-14"

[[row]]
id = "KA-086"
tests = ["frob-kir::laws_c14::s3_adjoint_duality_exact", "frob-kir::laws_c14::s3_adjoint_duality_float"]
carrier = "SPEC-C-14"

[[row]]
id = "KA-087"
tests = ["frob-kir::laws_c14::s4_trace_replay", "frob-kir::laws_c14::s5_class_e_bit_equal", "frob-kir::laws_c14::s6_reassociation_rejected"]
carrier = "SPEC-C-14"

[[row]]
id = "KA-212"
carrier = "N12p2-02"
tests = [
  "frob-kir::laws_c14::s6_reassociation_rejected",
]
+++

# Arithmetic fixtures for C-14

**TARGET**

- KA-085 changing the half coefficient alters the emitted Cayley map while leaving the independent symbolic evaluation intact.
- KA-086 checks the polynomial pairing exactly. The binary64 bound of 64 ULPs uses the sum of absolute terms so a near-zero dot product cannot dominate the comparison. A sign flip in the transpose breaks duality.

## KA-085

Take h = 1/8 and q = Q/2 with Q = (s,t) having four independent ±1
entries. For integer angular and linear velocities ω,v in [−4,4]³ put

    D = 256 + ω·ω
    U = 256v + 16ω×v + ω(ω·v)
    A(Q)u = (s² − t·t)u + 2t(t·u) + 2s(t×u).

The unnormalized quaternion is Q(16,ω)/32 by quaternion multiplication.
The scalar denominator d = D/256. Clearing the Cayley translation
denominator gives U/(8D) in the body frame. The rotation A(Q)/4 is a
signed permutation, giving (32Dp + A(Q)U)/(32D) in world coordinates.
Form the integers before rounding the final quotient. Use nonzero
positions of magnitude at least four to avoid near cancellation.

For normalization, 1² + 2² + 2² + 4² = 25. Rotating the entries,
independently choosing signs and multiplying all four by the same
positive binary scale leaves the norm five times the scale.

Compare 10,000 inputs with emitted Rust and dual evaluation. NC-0477
changes a half to a quarter. The host f32 interpreter and emitted
body must also agree bitwise. GATE-SPARK-02 governs device parity.
The separate FrankenSymPy run and device runs remain with their owners.

## KA-086

For integer Q = (5,t), A(Q)ᵀ = A((5,−t)). Both rotations have the
same positive denominator Q·Q. Clear it and compare integer dot products.
For an arbitrary matrix the two scalar forms each expand into the nine
terms wᵢ Jᵢⱼ vⱼ. The G0 checker normalizes both polynomials independently.
NC-0478 negates one contribution to the transpose.

For each actual smooth graph, accumulate tangents forward and covectors
backward. Let S be the sum of the absolute products in both dot products.
Use 64(nextUp(S) − S) in binary64 and 10⁻⁵ S in binary32. The registry
scalar for this row counts binary64 ulp.

## KA-087

The spacing around 10⁸ in binary32 is eight. Adding one to −10⁸
therefore leaves it unchanged. Cancelling first yields one and cancelling
last yields zero. NC-0479 (CX-039) accepts the invalid trace using an
integer identity, which cannot establish equality of rounded operations.
