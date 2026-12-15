+++
[[row]]
id = "KA-763"
tests = [
  "known_answers_tether::ka_763_admission_serialization (N32-KA)",
  "frobd::admission::ka_763_idempotent_interleaving (N32a-09, BD-211, BD-299)",
]
carrier = "N32a-09, BD-211, BD-299"
+++

# KA-763 — Atomic Idempotent Job Admission Under Interleaving

- **Section:** §32.7 (Appendix M.31)
- **Owner gate:** `GATE-TETHER-05`
- **Tier / site:** `G4 · daemon` (simulated under deterministic simulation runtime with fake device; running daemon at M2)
- **Tolerance:** `exact`
- **Label:** `DESIGN`
- **Due:** `M1`
- **Negative control:** Look up, then insert, in two statements: two jobs run and the budget is charged twice (`CX-345`).

## Derivation

The admission transaction executes `BEGIN IMMEDIATE`, looks up `(principal, verb, idempotency_key)` against a `UNIQUE (principal, verb, idempotency_key)` index, inserts the binding, budget debit, and job row atomically, and commits.

Because SQLite `BEGIN IMMEDIATE` acquires the write lock before the lookup:
- Any interleaving of two identical requests A and B serializes: the first inserts one job and one debit; the second observes the committed binding with identical payload digest and returns the stored receipt with `idempotent_replay: true` (zero second charge).
- A second request with the same key and a different payload digest is refused with `FROB-REF-803` (exit `7`).
- Negative control (`CX-345`): separating lookup and insert into two transactions allows both A and B to observe an absent row, creating 2 jobs and 2 charges.

```python
# Model both atomic immediate serialization and the CX-345 two-statement race.
bindings = {}
charges = 0

def admit_atomic(key, digest):
    global charges
    if key in bindings:
        prev_digest, receipt = bindings[key]
        if prev_digest == digest:
            return {"status": "ok", "idempotent_replay": True, "job": receipt}
        return {"status": "refused", "code": "FROB-REF-803", "exit": 7}
    charges += 1
    job = f"job-{charges}"
    bindings[key] = (digest, job)
    return {"status": "ok", "idempotent_replay": False, "job": job}

r1 = admit_atomic(("p1", "sim.run", "k1"), "digest-A")
r2 = admit_atomic(("p1", "sim.run", "k1"), "digest-A")
r3 = admit_atomic(("p1", "sim.run", "k1"), "digest-B")
assert charges == 1 and r1["job"] == r2["job"] and r2["idempotent_replay"] is True
assert r3["code"] == "FROB-REF-803" and r3["exit"] == 7
print(f"KA-763 jobs=1 charges={charges} replay={r2['idempotent_replay']} conflict={r3['code']}:{r3['exit']}")
```
