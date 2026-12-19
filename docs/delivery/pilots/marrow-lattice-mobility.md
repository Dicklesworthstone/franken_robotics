# PILOT-C-01 · Structural mobility of closed linkages

This protocol fixes the inputs and decision rule for N13-27 before the
first computation. The exact constraint rank remains the method of record.
The best possible gain is an explanation of mobility on exceptional
over-constrained loops and a correct abstention on a paradoxical one.
There is no speed claim. The only mechanism this pilot can fund is N13-28.

## Frozen design

Use CPython 3.15.0 on the host with standard-library `fractions.Fraction`,
one CPU core under E0, a one-minute limit per invocation and no GPU.
The register pins both this document and
[`mobility.py`](../../../pilots/c01-lattice-mobility/mobility.py) by BLAKE3.
From the repository root the measuring command is
`python3 -I -B pilots/c01-lattice-mobility/mobility.py`. The same program
with `--test` checks the named identities and negative controls.
`scripts/e2e/pilot_c01.sh` checks the registration, records the output,
runs the planted implementations and checks their detection. These are
standalone measurements. The production mobility verb is outside this pilot.

All dimensions use metres. A right-handed rotation with half-angle
tangent t uses c = (1 − t²)/(1 + t²) and s = 2t/(1 + t²). Multiply
homogeneous transforms in declared order. In a common base frame each
revolute axis z through p contributes the angular-first screw (z, p × z).
The inverse limb may use the same positive axes since negating whole
columns leaves rank unchanged.

**Admission precedes either method.** Require the exact loop product to
equal the 4 × 4 identity at each pose. Record the parameter, every screw
and the actual product. No near-identity tolerances, rejected replacements
or post-registration sample choices. Ten Sarrus, five Bennett and five
leg poses form the full comparison.

The reference forms the 6 × m loop Jacobian with all joint screws as
columns. It searches square minors in descending order and records the
first nonzero determinant and its row and column indices. Mobility is
m minus that rank. The separate lattice calculation forms rational row
spaces by elimination. Starting from each space, extend it by all Lie
brackets until the dimension stops increasing. A limb fills its connected
subgroup locally only when the evaluated screws span its closure. A loop
contained in one proper subgroup of dimension d and filling it has
mobility m − d. Otherwise intersect the filled, proper limb algebras by
annihilators, then add the sum of the idle limb dimensions. An unfilled
limb or a six-dimensional limb closure on these short loops requires
`undecided`. The lattice receives no determinant answer or linkage name.

## Predicted rows and hand arguments

| Linkage | Poses | Spatial count | Jacobian rank | Mobility | Lattice |
| --- | ---: | ---: | ---: | ---: | --- |
| Sarrus | 5 | 0 | 5 | 1 | 1 |
| Sarrus, 3–4–5 links | 5 | 0 | 5 | 1 | 1 |
| Bennett | 5 | −2 | 3 | 1 | undecided |
| Parallelogram foot | 5 | −2 | 3 | 1 | 1 |

For m one-degree joints and m links, the spatial Grübler–Kutzbach
count 6(m − 1 − m) + m is m − 6. It fails as a mobility method here
(CX-019).

### Sarrus · KA-037

Keep the [reference assembly](../../derivations/sarrus.md) unchanged.
Use (a,b) = (1,1) and separately (3,4). The first limb turns about x
through the origin, (0,a,b) and (0,0,2b) at rest. The second turns about
y through the origin, (a,0,b) and (0,0,2b). For t in
{−1/4, −1/8, 0, 1/8, 1/4}, use angles θ, −2θ, θ on the first limb,
and their negatives on the second. The two fixed offsets of the first
limb are (0,a,b) and (0,−a,b). Exchange x and y for the other limb.
Both terminal orientations are identity. Both terminal positions have
only the z component 2(as + bc). The intermediate transverse offset
ac − bs and the terminal height are nonzero on this set.

Three noncollinear parallel-axis revolutes span the three-dimensional
planar-gliding algebra G(u) of rotations about u and translations
perpendicular to u. Each limb fills it with zero idle coordinates.
G(eₓ) ∩ G(eᵧ) is line translation along eₓ × eᵧ = e_z. The two
three-dimensional spans sum to dimension five.

### Bennett · KA-038

Use the [directed Bennett derivation](../../derivations/bennett.md),
including its five samples u ∈ {−3, −1, 1, 2, 4}, v = 5/u. The loop
is ABAB. Each step is Rz(joint) Tx(length) Rx(twist). A uses 3, u
and the twist cosine and sine (4/5,3/5). B uses 4, v and (−3/5,−4/5).
The directed second twist β − π is essential. The scalar part of the
unnormalized AB quaternion is (5 − uv)/3. Its rotation R is a half
turn and its translation p satisfies (I + R)p = 0. The product closes.

The first three angular columns have determinant −12 sin(φ)/25 ≠ 0.
Differentiating uv = 5 gives a null direction with alternating
u/(1+u²), −v/(1+v²), hence rank three. Adjacent axes are skew. Their
screws span no closed two-dimensional algebra and generate all of
𝔰𝔢(3), which two coordinates cannot fill. The lattice must abstain,
even though a rule guessing one would agree with rank.

### Parallelogram foot

A spatially embedded planar four-bar uses opposite equal sides 5 and
13 from the 3–4–5 and 5–12–13 triangles. Four z-axis rotations with
angles θ, −θ, θ, −θ precede local x displacements 5, 13, −5, −13.
Use t ∈ {1/3, 1/2, 2/3, 3/4, 1}. The first two translations cancel
the last two and the net angle is zero. The nonzero area gives three
independent planar-gliding screws. Inside G(e_z) the planar count
3(4 − 1 − 4) + 4 and the formula 4 − dim G(e_z) both give one.

## Controls and decision rule

The literal single-length perturbation 3 → 31/10 with zero axial
offsets has **no assembly**. This discrepancy was recorded on N13-27
before registration (comment 5955). Write zᵢ for the four joint
directions and xᵢ = (zᵢ × zᵢ₊₁)/sin(twistᵢ) for their common normals.
Translation closure after that change would require

    5 (z₁ + z₃) × (z₂ + z₄) = −(z₁ × z₂)/6.

The right side is nonzero. Both sums must lie in the span of z₁ and z₂,
so all zᵢ lie in one plane. The four normals must then be collinear,
yet no signed sum ±31 ±40 ±30 ±40 vanishes. The script must refuse
the literal perturbation before computing a mobility. A numerical
near-solution would violate admission.

A **separate reassembled control** at u = 1 uses that first length 31/10,
preserves the four directed twists and solves three compensating offsets
along the first three joint axes. Insert Tz(dᵢ) before Tx at each step.
Solve [z₁ z₂ z₃]d = −x₁/10 exactly and recheck the complete transform.
The first and last axes stay fixed. The third-axis shift is parallel to
that axis. The second axis moves by a vector with projection 1/10 on
x₁, changing its moment. The previous angular null direction has nonzero
second entry, hence cannot cancel the translation any longer. Expect
rank four and mobility zero. The added offsets make this a different
linkage. This is the rank sensitivity check.

Also reject v = 6/u before rank, the count alone, and the unfilled
intersection SE(3) ∩ SE(3) with dimension six as an answer for Bennett.
Run two separate plants. The Bennett plant treats its closure as a
filled three-dimensional group and returns 4 − 3. The Sarrus plant
returns two for the intersection. The harness must flag both.

One decided discrepancy or **any** numerical Bennett answer triggers
KILL-MARROW-LATTICE. A missing pose, failed closure, unexpected
abstention, rank mismatch or missed control also precludes funding.
Record the first output unchanged, including on failure. Only complete
agreement with the table and every control gives `falsifier-rejected`.
Otherwise record `falsifier-holds` and retain only exact sampled rank,
with method `rank`. A successful pilot permits advisory lattice work.
The rank method ships either way. GATE-GAUNT-08 and GATE-ATEL-02
require their own decisions.
