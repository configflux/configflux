#!/usr/bin/env bash
# Tests for tools/devcontainer/check_host_disk.sh, the host-drive floor the devcontainer's
# initializeCommand enforces before the container starts. Free space is driven
# through CONFIGFLUX_HOST_DF_OVERRIDE, so no real drive is inspected.
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPT="${SCRIPT_DIR}/check_host_disk.sh"
[[ -f "${SCRIPT}" ]] || { echo "FAIL: cannot locate ${SCRIPT}" >&2; exit 1; }

FAILURES=0
OUT="$(mktemp)"
trap 'rm -f "${OUT}"' EXIT

# expect <want-exit> <desc> <pattern|-> VAR=val...
expect() {
  local want="$1" desc="$2" pattern="$3" got=0
  shift 3
  ( for kv in "$@"; do export "${kv?}"; done; bash "${SCRIPT}" ) >"${OUT}" 2>&1 || got=$?
  if [[ "${got}" -ne "${want}" ]]; then
    printf 'FAIL - %s: expected exit %s, got %s\n' "${desc}" "${want}" "${got}" >&2
    cat "${OUT}" >&2
    FAILURES=$(( FAILURES + 1 ))
  elif [[ "${pattern}" != "-" ]] && ! grep -q -- "${pattern}" "${OUT}"; then
    printf 'FAIL - %s: output lacks %s\n' "${desc}" "${pattern}" >&2
    cat "${OUT}" >&2
    FAILURES=$(( FAILURES + 1 ))
  else
    printf 'ok  - %s\n' "${desc}"
  fi
}

expect 1 "a drive below the floor refuses the container start" "/mnt/d has 1GB free" \
  "CONFIGFLUX_HOST_DF_OVERRIDE=$(printf '69 /mnt/c\n1 /mnt/d')"

expect 0 "a drive between the floor and twice it warns but starts" "\[warn\] /mnt/d" \
  "CONFIGFLUX_HOST_DF_OVERRIDE=$(printf '200 /mnt/c\n45 /mnt/d')"

expect 0 "healthy drives start" "/mnt/d ok: 600GB" \
  "CONFIGFLUX_HOST_DF_OVERRIDE=$(printf '200 /mnt/c\n600 /mnt/d')"

expect 0 "a lowered floor lets one start through" "-" \
  "CONFIGFLUX_HOST_DF_OVERRIDE=1 /mnt/d" "CONFIGFLUX_HOST_DISK_MIN_GB=0"

# No Windows drive visible (not WSL, or an empty explicit list): nothing to
# check, so the start must never be refused.
expect 0 "no visible host drive never blocks" "-" \
  "CONFIGFLUX_HOST_DRIVES= " "CONFIGFLUX_HOST_DF_OVERRIDE="

if [[ "${FAILURES}" -gt 0 ]]; then
  echo "${FAILURES} check_host_disk test(s) failed" >&2
  exit 1
fi
echo "all check_host_disk tests passed"
