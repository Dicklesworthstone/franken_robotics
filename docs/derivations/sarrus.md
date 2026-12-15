+++
[[row]]
id = "KA-037"
tests = ["frob-lie::laws_c01::s5_sarrus"]
carrier = "SPEC-C-01"
+++

# Sarrus at its reference assembly

Use metres, right-handed coordinates and angular components first. Both
three-joint limbs join the same base and platform at zero angles. Their
terminal transforms agree, so the return along the second limb closes
the loop exactly. The three x axes pass through (0,0,0), (0,1,1) and
(0,0,2). The three y axes pass through (0,0,0), (1,0,1) and (0,0,2).

For an axis w through p, stack (w, p × w) as a row. Reversing a limb
would negate its rows without changing the rank. With the positive axis
conventions above the six rows are

```
1 0 0   0 0  0
1 0 0   0 1 -1
1 0 0   0 2  0
0 1 0   0 0  0
0 1 0  -1 0  1
0 1 0  -2 0  0
```

The first limb spans (ωx, vy, vz), the second (ωy, vx, vz).
Each indicated three-column minor is 2. These are bracket-closed planar
algebras, each filled by its limb. Their intersection is vertical
translation alone, with zero idle coordinates on either limb.

The first five rows on all columns except ωz have determinant −2.
The missing column vanishes, so rank is exactly 5 and nullity is 1.
The count gives 6(6 − 1 − 6) + 6 = 0. It assumes six independent
constraints where this assembly only has five.
