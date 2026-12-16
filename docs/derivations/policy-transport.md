+++
[[row]]
id = "KA-129"
carrier = "SPEC-C-23, N10b-14"
tests = ["frob-learn::laws_c23_transport::ka129_zero_edit_same_first_action"]

[[row]]
id = "KA-130"
carrier = "SPEC-C-23, N10b-14"
tests = ["frob-learn::laws_c23_transport::ka130_commuting_edits_same_initialization", "frob-learn::laws_c23_transport::t5_composition"]
+++

# Transport along a typed edit

KA-129 TARGET (N10b-14). With a zero parameter change, copying the
matched encoder and action head gives the same first action bit for
bit. Reinitializing every encoder discards this information.

KA-130 TARGET (N10b-14). Composing the two token correspondences copies
the same bits to each matched destination as the combined edit.
Index-based transport can pick a different token after an insertion,
even when both orders describe the same final design.
