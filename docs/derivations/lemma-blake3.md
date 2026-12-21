+++
[[row]]
id = "KA-223"
carrier = "N12-10"
tests = [
  "frob-cert::blake3_vectors::blake3_vectors",
  "frob-cert::blake3_vectors::blake3_empty",
]
+++

# KA-223 · Auditor digest parity

The published BLAKE3 empty digest is
`af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262`.
Compare all output bytes for each published vector. The independent
N12-10 comparison with fs-blake3 requires one million random inputs
and zero disagreements. A published-vector run alone leaves it open.

What the control gives (`N38b-30`, `KA-223`, `NC-1881`, `frob-cert/nc-blake3-fixed-counter`): holding the BLAKE3 chunk counter at `0` after chunk `0` produces a digest mismatch on every official vector longer than one `1,024`-byte chunk.
