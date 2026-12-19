# PILOT-MARROW-03 · Does changing the body frame change an inertia step?

FoggyBeaver registers N13-29 on 2026-12-19 UTC for WP-68, §13.10.
One CPU core gets at most 60 seconds. The primary calculation uses the
Python standard library. BoldMaple checks the committed inputs independently.
This is a feasibility test. It measures neither identification accuracy nor speed.

## Predictions before evaluation

For a uniform box of mass m, each diagonal second moment is m times the
corresponding squared side length divided by twelve. The 1 kg box has
sides (0.2, 0.1, 0.1) m. The 4 kg box has sides (0.1, 0.2, 0.2) m.
The two pseudo-inertias at the centre of mass are

- A = diag(1/300, 1/1200, 1/1200, 1)
- B = diag(1/300, 1/75, 1/75, 4).

For t = k/10 with k from 1 through 10, the affine-invariant path from A
to B has entries (1/300, 16ᵗ/1200, 16ᵗ/1200, 4ᵗ). At one half this
is a 2 kg cube with second moments 1/300. All four leading principal
minors must be positive. From B toward A, extrapolate at k equal to
11, 12, 13, 14, 15, 16, 18, 20, 25 and 30. The geodesic stays positive.
On the straight line the yy moment is 1/75 − t/80, which vanishes at
16/15. Mass is 4 − 3t, which vanishes at 4/3. Each becomes negative
strictly after its own crossing. The segment itself lies in a convex cone.

## Independent frame calculation

Shift by 1/20 m along x using the homogeneous translation G. Compute
the geodesic directly between GAGᵀ and GBGᵀ, with the principal square
root of the coupled x and mass block, symmetric whitening, and a matrix
power by linear interpolation on its two distinct eigenvalues. Compare
this result with Gγ(t)Gᵀ at all ten forward times. The two computations
share elementary interval operations. Neither supplies the other's inputs.
The other two diagonal entries are scalar powers. The remaining entries
are structurally zero. The receipt stores (xx, x-mass, yy, zz, mass).
Every endpoint is an integer in units of 2⁻²⁰⁰, rounded outwards.
Every pair of intervals must overlap and both widths must be below 2⁻¹⁵⁰.
At one half and one, both sides must contain the exact rational matrix.

Apply the scalar interpolation entry by entry to the nonzero entries
of the shifted matrices as a negative control. At the midpoint its xx
interval must miss 1/300 + 2/400 = 1/120. Missing this defect or
either straight-line crossing invalidates the run.

## Decision and replay

A nonpositive leading minor, disjoint transport bounds, a failed exact
anchor or an insufficiently narrow enclosure fails this pilot. Keep the
projected Euclidean fit if the falsifier holds. Passing supports only
positive definiteness on these inputs. The mass-support bound must be
checked separately after any step. KILL-MARROW-INERTIA also reads
PILOT-C-03 before funding N13-30.

Run `scripts/e2e/pilot_marrow_inertia.sh` after the registration commit.
The registered measurement is `python3 -I -B tools/pilots/marrow_inertia/geodesic.py`.
Its BLAKE3 digest is `blake3:8db9ead74796b5cf1f69d1e501bdf0233d204202236d3297929df92b28dfbd06`.
The receipt consists of exactly its newline-terminated JSON output.
