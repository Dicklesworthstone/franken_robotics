+++
[[row]]
id = "KA-783"
tests = ["xtask::check_deps::cert_dependency_fails", "frob-cert::independence_and_cli::source_scan_forbid_unsafe_and_forbidden_imports", "frob-cert::independence_and_cli::verify_reads_only_named_files"]
carrier = "N34-25, BD-026, N25b-05, N12-34"
pending = "N25b-05"
+++

# KA-783 — Auditor independence

The independent checker of §34.11 uses only the standard library. With
no dependency edges, `cargo tree -p frob-cert` contains just the root
line (N34-25). A copied crate must build offline on its pinned stable
compiler. Auditing a local bundle needs no network operations or child
processes, so both syscall counts must be zero (BD-026 and N25b-05).

At M1 the G0 auditor entry `ka:KA-783@auditor` must compare the standalone
`frob-verify` verdict with the daemon verdict for every corpus member
(N12-34). The two paths implement the same decision, so even one
disagreement fails GATE-WS-03.

Agreement alone cannot detect a shared hashing bug. In CX-362,
`N25b-05:shared-canonicalizer-drops-field` makes both sides omit a
statement field. Changing that field then passes with the defective
shared checker. The independent checker must reject the changed bundle.
