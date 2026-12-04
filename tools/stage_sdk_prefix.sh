#!/usr/bin/env bash
# SPDX-License-Identifier: BUSL-1.1
#
# tools/stage_sdk_prefix.sh
#
# Stage the ConfigFlux runtime SDK: the directory a release packs into
# configflux-sdk-v<release>-<platform>.tar.gz (ADR-0065 D1). It is a CMake
# install prefix for the runtime C ABI and holds exactly:
#
#   lib/libconfigflux_runtime_c_abi.a
#   lib/cmake/configflux_runtime/configflux_runtimeConfig.cmake
#   lib/cmake/configflux_runtime/configflux_runtimeConfigVersion.cmake
#   include/configflux/sdk/runtime_c_abi.h
#   include/configflux/sdk/runtime_linked_c_abi.h
#   include/configflux/sdk/protocol_version.h
#   share/configflux_runtime/ABI_VERSION
#   share/configflux_runtime/native-static-libs
#   LICENSE  NOTICE  LICENSING.md  README.md
#
# The CMake config exports the imported target configflux::runtime_c_abi and
# accepts only a request for its own version. CMake versions are numeric, so
# the package version is the release's numeric core (0.5.0 for 0.5.0-beta.1)
# and the config exports the full release as CONFIGFLUX_RUNTIME_RELEASE, which
# tells a beta from its final (ADR-0069 D2). Both CMake files and the README
# are rendered from the templates in tools/sdk_package/ by text substitution, so
# staging needs no cmake. The protocol schema version is read from the staged
# protocol_version.h; the C ABI version and the link line are given.
#
# Usage:
#   tools/stage_sdk_prefix.sh --lib <archive.a> --headers <dir> \
#     --version X.Y.Z[-beta.N] --abi-version A.B.C \
#     [--native-static-libs "<-l flags>"] [--license-dir <dir>] --out <dir>
#
#   --version             the release, a final X.Y.Z or a beta X.Y.Z-beta.N
#   --lib                 the runtime C ABI static library, copied as
#                         lib/libconfigflux_runtime_c_abi.a
#   --headers             the directory holding runtime_c_abi.h,
#                         runtime_linked_c_abi.h and protocol_version.h
#   --native-static-libs  the system libraries the archive needs, as rustc
#                         reports them (`--print native-static-libs`); default
#                         "-lgcc_s -lutil -lrt -lpthread -lm -ldl -lc"
#   --license-dir         where LICENSE, NOTICE and LICENSING.md are read;
#                         default: the source tree this script belongs to
#   --out                 the directory to create; it must be absent or empty,
#                         and its name is the archive name the README uses
#
# Exit codes:
#   0  staged
#   1  usage error
#   2  an input is missing, empty or malformed, or --out is not empty
#
# Reference: docs/adrs/0065-sdk-distribution-and-customer-seat-conformance.md

set -euo pipefail

# The real location, so the templates and the default license text are found
# beside the script even when it is invoked through a symlink.
SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
TEMPLATE_DIR="${SCRIPT_DIR}/sdk_package"

SDK_HEADERS=(runtime_c_abi.h runtime_linked_c_abi.h protocol_version.h)
LICENSE_FILES=(LICENSE NOTICE LICENSING.md)
DEFAULT_NATIVE_STATIC_LIBS="-lgcc_s -lutil -lrt -lpthread -lm -ldl -lc"

usage() {
  sed -n '/^# Usage:/,/^# Reference:/p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

die() {  # <exit code> <message>
  echo "stage_sdk_prefix: $2" >&2
  exit "$1"
}

LIB="" HEADERS="" VERSION="" ABI_VERSION="" OUT=""
NATIVE_LIBS="${DEFAULT_NATIVE_STATIC_LIBS}"
LICENSE_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
while [[ $# -gt 0 ]]; do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --lib|--headers|--version|--abi-version|--native-static-libs|--license-dir|--out)
      [[ $# -ge 2 ]] || die 1 "$1 needs a value"
      case "$1" in
        --lib) LIB="$2" ;;
        --headers) HEADERS="$2" ;;
        --version) VERSION="$2" ;;
        --abi-version) ABI_VERSION="$2" ;;
        --native-static-libs) NATIVE_LIBS="$2" ;;
        --license-dir) LICENSE_DIR="$2" ;;
        --out) OUT="$2" ;;
      esac
      shift 2 ;;
    *) usage >&2; die 1 "unknown argument '$1'" ;;
  esac
done
for pair in "--lib:${LIB}" "--headers:${HEADERS}" "--version:${VERSION}" \
  "--abi-version:${ABI_VERSION}" "--out:${OUT}"; do
  [[ -n "${pair#*:}" ]] || die 1 "${pair%%:*} is required"
done

# --- Validate every input before anything is written -------------------------
# Each value below lands in a rendered file; the character sets keep a value
# from ending a CMake string or a sed replacement early.
# The release version grammar (ADR-0069 D1), copied verbatim from its owner.
VERSION_ERE='[0-9]+\.[0-9]+\.[0-9]+(-beta\.[1-9][0-9]*)?'
[[ "${VERSION}" =~ ^${VERSION_ERE}$ ]] \
  || die 2 "--version '${VERSION}' is not X.Y.Z or X.Y.Z-beta.N"
# The numeric core, the only form a CMake version admits (ADR-0069 D2).
[[ "${VERSION}" =~ ^([0-9]+\.[0-9]+\.[0-9]+) ]]
CORE="${BASH_REMATCH[1]}"
[[ "${ABI_VERSION}" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] \
  || die 2 "--abi-version '${ABI_VERSION}' is not A.B.C"

read -r -a native_flags <<< "${NATIVE_LIBS}"
[[ ${#native_flags[@]} -gt 0 ]] || die 2 "--native-static-libs is empty"
for flag in "${native_flags[@]}"; do
  [[ "${flag}" =~ ^-l[A-Za-z0-9_.+-]+$ ]] \
    || die 2 "--native-static-libs holds '${flag}', which is not a -l<library> flag"
done
NATIVE_LIBS="${native_flags[*]}"
NATIVE_LIBS_CMAKE="$(IFS=';'; printf '%s' "${native_flags[*]}")"

[[ -f "${LIB}" && -s "${LIB}" ]] || die 2 "--lib '${LIB}' is missing or empty"
[[ "$(head -c 8 "${LIB}")" == '!<arch>' ]] \
  || die 2 "--lib '${LIB}' is not an ar archive"

for h in "${SDK_HEADERS[@]}"; do
  [[ -s "${HEADERS}/${h}" ]] || die 2 "header '${h}' is missing or empty in ${HEADERS}"
done
protocol="$(sed -n 's/.*kProtocolSchemaVersion[[:space:]]*=[[:space:]]*\([0-9][0-9]*\)[[:space:]]*;.*/\1/p' \
  "${HEADERS}/protocol_version.h")"
[[ "${protocol}" =~ ^[0-9]+$ ]] \
  || die 2 "no single kProtocolSchemaVersion in ${HEADERS}/protocol_version.h"

for l in "${LICENSE_FILES[@]}"; do
  [[ -s "${LICENSE_DIR}/${l}" ]] || die 2 "license file '${l}' is missing or empty in ${LICENSE_DIR}"
done
for t in configflux_runtimeConfig.cmake.in configflux_runtimeConfigVersion.cmake.in README.md.in; do
  [[ -s "${TEMPLATE_DIR}/${t}" ]] || die 2 "template '${t}' is missing in ${TEMPLATE_DIR}"
done

name="$(basename "${OUT}")"
[[ "${name}" =~ ^[A-Za-z0-9._+-]+$ ]] || die 2 "--out '${OUT}' has an unusable directory name"
if [[ -e "${OUT}" ]]; then
  [[ -d "${OUT}" && -z "$(ls -A "${OUT}")" ]] || die 2 "--out '${OUT}' exists and is not an empty directory"
fi

# --- Stage ---------------------------------------------------------------------
render() {  # <template> <destination>
  sed -e "s|@CONFIGFLUX_SDK_NAME@|${name}|g" \
      -e "s|@CONFIGFLUX_RUNTIME_VERSION@|${CORE}|g" \
      -e "s|@CONFIGFLUX_RUNTIME_RELEASE@|${VERSION}|g" \
      -e "s|@CONFIGFLUX_RUNTIME_ABI_VERSION@|${ABI_VERSION}|g" \
      -e "s|@CONFIGFLUX_RUNTIME_PROTOCOL_SCHEMA_VERSION@|${protocol}|g" \
      -e "s|@CONFIGFLUX_RUNTIME_NATIVE_STATIC_LIBS@|${NATIVE_LIBS_CMAKE}|g" \
      "${TEMPLATE_DIR}/$1" > "$2"
  chmod 0644 "$2"
  if grep -q '@CONFIGFLUX_[A-Z_]*@' "$2"; then
    die 2 "$1 left a placeholder unrendered in $2"
  fi
}

umask 022
cmake_dir="${OUT}/lib/cmake/configflux_runtime"
share_dir="${OUT}/share/configflux_runtime"
mkdir -p "${cmake_dir}" "${OUT}/include/configflux/sdk" "${share_dir}"

install -m 0644 "${LIB}" "${OUT}/lib/libconfigflux_runtime_c_abi.a"
for h in "${SDK_HEADERS[@]}"; do
  install -m 0644 "${HEADERS}/${h}" "${OUT}/include/configflux/sdk/${h}"
done
printf '%s\n' "${ABI_VERSION}" > "${share_dir}/ABI_VERSION"
printf '%s\n' "${NATIVE_LIBS}" > "${share_dir}/native-static-libs"
chmod 0644 "${share_dir}/ABI_VERSION" "${share_dir}/native-static-libs"

render configflux_runtimeConfig.cmake.in "${cmake_dir}/configflux_runtimeConfig.cmake"
render configflux_runtimeConfigVersion.cmake.in "${cmake_dir}/configflux_runtimeConfigVersion.cmake"
render README.md.in "${OUT}/README.md"
for l in "${LICENSE_FILES[@]}"; do
  install -m 0644 "${LICENSE_DIR}/${l}" "${OUT}/${l}"
done

echo "staged ${OUT} (release ${VERSION}, CMake version ${CORE}, C ABI ${ABI_VERSION}, protocol schema ${protocol})"
