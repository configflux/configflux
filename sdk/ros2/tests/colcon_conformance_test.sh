#!/usr/bin/env bash
# SPDX-License-Identifier: BUSL-1.1
#
# A real colcon build and test of the public ROS 2 package, the way a customer
# builds it (ADR-0065 D6).
#
# The package builds with plain colcon, no build-tool involvement, against:
#   * an SDK prefix that tools/stage_sdk_prefix.sh stages from the runtime C ABI
#     archive of this build (//runtime:runtime_c_abi_static), in the layout of
#     configflux-sdk-v<version>-<platform>.tar.gz; and
#   * the compiler, interpreter and runtime binaries of this build, in place of
#     the unpacked release binaries.
# sdk/cpp, sdk/ros2/src, examples/03-motor-controller and VERSION are copied
# into $TEST_TMPDIR/ws with their checkout layout, so nothing is written inside
# the source tree; HOME and COLCON_HOME point into $TEST_TMPDIR too, so no user
# configuration reaches the build.
#
# There is no skip: without /opt/ros this test FAILS. Whether a host without
# ROS 2 may leave it out is the per-change gate's decision
# (PROJECT_REQUIRE_ROS2), never this script's.
#
# The log records the wall time of each phase and one line with the peak of the
# summed resident set of the colcon process tree, sampled every 0.5 s over the
# colcon build and colcon test phases. Both are logged, not asserted.
set -euo pipefail

log() { printf 'colcon_conformance: %s\n' "$*"; }
fail() {
  printf 'colcon_conformance: FAIL: %s\n' "$*" >&2
  exit 1
}

# ---------------------------------------------------------------------------
# ROS 2 and the toolchain. A missing piece fails here, by name.
# ---------------------------------------------------------------------------
[[ -d /opt/ros ]] \
  || fail "/opt/ros is absent: this test builds the ROS 2 SDK with colcon and needs a ROS 2 installation (it never skips)"
ROS_DISTRO="${ROS_DISTRO:-$(ls /opt/ros | tail -1)}"
[[ -n "${ROS_DISTRO}" && -f "/opt/ros/${ROS_DISTRO}/setup.bash" ]] \
  || fail "no ROS 2 distribution to source: /opt/ros/${ROS_DISTRO}/setup.bash does not exist"
for tool in clang clang++ colcon python3; do
  command -v "${tool}" >/dev/null || fail "${tool} is not on PATH"
done

# ---------------------------------------------------------------------------
# Runfiles (rootpath env vars set by the sh_test `env` attribute).
# ---------------------------------------------------------------------------
[[ -n "${TEST_SRCDIR:-}" && -n "${TEST_TMPDIR:-}" ]] \
  || fail "TEST_SRCDIR and TEST_TMPDIR are unset; run this under bazel test"
RUNFILES_ROOT="${TEST_SRCDIR}/_main"
for var in COMPILER_RLOCATION INTERPRETER_RLOCATION RUNTIME_RLOCATION \
    C_ABI_LIB_RLOCATION STAGE_SDK_PREFIX_RLOCATION VERSION_RLOCATION; do
  [[ -n "${!var:-}" ]] || fail "${var} is not set by the sh_test env"
done
COMPILER="${RUNFILES_ROOT}/${COMPILER_RLOCATION}"
INTERPRETER="${RUNFILES_ROOT}/${INTERPRETER_RLOCATION}"
RUNTIME="${RUNFILES_ROOT}/${RUNTIME_RLOCATION}"
C_ABI_LIB="${RUNFILES_ROOT}/${C_ABI_LIB_RLOCATION}"
STAGE_SDK_PREFIX="${RUNFILES_ROOT}/${STAGE_SDK_PREFIX_RLOCATION}"
VERSION_FILE="${RUNFILES_ROOT}/${VERSION_RLOCATION}"
for bin in "${COMPILER}" "${INTERPRETER}" "${RUNTIME}"; do
  [[ -x "${bin}" ]] || fail "binary not executable at ${bin}"
done
for f in "${C_ABI_LIB}" "${STAGE_SDK_PREFIX}" "${VERSION_FILE}"; do
  [[ -f "${f}" ]] || fail "data file not found at ${f}"
done
for dir in sdk/cpp sdk/ros2/src examples/03-motor-controller; do
  [[ -d "${RUNFILES_ROOT}/${dir}" ]] || fail "${dir} is missing from the runfiles"
done

# ---------------------------------------------------------------------------
# The workspace: the public tree as a checkout lays it out. The ament wrapper
# builds ../../../cpp, sdk/cpp reads ../../VERSION, and the link proof fixture
# reads examples/03-motor-controller, all relative to the package sources.
# ---------------------------------------------------------------------------
# Wall time per phase, logged only. finish() also reports the phase a failure
# stopped in and, once the sampler below runs, the peak RSS line.
phase_started=""
phase_t0=0
phase_start() {
  phase_started="$1"
  phase_t0="${SECONDS}"
}
phase_end() {
  log "${phase_started}: $((SECONDS - phase_t0)) s"
  phase_started=""
}

sampler_pid=""
finish() {
  local rc="$1"
  if [[ -n "${sampler_pid}" ]]; then
    kill "${sampler_pid}" 2>/dev/null || true
    wait "${sampler_pid}" 2>/dev/null || true
    log "peak RSS of the colcon process tree: $(($(cat "${PEAK_FILE}") / 1024)) MiB (summed over every process colcon started, sampled every 0.5 s over colcon build and colcon test)"
  fi
  if [[ -n "${phase_started}" ]]; then
    log "${phase_started}: stopped after $((SECONDS - phase_t0)) s (exit ${rc})"
  fi
  exit "${rc}"
}
trap 'finish $?' EXIT

phase_start "stage"
WS="${TEST_TMPDIR}/ws"
rm -rf "${WS}"
mkdir -p "${WS}/sdk/ros2" "${WS}/examples"
cp -RL "${RUNFILES_ROOT}/sdk/cpp" "${WS}/sdk/cpp"
cp -RL "${RUNFILES_ROOT}/sdk/ros2/src" "${WS}/sdk/ros2/src"
cp -RL "${RUNFILES_ROOT}/examples/03-motor-controller" "${WS}/examples/03-motor-controller"
cp -L "${VERSION_FILE}" "${WS}/VERSION"

# The SDK prefix. The release version comes from VERSION and the C ABI version
# from the runtime binary this build produced; neither is copied here.
# A final X.Y.Z or a beta X.Y.Z-beta.N (the release version grammar, copied
# verbatim); the prefix directory keeps the full release, as the tarball does.
VERSION_ERE='[0-9]+\.[0-9]+\.[0-9]+(-beta\.[1-9][0-9]*)?'
VERSION="$(head -n 1 "${VERSION_FILE}" | tr -d '[:space:]')"
[[ "${VERSION}" =~ ^${VERSION_ERE}$ ]] || fail "VERSION holds '${VERSION}', not X.Y.Z or X.Y.Z-beta.N"
runtime_version="$("${RUNTIME}" --version)"
ABI_VERSION="$(sed -n 's/.*c_abi \([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\).*/\1/p' \
  <<<"${runtime_version}" | head -n 1)"
[[ -n "${ABI_VERSION}" ]] \
  || fail "cannot read the C ABI version (c_abi X.Y.Z) from 'runtime --version': ${runtime_version}"
CONFIGFLUX_SDK_PREFIX="${TEST_TMPDIR}/sdk/configflux-sdk-v${VERSION}-$(uname -m)-linux"
rm -rf "${TEST_TMPDIR}/sdk"
mkdir -p "${TEST_TMPDIR}/sdk"
bash "${STAGE_SDK_PREFIX}" --lib "${C_ABI_LIB}" \
  --headers "${WS}/sdk/cpp/include/configflux/sdk" \
  --version "${VERSION}" --abi-version "${ABI_VERSION}" \
  --out "${CONFIGFLUX_SDK_PREFIX}"

# The binaries, under the names the link proof fixture looks for.
CONFIGFLUX_BIN_DIR="${TEST_TMPDIR}/bin"
rm -rf "${CONFIGFLUX_BIN_DIR}"
mkdir -p "${CONFIGFLUX_BIN_DIR}"
cp -L "${COMPILER}" "${CONFIGFLUX_BIN_DIR}/compiler"
cp -L "${INTERPRETER}" "${CONFIGFLUX_BIN_DIR}/interpreter"
cp -L "${RUNTIME}" "${CONFIGFLUX_BIN_DIR}/runtime"
phase_end

export HOME="${TEST_TMPDIR}/home"
export COLCON_HOME="${TEST_TMPDIR}/colcon-home"
export TMPDIR="${TEST_TMPDIR}/tmp"
mkdir -p "${HOME}" "${COLCON_HOME}" "${TMPDIR}"
export CC=clang
export CXX=clang++
export MAKEFLAGS=-j2

# ---------------------------------------------------------------------------
# Peak memory of the colcon process tree, for the log. A background sampler
# sums the resident set of every descendant of this shell except itself, from
# /proc (no ps needed), every 0.5 s, and keeps the peak in PEAK_FILE.
# ---------------------------------------------------------------------------
PAGE_KB=$(($(getconf PAGESIZE) / 1024))
PEAK_FILE="${TEST_TMPDIR}/colcon-peak-rss-kb"
printf '0\n' >"${PEAK_FILE}"

tree_rss_kb() {  # <root pid> <pid whose subtree is excluded>
  local root="$1" skip="$2" stat line pid rest total=0 p
  local -a fields=() queue=()
  local -A children=() rss_pages=()
  for stat in /proc/[0-9]*/stat; do
    { read -r line <"${stat}"; } 2>/dev/null || continue
    pid="${line%% *}"
    # Drop "pid (comm) "; comm may itself hold spaces or parentheses.
    rest="${line##*) }"
    read -r -a fields <<<"${rest}"
    children[${fields[1]}]+=" ${pid}"
    rss_pages[${pid}]="${fields[21]}"
  done
  read -r -a queue <<<"${children[${root}]:-}"
  while ((${#queue[@]} > 0)); do
    p="${queue[0]}"
    queue=("${queue[@]:1}")
    [[ "${p}" != "${skip}" ]] || continue
    total=$((total + ${rss_pages[${p}]:-0}))
    read -r -a fields <<<"${children[${p}]:-}"
    queue+=("${fields[@]}")
  done
  printf '%s\n' "$((total * PAGE_KB))"
}

sample_peak_rss() {
  set +eu  # best effort; this is the sampler's own subshell
  local self="${BASHPID}" peak=0 now
  while kill -0 "$$" 2>/dev/null; do
    now="$(tree_rss_kb "$$" "${self}")"
    if ((${now:-0} > peak)); then
      peak="${now}"
      printf '%s\n' "${peak}" >"${PEAK_FILE}"
    fi
    sleep 0.5
  done
}

sample_peak_rss >/dev/null 2>&1 &
sampler_pid=$!

# ---------------------------------------------------------------------------
# The customer-seat commands. They mirror the customer-seat block of
# sdk/ros2/README.md (W2.4), which the customer-seat harness
# (W2.2) replays byte for byte in a clean ROS 2 container:
# change one, change the others. This test adds only
# -DCONFIGFLUX_REQUIRE_RUNTIME_FIXTURE=ON (the link proof must drive the live
# runtime), --executor sequential --parallel-workers 1, and MAKEFLAGS=-j2
# (exported above); the last two bound peak memory for the per-change gate.
# ---------------------------------------------------------------------------
cd "${WS}"
set +u  # setup.bash reads variables it never defines
source /opt/ros/$ROS_DISTRO/setup.bash
set -u
cd sdk/ros2
phase_start "colcon build"
colcon build --merge-install --executor sequential --parallel-workers 1 --cmake-args -DBUILD_TESTING=ON -DCMAKE_PREFIX_PATH="$CONFIGFLUX_SDK_PREFIX" -DCONFIGFLUX_BIN_DIR="$CONFIGFLUX_BIN_DIR" -DCONFIGFLUX_REQUIRE_RUNTIME_FIXTURE=ON
phase_end
phase_start "colcon test"
colcon test --merge-install --executor sequential --parallel-workers 1
colcon test-result --verbose
phase_end

# ---------------------------------------------------------------------------
# colcon test-result passes a skipped case, so a link proof whose live half
# never ran would pass it. Hold the gtest results to: none skipped, and each
# of the link proof's live-runtime cases ran to completion.
# ---------------------------------------------------------------------------
mapfile -t results < <(find build -name '*.gtest.xml' -print | LC_ALL=C sort)
[[ ${#results[@]} -gt 0 ]] || fail "colcon test left no gtest results under build/"
if skipped="$(grep -l -E 'result="skipped"|<skipped' "${results[@]}")"; then
  fail "gtest cases were skipped in: ${skipped//$'\n'/ }"
fi
link_proof="$(find build -name 'configflux_ros2_link_proof_test.gtest.xml' -print -quit)"
[[ -n "${link_proof}" ]] || fail "no gtest result for configflux_ros2_link_proof_test"
for live_case in AdapterRequestsAreAcceptedByTheLiveRuntime AtomicSetGuardIsForwarded \
  PullLeavesTheUploadCursorAndOnlyTheExportCarriesAuditEvents; do
  grep -Eq "<testcase name=\"${live_case}\"[^>]*result=\"completed\"" "${link_proof}" \
    || fail "the link proof's live-runtime case ${live_case} did not run to completion (${link_proof})"
done
# Every case, by executable, with its result: the log shows which ran without
# the build tree. A failed case has already failed colcon test-result above.
for xml in "${results[@]}"; do
  while read -r name result; do
    log "gtest $(basename "${xml}" .gtest.xml) ${name} ${result}"
  done < <(sed -n 's/.*<testcase name="\([^"]*\)".* result="\([a-z]*\)".*/\1 \2/p' "${xml}")
done
log "PASS: ${#results[@]} gtest result files, no case skipped, and the link proof drove the live runtime"
