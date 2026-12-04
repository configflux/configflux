#!/usr/bin/env bash

# configflux_clang_toolchain_dir: print where the optional clang bundle lives,
# or nothing when there is no location. CONFIGFLUX_CLANG_TOOLCHAIN_DIR wins
# when non-empty; otherwise the bundle lives in the per-user cache directory,
# $XDG_CACHE_HOME (only when absolute) or else $HOME/.cache (only when
# absolute). It is never a fixed name in a shared directory such as /tmp,
# which another local account could create first.
configflux_clang_toolchain_dir() {
  if [[ -n "${CONFIGFLUX_CLANG_TOOLCHAIN_DIR:-}" ]]; then
    printf '%s\n' "${CONFIGFLUX_CLANG_TOOLCHAIN_DIR}"
  elif [[ "${XDG_CACHE_HOME:-}" == /* ]]; then
    printf '%s\n' "${XDG_CACHE_HOME}/configflux/clang-toolchain"
  elif [[ "${HOME:-}" == /* ]]; then
    printf '%s\n' "${HOME}/.cache/configflux/clang-toolchain"
  fi
}

# configflux_clang_vetted_toolchain_dir DIR: decide whether a bundle directory
# may be used. It prints on stdout in every case and leaves messages to the
# caller:
#   1: DIR is empty or nothing exists there; prints nothing.
#   2: DIR is refused; prints one reason: "not a directory", "not accessible",
#      "not owned by the current user" or "writable by group or others".
#   0: DIR may be used; prints its canonical path, every symlink resolved.
# Only the effective user is an accepted owner. Callers use the canonical path
# from then on, so a symlink changed after the check cannot redirect them.
configflux_clang_vetted_toolchain_dir() {
  local dir="${1:-}" canonical writable

  if [[ -z "${dir}" ]] || [[ ! -e "${dir}" && ! -L "${dir}" ]]; then
    return 1
  fi
  # A relative DIR must not be looked up through CDPATH or read as "cd -".
  if [[ "${dir}" != /* ]]; then
    dir="./${dir}"
  fi
  if [[ ! -d "${dir}" ]]; then
    printf '%s\n' "not a directory"
    return 2
  fi
  if ! canonical="$(CDPATH='' cd -P -- "${dir}" 2>/dev/null && pwd -P)"; then
    printf '%s\n' "not accessible"
    return 2
  fi
  if [[ ! -O "${canonical}" ]]; then
    printf '%s\n' "not owned by the current user"
    return 2
  fi
  if ! writable="$(find "${canonical}" -prune \( -perm -020 -o -perm -002 \) -print 2>/dev/null)"; then
    printf '%s\n' "not accessible"
    return 2
  fi
  if [[ -n "${writable}" ]]; then
    printf '%s\n' "writable by group or others"
    return 2
  fi
  printf '%s\n' "${canonical}"
}

configflux_clang_runtime_lib_path() {
  local root_dir="$1"
  local multiarch=""
  local joined=""
  local candidate
  local -a candidates=()
  local -a existing=()
  local -A seen=()

  if command -v dpkg-architecture >/dev/null 2>&1; then
    # dpkg-architecture learns the host type by running "$CC -dumpmachine"
    # (gcc when CC is unset). CC can name the clang shim or launcher that is
    # asking, which would then re-enter itself without bound, so the probe
    # runs with CC and CXX unset.
    multiarch="$(unset CC CXX; dpkg-architecture -qDEB_HOST_MULTIARCH 2>/dev/null || true)"
  fi

  if [[ -n "${multiarch}" ]]; then
    candidates+=("${root_dir}/usr/lib/${multiarch}")
    candidates+=("${root_dir}/lib/${multiarch}")
  fi

  candidates+=("${root_dir}/usr/lib")
  candidates+=("${root_dir}/lib")

  for candidate in "${root_dir}/usr/lib/"*-linux-gnu "${root_dir}/lib/"*-linux-gnu; do
    if [[ -d "${candidate}" ]]; then
      candidates+=("${candidate}")
    fi
  done

  for candidate in "${candidates[@]}"; do
    if [[ ! -d "${candidate}" ]]; then
      continue
    fi
    if [[ -n "${seen["${candidate}"]+x}" ]]; then
      continue
    fi
    seen["${candidate}"]=1
    existing+=("${candidate}")
  done

  for candidate in "${existing[@]}"; do
    if [[ -z "${joined}" ]]; then
      joined="${candidate}"
    else
      joined="${joined}:${candidate}"
    fi
  done

  printf '%s\n' "${joined}"
}
