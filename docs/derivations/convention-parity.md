+++

[[row]]
id = "KA-195"
tests = ["frob-lie::sagittal_mirror_axes (N13-02)"]
carrier = "N13-02"

[[row]]
id = "KA-196"
tests = ["frob-lie::parity_map_preserves_pairing_and_bracket (N13-02)"]
carrier = "N13-02"
+++

# Reflection through the sagittal plane

For an orthogonal P the cross product of Pa and Pb is det(P) P(a × b). Thus torque and angular velocity both acquire the determinant, while force and linear velocity transform by P. Two axial factors cancel in their dot product. Substitution into the rotational and mixed terms of the bracket gives the same transformed bracket.

For P = diag(1,−1,1) the angular block is diag(−1,1,−1). Pitch is fixed, while roll and yaw change sign. Omitting the determinant incorrectly preserves yaw.

What the control gives (`N38b-30`, `NC-1871`, linked `N13-02` / `N13-18:M4`, `frob-lie/cx-100`): with `T(P) = diag(P, P)` reflecting angular vectors as polar vectors, the mirrored Lie bracket disagrees with `T([xi, eta])` under sagittal reflection `P = diag(1, -1, 1)`.
