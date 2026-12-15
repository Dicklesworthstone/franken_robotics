+++
[[row]]
id = "KA-038"
tests = ["frob-lie::laws_c01::s6_bennett"]
carrier = "SPEC-C-01"
+++

# Bennett loop with directed joint axes

Use lengths a = 3, b = 4 metres. The unsigned twists satisfy
(sin α, cos α) = (3/5, 4/5) and (sin β, cos β) = (4/5, 3/5).
Both length-to-sine ratios are 5. Take the **directed** twists α and
β − π. Their half-angle tangents are 1/3 and −2. A step from one
joint frame to the next is Rz(θ) Tx(length) Rx(twist). The loop is ABAB
with A using a, α, u = tan(θ/2) and B using b, β − π, v = tan(φ/2).
An unsigned β in this product would describe a different assembly.

For half-angle tangents t, use c = (1 − t²)/(1 + t²), s = 2t/(1 + t²).
For a link of length l with joint pair (c,s) and twist pair (C,S)
the top three rows of its homogeneous matrix are

```
c  -sC   sS   lc
s   cC  -cS   ls
0    S    C    0
```

The unnormalised scalar part of the rotation quaternion of AB is
1 − (1/3)(−2) − uv(1 + (1/3)(−2)) = (5 − uv)/3.
Setting v = 5/u makes AB a half-turn. Translation must also close.
Writing AB = (R,p), multiply the two displayed matrices and substitute
v = 5/u. The translation is p = Rz(θ)(3 + 4 cos φ, 16 sin φ / 5,
12 sin φ / 5). It satisfies (I + R)p = 0. The reference checks all
entries of (AB)² against identity before admitting each sample.
Changing v to 6/u must fail admission.

The spatial Jacobian columns are the z-axis screw carried by each
prefix I, A, AB, ABA. Differentiating uv = 5 gives a null vector with
alternating entries u/(1+u²), −v/(1+v²). This bounds the rank by 3.
The determinant of the angular block of the first three columns is
−12 sin φ / 25. In sample order the nonzero minors are

| u | −3 | −1 | 1 | 2 | 4 |
|---|---|---|---|---|---|
| determinant | 36/85 | 12/65 | −12/65 | −48/145 | −96/205 |

Each pose therefore has rank 3 and mobility 4 − 3 = 1. Each pair of
successive skew axes generates the full rigid-motion algebra. Two
coordinates cannot fill it, so the lattice returns `undecided`. The
Grübler–Kutzbach count alone gives 6(4 − 1 − 4) + 4 = −2.
