#!/usr/bin/env bash
# Tests for tools/generate_release_notes.sh.
#
# Each case runs the script against the synthetic fixture CHANGELOG under
# tools/testdata/ with CHANGELOG_PATH overridden, so the test is fully
# hermetic and independent of whether a real CHANGELOG.md exists at the
# workspace root (it does not today — see ADR-0002).
set -euo pipefail

if [[ -n "${BUILD_WORKSPACE_DIRECTORY:-}" ]]; then
    WORKSPACE_ROOT="${BUILD_WORKSPACE_DIRECTORY}"
else
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    WORKSPACE_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
fi

# Under `bazel test`, srcs/data live in the runfiles tree rooted at PWD.
# Outside Bazel, they live in the workspace checkout.
if [[ -f "tools/generate_release_notes.sh" ]]; then
    SCRIPT="$(pwd)/tools/generate_release_notes.sh"
    FIXTURE="$(pwd)/tools/testdata/CHANGELOG.sample.md"
else
    SCRIPT="${WORKSPACE_ROOT}/tools/generate_release_notes.sh"
    FIXTURE="${WORKSPACE_ROOT}/tools/testdata/CHANGELOG.sample.md"
fi

if [[ ! -x "${SCRIPT}" ]]; then
    echo "missing executable: ${SCRIPT}" >&2
    exit 1
fi
if [[ ! -f "${FIXTURE}" ]]; then
    echo "missing fixture: ${FIXTURE}" >&2
    exit 1
fi

PASS_COUNT=0
FAIL_COUNT=0

assert_eq() {
    local expected="$1" actual="$2" label="$3"
    if [[ "${expected}" == "${actual}" ]]; then
        PASS_COUNT=$((PASS_COUNT + 1))
        echo "  PASS: ${label}"
    else
        FAIL_COUNT=$((FAIL_COUNT + 1))
        {
            echo "  FAIL: ${label}"
            echo "  ---- expected ----"
            echo "${expected}"
            echo "  ---- actual ----"
            echo "${actual}"
            echo "  ----------------"
        } >&2
    fi
}

assert_contains() {
    local needle="$1" haystack="$2" label="$3"
    # Here-string, NOT `printf '%s' "${haystack}" | grep -qF`. Under `set -o
    # pipefail` the piped form is a parallel-load flake: grep
    # -q matches and exits, closing the pipe while printf is still writing;
    # printf takes SIGPIPE (141), pipefail promotes the pipeline to 141, and the
    # `if` wrongly reports a present needle as "not found". The here-string has
    # no writer to kill.
    if grep -qF -- "${needle}" <<<"${haystack}"; then
        PASS_COUNT=$((PASS_COUNT + 1))
        echo "  PASS: ${label}"
    else
        FAIL_COUNT=$((FAIL_COUNT + 1))
        {
            echo "  FAIL: ${label}: '${needle}' not found"
            echo "  ---- haystack ----"
            echo "${haystack}"
            echo "  ------------------"
        } >&2
    fi
}

assert_not_contains() {
    local needle="$1" haystack="$2" label="$3"
    # Here-string, NOT `printf '%s' "${haystack}" | grep -qF` (see assert_contains
    # above): the piped form is a SIGPIPE-under-pipefail flake.
    # Here the false negative is worse — it would silently mask an unwanted needle
    # that IS present, flipping a real FAIL into a spurious PASS.
    if grep -qF -- "${needle}" <<<"${haystack}"; then
        FAIL_COUNT=$((FAIL_COUNT + 1))
        {
            echo "  FAIL: ${label}: unwanted '${needle}' appeared"
            echo "  ---- haystack ----"
            echo "${haystack}"
            echo "  ------------------"
        } >&2
    else
        PASS_COUNT=$((PASS_COUNT + 1))
        echo "  PASS: ${label}"
    fi
}

assert_exit_code() {
    local expected="$1" actual="$2" label="$3"
    if [[ "${expected}" == "${actual}" ]]; then
        PASS_COUNT=$((PASS_COUNT + 1))
        echo "  PASS: ${label}"
    else
        FAIL_COUNT=$((FAIL_COUNT + 1))
        echo "  FAIL: ${label}: expected exit ${expected}, got ${actual}" >&2
    fi
}

run() {
    # Usage: run VERSION_ARG [EXTRA_ENV...]
    # Emits: stdout on fd1, exit code on fd3.
    CHANGELOG_PATH="${FIXTURE}" VERSION_FILE="/nonexistent/VERSION" \
        "${SCRIPT}" "$@"
}

echo "test_generate_release_notes:"

# Case 1: extract the known 0.1.0 entry (unprefixed).
echo "case 1: extract 0.1.0 (unprefixed)"
out_1="$(run 0.1.0)"
rc_1=$?
assert_exit_code 0 "${rc_1}" "case 1: exit 0"
assert_contains "# v0.1.0 — 2026-04-09" "${out_1}" "case 1: title line"
assert_contains "### Added" "${out_1}" "case 1: Added section"
assert_contains "First public release of ConfigFlux." "${out_1}" "case 1: body sentence"
assert_contains "### Security" "${out_1}" "case 1: Security section"
assert_not_contains "motor-limits" "${out_1}" "case 1: no 0.2.0 leak"
assert_not_contains "## [0.0.1]" "${out_1}" "case 1: no prior-version heading leak"
assert_not_contains "Unreleased" "${out_1}" "case 1: no Unreleased leak"

# Case 2: v-prefix accepted and normalized.
echo "case 2: extract v0.1.0 (prefixed)"
out_2="$(run v0.1.0)"
rc_2=$?
assert_exit_code 0 "${rc_2}" "case 2: exit 0"
assert_contains "# v0.1.0 — 2026-04-09" "${out_2}" "case 2: title line"
assert_eq "${out_1}" "${out_2}" "case 2: same body as unprefixed"

# Case 3: middle version (0.2.0) extracts cleanly without bleeding into 0.1.0.
echo "case 3: extract 0.2.0"
out_3="$(run 0.2.0)"
rc_3=$?
assert_exit_code 0 "${rc_3}" "case 3: exit 0"
assert_contains "# v0.2.0 — 2026-05-15" "${out_3}" "case 3: title line"
assert_contains "motor-limits" "${out_3}" "case 3: body content"
assert_contains "PRODUCT_SCHEMA_VERSION" "${out_3}" "case 3: interface-version callout"
assert_not_contains "First public release of ConfigFlux" "${out_3}" "case 3: no 0.1.0 leak"
assert_not_contains "Unreleased" "${out_3}" "case 3: no Unreleased leak"

# Case 4: unknown version returns exit 4.
echo "case 4: unknown version"
set +e
err_4="$(run 9.9.9 2>&1 1>/dev/null)"
rc_4=$?
set -e
assert_exit_code 4 "${rc_4}" "case 4: exit 4"
assert_contains "no entry for version 9.9.9" "${err_4}" "case 4: error message"

# Case 5: invalid SemVer returns exit 1.
echo "case 5: invalid SemVer"
set +e
err_5="$(run "not-a-version" 2>&1 1>/dev/null)"
rc_5=$?
set -e
assert_exit_code 1 "${rc_5}" "case 5: exit 1"
assert_contains "not a SemVer" "${err_5}" "case 5: error message"

# Case 6: missing CHANGELOG returns exit 2.
echo "case 6: missing CHANGELOG"
set +e
err_6="$(CHANGELOG_PATH="/nonexistent/CHANGELOG.md" VERSION_FILE="/nonexistent/VERSION" \
    "${SCRIPT}" 0.1.0 2>&1 1>/dev/null)"
rc_6=$?
set -e
assert_exit_code 2 "${rc_6}" "case 6: exit 2"
assert_contains "CHANGELOG not found" "${err_6}" "case 6: error message"

# Case 7: no argument + no VERSION file returns exit 3.
echo "case 7: missing VERSION file, no arg"
set +e
err_7="$(CHANGELOG_PATH="${FIXTURE}" VERSION_FILE="/nonexistent/VERSION" \
    "${SCRIPT}" 2>&1 1>/dev/null)"
rc_7=$?
set -e
assert_exit_code 3 "${rc_7}" "case 7: exit 3"
assert_contains "VERSION file not found" "${err_7}" "case 7: error message"

# Case 8: no argument, version read from a provided VERSION file.
echo "case 8: read VERSION file"
tmpdir="$(mktemp -d)"
trap 'rm -rf "${tmpdir}"' EXIT
printf '0.2.0\n' > "${tmpdir}/VERSION"
out_8="$(CHANGELOG_PATH="${FIXTURE}" VERSION_FILE="${tmpdir}/VERSION" "${SCRIPT}")"
rc_8=$?
assert_exit_code 0 "${rc_8}" "case 8: exit 0"
assert_contains "# v0.2.0 — 2026-05-15" "${out_8}" "case 8: title from VERSION file"

# Case 9: VERSION file with v-prefix and trailing whitespace still works.
echo "case 9: VERSION file with v-prefix and whitespace"
printf '   v0.1.0   \n' > "${tmpdir}/VERSION"
out_9="$(CHANGELOG_PATH="${FIXTURE}" VERSION_FILE="${tmpdir}/VERSION" "${SCRIPT}")"
rc_9=$?
assert_exit_code 0 "${rc_9}" "case 9: exit 0"
assert_contains "# v0.1.0 — 2026-04-09" "${out_9}" "case 9: normalized title"

# ---------------------------------------------------------------------------
# Beta mode (ADR-0069 D6): a beta's notes come from [Unreleased] plus a fixed
# pre-release banner; a beta with nothing in [Unreleased] is refused (exit 5).
# Extra fixtures are written into ${tmpdir} so the tracked fixture stays the
# single sample CHANGELOG.
# ---------------------------------------------------------------------------

BANNER_0_5_0='This build is a pre-release of 0.5.0, published for evaluation. It carries no compatibility promise: a later beta, or the final 0.5.0 release, may change anything it introduces. Report findings with the "Beta feedback" issue template on the GitHub repository, or email hello@configflux.dev.'

# Case 10: a beta with content renders title, banner, "Changes since" the
# newest final heading, and the [Unreleased] body verbatim, in that order.
echo "case 10: beta notes from [Unreleased]"
set +e
out_10="$(run 0.5.0-beta.1)"
rc_10=$?
set -e
assert_exit_code 0 "${rc_10}" "case 10: exit 0"
expected_10="# Release v0.5.0-beta.1

${BANNER_0_5_0}

## Changes since v0.2.0

### Added

- Work-in-progress feature that is not yet released."
assert_eq "${expected_10}" "${out_10}" "case 10: exact beta notes"
assert_not_contains "motor-limits" "${out_10}" "case 10: no 0.2.0 body leak"
assert_not_contains "## [Unreleased]" "${out_10}" "case 10: no raw Unreleased heading"

# Case 11: a v-prefixed beta is accepted and normalized like a final.
echo "case 11: v-prefixed beta"
set +e
out_11="$(run v0.5.0-beta.12)"
rc_11=$?
set -e
assert_exit_code 0 "${rc_11}" "case 11: exit 0"
assert_contains "# Release v0.5.0-beta.12" "${out_11}" "case 11: title keeps the full string"
assert_contains "pre-release of 0.5.0," "${out_11}" "case 11: banner names the numeric core"
assert_contains "## Changes since v0.2.0" "${out_11}" "case 11: since the newest final"

# Case 12: [Unreleased] holds only a sub-heading; the bullets below belong to
# the next release heading and must not satisfy the beta. Exit 5, no stdout.
echo "case 12: beta with empty [Unreleased]"
cat > "${tmpdir}/CHANGELOG.empty.md" <<'EOF'
# Changelog

## [Unreleased]

### Added

## [0.4.0] - 2026-09-19

### Added

- Shipped in the final release.
EOF
set +e
out_12="$(CHANGELOG_PATH="${tmpdir}/CHANGELOG.empty.md" VERSION_FILE=/nonexistent/VERSION \
    "${SCRIPT}" 0.5.0-beta.1 2>"${tmpdir}/err_12")"
rc_12=$?
set -e
assert_exit_code 5 "${rc_12}" "case 12: exit 5"
assert_eq "" "${out_12}" "case 12: no notes on stdout"
assert_contains "beta requested but [Unreleased] is empty" "$(cat "${tmpdir}/err_12")" \
    "case 12: error message"

# Case 13: no [Unreleased] heading at all is refused the same way.
echo "case 13: beta with no [Unreleased] heading"
cat > "${tmpdir}/CHANGELOG.nounreleased.md" <<'EOF'
# Changelog

## [0.4.0] - 2026-09-19

### Added

- Shipped in the final release.
EOF
set +e
err_13="$(CHANGELOG_PATH="${tmpdir}/CHANGELOG.nounreleased.md" VERSION_FILE=/nonexistent/VERSION \
    "${SCRIPT}" 0.5.0-beta.1 2>&1 1>/dev/null)"
rc_13=$?
set -e
assert_exit_code 5 "${rc_13}" "case 13: exit 5"
assert_contains "beta requested but [Unreleased] is empty" "${err_13}" "case 13: error message"

# Case 14: before any final release there is no baseline, so the section
# heading is a plain "Changes" with no "since" clause.
echo "case 14: beta before the first final release"
cat > "${tmpdir}/CHANGELOG.nofinal.md" <<'EOF'
# Changelog

## [Unreleased]

- First beta content.
EOF
set +e
out_14="$(CHANGELOG_PATH="${tmpdir}/CHANGELOG.nofinal.md" VERSION_FILE=/nonexistent/VERSION \
    "${SCRIPT}" 0.1.0-beta.1)"
rc_14=$?
set -e
assert_exit_code 0 "${rc_14}" "case 14: exit 0"
assert_contains "## Changes" "${out_14}" "case 14: plain Changes heading"
assert_not_contains "since" "${out_14}" "case 14: no since clause"
assert_contains "- First beta content." "${out_14}" "case 14: body"

# Case 15: a final is never satisfied by [Unreleased]: the fixture's
# [Unreleased] is non-empty, yet a final with no heading of its own is exit 4.
echo "case 15: final ignores [Unreleased]"
set +e
out_15="$(run 0.3.0 2>/dev/null)"
rc_15=$?
set -e
assert_exit_code 4 "${rc_15}" "case 15: exit 4"
assert_eq "" "${out_15}" "case 15: no notes on stdout"

# Case 16: every shape outside the one grammar is exit 1 with the usage line.
echo "case 16: rejected version shapes"
for bad in 0.5.0-rc.1 v0.5.0-rc.1 0.5.0-beta.0 0.5.0-beta.01 0.5.0-beta \
    0.5.0-beta.1+b1 0.5.0+b1 0.5.0-alpha.1 0.5 0.5.0.1; do
    set +e
    err_16="$(run "${bad}" 2>&1 1>/dev/null)"
    rc_16=$?
    set -e
    assert_exit_code 1 "${rc_16}" "case 16: ${bad} exit 1"
    assert_contains "usage:" "${err_16}" "case 16: ${bad} usage message"
done

# Case 17: a beta read from the VERSION file takes beta mode too.
echo "case 17: beta from VERSION file"
printf '0.5.0-beta.3\n' > "${tmpdir}/VERSION"
set +e
out_17="$(CHANGELOG_PATH="${FIXTURE}" VERSION_FILE="${tmpdir}/VERSION" "${SCRIPT}")"
rc_17=$?
set -e
assert_exit_code 0 "${rc_17}" "case 17: exit 0"
assert_contains "# Release v0.5.0-beta.3" "${out_17}" "case 17: title from VERSION file"

# ---------------------------------------------------------------------------

echo ""
echo "test_generate_release_notes: ${PASS_COUNT} passed, ${FAIL_COUNT} failed"
if [[ "${FAIL_COUNT}" -gt 0 ]]; then
    exit 1
fi
