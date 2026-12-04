#!/usr/bin/env bash
# tools/devcontainer/check_host_disk.sh — host-drive floor, checked before the devcontainer
# starts.
#
# Trigger:  .devcontainer/devcontainer.json `initializeCommand`, which runs on
#           the host (WSL) before the container is created or started.
# Purpose:  The WSL and Docker Desktop virtual disks live on a Windows drive and
#           only ever grow. From inside the container that drive is invisible
#           (df reports the virtual disk), so this is the one point where its
#           free space can be checked. Below the floor the container does not
#           start: running out mid-build leaves Docker unable to mount its data
#           disk at all, which is far harder to recover from than a refused start.
# Behavior: Checks every Windows drive WSL mounts under /mnt/<letter> (or the
#           drives in CONFIGFLUX_HOST_DRIVES). Exit 1 below
#           CONFIGFLUX_HOST_DISK_MIN_GB, warn below twice that, exit 0
#           otherwise. Outside WSL there is nothing to see and it exits 0.
# Risk:     Read-only. A false block is cleared by freeing space, compacting the
#           VHDX, or lowering the floor for one start.
# Rollback: Remove the initializeCommand entry.
# Test seam: CONFIGFLUX_HOST_DF_OVERRIDE — newline list of "<free_gb> <mount>".
set -euo pipefail

MIN_GB="${CONFIGFLUX_HOST_DISK_MIN_GB:-30}"
WARN_GB=$(( MIN_GB * 2 ))

host_drives() {
  if [[ -n "${CONFIGFLUX_HOST_DRIVES:-}" ]]; then
    printf '%s\n' ${CONFIGFLUX_HOST_DRIVES}
    return 0
  fi
  awk '($3 == "9p" || $3 == "drvfs") && $2 ~ /^\/mnt\/[a-z]$/ {print $2}' /proc/mounts 2>/dev/null || true
}

drive_free_gb() {
  if [[ -n "${CONFIGFLUX_HOST_DF_OVERRIDE:-}" ]]; then
    printf '%s\n' "${CONFIGFLUX_HOST_DF_OVERRIDE}"
    return 0
  fi
  local drive free_kb
  while IFS= read -r drive; do
    [[ -n "${drive}" ]] || continue
    free_kb="$(timeout 10 df -Pk "${drive}" 2>/dev/null | awk 'NR==2 {print $4}' || true)"
    [[ -n "${free_kb}" ]] && printf '%s %s\n' "$(( free_kb / 1024 / 1024 ))" "${drive}"
  done < <(host_drives)
  return 0
}

rc=0
while read -r free drive; do
  [[ -n "${drive:-}" ]] || continue
  if [[ "${free}" -lt "${MIN_GB}" ]]; then
    printf '[host-disk][block] %s has %sGB free < %sGB floor. The devcontainer will not start.\n' "${drive}" "${free}" "${MIN_GB}" >&2
    printf '[host-disk][block] Free space there (docker builder prune, compact the WSL/Docker .vhdx with diskpart),\n' >&2
    printf '[host-disk][block] or start once with CONFIGFLUX_HOST_DISK_MIN_GB lowered.\n' >&2
    rc=1
  elif [[ "${free}" -lt "${WARN_GB}" ]]; then
    printf '[host-disk][warn] %s has %sGB free (< %sGB). Reclaim space soon.\n' "${drive}" "${free}" "${WARN_GB}" >&2
  else
    printf '[host-disk] %s ok: %sGB free\n' "${drive}" "${free}"
  fi
done < <(drive_free_gb)

exit "${rc}"
