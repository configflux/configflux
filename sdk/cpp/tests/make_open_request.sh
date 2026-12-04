#!/usr/bin/env bash
# Build a runtime-open request from example 03 with the shipped binaries
# (ADR-0065 D7).
#
# usage: make_open_request.sh <compiler> <interpreter> <example-dir> <out-dir>
#
# <example-dir> is examples/03-motor-controller. Only the product binaries run
# here -- no build tool and no checked-in fixture:
#
#   compiler compile            -> CMP package + sibling .ccm   (<out-dir>/cmp)
#   interpreter open            -> ModelHandle (carries ccm_ref)
#   interpreter init-state      -> SelectionState (encoder_type pinned)
#   interpreter select (x2)     -> motor_class=brushed_dc, power_rating=high
#   interpreter resolve         -> the resolved snapshot        (resolve.res.json)
#   projection                  -> the runtime-open request     (ropen.req.json)
#
# Every request carries the schema_version the compiler reports, so the request
# follows the binaries across a schema bump; a checked-in fixture would not.
# The request names the compiled package under <out-dir>/cmp (its ccm_ref), so
# keep <out-dir> for as long as the request is used. Re-running over the same
# <out-dir> replaces what an earlier run wrote there.
#
# Callers: runtime_sdk_linked_abi_e2e_test.sh beside this file, and the colcon
# link-proof fixture in sdk/ros2/src/configflux_ros2_sdk/CMakeLists.txt.
set -euo pipefail

if [[ $# -ne 4 ]]; then
  echo "usage: $(basename "$0") <compiler> <interpreter> <example-dir> <out-dir>" >&2
  exit 2
fi

COMPILER="$1"
INTERPRETER="$2"
EXAMPLE_DIR="$3"
DEFS="${EXAMPLE_DIR}/00_definitions.json"
COMPONENTS="${EXAMPLE_DIR}/10_components.json"

for bin in "${COMPILER}" "${INTERPRETER}"; do
  if [[ ! -x "${bin}" ]]; then
    echo "ERROR: binary not executable at ${bin}" >&2
    exit 2
  fi
done
for f in "${DEFS}" "${COMPONENTS}"; do
  if [[ ! -f "${f}" ]]; then
    echo "ERROR: example source not found at ${f}" >&2
    exit 2
  fi
done

mkdir -p "$4"
OUT="$(cd "$4" && pwd)"
# The compile output lives in a subdirectory this script owns outright, so a
# re-run can clear it without touching anything else under <out-dir>.
rm -rf "${OUT}/cmp"
mkdir -p "${OUT}/cmp"

SCOPE="all"

fail() {
  echo "ASSERT FAILED: $*" >&2
  exit 1
}

jget() {
  python3 -c 'import json,sys
d=json.load(open(sys.argv[1]))
print(eval(sys.argv[2]))' "$1" "$2"
}

assert_status_ok() {
  local file="$1" label="$2" status
  status="$(jget "${file}" 'd["status"]')"
  if [[ "${status}" != "ok" ]]; then
    echo "--- ${label} response ---" >&2
    cat "${file}" >&2 || true
    fail "${label}: expected status ok, got '${status}'"
  fi
}

step() { printf '\n=== %s ===\n' "$1"; }

# ---------------------------------------------------------------------------
# 1) compile  (CMP package + sibling .ccm the runtime open requires)
# ---------------------------------------------------------------------------
step "compile"
"${COMPILER}" compile \
  --source "${DEFS}" \
  --source "${COMPONENTS}" \
  --out "${OUT}/cmp" \
  > "${OUT}/compile.result.json"
assert_status_ok "${OUT}/compile.result.json" "compile"
[[ -f "${OUT}/cmp/ccm/ccm.symbols.json" ]] || fail "compile: sibling .ccm not emitted"
SCHEMA_VERSION="$(jget "${OUT}/compile.result.json" 'd["schema_version"]')"
[[ "${SCHEMA_VERSION}" =~ ^[0-9]+$ ]] ||
  fail "compile: schema_version '${SCHEMA_VERSION}' is not a non-negative integer"

# ---------------------------------------------------------------------------
# 2) interpreter open
# ---------------------------------------------------------------------------
step "open"
python3 -c 'import json,sys
json.dump({"schema_version":int(sys.argv[3]),"cmp_manifest_ref":sys.argv[1]},open(sys.argv[2],"w"))' \
  "${OUT}/cmp/cmp.manifest.json" "${OUT}/open.req.json" "${SCHEMA_VERSION}"
"${INTERPRETER}" open \
  --request-file "${OUT}/open.req.json" \
  --response-file "${OUT}/open.res.json"
assert_status_ok "${OUT}/open.res.json" "open"

# ---------------------------------------------------------------------------
# 3) init-selection-state  (encoder_type pinned as a context tag)
# ---------------------------------------------------------------------------
step "init-selection-state"
python3 -c 'import json,sys
o=json.load(open(sys.argv[1]))
json.dump({"schema_version":int(sys.argv[4]),"model_handle":o["model_handle"],"scope":sys.argv[3],
          "context_tags":{"encoder_type":"absolute"}},open(sys.argv[2],"w"))' \
  "${OUT}/open.res.json" "${OUT}/init.req.json" "${SCOPE}" "${SCHEMA_VERSION}"
"${INTERPRETER}" init-selection-state \
  --request-file "${OUT}/init.req.json" \
  --response-file "${OUT}/init.res.json"
assert_status_ok "${OUT}/init.res.json" "init-selection-state"

# ---------------------------------------------------------------------------
# 4) select x2  (motor_class=brushed_dc, then power_rating=high)
# ---------------------------------------------------------------------------
select_facet() {
  local prev="$1" out="$2" facet="$3" option="$4"
  python3 -c 'import json,sys
o=json.load(open(sys.argv[1])); s=json.load(open(sys.argv[2]))
json.dump({"schema_version":int(sys.argv[7]),"model_handle":o["model_handle"],"scope":sys.argv[4],
          "selection_state":s["selection_state"],
          "selection_delta":{"facet":sys.argv[5],"option":sys.argv[6]}},
          open(sys.argv[3],"w"))' \
    "${OUT}/open.res.json" "${prev}" "${out}.req.json" "${SCOPE}" "${facet}" "${option}" \
    "${SCHEMA_VERSION}"
  "${INTERPRETER}" select \
    --request-file "${out}.req.json" \
    --response-file "${out}.res.json"
  assert_status_ok "${out}.res.json" "select ${facet}=${option}"
}

step "select motor_class=brushed_dc"
select_facet "${OUT}/init.res.json" "${OUT}/sel1" "motor_class" "brushed_dc"
step "select power_rating=high"
select_facet "${OUT}/sel1.res.json" "${OUT}/sel2" "power_rating" "high"

# ---------------------------------------------------------------------------
# 5) resolve  (the snapshot the runtime opens)
# ---------------------------------------------------------------------------
step "resolve"
python3 -c 'import json,sys
o=json.load(open(sys.argv[1])); s=json.load(open(sys.argv[2]))
json.dump({"schema_version":int(sys.argv[5]),"model_handle":o["model_handle"],"scope":sys.argv[4],
          "selection_state":s["selection_state"]},open(sys.argv[3],"w"))' \
  "${OUT}/open.res.json" "${OUT}/sel2.res.json" "${OUT}/resolve.req.json" "${SCOPE}" \
  "${SCHEMA_VERSION}"
"${INTERPRETER}" resolve \
  --request-file "${OUT}/resolve.req.json" \
  --response-file "${OUT}/resolve.res.json"
assert_status_ok "${OUT}/resolve.res.json" "resolve"

# ---------------------------------------------------------------------------
# 6) build the runtime-open request  (same projection as the e2e_03 handoff)
# ---------------------------------------------------------------------------
step "build runtime-open request"
python3 -c 'import json,sys
d=json.load(open(sys.argv[1])); o=json.load(open(sys.argv[2]))
req={"schema_version":int(sys.argv[4]),"model_hash":d["model_hash"],
     "ccm_ref":o["model_handle"]["ccm_ref"],"resolve_hash":d["resolve_hash"],
     "scope":d["scope"],"resolved_output":d["resolved_output"],
     "resolved_component_dependencies":d.get("resolved_component_dependencies",{}),
     "resolved_artifacts":d.get("resolved_artifacts",{}),
     "context_tags":d.get("context_tags",{}),"choices":d.get("choices",{})}
json.dump(req,open(sys.argv[3],"w"))' \
  "${OUT}/resolve.res.json" "${OUT}/open.res.json" "${OUT}/ropen.req.json" "${SCHEMA_VERSION}"

echo "runtime-open request: ${OUT}/ropen.req.json"
