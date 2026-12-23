#!/usr/bin/env bash
# Shared verb-cluster conformance helper library (`NJL-02`, `GATE-TETHER-02`).
#
# Sourced by `scripts/e2e/verbs_<cluster>.sh` after `scripts/e2e/lib.sh`.
# Provides `verbs_cluster_conformance <cluster> [milestone]`.
# Compatible with bash 3.2 (macOS) and Linux. Never deletes files or directories (AGENTS.md Rule 6).

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  printf 'scripts/e2e/verbs_lib.sh must be sourced, not executed\n' >&2
  exit 2
fi

_verbs_resolve_diff_bin() {
  if [ -n "${FROB_SURFACE_DIFF_BIN:-}" ] && [ -x "${FROB_SURFACE_DIFF_BIN}" ]; then
    printf '%s' "${FROB_SURFACE_DIFF_BIN}"
    return 0
  fi
  local cand
  for cand in \
    "${CARGO_TARGET_DIR:-}/debug/frob-surface-diff" \
    "${CARGO_TARGET_DIR:-}/release/frob-surface-diff" \
    "${E2E_REPO_ROOT}/target/debug/frob-surface-diff" \
    "${E2E_REPO_ROOT}/target/release/frob-surface-diff"; do
    if [ -n "${cand}" ] && [ -x "${cand}" ]; then
      printf '%s' "${cand}"
      return 0
    fi
  done
  if command -v frob-surface-diff >/dev/null 2>&1; then
    command -v frob-surface-diff
    return 0
  fi
  return 1
}

_verbs_resolve_mcp_bin() {
  if [ -n "${FROB_MCP_BIN:-}" ] && [ -x "${FROB_MCP_BIN}" ]; then
    printf '%s' "${FROB_MCP_BIN}"
    return 0
  fi
  local cand
  for cand in \
    "${CARGO_TARGET_DIR:-}/debug/frob-mcp" \
    "${CARGO_TARGET_DIR:-}/release/frob-mcp" \
    "${E2E_REPO_ROOT}/target/debug/frob-mcp" \
    "${E2E_REPO_ROOT}/target/release/frob-mcp"; do
    if [ -n "${cand}" ] && [ -x "${cand}" ]; then
      printf '%s' "${cand}"
      return 0
    fi
  done
  if command -v frob-mcp >/dev/null 2>&1; then
    command -v frob-mcp
    return 0
  fi
  return 1
}

# Run all six logged conformance checks for `<cluster>`:
#   1. `frob-surface-diff parity --cluster <cluster>`
#   2. `frob-surface-diff snapshot --check --cluster <cluster>`
#   3. First registry example per verb (with identity substitution, `--sync-wait-ms` on exit-8 wait)
#   4. Live MCP parity call over stdio (`frob-mcp`) and daemon HTTP (`frobd --mcp` when present, else logged skip N32a-14)
#   5. Behavioural refusal checks (802 misspelt parameter; 805 missing key skipped at M0 naming N32a-09; 724 absent handler)
#   6. Single-envelope (`INV-TETHER-02`) and zero exit-1 assertion across all calls
verbs_cluster_conformance() {
  local cluster="${1:-}"
  local milestone="${2:-M0}"
  if [ -z "${cluster}" ]; then
    printf 'verbs_cluster_conformance requires <cluster>\n' >&2
    return 2
  fi

  local diff_bin=""
  if ! diff_bin="$(_verbs_resolve_diff_bin)"; then
    e2e_skip "frob-surface-diff binary not built; build with cargo build -p frob-conformance --bin frob-surface-diff"
    return 0
  fi

  local mcp_bin=""
  # e2e_init runs in scratch, which may be outside the checkout.
  local parity_args=(parity --repo-root "${E2E_REPO_ROOT}" --cluster "${cluster}" --milestone "${milestone}" --frob "${FROB_BIN}" --json)
  if mcp_bin="$(_verbs_resolve_mcp_bin)"; then
    parity_args+=(--frob-mcp "${mcp_bin}")
  elif [ -n "${FROB_MCP_URL:-}" ]; then
    parity_args+=(--mcp-url "${FROB_MCP_URL}")
  else
    e2e_skip "live frob-mcp binary absent; running CLI-only parity (--no-mcp)"
    parity_args+=(--no-mcp)
  fi

  e2e_step "cluster_${cluster}_parity" "Run frob-surface-diff parity for cluster ${cluster}"
  e2e_cmd --name "surface_diff_parity_${cluster}" -- "${diff_bin}" "${parity_args[@]}"
  e2e_assert_eq "parity_${cluster}_exit" "${E2E_LAST_EXIT}" "0"
  e2e_assert_json "parity_${cluster}_schema" "/schema" "frob.verbs.parity/1"
  e2e_assert_json "parity_${cluster}_missing_cli" "/missing_cli" "[]"
  e2e_assert_json "parity_${cluster}_missing_mcp" "/missing_mcp" "[]"
  e2e_assert_json "parity_${cluster}_extra_cli" "/extra_cli" "[]"
  e2e_assert_json "parity_${cluster}_extra_mcp" "/extra_mcp" "[]"
  e2e_assert_json "parity_${cluster}_field_diffs" "/field_diffs" "[]"
  e2e_assert_json "parity_${cluster}_behaviour_diffs" "/behaviour_diffs" "[]"

  e2e_step "cluster_${cluster}_snapshot" "Verify D0 golden help snapshots for cluster ${cluster}"
  if [ -d "${E2E_REPO_ROOT}/fixtures/golden/verbs/${cluster}" ]; then
    e2e_cmd --name "surface_diff_snapshot_${cluster}" -- \
      "${diff_bin}" snapshot --repo-root "${E2E_REPO_ROOT}" --check --cluster "${cluster}" --frob "${FROB_BIN}" --json
    e2e_assert_eq "snapshot_${cluster}_exit" "${E2E_LAST_EXIT}" "0"
    e2e_assert_json "snapshot_${cluster}_diffs" "/diffs" "0"
  else
    e2e_skip "no golden snapshot directory fixtures/golden/verbs/${cluster} yet"
  fi

  e2e_step "cluster_${cluster}_daemon_mcp" "Check frobd --mcp parity (N32a-14, M2)"
  if [ -n "${FROBD_MCP_URL:-}" ]; then
    e2e_cmd --name "surface_diff_frobd_mcp_${cluster}" -- \
      "${diff_bin}" parity --repo-root "${E2E_REPO_ROOT}" --cluster "${cluster}" --milestone "${milestone}" \
      --frob "${FROB_BIN}" --mcp-url "${FROBD_MCP_URL}" --json
    e2e_assert_eq "frobd_mcp_parity_${cluster}_exit" "${E2E_LAST_EXIT}" "0"
  else
    e2e_skip "frobd --mcp daemon transport lands in N32a-14 (M2)"
  fi
}
