+++
[[row]]
id = "KA-532"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_arithmetic_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "fnp_stride_converter (BD-036)", "spark_stride_boundary_contract (N21a-05)"]
carrier = "BD-036, N21a-05"
+++

# Stride Conventions at the Kernel Boundary (`spark-stride-conventions`, KA-532)

- **Authority:** §21.5, §21.23, Appendix M.20, `N21-KA` Notes 6 and 7.
- **Classification:** `DESIGN arithmetic`.

## Derivation

Consider a contiguous $2 \times 2$ row-major `f32` (4-byte) array with shape `(2, 2)`:
- **Element strides:** $(2, 1)$. Element index for `[1, 1]` is $1 \cdot 2 + 1 \cdot 1 = 3$.
- **Byte strides:** $(8, 4)$ (4 bytes per `f32`). Dividing by element size $4$ recovers element strides $(2, 1)$ and element index $3$.
- **Unconverted verbatim bug:** interpreting byte strides $(8, 4)$ directly as element strides onto a 16-element buffer computes $1 \cdot 8 + 1 \cdot 4 = 12$, which stays silently in bounds while reading the wrong element.

Any view crossing the kernel boundary must carry its stride unit and signedness, materialize a contiguous copy charged to the receipt, or refuse under a zero-copy contract (`FROB-REF-617`).

## Negative control

Plant `N21c-30:spark.verbatim-strides`: a verbatim stride copy onto a 16-element buffer reads element $8 + 4 = 12$ instead of $3$ and must be caught. Per Note 7, this plant is shared with `CX-218` and takes the gates of `CX-218`'s record when `N21-CX` lands.
