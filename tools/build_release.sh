#!/usr/bin/env bash
# tools/build_release.sh
#
# Build the Linux release tarballs locally for one or both target platforms:
# the static-musl binaries and the SDK, which is the runtime C ABI as a
# glibc-2.28 static library with its headers and CMake config (ADR-0065 D1/D2).
# Mirrors the build steps of .github/workflows/release.yml so maintainers can
# reproduce CI behavior before pushing a v-tag.
#
# This script does NOT sign, upload, or tag. Its only job is to produce the
# tarballs (each with a .sha256) under `dist/` so you can inspect the binaries
# and the SDK, run them, and diff them against a CI-built copy.
#
# Requirements:
#   - rustup with `x86_64-unknown-linux-musl` and/or
#     `aarch64-unknown-linux-musl` targets installed, plus the matching
#     `*-unknown-linux-gnu` target for the SDK library
#   - cargo-zigbuild  (cargo install --locked cargo-zigbuild)
#   - zig             (pip install ziglang, or a system `zig` on PATH)
#
# Usage:
#   tools/build_release.sh                 # build all supported platforms
#   tools/build_release.sh x86_64-linux    # build only one platform
#   tools/build_release.sh aarch64-linux
#   tools/build_release.sh --stage-only    # stage layout + license text only,
#                                          # no cross-compile (binaries and the
#                                          # SDK library stubbed); used by
#                                          # build_release_test.sh
#   tools/build_release.sh --root DIR      # read VERSION, license text and the
#                                          # SDK sources from DIR and write
#                                          # dist/ under it
#
# Output:
#   dist/configflux-v<version>-<platform>/{compiler,interpreter,runtime,cfx,LICENSE,NOTICE,LICENSING.md}
#   dist/configflux-v<version>-<platform>.tar.gz
#   dist/configflux-sdk-v<version>-<platform>/   (staged by tools/stage_sdk_prefix.sh)
#   dist/configflux-sdk-v<version>-<platform>.tar.gz
#
# The three license files ship VERBATIM at the tarball root. LICENSE and NOTICE
# both cross-reference LICENSING.md by name, and LICENSING.md carries the
# dual-license summary + Change Date table + commercial-licensing contact, so
# all three are load-bearing; a missing or empty one fails the build rather than
# shipping a tarball with omitted/dangling license terms. The check is
# self-contained so it holds when run from the published OSS source tree too.
#
# Exit codes:
#   0  success
#   1  usage error or missing prerequisite
#   2  build failed, a required license file (LICENSE, NOTICE, LICENSING.md)
#      is missing or empty at the repo root, or an SDK input (a header, the C
#      ABI version, the library's link line) is missing or unreadable
#
# Reference: docs/adrs/0009-binary-release-packaging.md,
#            docs/adrs/0065-sdk-distribution-and-customer-seat-conformance.md

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

usage() {
  cat <<'EOF'
Usage: tools/build_release.sh [PLATFORM] [--stage-only] [--root DIR]

PLATFORM is one of:
  x86_64-linux      Build only x86_64 (binaries: musl; SDK library: glibc 2.28)
  aarch64-linux     Build only aarch64 (binaries: musl; SDK library: glibc 2.28)
  (omitted)         Build both

Options:
  --stage-only      Assemble both tarball layouts + license text WITHOUT cross-
                    compiling; the four binaries and the SDK library are
                    stubbed. Lets the layout invariants be exercised with no
                    rustup/zig/musl toolchain.
  --root DIR        Read VERSION, the license text and the SDK sources from DIR
                    (and write dist/ under it) instead of this script's own
                    repo. Used by build_release_test.sh to target a throwaway
                    fixture.

See docs/adrs/0009-binary-release-packaging.md for the full decision record.
EOF
}

# ---------------------------------------------------------------------------
# Platform mapping: user-facing name -> rust target triple
# ---------------------------------------------------------------------------
declare -a ALL_PLATFORMS=(x86_64-linux aarch64-linux)
target_for() {
  case "$1" in
    x86_64-linux)  echo "x86_64-unknown-linux-musl" ;;
    aarch64-linux) echo "aarch64-unknown-linux-musl" ;;
    *) echo "" ;;
  esac
}
# The SDK library is built for glibc, because its consumers are glibc
# processes (ADR-0065 D2); the triple suffix below pins the glibc version
# cargo-zigbuild compiles against, which is the floor the SDK README states.
sdk_target_for() {
  case "$1" in
    x86_64-linux)  echo "x86_64-unknown-linux-gnu" ;;
    aarch64-linux) echo "aarch64-unknown-linux-gnu" ;;
    *) echo "" ;;
  esac
}
SDK_GLIBC_FLOOR="2.28"
SDK_LIB="libconfigflux_runtime_c_abi.a"
SDK_HEADER_DIR="sdk/cpp/include/configflux/sdk"
SDK_HEADERS=(runtime_c_abi.h runtime_linked_c_abi.h protocol_version.h)
ABI_SOURCE="runtime/src/runtime_c_abi.rs"

# License text shipped verbatim at the tarball root (validated present and
# non-empty below; the build fails closed if any is absent). All three are
# load-bearing under the BUSL-1.1 dual license (ADR-0046) and none is redundant:
# LICENSE is the operative grant, NOTICE carries copyright + third-party
# attribution, and LICENSING.md holds the dual-license summary, the Change Date
# table and the commercial-licensing contact. LICENSE and NOTICE BOTH
# cross-reference LICENSING.md by name, so dropping it would ship two dangling
# pointers.
RELEASE_LICENSE_FILES=(LICENSE NOTICE LICENSING.md)

# ---------------------------------------------------------------------------
# Arg parsing (order-independent: [PLATFORM] [--stage-only] [--root DIR])
# ---------------------------------------------------------------------------
STAGE_ONLY=0
PLATFORM_ARG=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    -h|--help)    usage; exit 0 ;;
    --stage-only) STAGE_ONLY=1; shift ;;
    --root)       ROOT="$(cd "${2:?--root needs a value}" && pwd)"; shift 2 ;;
    x86_64-linux|aarch64-linux)
      if [ -n "${PLATFORM_ARG}" ]; then
        echo "error: more than one platform given" >&2
        exit 1
      fi
      PLATFORM_ARG="$1"; shift ;;
    *)
      echo "error: unknown argument '$1'" >&2
      usage >&2
      exit 1 ;;
  esac
done

if [ -z "${PLATFORM_ARG}" ]; then
  PLATFORMS=("${ALL_PLATFORMS[@]}")
else
  PLATFORMS=("${PLATFORM_ARG}")
fi

# ---------------------------------------------------------------------------
# Prerequisite checks
# ---------------------------------------------------------------------------
# The cross-compile toolchain is only needed for a real build; --stage-only
# assembles the tarball layouts + license text with no toolchain at all, and
# needs only `ar` to write the stub library.
if [ "${STAGE_ONLY}" -eq 0 ]; then
  if ! command -v cargo-zigbuild >/dev/null 2>&1; then
    echo "error: cargo-zigbuild not found on PATH" >&2
    echo "       install with: cargo install --locked cargo-zigbuild" >&2
    exit 1
  fi

  if ! command -v cargo >/dev/null 2>&1; then
    echo "error: cargo not found on PATH" >&2
    exit 1
  fi
elif ! command -v ar >/dev/null 2>&1; then
  echo "error: ar not found on PATH (--stage-only writes a stub archive with it)" >&2
  exit 1
fi

# ---------------------------------------------------------------------------
# Resolve version (from VERSION file, or 0.0.0-dev if missing)
# ---------------------------------------------------------------------------
if [ -f "${ROOT}/VERSION" ]; then
  VERSION="$(tr -d '[:space:]' < "${ROOT}/VERSION")"
else
  VERSION="0.0.0-dev"
fi

# ---------------------------------------------------------------------------
# Build loop
# ---------------------------------------------------------------------------
cd "${ROOT}"
mkdir -p dist
WORK_TMP="$(mktemp -d)"
trap 'rm -rf "${WORK_TMP}"' EXIT

# ---------------------------------------------------------------------------
# License-text validation (FAIL CLOSED, up front before the cross-compile).
#
# Every RELEASE_LICENSE_FILES entry must be present and non-empty at the repo
# root. A release tarball that ships binaries with omitted or dangling license
# terms is a licensing defect, not a cosmetic gap — so a missing or empty
# license file aborts the build here rather than shipping silently (the old code
# copied NOTICE only `if [ -f NOTICE ]` and never shipped LICENSING.md at all).
# The check is self-contained (no repo-internal tooling), so it holds identically
# when this script runs from the published OSS source tree.
# ---------------------------------------------------------------------------
for l in "${RELEASE_LICENSE_FILES[@]}"; do
  if [ ! -s "${ROOT}/${l}" ]; then
    echo "error: required license file '${l}' is missing or empty at ${ROOT}/${l}" >&2
    echo "       — refusing to ship a release tarball with omitted/dangling license terms" >&2
    exit 2
  fi
done

# ---------------------------------------------------------------------------
# SDK inputs (FAIL CLOSED, up front for the same reason). The SDK tarball ships
# the three C ABI headers and records the C ABI version runtime_c_abi.rs
# declares; without either it would not describe the library it carries.
# ---------------------------------------------------------------------------
for h in "${SDK_HEADERS[@]}"; do
  if [ ! -s "${ROOT}/${SDK_HEADER_DIR}/${h}" ]; then
    echo "error: SDK header '${SDK_HEADER_DIR}/${h}' is missing or empty at ${ROOT}" >&2
    exit 2
  fi
done
abi_part() {  # <MAJOR|MINOR|PATCH>
  sed -n "s/^pub const CONFIGFLUX_RUNTIME_C_ABI_VERSION_$1: u32 = \([0-9][0-9]*\);$/\1/p" \
    "${ROOT}/${ABI_SOURCE}" 2>/dev/null || true
}
ABI_VERSION="$(abi_part MAJOR).$(abi_part MINOR).$(abi_part PATCH)"
if ! [[ "${ABI_VERSION}" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "error: cannot read one C ABI version (MAJOR, MINOR, PATCH) from ${ROOT}/${ABI_SOURCE}" >&2
  exit 2
fi

for platform in "${PLATFORMS[@]}"; do
  target="$(target_for "${platform}")"
  sdk_target="$(sdk_target_for "${platform}")"
  if [ -z "${target}" ] || [ -z "${sdk_target}" ]; then
    echo "error: no rust target mapping for platform '${platform}'" >&2
    exit 1
  fi

  echo "==> Building ${platform} (${target})"

  if [ "${STAGE_ONLY}" -eq 0 ]; then
    # Ensure rustup has the target installed (idempotent; requires rustup)
    if command -v rustup >/dev/null 2>&1; then
      rustup target add "${target}" >/dev/null 2>&1 || true
    fi

    # --bins: the runtime package also has the SDK's staticlib target, which
    # this musl build must not compile (ADR-0009 Amendment 5).
    cargo zigbuild --release --locked \
      --target "${target}" \
      --package compiler \
      --package interpreter \
      --package runtime \
      --package cfx \
      --bins
  else
    echo "    (stage-only: skipping cross-compile; binaries will be stubbed)"
  fi

  stage_dir="configflux-v${VERSION}-${platform}"
  stage_path="dist/${stage_dir}"
  rm -rf "${stage_path}"
  mkdir -p "${stage_path}"

  for bin in compiler interpreter runtime cfx; do
    if [ "${STAGE_ONLY}" -eq 0 ]; then
      cp "target/${target}/release/${bin}" "${stage_path}/${bin}"
    else
      # Stage-only: a mode-0755 stub stands in for the real binary so the
      # tarball layout + license invariant can be exercised without a build.
      printf '#!/bin/sh\necho "stub %s (stage-only build)" >&2\nexit 0\n' \
        "${bin}" > "${stage_path}/${bin}"
    fi
    chmod +x "${stage_path}/${bin}"
  done

  # License text: all three files, validated present up front, copied verbatim
  # to the tarball root. The post-copy non-empty assertion guards against a
  # future refactor silently dropping one (an empty license file is as much a
  # defect as an absent one).
  for l in "${RELEASE_LICENSE_FILES[@]}"; do
    cp "${ROOT}/${l}" "${stage_path}/${l}"
    [ -s "${stage_path}/${l}" ] || {
      echo "error: license file '${l}' empty after copy" >&2
      exit 2
    }
  done

  (
    cd dist
    tar --sort=name \
        --owner=0 --group=0 --numeric-owner \
        -czf "${stage_dir}.tar.gz" "${stage_dir}"
    sha256sum "${stage_dir}.tar.gz" > "${stage_dir}.tar.gz.sha256"
  )

  echo "==> Built dist/${stage_dir}.tar.gz"

  # -------------------------------------------------------------------------
  # SDK tarball (ADR-0065 D1/D2): the runtime C ABI static library, built for
  # the SDK_GLIBC_FLOOR glibc, staged with its headers and CMake config.
  # -------------------------------------------------------------------------
  echo "==> Building SDK ${platform} (${sdk_target}.${SDK_GLIBC_FLOOR})"
  sdk_dir="configflux-sdk-v${VERSION}-${platform}"
  native_args=()
  if [ "${STAGE_ONLY}" -eq 0 ]; then
    if command -v rustup >/dev/null 2>&1; then
      rustup target add "${sdk_target}" >/dev/null 2>&1 || true
    fi
    cargo zigbuild --release --locked \
      --target "${sdk_target}.${SDK_GLIBC_FLOOR}" \
      --package runtime \
      --lib
    # rustc reports the system libraries a consumer must link with the archive
    # only while compiling it, so a second pass recompiles the one crate with
    # `--print native-static-libs`. Plain `cargo rustc` cannot resolve the
    # glibc-suffixed triple, so cargo-zigbuild's rustc subcommand runs it.
    cargo-zigbuild rustc --release --locked --color never \
      --target "${sdk_target}.${SDK_GLIBC_FLOOR}" \
      --package runtime \
      --lib -- --print native-static-libs 2>&1 | tee "${WORK_TMP}/rustc.log"
    native_libs="$(sed -n 's/^note: native-static-libs: //p' "${WORK_TMP}/rustc.log" | tail -n 1)"
    if [ -z "${native_libs}" ]; then
      echo "error: rustc reported no native-static-libs for ${SDK_LIB}" >&2
      exit 2
    fi
    native_args=(--native-static-libs "${native_libs}")
    sdk_lib="target/${sdk_target}/release/${SDK_LIB}"
  else
    # Stage-only: an archive holding one stub member stands in for the library.
    echo "    (stage-only: skipping the SDK library build; it will be stubbed)"
    printf 'stage-only stub: no library was compiled\n' > "${WORK_TMP}/STAGE_ONLY_STUB"
    sdk_lib="${WORK_TMP}/${SDK_LIB}"
    rm -f "${sdk_lib}"
    ar rcs "${sdk_lib}" "${WORK_TMP}/STAGE_ONLY_STUB"
  fi

  rm -rf "dist/${sdk_dir}"
  "${SCRIPT_DIR}/stage_sdk_prefix.sh" \
    --lib "${sdk_lib}" \
    --headers "${ROOT}/${SDK_HEADER_DIR}" \
    --version "${VERSION}" \
    --abi-version "${ABI_VERSION}" \
    ${native_args[@]+"${native_args[@]}"} \
    --license-dir "${ROOT}" \
    --out "dist/${sdk_dir}"

  # File entries only, in sorted order: the archive lists exactly the D1
  # members below one top-level directory, and `tar -x` creates the parents.
  (
    cd dist
    find "${sdk_dir}" -type f -print | LC_ALL=C sort \
      | tar --owner=0 --group=0 --numeric-owner --no-recursion \
          -czf "${sdk_dir}.tar.gz" -T -
    sha256sum "${sdk_dir}.tar.gz" > "${sdk_dir}.tar.gz.sha256"
  )

  echo "==> Built dist/${sdk_dir}.tar.gz"
done

echo
echo "Done. Artifacts under dist/:"
ls -1 dist/*.tar.gz 2>/dev/null || true
