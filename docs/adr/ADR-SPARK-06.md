# ADR-SPARK-06: One Arena per Bucket, Epoch-Fenced Leases, and Fingerprint-Keyed Kernel Cache

## Status

accepted

## Decision

1. Each bucket owns one device arena allocated once up front; the host reads device memory only under an explicit, epoch-fenced lease.
2. Compiled device kernel binaries live in a content-addressed cache keyed by the canonical hardware fingerprint (`frob.fingerprint/1`), driver/compiler version, and kernel manifest digest.

## Reason

Eliminating per-step device allocations keeps the hot stepping path deterministic and leak-free. Keying the binary cache by the full hardware and toolchain fingerprint guarantees no stale binary is loaded after a driver, GPU, or compiler update.

## Alternatives rejected

- Allocating and freeing device buffers on every simulation step.
- Keying the compiled kernel cache by an unstable or non-cryptographic hasher (or omitting driver/device identity from the key).

## Enforcement

- `INV-SPARK-03` (zero hot-path device allocations after arena initialization)
- `INV-SPARK-06` (epoch-fenced host lease enforcement and fingerprint-keyed binary cache hit/invalidation)
- `GATE-SPARK-07`, `GATE-SPARK-11` (hardware fingerprint repeatability and arena/cache gates)
- `FROB-REF-612`, `FROB-REF-614` (arena/lease and cache-key refusals)

## Governed beads

- `BD-173` (Spark device services: arena, epoch-fenced leases, kernel cache `spark.cache`, `spark.precompile`)
- `BD-029` (hardware fingerprint `frob.fingerprint/1`)

## Revisit when

- Cross-process shared device arenas or remote precompiled binary distribution requires extending the cache key or lease protocol.
