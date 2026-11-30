# ADR-WM-05: Zero-PII Private Video Quarantine and Partner Audit Redaction (`FROB-REF-518`)

- **Status:** Accepted
- **Date:** 2026-11-29
- **Owner:** `frob-worldmodel` (`UWM-01`, `UWM-02`, `UWM-06`, `WP-83`)
- **Cross-references:** `NWM-REF` (`FROB-REF-518`), `ADR-WM-02`

## Context

Real-world crowdsourced dashcam footage (such as Nexar's partner driving clips) and physical Arena recordings contain faces, license plates, GPS coordinates, EXIF metadata, and local filesystem paths. Exporting raw frames or unredacted metadata in audit reports, traces, or refusal error strings would violate partner privacy commitments.

## Decision

1. **Explicit `DatasetScope` tagging:** Every clip and audit bundle is tagged `synthetic`, `public`, or `private:<namespace>`.
2. **Fail-closed privacy gate (`FROB-REF-518`):**
   - When `dataset_scope` is `private:*`, `wm.export-audit` (`frob_worldmodel::export`) refuses any payload containing raw frame blobs, EXIF/GPS keys (`gps`, `lat`, `lon`, `exif`, `license_plate`), or absolute host filesystem paths (`/Users/`, `/home/`, `/Volumes/`, `C:\`) unless `--redact-private` strips them down to content-addressed BLAKE3 clip digests, kinematic physics metrics, and aggregate latent statistics.
3. **Zero-echo refusal rule:** Even `FROB-REF-518` refusal messages report ONLY the offending field pointer and redaction category (e.g., `observed = "private-frame-blob"` or `"private-pii-field"`), NEVER echoing the raw value or path.

## Consequences

- Makes `frob.nexar.audit/1` bundles safe to share directly with external partners without manual scrubbing.
