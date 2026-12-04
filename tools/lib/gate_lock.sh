#!/usr/bin/env bash
# gate_lock.sh — one gate at a time per repository (ADR-0076 D1).
#
# gate_lock_exec <lockfile> <timeout_seconds> -- <command...>
#   Replaces the shell with `flock -o -w <timeout> <lockfile> <command...>`.
#   `-o` closes the lock fd in the child, so the lock lives in the flock parent
#   and a build server started by the command never inherits it. Exit 75 on
#   timeout. Prints one line when the lock is already held.

gate_lock_exec() {
  local lockfile="$1" timeout="$2"
  shift 2
  [[ "${1:-}" == "--" ]] && shift
  if ! flock -n "${lockfile}" true 2>/dev/null; then
    printf '[local-gate] waiting for the gate lock (%s); one gate at a time per repository (ADR-0076)\n' "${lockfile}" >&2
  fi
  exec flock -o -w "${timeout}" -E 75 "${lockfile}" "$@"
}

# gate_lock_reexec_if_needed <workspace_root> <gate_script> [gate args...]
#   Re-executes the gate under the lock unless CONFIGFLUX_GATE_LOCK=off or
#   CONFIGFLUX_GATE_LOCK_HELD=1 (a nested gate inherits the held lock). The lock
#   file lives in the common git dir, so every worktree shares it; without a git
#   dir (and no CONFIGFLUX_GATE_LOCK_FILE) the gate runs unlocked.
gate_lock_reexec_if_needed() {
  local root="$1" self="$2" lockfile="${CONFIGFLUX_GATE_LOCK_FILE:-}" common
  shift 2
  [[ "${CONFIGFLUX_GATE_LOCK:-on}" == "off" || "${CONFIGFLUX_GATE_LOCK_HELD:-}" == "1" ]] && return 0
  if [[ -z "${lockfile}" ]] \
    && common="$(git -C "${root}" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)"; then
    lockfile="${common}/configflux-gate.lock"
  fi
  if [[ -z "${lockfile}" ]]; then
    printf '[local-gate] no git dir; gate lock skipped\n'
    return 0
  fi
  export CONFIGFLUX_GATE_LOCK_HELD=1
  gate_lock_exec "${lockfile}" "${CONFIGFLUX_GATE_LOCK_TIMEOUT:-5400}" -- bash "${self}" "$@"
}
