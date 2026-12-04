#!/usr/bin/env bash
# tools/generate_release_notes.sh
#
# Extract a single version's entry from CHANGELOG.md and emit a GitHub
# Release body in Markdown on stdout. A beta version (X.Y.Z-beta.N) takes its
# notes from the [Unreleased] section instead; see "Beta mode" below.
#
# Usage:
#     tools/generate_release_notes.sh [VERSION] > /tmp/release-notes.md
#     tools/generate_release_notes.sh                # reads VERSION file
#     tools/generate_release_notes.sh 0.1.0          # explicit, unprefixed
#     tools/generate_release_notes.sh v0.1.0         # explicit, prefixed
#     tools/generate_release_notes.sh 0.5.0-beta.1   # beta, from [Unreleased]
#     gh release create v0.1.0 --notes-file /tmp/release-notes.md
#
# Overrides (for tests / custom checkouts):
#     CHANGELOG_PATH=path/to/CHANGELOG.md  tools/generate_release_notes.sh 0.1.0
#     VERSION_FILE=path/to/VERSION         tools/generate_release_notes.sh
#
# Exit codes:
#     0  success; release notes written to stdout
#     1  generic failure (I/O error, bad args)
#     2  CHANGELOG.md not found
#     3  VERSION file missing and no arg given
#     4  requested version has no entry in CHANGELOG.md
#     5  beta requested but [Unreleased] is missing or has no "- " entry
#
# ---------------------------------------------------------------------------
# Release notes policy (ADR-0002 §3)
# ---------------------------------------------------------------------------
#
# CHANGELOG.md follows Keep a Changelog 1.1.0. Each released version lives
# under a heading of the exact shape:
#
#     ## [X.Y.Z] - YYYY-MM-DD
#
# and contains zero or more sub-sections from this ordered set:
#
#     ### Added
#     ### Changed
#     ### Deprecated
#     ### Removed
#     ### Fixed
#     ### Security
#
# Entries are user-facing sentences, not commit messages.
#
# What goes IN release notes (and therefore in CHANGELOG.md):
#   - User-facing behaviour changes (CLI flags, output format, defaults).
#   - Breaking changes (bump the minor on 0.x, major on >=1.0).
#   - New scenario packs / new public features.
#   - Public API changes (Rust crate API, C ABI, ROS2 topics/services).
#   - Interface version bumps (PRODUCT_SCHEMA_VERSION,
#     CONFIGFLUX_RUNTIME_C_ABI_VERSION_*) — call these out explicitly.
#   - Security fixes with a brief impact summary.
#   - Deprecations with the target removal version.
#
# What stays OUT of release notes:
#   - Internal refactors with no user-visible effect.
#   - Tooling-only changes (Bazel wiring, lint rules, CI tweaks).
#   - Test-only changes.
#   - Planning docs, ADRs, bd workflow changes.
#   - Typo fixes and comment-only edits.
#
# Version normalization (ADR-0002 §7):
#     The script accepts either `0.1.0` or `v0.1.0` as input and normalizes
#     internally to the unprefixed form when matching CHANGELOG headings.
#     The GitHub Release title it emits uses the prefixed form (`v0.1.0`).
#
# Version grammar (ADR-0069 D1):
#     X.Y.Z or X.Y.Z-beta.N (N >= 1, no leading zero), matched against the
#     one ERE literal held in VERSION_ERE below. This script ships in the
#     public tree and runs from the public checkout, so it copies the literal
#     rather than importing it; the version-grammar parity test fails when the
#     copy drifts. Any other shape (rc, alpha, beta.0, build metadata) is
#     exit 1.
#
# Beta mode (ADR-0069 D6):
#     A beta gets no heading of its own in CHANGELOG.md. Its notes are:
#       - the title `# Release vX.Y.Z-beta.N`;
#       - a fixed banner saying the build is a pre-release of X.Y.Z, that it
#         carries no compatibility promise, and where to send feedback;
#       - `## Changes since vA.B.C`, where A.B.C is the first (newest)
#         `## [A.B.C] - YYYY-MM-DD` heading in CHANGELOG.md, or a plain
#         `## Changes` when no final release heading exists yet;
#       - the body of `## [Unreleased]` up to the next `## ` heading, as
#         written, with leading and trailing blank lines trimmed.
#     [Unreleased] must hold at least one line starting with "- " before the
#     next `## ` heading, otherwise the script exits 5 and prints nothing on
#     stdout. A final version never reads [Unreleased].
#
# ---------------------------------------------------------------------------

set -euo pipefail

err() {
    printf 'generate_release_notes: %s\n' "$*" >&2
}

# Locate the workspace root. In a Bazel sh_binary run the environment
# variable BUILD_WORKSPACE_DIRECTORY is the right answer. Otherwise walk up
# from the script's own directory.
if [[ -n "${BUILD_WORKSPACE_DIRECTORY:-}" ]]; then
    WORKSPACE_ROOT="${BUILD_WORKSPACE_DIRECTORY}"
else
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    WORKSPACE_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
fi

CHANGELOG_PATH="${CHANGELOG_PATH:-${WORKSPACE_ROOT}/CHANGELOG.md}"
VERSION_FILE="${VERSION_FILE:-${WORKSPACE_ROOT}/VERSION}"

# ---------------------------------------------------------------------------
# Resolve the requested version
# ---------------------------------------------------------------------------

raw_version="${1:-}"

if [[ -z "${raw_version}" ]]; then
    if [[ ! -f "${VERSION_FILE}" ]]; then
        err "no version argument given and VERSION file not found at ${VERSION_FILE}"
        exit 3
    fi
    raw_version="$(tr -d '[:space:]' < "${VERSION_FILE}")"
    if [[ -z "${raw_version}" ]]; then
        err "VERSION file ${VERSION_FILE} is empty"
        exit 3
    fi
fi

# Normalize: strip a leading v/V if present.
unprefixed="${raw_version#[vV]}"
prefixed="v${unprefixed}"

# The release version grammar, copied verbatim from its owner (ADR-0069 D1).
VERSION_ERE='[0-9]+\.[0-9]+\.[0-9]+(-beta\.[1-9][0-9]*)?'

if ! [[ "${unprefixed}" =~ ^${VERSION_ERE}$ ]]; then
    err "not a SemVer X.Y.Z or X.Y.Z-beta.N version: '${raw_version}'"
    err "usage: generate_release_notes.sh [X.Y.Z | X.Y.Z-beta.N] (a leading v is optional)"
    exit 1
fi

# ---------------------------------------------------------------------------
# Read the CHANGELOG
# ---------------------------------------------------------------------------

if [[ ! -f "${CHANGELOG_PATH}" ]]; then
    err "CHANGELOG not found at ${CHANGELOG_PATH}"
    exit 2
fi

# Drop leading and trailing blank lines from stdin; keep everything between.
trim_blank_edges() {
    awk '
        { if (started || $0 != "") { lines[++n] = $0; started = 1 } }
        END {
            while (n > 0 && lines[n] == "") { n-- }
            for (i = 1; i <= n; i++) { print lines[i] }
        }
    '
}

# ---------------------------------------------------------------------------
# Beta mode: notes from [Unreleased] plus the pre-release banner
# ---------------------------------------------------------------------------

if [[ "${unprefixed}" == *-beta.* ]]; then
    core="${unprefixed%%-*}"

    # The [Unreleased] body, up to the next level-2 heading or EOF.
    unreleased="$(
        awk '
            /^## \[Unreleased\][[:space:]]*$/ { in_block = 1; next }
            in_block && /^## / { exit }
            in_block { print }
        ' "${CHANGELOG_PATH}" | trim_blank_edges
    )"
    if ! grep -q -- '^- ' <<<"${unreleased}"; then
        err "beta requested but [Unreleased] is empty in ${CHANGELOG_PATH}:" \
            "a beta's notes come from [Unreleased], which needs at least one '- ' entry"
        exit 5
    fi

    # The newest final release is the first final heading in the file.
    last_final="$(
        grep -E '^## \[[0-9]+\.[0-9]+\.[0-9]+\] - [0-9]{4}-[0-9]{2}-[0-9]{2}$' \
            "${CHANGELOG_PATH}" | head -1 | sed -E 's/^## \[([^]]*)\].*/\1/' || true
    )"
    if [[ -n "${last_final}" ]]; then
        changes_heading="## Changes since v${last_final}"
    else
        changes_heading="## Changes"
    fi

    printf '# Release %s\n\n' "${prefixed}"
    printf 'This build is a pre-release of %s, published for evaluation.' "${core}"
    printf ' It carries no compatibility promise: a later beta, or the final %s' "${core}"
    printf ' release, may change anything it introduces.'
    printf ' Report findings with the "Beta feedback" issue template on the GitHub'
    printf ' repository, or email hello@configflux.dev.\n\n'
    printf '%s\n\n' "${changes_heading}"
    printf '%s\n' "${unreleased}"
    exit 0
fi

# Locate and parse the heading line for this version. The heading regex is
# pinned by ADR-0002 §3 so a line-oriented match is safe.
heading_regex="^## \[${unprefixed//./\\.}\] - [0-9]{4}-[0-9]{2}-[0-9]{2}\$"
heading_line="$(grep -E "${heading_regex}" "${CHANGELOG_PATH}" | head -1 || true)"

if [[ -z "${heading_line}" ]]; then
    err "no entry for version ${unprefixed} in ${CHANGELOG_PATH}"
    exit 4
fi

# Date is the token after " - ".
release_date="${heading_line##* - }"

# Extract the body: everything after the matching heading, up to (but not
# including) the next "## [" heading or EOF. Keep in-block "### ..." and
# deeper headings intact. Strip leading and trailing blank lines.
body="$(
    awk -v ver="${unprefixed}" '
        BEGIN { in_block = 0 }
        /^## \[[0-9]+\.[0-9]+\.[0-9]+\] - [0-9]{4}-[0-9]{2}-[0-9]{2}$/ {
            if (in_block) { exit }
            cur = $2
            gsub(/[\[\]]/, "", cur)
            if (cur == ver) {
                in_block = 1
                next
            }
        }
        in_block && /^## \[/ { exit }
        in_block { print }
    ' "${CHANGELOG_PATH}" | trim_blank_edges
)"

if [[ -z "${body}" ]]; then
    err "version ${unprefixed} heading found but body is empty in ${CHANGELOG_PATH}"
    exit 4
fi

# ---------------------------------------------------------------------------
# Emit the GitHub Release body
# ---------------------------------------------------------------------------

printf '# %s — %s\n\n' "${prefixed}" "${release_date}"
printf '%s\n' "${body}"
