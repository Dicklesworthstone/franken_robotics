+++
[[row]]
id = "KA-782"
tests = ["frob-core::json_fuzz_lane::json_admit_fuzz_10m", "frob-core::json_fuzz_lane::json_admit_fuzz_planted_negative_caught"]
carrier = "N34-22, BD-141, N34p1-01, N34p1-02, N34p1-03, BD-410, N34-23"
pending = "N34-22"
+++

# KA-782 — Format round trips

For each format due under §34.9, parsing and writing a canonical artifact
must return exactly its original bytes. The same holds for the printed
view after conversion through canonical form where a view exists. A
single-byte change to a canonical encoding must either be refused or
produce a different identity. Otherwise distinct encodings would pass
as the same canonical artifact. The allowed difference count is zero.
The key-order defect of KA-781 breaks the first relation.

GATE-WS-02 requires 10,000 seeded cases per applicable relation per
format on the G3 host. G4 separately requires zero panics in 10⁷ fuzz
executions per reader. The shared JSON admission test covers only that
reader. N34-22 owns the harness and N34-23 the user path.

The M1 denominator is seven (BD-141). N34p1-01 adds `.fscene` at M2,
N34p1-02 adds `.fclear` and `.fmcw` at M3, and N34p1-03 adds `.fskill`
and `.fenergy` at M4. BD-410 adds `.fbuild` at M5. The successive
denominators are 7, 8, 10, 12 and 13. Count only due formats in the
measurement for `ka:KA-782@host`.
