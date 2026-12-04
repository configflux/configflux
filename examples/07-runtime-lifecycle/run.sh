#!/usr/bin/env bash
# 07-runtime-lifecycle — the runtime write lifecycle over the command line
#
# One session, driven through every write a technician or a service makes in
# the field, one runtime process per command:
#
#   1 compile + cfx resolve    2 runtime-open            3 set-parameter
#   4 list-dirty-parameters    5 rollback-dirty          6 commit-configuration
#   7 a refused set-parameters-atomically batch          8 auto-reset policy
#   9 a write left uncommitted past its deadline
#  10 runtime-open again, with the committed overlay
#
# The runtime keeps no state between processes. The whole session is the
# `runtime_snapshot` each response carries, and this script copies it into the
# next request. A refused command returns no snapshot, so the caller keeps the
# one it had. Every request and response is written to the output directory as
# <step>_<command>.request.json and <step>_<command>.response.json.
#
# Every line a step prints is checked before it is printed; a claim that does
# not hold stops the script with the reason. Needs bash, python3 (no jq), and
# the compiler, cfx and runtime binaries. README.md shows the exact output.
set -euo pipefail

EXAMPLE_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "${EXAMPLE_DIR}/../.." && pwd)"
# OUT_DIR defaults to ${EXAMPLE_DIR}/out but can be overridden so the script
# also runs from a read-only checkout.
OUT_DIR="${CONFIGFLUX_EXAMPLE_OUT_DIR:-${EXAMPLE_DIR}/out}"

# ---------------------------------------------------------------------------
# Binaries
# ---------------------------------------------------------------------------

# Each binary is located the same way: an explicit environment override wins,
# otherwise the locally built one. The override names are the contract a
# release tarball is driven through, so the example runs unchanged against a
# download or a source build.
find_binary() {
  local env_var="$1" built_rel="$2" name="$3"
  local override="${!env_var:-}"
  if [[ -n "${override}" ]]; then
    echo "${override}"
    return
  fi
  if [[ -x "${REPO_ROOT}/${built_rel}" ]]; then
    echo "${REPO_ROOT}/${built_rel}"
    return
  fi
  echo >&2 "Error: ${name} binary not found."
  echo >&2 "  Set:            export ${env_var}=/path/to/${name}"
  echo >&2 "                  (the release tarball ships it as '${name}')"
  echo >&2 "  Or build it:    bazel build //compiler //cfx //runtime"
  exit 1
}

COMPILER="$(find_binary CONFIGFLUX_COMPILER bazel-bin/compiler/compiler compiler)"
CFX="$(find_binary CONFIGFLUX_CFX bazel-bin/cfx/cfx cfx)"
RUNTIME="$(find_binary CONFIGFLUX_RUNTIME bazel-bin/runtime/runtime runtime)"

if ! command -v python3 > /dev/null 2>&1; then
  echo >&2 "Error: python3 is required (it builds every request and checks every response)."
  exit 1
fi

# Every request carries the protocol schema_version. It is read from the
# runtime rather than written down here, so the example always speaks the
# protocol of the binary it drives.
VERSION_LINE="$("${RUNTIME}" --version)"
if [[ ! "${VERSION_LINE}" =~ protocol\ schema_version\ ([0-9]+) ]]; then
  echo >&2 "Error: '${RUNTIME} --version' does not report a protocol schema_version:"
  echo >&2 "  ${VERSION_LINE}"
  exit 1
fi
SCHEMA_VERSION="${BASH_REMATCH[1]}"

# lifecycle=runtime: writable in the field. lifecycle=construction: fixed when
# the drive is built, so a runtime write to it is refused.
PID_PATH="component.motion_controller.param.pid_gain_trim"
FROZEN_PATH="component.motor_drive.param.control_mode"
ACTOR="field-technician"

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------

step() { printf '== %s ==\n' "$1"; }

# open_request TAG [FROM] — write out/TAG.request.json for runtime-open: the
# configuration step 1 resolved, the compiled solver model it belongs to, and,
# given FROM, the committed overlay out/FROM.response.json's snapshot holds.
open_request() {
  python3 - "${OUT_DIR}" "${SCHEMA_VERSION}" "$@" << 'PY'
import json, sys
out, version, tag = sys.argv[1:4]
with open(f"{out}/01_resolve.response.json") as handle:
    resolved = json.load(handle)
request = {"schema_version": int(version), "ccm_ref": f"{out}/model/ccm"}
# The resolve result travels unchanged: runtime-open recomputes the
# resolve_hash from these fields and refuses a copy that drops one. A resolve
# leaves out the maps that are empty, and the runtime reads a missing one as
# empty too.
for key in ("model_hash", "resolve_hash", "scope", "resolved_output",
            "resolved_component_dependencies", "resolved_artifacts",
            "context_tags", "choices", "defaulted_choices", "implied_choices",
            "closed_facet_domains"):
    if key in resolved:
        request[key] = resolved[key]
if len(sys.argv) > 4:
    with open(f"{out}/{sys.argv[4]}.response.json") as handle:
        snapshot = json.load(handle)["runtime_snapshot"]
    request["committed_overlay"] = snapshot["committed_overlay"]
with open(f"{out}/{tag}.request.json", "w") as handle:
    json.dump(request, handle, indent=2)
    handle.write("\n")
PY
}

# request TAG FROM [FIELDS] — write out/TAG.request.json: the schema_version,
# the runtime_snapshot out/FROM.response.json carries, and FIELDS, the
# command's own fields as a Python dict literal. Copying that snapshot forward
# is what keeps the session alive.
request() {
  python3 - "${OUT_DIR}" "${SCHEMA_VERSION}" "$@" << 'PY'
import ast, json, sys
out, version, tag, source = sys.argv[1:5]
with open(f"{out}/{source}.response.json") as handle:
    snapshot = json.load(handle).get("runtime_snapshot")
if snapshot is None:
    sys.exit(f"Error: {source}.response.json carries no runtime_snapshot")
request = {"schema_version": int(version), "runtime_snapshot": snapshot}
if len(sys.argv) > 5:
    request.update(ast.literal_eval(sys.argv[5]))
with open(f"{out}/{tag}.request.json", "w") as handle:
    json.dump(request, handle, indent=2)
    handle.write("\n")
PY
}

# send TAG COMMAND [EXIT] — run one runtime command as its own process on
# out/TAG.request.json, writing out/TAG.response.json, and require its exit
# status: 0 when the command succeeded, 2 when the runtime refused it and said
# why in the response, 1 when the request never reached a verdict.
send() {
  local tag="$1" command="$2" expected="${3:-0}" status=0
  "${RUNTIME}" "${command}" \
    --request-file "${OUT_DIR}/${tag}.request.json" \
    --response-file "${OUT_DIR}/${tag}.response.json" || status=$?
  if [[ "${status}" -ne "${expected}" ]]; then
    echo >&2 "Error: ${command} exited ${status}, expected ${expected}"
    cat >&2 "${OUT_DIR}/${tag}.response.json" 2> /dev/null || true
    exit 1
  fi
}

# check — run the python3 snippet on stdin over the responses. load(TAG) reads
# out/TAG.response.json, fail(WHY) stops the example, and PID, FROZEN and DIRTY
# name the two parameters and the scope-qualified path dirty-state responses
# report. A snippet prints a step's lines only after checking what they claim.
check() {
  local snippet
  snippet="$(cat)"
  python3 -c "
import json, sys
OUT, PID, FROZEN = sys.argv[1:4]
DIRTY = 'all/' + PID
def load(tag):
    with open(OUT + '/' + tag + '.response.json') as handle:
        return json.load(handle)
def fail(why):
    sys.exit('Error: ' + why)
${snippet}" "${OUT_DIR}" "${PID_PATH}" "${FROZEN_PATH}"
}

# ---------------------------------------------------------------------------
# The ten steps
# ---------------------------------------------------------------------------

step_resolve() {
  step "1. compile + cfx resolve: the configuration the session opens"
  "${COMPILER}" compile \
    --source "${EXAMPLE_DIR}/00_definitions.json" \
    --source "${EXAMPLE_DIR}/10_components.json" \
    --out "${OUT_DIR}/model" > "${OUT_DIR}/01_compile.json"
  # cfx has no --scope flag, so a small selection file pins the scope.
  printf '{"schema_version":%s,"model_hash":"","scope":"all","context_tags":{},"choices":{},"selection_state_hash":""}\n' \
    "${SCHEMA_VERSION}" > "${OUT_DIR}/01_selection.json"
  "${CFX}" resolve \
    --model "${OUT_DIR}/model/cmp.manifest.json" \
    --selection-file "${OUT_DIR}/01_selection.json" \
    --select motor_class=brushed_dc \
    --select power_rating=high \
    --select encoder_type=absolute \
    --out "${OUT_DIR}/resolved" \
    --format json > "${OUT_DIR}/01_resolve.response.json"
  check << 'PY'
resolved = load("01_resolve")
if resolved["status"] != "ok":
    fail(f"cfx resolve reported status {resolved['status']!r}")
choices = ", ".join(f"{facet}={option}" for facet, option in sorted(resolved["choices"].items()))
print(f"  -> scope {resolved['scope']}: {choices}")
PY
}

step_open() {
  step "2. runtime-open: a session on the resolved configuration"
  open_request 02_runtime_open
  send 02_runtime_open runtime-open
  request 02_get_parameter 02_runtime_open "{'path': '${PID_PATH}'}"
  send 02_get_parameter get-parameter
  request 02_get_configuration_identity 02_runtime_open
  send 02_get_configuration_identity get-configuration-identity
  check << 'PY'
value = load("02_get_parameter")["parameter"]["value"]
identity = load("02_get_configuration_identity")["identity"]
if identity["working_configuration_id"] != identity["committed_configuration_id"]:
    fail("a session with no writes already differs from its committed configuration")
if value == 0.42:
    fail("pid_gain_trim is already 0.42, so steps 3 to 5 could not show a change")
print(f"  -> committed pid_gain_trim = {value}")
print("  -> nothing is dirty: working configuration id == committed configuration id")
PY
}

step_set() {
  step "3. set-parameter: trim the gain"
  request 03_set_parameter 02_runtime_open "{'path': '${PID_PATH}', 'value': 0.42}"
  send 03_set_parameter set-parameter
  check << 'PY'
value = load("03_set_parameter")["parameter"]["value"]
if value != 0.42:
    fail(f"set-parameter echoed {value!r}, expected 0.42")
print(f"  -> accepted: pid_gain_trim = {value}, dirty until committed or rolled back")
PY
}

step_list_dirty() {
  step "4. list-dirty-parameters: what is written but not committed"
  request 04_list_dirty_parameters 03_set_parameter "{'scope_root': 'all'}"
  send 04_list_dirty_parameters list-dirty-parameters
  check << 'PY'
dirty = load("04_list_dirty_parameters")["dirty_paths"]
if dirty != [DIRTY]:
    fail(f"dirty_paths is {dirty!r}, expected [{DIRTY!r}]")
print(f"  -> dirty: {DIRTY}")
PY
}

step_rollback() {
  step "5. rollback-dirty (mode all): discard the trim"
  request 05_rollback_dirty 03_set_parameter "{'mode': 'all', 'actor': '${ACTOR}'}"
  send 05_rollback_dirty rollback-dirty
  request 05_get_parameter 05_rollback_dirty "{'path': '${PID_PATH}'}"
  send 05_get_parameter get-parameter
  request 05_list_dirty_parameters 05_rollback_dirty "{'scope_root': 'all'}"
  send 05_list_dirty_parameters list-dirty-parameters
  check << 'PY'
rollback = load("05_rollback_dirty")
if rollback.get("outcome") != "rolled_back":
    fail(f"outcome is {rollback.get('outcome')!r}, expected 'rolled_back'")
if rollback["rolled_back_paths"] != [DIRTY]:
    fail(f"rolled_back_paths is {rollback['rolled_back_paths']!r}, expected [{DIRTY!r}]")
if rollback["remaining_dirty_paths"] != [] or load("05_list_dirty_parameters")["dirty_paths"] != []:
    fail("a path is still dirty after rollback-dirty")
committed = load("02_get_parameter")["parameter"]["value"]
value = load("05_get_parameter")["parameter"]["value"]
if value != committed:
    fail(f"pid_gain_trim is {value!r} after rollback, expected the committed {committed!r}")
print(f"  -> rolled back: {DIRTY}")
print(f"  -> pid_gain_trim = {value} again, and nothing is dirty")
PY
}

step_commit() {
  step "6. commit-configuration: trim again and keep it"
  request 06_set_parameter 05_rollback_dirty "{'path': '${PID_PATH}', 'value': 0.42}"
  send 06_set_parameter set-parameter
  request 06_commit_configuration 06_set_parameter \
    "{'actor': '${ACTOR}', 'reason': 'keep the tuned gain'}"
  send 06_commit_configuration commit-configuration
  request 06_get_configuration_identity 06_commit_configuration
  send 06_get_configuration_identity get-configuration-identity
  check << 'PY'
commit = load("06_commit_configuration")
changes = commit["changed_paths"]
if [change["path"] for change in changes] != [DIRTY]:
    fail(f"commit changed {[change['path'] for change in changes]!r}, expected [{DIRTY!r}]")
before = load("02_get_configuration_identity")["identity"]
after = load("06_get_configuration_identity")["identity"]
if after["committed_configuration_id"] == before["committed_configuration_id"]:
    fail("the committed configuration id did not change")
if after["committed_configuration_id"] != commit["target_configuration_id"]:
    fail("the session's committed configuration id is not the commit's target")
if after["working_configuration_id"] != after["committed_configuration_id"]:
    fail("the session is still dirty after the commit")
change = changes[0]
print(f"  -> committed {change['path']}: {change['before_value']} -> {change['after_value']}")
print("  -> the committed configuration id changed; working == committed again")
PY
}

step_refused_batch() {
  step "7. set-parameters-atomically: one allowed write, one forbidden"
  request 07_set_parameters_atomically 06_commit_configuration \
    "{'writes': [{'path': '${PID_PATH}', 'value': 0.5},
                 {'path': '${FROZEN_PATH}', 'value': 'foc'}],
      'actor': '${ACTOR}'}"
  send 07_set_parameters_atomically set-parameters-atomically 2
  # The refusal returned no snapshot, so the session carries on from step 6's.
  request 07_get_parameter 06_commit_configuration "{'path': '${PID_PATH}'}"
  send 07_get_parameter get-parameter
  check << 'PY'
refused = load("07_set_parameters_atomically")
if refused["status"] != "error" or refused["rejected_paths"] != [FROZEN]:
    fail(f"expected a refusal naming {FROZEN}, got status {refused['status']!r}")
if refused.get("applied_count", 0) != 0 or "runtime_snapshot" in refused:
    fail("the refused batch applied a write or returned a snapshot")
codes = ", ".join(entry["code"] for entry in refused["diagnostics"]["diagnostics"])
value = load("07_get_parameter")["parameter"]["value"]
if value != 0.42:
    fail(f"the allowed half of the refused batch was applied: pid_gain_trim is {value!r}")
print(f"  -> refused with exit 2: {codes} on {FROZEN}")
print(f"  -> applied_count 0 and no snapshot returned; pid_gain_trim is still {value}")
PY
}

step_policy() {
  step "8. get/set/get-auto-reset-policy: re-time the reset of forgotten writes"
  request 08_get_auto_reset_policy 06_commit_configuration
  send 08_get_auto_reset_policy get-auto-reset-policy
  request 08_set_auto_reset_policy 06_commit_configuration \
    "{'auto_reset_policy': {'enabled': True, 'default_timeout_ms': 60000,
                            'per_path_overrides': {}}}"
  send 08_set_auto_reset_policy set-auto-reset-policy
  request 08_get_auto_reset_policy_again 08_set_auto_reset_policy
  send 08_get_auto_reset_policy_again get-auto-reset-policy
  check << 'PY'
before = load("08_get_auto_reset_policy")["auto_reset_policy"]
after = load("08_get_auto_reset_policy_again")["auto_reset_policy"]
if after["enabled"] is not True or after["default_timeout_ms"] != 60000:
    fail(f"the policy read back is {after!r}, not the one just set")
if after["policy_revision"] <= before["policy_revision"]:
    fail("the policy revision did not advance")
def describe(policy):
    state = "enabled" if policy["enabled"] else "disabled"
    timeout = policy["default_timeout_ms"]
    revision = policy["policy_revision"]
    return f"{state}, default_timeout_ms {timeout}, policy_revision {revision}"
print(f"  -> before: {describe(before)}")
print(f"  -> after: {describe(after)}")
PY
}

step_expiry() {
  step "9. auto-reset: a write left uncommitted past its deadline"
  request 09_set_auto_reset_policy 08_set_auto_reset_policy \
    "{'auto_reset_policy': {'enabled': True, 'default_timeout_ms': 1000,
                            'per_path_overrides': {}}}"
  send 09_set_auto_reset_policy set-auto-reset-policy
  request 09_set_parameter 09_set_auto_reset_policy "{'path': '${PID_PATH}', 'value': 0.5}"
  send 09_set_parameter set-parameter
  # Nothing runs between two runtime commands, so the deadline passes unseen.
  sleep 1.1
  request 09_list_dirty_parameters 09_set_parameter "{'scope_root': 'all'}"
  send 09_list_dirty_parameters list-dirty-parameters
  # A read returns no snapshot, so rollback-dirty carries the write's snapshot.
  request 09_rollback_dirty 09_set_parameter "{'mode': 'all', 'actor': '${ACTOR}'}"
  send 09_rollback_dirty rollback-dirty
  request 09_get_parameter 09_rollback_dirty "{'path': '${PID_PATH}'}"
  send 09_get_parameter get-parameter
  check << 'PY'
entry = load("09_set_parameter")["runtime_snapshot"]["dirty_metadata"]["all"][PID]
deadline = entry["reset_deadline_unix_ms"]
if deadline - entry["dirty_since_unix_ms"] != 1000:
    fail(f"the write is due {deadline - entry['dirty_since_unix_ms']} ms after it, expected 1000")
listed = load("09_list_dirty_parameters")
if listed["dirty_paths"] != [DIRTY] or listed["expired_paths"] != [DIRTY]:
    fail(f"expected {DIRTY} dirty and expired, got {listed['dirty_paths']!r} "
         f"and {listed['expired_paths']!r}")
rollback = load("09_rollback_dirty")
if rollback.get("outcome") != "nothing_dirty":
    fail(f"outcome is {rollback.get('outcome')!r}, expected 'nothing_dirty'")
resets = rollback["applied_resets"]
if [(r["scope_root"], r["path"], r["cause"]) for r in resets] != [("all", PID, "timeout")]:
    fail(f"expected one timeout reset of {DIRTY}, got {resets!r}")
if resets[0]["deadline_unix_ms"] != deadline or resets[0]["generation"] != entry["generation"]:
    fail("the reported reset is not the write that expired")
events = rollback["runtime_snapshot"]["event_bus"]["events"]
if not any(event["event_id"] == resets[0]["event_id"] and event["event_kind"] == "reset_applied"
           for event in events):
    fail("applied_resets names an event the returned snapshot does not hold")
if rollback["rolled_back_paths"] != [] or rollback["remaining_dirty_paths"] != []:
    fail("rollback-dirty rolled back a write the reset had already discarded")
value = load("09_get_parameter")["parameter"]["value"]
if value != 0.42:
    fail(f"pid_gain_trim is {value!r} after the reset, expected the committed 0.42")
print("  -> set-auto-reset-policy: default_timeout_ms 1000, then set-parameter: pid_gain_trim = 0.5")
print(f"  -> 1.1 s later, list-dirty-parameters: still dirty, and expired: {DIRTY}")
print(f"  -> rollback-dirty (mode all): applied_resets reports the timeout reset of {DIRTY}")
print(f"  -> rolled_back_paths is empty, and pid_gain_trim = {value} again")
PY
}

step_reopen() {
  step "10. runtime-open again, with the committed overlay"
  open_request 10_runtime_open 09_rollback_dirty
  send 10_runtime_open runtime-open
  request 10_get_parameter 10_runtime_open "{'path': '${PID_PATH}'}"
  send 10_get_parameter get-parameter
  request 10_get_configuration_identity 10_runtime_open
  send 10_get_configuration_identity get-configuration-identity
  check << 'PY'
value = load("10_get_parameter")["parameter"]["value"]
if value != 0.42:
    fail(f"the re-opened session reads pid_gain_trim = {value!r}, expected 0.42")
with open(OUT + "/06_get_configuration_identity.response.json", "rb") as handle:
    committed = handle.read()
with open(OUT + "/10_get_configuration_identity.response.json", "rb") as handle:
    reopened = handle.read()
if reopened != committed:
    fail("get-configuration-identity differs between the committed and the re-opened session")
print(f"  -> pid_gain_trim = {value} in the re-opened session")
print("  -> get-configuration-identity is byte-identical to the committed session's")
PY
}

run_lifecycle() {
  step_resolve
  step_open
  step_set
  step_list_dirty
  step_rollback
  step_commit
  step_refused_batch
  step_policy
  step_expiry
  step_reopen
}

rm -rf "${OUT_DIR}"
mkdir -p "${OUT_DIR}"
run_lifecycle
echo "Done: all ten steps held against these binaries."
