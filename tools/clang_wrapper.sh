#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=tools/clang_toolchain_env.sh
source "${SCRIPT_DIR}/clang_toolchain_env.sh"

usage() {
  cat <<'EOF'
Usage:
  tools/clang_wrapper.sh --compiler <clang|clang++> [compiler args...]

Description:
  Resolves a clang/clang++ executable for ConfigFlux clang-only builds.
  Resolution order:
    1. CONFIGFLUX_CLANG_BIN_DIR/<compiler>[(-18)]
    2. the optional clang bundle in CONFIGFLUX_CLANG_TOOLCHAIN_DIR (default:
       $XDG_CACHE_HOME/configflux/clang-toolchain when XDG_CACHE_HOME is an
       absolute path, else $HOME/.cache/configflux/clang-toolchain)
    3. <compiler> on PATH
    4. common distro install paths

  The bundle is used only when the current user owns its directory and
  neither group nor others can write it. Any other bundle is ignored with a
  warning, and resolution goes on with PATH. While the bundle is not used,
  step 3 skips every <compiler> inside its directory.

  If no compiler is found, run:
    tools/install_clang_toolchain.sh
EOF
}

if [[ $# -lt 1 ]]; then
  usage >&2
  exit 2
fi

compiler=""
case "$1" in
  --compiler=clang)
    compiler="clang"
    shift
    ;;
  --compiler=clang++)
    compiler="clang++"
    shift
    ;;
  --compiler)
    if [[ $# -lt 2 ]]; then
      usage >&2
      exit 2
    fi
    compiler="$2"
    shift 2
    ;;
  -h|--help)
    usage
    exit 0
    ;;
  *)
    usage >&2
    exit 2
    ;;
esac

if [[ "${compiler}" != "clang" && "${compiler}" != "clang++" ]]; then
  echo "error: unsupported compiler '${compiler}' (expected clang or clang++)" >&2
  exit 2
fi

# The bundle's compilers and library directories come only from a vetted
# bundle, through its canonical path. A refused bundle is skipped rather than
# fatal: otherwise any account able to create the configured directory could
# break every other user's builds.
bundle_dir="$(configflux_clang_toolchain_dir)"
bundle_root=""
bundle_lib_path=""
bundle_status=0
bundle_vetted="$(configflux_clang_vetted_toolchain_dir "${bundle_dir}")" || bundle_status=$?
case "${bundle_status}" in
  0)
    bundle_root="${bundle_vetted}/root"
    bundle_lib_path="$(configflux_clang_runtime_lib_path "${bundle_root}")"
    ;;
  1)  # nothing there: no bundle, and nothing to report
    ;;
  *)
    echo "warning: ignoring clang bundle at ${bundle_dir}: ${bundle_vetted}" >&2
    ;;
esac

# lexical_path PATH: PATH made absolute from the current directory, with empty
# and "." components dropped and each ".." dropping the component before it.
lexical_path() {
  local rest="$1/" part folded=""
  if [[ "$1" != /* ]]; then rest="${PWD}/${rest}"; fi
  while [[ -n "${rest}" ]]; do
    part="${rest%%/*}"
    rest="${rest#*/}"
    case "${part}" in
      "" | .) ;;
      ..) folded="${folded%/*}" ;;
      *) folded="${folded}/${part}" ;;
    esac
  done
  printf '%s\n' "${folded:-/}"
}

# A PATH entry inside the bundle directory would supply the bundle's compiler
# all the same. So unless the bundle passed vetting, whether it was refused or
# absent (a directory may appear after the check), the PATH step skips every
# candidate inside that directory. A candidate is inside when its spelling or
# its canonical path equals, or lies below on whole path components, either
# the configured location made absolute or that location's canonical path.
declare -a unvetted_bundle=()
if [[ "${bundle_status}" -ne 0 && -n "${bundle_dir}" ]]; then
  unvetted_bundle+=("$(lexical_path "${bundle_dir}")")
  if bundle_real="$(readlink -f -- "${bundle_dir}" 2>/dev/null)" && [[ -n "${bundle_real}" ]]; then
    unvetted_bundle+=("${bundle_real}")
  fi
fi
in_unvetted_bundle() {  # in_unvetted_bundle FILE
  local form bound
  for form in "$(lexical_path "$1")" "$(readlink -f -- "$1" 2>/dev/null)"; do
    for bound in "${unvetted_bundle[@]}"; do
      if [[ -n "${form}" && ( "${form}" == "${bound}" || "${form}" == "${bound%/}/"* ) ]]; then
        return 0
      fi
    done
  done
  return 1
}

declare -a candidates=()

if [[ -n "${CONFIGFLUX_CLANG_BIN_DIR:-}" ]]; then
  candidates+=("${CONFIGFLUX_CLANG_BIN_DIR}/${compiler}")
  candidates+=("${CONFIGFLUX_CLANG_BIN_DIR}/${compiler}-18")
fi

if [[ -n "${bundle_root}" ]]; then
  candidates+=("${bundle_root}/usr/bin/${compiler}-18")
  candidates+=("${bundle_root}/usr/bin/${compiler}")
fi

path_candidate="$(command -v "${compiler}" 2>/dev/null)" || path_candidate=""
if [[ -n "${path_candidate}" && ${#unvetted_bundle[@]} -gt 0 ]] &&
  in_unvetted_bundle "${path_candidate}"; then
  # The first hit lies in the unvetted bundle, so walk PATH in order for the
  # first executable <compiler> outside it.
  path_candidate=""
  path_rest="${PATH-}:"
  while [[ -z "${path_candidate}" && -n "${path_rest}" ]]; do
    path_entry="${path_rest%%:*}"
    path_rest="${path_rest#*:}"
    path_candidate="${path_entry:-.}/${compiler}"
    if [[ ! -f "${path_candidate}" || ! -x "${path_candidate}" ]] ||
      in_unvetted_bundle "${path_candidate}"; then
      path_candidate=""
    fi
  done
fi
if [[ -n "${path_candidate}" ]]; then
  # Avoid infinite recursion: skip if PATH resolves back to our own wrapper
  # or to a shim that would re-invoke us (e.g. tools/clang → clang_wrapper.sh).
  # Use readlink -f to canonicalise paths — the Bazel sandbox and git worktrees
  # may expose the script through symlink chains or different mount points that
  # make naive path comparison unreliable.
  path_candidate_real="$(readlink -f "${path_candidate}" 2>/dev/null || echo "${path_candidate}")"
  script_real="$(readlink -f "${BASH_SOURCE[0]}" 2>/dev/null || echo "${BASH_SOURCE[0]}")"
  _clang_wrapper_is_self() {
    # (a) candidate IS the wrapper itself (symlink or same file)
    [[ "${path_candidate_real}" == "${script_real}" ]] && return 0
    # (b) candidate sits next to a clang_wrapper.sh — it is a shim that
    #     would re-invoke us, causing infinite recursion
    local cand_dir
    cand_dir="$(dirname "${path_candidate_real}")"
    [[ -f "${cand_dir}/clang_wrapper.sh" ]] && return 0
    return 1
  }
  if ! _clang_wrapper_is_self; then
    candidates+=("${path_candidate}")
  fi
fi

candidates+=("/usr/bin/${compiler}")
candidates+=("/usr/local/bin/${compiler}")
candidates+=("/usr/lib/llvm-18/bin/${compiler}")
candidates+=("/usr/lib/llvm-17/bin/${compiler}")
candidates+=("/opt/homebrew/opt/llvm/bin/${compiler}")

resolved=""
for candidate in "${candidates[@]}"; do
  if [[ -x "${candidate}" ]]; then
    resolved="${candidate}"
    break
  fi
done

if [[ -z "${resolved}" ]]; then
  echo "error: unable to locate ${compiler}" >&2
  echo "hint: run tools/install_clang_toolchain.sh to install a local non-root clang bundle" >&2
  echo "hint: or set CONFIGFLUX_CLANG_BIN_DIR to a directory containing ${compiler}" >&2
  exit 1
fi

if [[ -n "${bundle_root}" && "${resolved}" == "${bundle_root}/"* && -n "${bundle_lib_path}" ]]; then
  if [[ -n "${LD_LIBRARY_PATH:-}" ]]; then
    export LD_LIBRARY_PATH="${bundle_lib_path}:${LD_LIBRARY_PATH}"
  else
    export LD_LIBRARY_PATH="${bundle_lib_path}"
  fi
fi

exec "${resolved}" "$@"
