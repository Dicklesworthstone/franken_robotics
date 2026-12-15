+++
[[row]]
id = "KA-781"
tests = ["frob-core::canon::tests::key_order_identity", "frob-core::canon::tests::view_and_canonical_agree", "frob-conformance::ka_workspace::ka_781_key_order_identity", "frob-conformance::ka_workspace::ka_781_wrong_digest_fails_even_before_admission"]
carrier = "N34-18, N34-21, N34-22, N34-23"
+++

# KA-781 — Canonical key order

Under §34.9 both `{"b":1,"a":2}` and `{"a":2,"b":1}` denote the same map.
Sorting its keys by Unicode code point puts U+0061 before U+0062. Each
integer already has its shortest spelling. With no whitespace or final
newline the only canonical encoding is the 13 bytes `{"a":2,"b":1}`.
For a fixed schema the identity must agree exactly across both inputs.
Changing the schema changes the derive-key context.

On 2026-12-15, `tools/oracle/key_order_pair.py` supplied those bytes on
stdin to `b3sum 1.8.7` with `--derive-key <schema> --raw` for each of
the thirteen schemas in `registries/formats.toml`. The capture in
`tests/fixtures/oracle/key_order_pair.toml` pins each 32-byte result
and the SHA-256 of the executable, input, script and masked fixture.
No candidate writer or hashing implementation supplied the expected bytes.

The G0 host entry `ka:KA-781@host` compares both spellings in every domain.
Disabling key sorting (`N34-18:writer-no-key-sort`, CX-358) leaves the
first input in the wrong order. GATE-WS-02 must catch it. The same pair
is case 1 of N34-21, the respelling step of N34-22 and step 4 of N34-23.
