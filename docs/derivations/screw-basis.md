+++
[[row]]
id = "KA-039"
tests = ["frob-lie::laws_c01::s1_bracket_identities", "frob-lie::laws_c01::s2_closure_and_class", "frob-lie::laws_c01::s3_subgroup_composition", "frob-lie::laws_c01::s4_universal_is_product", "frob-lie::laws_c01::s7_lower_pairs", "frob-lie::laws_c01::t11_certificate_roundtrip"]
carrier = "SPEC-C-01"
+++

# Exact screw families and T-11 witnesses

**KA-039 · TARGET.** Dropping the linear bracket makes rotation about x and translation along y appear closed. Their commutator produces translation along z, outside the span.

Let Rᵢ = (eᵢ,0), Tᵢ = (0,eᵢ), H = Rz + (2/3)Tz. The canonical
generators for the twelve rows of C-01 in table order are

```
∅                  Tz                 Rz
H                  Tx Ty              Rz Tz
Tx Ty Tz           Rz Tx Ty           Rx Ry Rz
H Tx Ty            Rz Tx Ty Tz        Rx Ry Rz Tx Ty Tz
```

The cross product gives [Rx,Ry] = Rz, [Rx,Ty] = Tz and [Tx,Ty] = 0,
with cyclic permutations and antisymmetry. In particular the mixed
pair Rx, Ty is an ordered product with a three-dimensional planar
closure. Dropping the linear term instead leaves two columns and
misidentifies a cylindrical pair. The universal joint Rx, Ry has a
spherical closure, but the third rotation is absent from its input.

For i = 1,2,3 conjugate each family by a rotation around coordinate i
with half-angle tangent i/5 and a translation (i/2, −3/i, 1).
The adjoint preserves brackets. The added moment p × Rω is orthogonal
to Rω and preserves the pitch. In the two-dimensional translation
plane, adding translations to the rotation also preserves the pitch.

Reduce the closure to canonical rows B. For each bracket [Bᵢ,Bⱼ]
read its coefficients at the pivot columns. Reconstruct all six
coordinates from these coefficients, including zeros and diagonal
brackets. A change to a single coefficient is detectable because the
rows are independent. Compare the generated closure, the original
ordered coordinates when needed, both ranks, the pitch and the class.
This check also rejects a certificate for the correct closure that
silently promotes the original joint to the full subgroup.
