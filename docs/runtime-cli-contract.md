# Runtime CLI Product Contract v1 (Frozen)

Status: frozen
Date: 2026-02-14

## 1. Scope
This document freezes the runtime v1 binary command surface over
`compiler::runtime_api` for:
1. `runtime_open`
2. `get_scope_metadata`
3. `list_parameters`
4. `get_parameter`
5. `set_parameter`

This contract covers request/response envelopes, deterministic JSON transport,
exit-code behavior, and security invariants.

Runtime v2 command additions are frozen in [`docs/runtime-v2-contract.md`](runtime-v2-contract.md).
v1 commands remain backward compatible.

## 2. Commands (`configflux-runtime`)
The table lists every subcommand `configflux-runtime --help` lists, in the same
order, less clap's own `help`. Each row links the command's worked example: a
request and the response the runtime returned for it. The v1 commands' examples
are in §10 of this document; the v2 commands' are in §6 of the
[runtime v2 contract](runtime-v2-contract.md).

| Command | Purpose | Worked example |
|---|---|---|
| `runtime-open` | Open a session over a resolve result and its compiled solver model, and return the first `runtime_snapshot` | [§10.1](#runtime-open) |
| `get-scope-metadata` | Count the components, parameters and artifacts in one scope root | [§10.2](#get-scope-metadata) |
| `list-parameters` | List the parameter paths in one scope root | [§10.3](#list-parameters) |
| `get-parameter` | Read one parameter's value and metadata, or one field of a delivered catalogue entry | [§10.4](#get-parameter) |
| `set-parameter` | Write one parameter; the write stays dirty until it is committed or rolled back | [§10.5](#set-parameter) |
| `set-parameters-atomically` | Write several parameters as one batch that applies whole or not at all. The hidden alias `set-many-atomic`, which `--help` does not list, runs this command | [v2 §6.1](runtime-v2-contract.md#set-parameters-atomically) |
| `explain-rejection` | Explain why setting a parameter to a value would be refused, without changing the session | [v2 §6.13](runtime-v2-contract.md#explain-rejection) |
| `list-dirty-parameters` | List the dirty paths in one scope root, and those past their auto-reset deadline | [v2 §6.2](runtime-v2-contract.md#list-dirty-parameters) |
| `get-dirty-metadata` | Report whether one parameter is dirty, and who wrote it, when and why | [v2 §6.3](runtime-v2-contract.md#get-dirty-metadata) |
| `rollback-dirty` | Discard every dirty write, or the listed ones | [v2 §6.4](runtime-v2-contract.md#rollback-dirty) |
| `commit-configuration` | Commit the dirty writes as a new configuration version | [v2 §6.5](runtime-v2-contract.md#commit-configuration) |
| `get-configuration-identity` | Report the committed and working configuration ids | [v2 §6.6](runtime-v2-contract.md#get-configuration-identity) |
| `set-auto-reset-policy` | Set when an uncommitted write reverts on its own | [v2 §6.7](runtime-v2-contract.md#auto-reset-policy) |
| `get-auto-reset-policy` | Read the auto-reset policy | [v2 §6.7](runtime-v2-contract.md#auto-reset-policy) |
| `check-for-updates` | Record whether an upstream update is waiting, and report the sync status | [v2 §6.8](runtime-v2-contract.md#sync-operations) |
| `pull-updates` | Apply a batch of upstream writes | [v2 §6.8](runtime-v2-contract.md#sync-operations) |
| `get-sync-status` | Report the sync status | [v2 §6.8](runtime-v2-contract.md#sync-operations) |
| `subscribe-events` | Read the runtime events from a cursor on | [v2 §6.9](runtime-v2-contract.md#subscribe-events) |
| `push-audit-events` | Push pending audit events to the upstream sink and advance the upload cursor | [v2 §6.10](runtime-v2-contract.md#push-audit-events) |
| `export-pending-sync-bundle` | Export the pending sync state and audit events as an offline bundle | [v2 §6.11](runtime-v2-contract.md#export-pending-sync-bundle) |

Command-to-API mapping is 1:1:
1. `runtime-open` -> `runtime_open(RuntimeOpenRequest)`, plus the ADR-0030 D2
   `.ccm` usability precondition layered by the runtime CLI (the compiler may
   not import `solver`, ADR-0003 §2)
2. `get-scope-metadata` -> `get_scope_metadata(GetScopeMetadataRequest)`
3. `list-parameters` -> `list_parameters(ListParametersRequest)`
4. `get-parameter` -> `get_parameter(GetParameterRequest)`
5. `set-parameter` -> `set_parameter(SetParameterRequest)`, followed by the
   solver constraint check over the session's total known assignment (fail
   closed on a solver fault, ADR-0030 D4)
6. `set-parameters-atomically` ->
   `set_parameters_atomically(SetParametersAtomicallyRequest)`, likewise
   followed by the solver constraint check — applied to the batch as a whole,
   so writes that are individually valid but jointly violating are rejected
   together
7. `commit-configuration` ->
   `commit_configuration(CommitConfigurationRequest)`, likewise followed by the
   solver constraint check

## 3. I/O Modes
Default mode:
1. request JSON from `stdin`
2. response JSON to `stdout`

File mode:
1. request JSON from `--request-file <path>`
2. response JSON to `--response-file <path>`

Deterministic transport rules:
1. identical request bytes produce byte-stable response bytes for read commands
2. no nondeterministic metadata is injected by CLI transport
3. response payloads are serialized as one JSON object + trailing newline
4. request payload size is bounded to `8 MiB`
5. the model directory a request's `ccm_ref` names is read under the same
   discipline: every file the loader reads must be a regular file, each is read
   under a `1 GiB` per-file ceiling, and every name a manifest supplies
   (`partition_manifest` and each `partitions` entry) must be a plain filename,
   so no name taken from a manifest is joined outside the directory the request
   named; symbolic links are still resolved, so a link placed inside that
   directory can name a regular file elsewhere on the filesystem

## 3a. Statefulness and persistence
A committed configuration does not survive into a new process by itself. The
runtime keeps no state between invocations: each invocation is one process that
reads one request, writes one response and exits. A commit survives only when
the caller stores the `runtime_snapshot` from the last response that carried
one and passes it back.

All session state travels in `runtime_snapshot`:
1. `runtime-open` returns it.
2. Every other command takes it as the request's `runtime_snapshot` field.
3. On success, `set-parameter`, `set-parameters-atomically`, `rollback-dirty`,
   `commit-configuration`, `set-auto-reset-policy`, `check-for-updates`,
   `pull-updates` and `push-audit-events` return an updated `runtime_snapshot`
   that replaces the one the caller sent. The other commands return none.
4. A refused request returns no `runtime_snapshot`, so the caller keeps its
   previous one. The one exception is a `rollback-dirty` refused after it
   applied a due auto-reset: it returns the snapshot with that reset in
   `applied_resets` ([runtime v2 contract](runtime-v2-contract.md) §6.4).

The runtime persists nothing. It writes no state, journal or lock file. The only
file it writes is the response file the caller names with `--response-file`
(§3). Without a stored snapshot, a new `runtime-open` from the resolve output
starts from the resolved values, and every change committed earlier is gone.

A caller that stored the snapshot continues the session in a new process in one
of two ways:
1. Pass it as the `runtime_snapshot` of the next command.
2. Re-open: send the stored `runtime_snapshot` object, unchanged, as the
   `runtime-open` request body, with the `defaulted_choices` and
   `implied_choices` maps from the resolve result added as top-level members.
   The snapshot does not carry these two maps, so store them next to it. A
   resolve result carries `defaulted_choices` when the resolve auto-bound a
   facet default, and `implied_choices` when it recorded an implied choice. A
   resolve result with neither map needs nothing extra. `runtime-open`
   recomputes `resolve_hash` over both maps, so a re-open that leaves out a map
   the resolve result carries is refused with `E_RUNTIME_HASH_MISMATCH` and
   exit status `2`. The re-opened session keeps the committed and dirty values,
   the configuration identity, the auto-reset policy and deadlines, and the
   event, audit and commit id sequences. `runtime-open` applies any auto-reset
   whose deadline passed while no process ran and lists it in
   `applied_resets`.

`runtime-open` does not accept a `runtime_snapshot` field. A re-open that adds
only the stored `committed_overlay` to the original open request restores the
committed values and the configuration identity. It restarts the event, audit
and commit id sequences, so ids the earlier session issued can repeat.

Through the [runtime C ABI](runtime-c-abi.md), the session handle keeps the
snapshot in the calling process's memory, and
`configflux_runtime_session_snapshot_json` exports it. A new process restores
the session by passing the exported JSON to `configflux_runtime_session_open`,
with the resolve result's `defaulted_choices` and `implied_choices` added as
top-level members, as in way 2 above. Without a map the resolve result
carries, the open reports `E_RUNTIME_HASH_MISMATCH` in its response and returns
no session handle. There is no separate restore call. A snapshot exported
through the C ABI re-opens through the CLI, and the reverse, with the same two
maps added.

There is no persistence option. A request field the command does not declare,
such as a `persistence_root` naming a directory, is refused with
`E_RUNTIME_CLI_REQUEST_INVALID` and exit status `1` (§4, §7), and nothing is
created at that path.

The runtime checks a snapshot's hashes and its solver model reference when
`runtime-open` builds it, not when a later command uses it. Later commands act
on the `runtime_snapshot` as given, and nothing checksums or signs it. Store it
where only the integration can write it, and pass it back unmodified. The
[snapshot durability guide](runtime-v2-persistence.md) describes how to store
it.

## 4. Exit Codes
1. `0` -> command result `status = ok`
2. `2` -> command result `status = error`
3. `1` -> transport/CLI failure (argument misuse, I/O error, malformed JSON, oversized input)

## 5. Envelope Policy
Requests and responses are frozen to existing runtime API structs in `compiler`:
1. `RuntimeOpenRequest` / `RuntimeOpenResult`
2. `GetScopeMetadataRequest` / `GetScopeMetadataResult`
3. `ListParametersRequest` / `ListParametersResult`
4. `GetParameterRequest` / `GetParameterResult`
5. `SetParameterRequest` / `SetParameterResult`

Required response fields remain:
1. `schema_version`
2. `status`
3. `model_hash`
4. `resolve_hash`
5. `error_count`
6. `warning_count`
7. `diagnostics`

Two further fields report auto-reset (ADR-0066). Every command that applies
due auto-resets and returns a `runtime_snapshot`, `runtime-open` and
`set-parameter` among them, carries a top-level `applied_resets` list of the
resets it applied, empty when none was due. `runtime-open` also echoes the policy the session runs under as a
top-level `auto_reset_policy`: the one the request supplied, or the shipped
default, auto-reset enabled with a thirty-second timeout. Sections 4 and 6.7 of
[`docs/runtime-v2-contract.md`](runtime-v2-contract.md) document both fields, when a reset is applied,
and the expiry that `list-dirty-parameters` and `get-dirty-metadata` report
without applying it.

## 6. Diagnostic Families (Frozen)
Runtime domain diagnostics (from runtime API):
1. `E_RUNTIME_UNSUPPORTED_SCHEMA_VERSION`
2. `E_RUNTIME_OPEN_INVALID`
3. `E_RUNTIME_OPEN_SOLVER_MODEL_UNAVAILABLE` (ADR-0030 D2: `runtime-open` fails
   closed when the snapshot's `ccm_ref` does not resolve to a usable `.ccm`
   solver model — empty reference, unloadable artifact, or symbol-less stub —
   or resolves to one bound to a different model than the snapshot's
   `model_hash`)
4. `E_RUNTIME_HASH_MISMATCH`
5. `E_RUNTIME_UNKNOWN_SCOPE`
6. `E_RUNTIME_UNKNOWN_PATH`
7. `E_RUNTIME_TYPE_MISMATCH`
8. `E_RUNTIME_LIMIT_VIOLATION`
9. `E_RUNTIME_LIFECYCLE_IMMUTABLE`
10. `E_RUNTIME_ARTIFACT_UNKNOWN`

Selection-family diagnostics surfaced by `set-parameter`,
`set-parameters-atomically`, `commit-configuration` and `pull-updates` (the
solver constraint check, ADR-0017 §5 and its 2026-08-03 amendment, ADR-0030
D4, and ADR-0074):
1. `E_SELECTION_CONFLICT`, `E_SELECTION_INVALID_OPTION`,
   `E_SELECTION_UNKNOWN_FACET`, `E_SELECTION_UNSATISFIABLE` (typed constraint
   violations)
2. `E_SELECTION_ENGINE_DIVERGENCE` (ADR-0030 D4: an internal solver fault on a
   modeled write fails closed instead of being silently skipped)

Runtime CLI transport diagnostics:
1. `E_RUNTIME_CLI_ARGS_INVALID`
2. `E_RUNTIME_CLI_REQUEST_IO`
3. `E_RUNTIME_CLI_REQUEST_TOO_LARGE`
4. `E_RUNTIME_CLI_REQUEST_INVALID`
5. `E_RUNTIME_CLI_RESPONSE_IO`

## 7. Security Invariants (Mandatory)
1. Fail-closed parser behavior for malformed envelopes. A top-level request
   field the command does not declare is refused with
   `E_RUNTIME_CLI_REQUEST_INVALID` rather than ignored, and the diagnostic
   lists the fields the command declares, never the caller's text (ADR-0066
   D4).
2. Stable diagnostic code-family behavior across repeated failing requests.
3. Non-leaky stderr policy:
   - no stack traces
   - no request-payload secret echo
4. Explicit request/response file I/O classification (`not_found`, `permission_denied`, etc.).
5. Deterministic replay guarantees for read-path commands.
6. Write-path enforcement parity with runtime API policy checks:
   - lifecycle mutability
   - type compatibility
   - limits
   - artifact existence

## 8. Hash Lineage Continuity
For runtime operations derived from interpreter resolve outputs:
1. `runtime_open_result.model_hash == resolve_result.model_hash`
2. `runtime_open_result.resolve_hash == resolve_result.resolve_hash`
3. runtime read/write responses preserve the same `model_hash` + `resolve_hash`
4. runtime write/readback does not alter hash lineage identifiers

Upstream precondition (ADR-0054 §2/§6). A `resolve` whose total post-default
assignment violates a constraint the model declares is rejected with
`E_SELECTION_CONFLICT` and produces neither a `resolve_hash` nor a
`resolved_output`. There is therefore no snapshot for the runtime to open, and
no partial artifact to open by mistake: a configuration that broke a declared
policy cannot enter the runtime's lineage at all. This tightens what reaches
`runtime-open`; it changes no runtime command, envelope, exit code, or
diagnostic family.

## 9. Verification Evidence
Implementation evidence is validated by runtime RUN matrix tests:
1. `runtime/src/tests.rs` test cases `run_001` .. `run_050`
2. `//runtime:runtime_cli_test`
3. `//runtime:runtime_scenario_smoke_test`
4. `//runtime:runtime_scenario_medium_test`
5. `//runtime:runtime_system_e2e_gate_test`

## 10. Request and Response Examples
Each v1 command has a worked example here: a request and the response the
runtime returned for it. The examples are real. Each response is the output of
`configflux-runtime` for the request above it, pretty-printed, from one session
over the model in [`examples/07-runtime-lifecycle`](../examples/07-runtime-lifecycle/),
resolved at scope `all` with `power_rating=high` and `encoder_type=absolute`
selected. The exception is the second `get-parameter` example (§10.4), which
reads a catalogue field in
[`examples/06-catalogue-polyrepo`](../examples/06-catalogue-polyrepo/).

`schema_version` is the current product schema version (`5`). Two members are
elided, each as `{ "...": "elided" }`:
1. `runtime_snapshot`. In a request, send the snapshot the last response that
   carried one returned, unchanged (§3a). In a response, it is the updated
   session state to send with the next request.
2. `resolved_output` in the `runtime-open` request, copied unchanged from the
   resolve result.

The line introducing each example names the envelope struct it deserializes
into (§5).

### 10.1 `runtime-open` <a id="runtime-open"></a>
The request is the members of the resolve result that `runtime-open` declares,
copied unchanged, plus `ccm_ref`, the path to the compiled model's `ccm/`
directory. Copy only the members the resolve result carries: this one carries
`defaulted_choices` because `motor_class` took its default, and no
`context_tags` or `implied_choices`. `runtime-open` recomputes `resolve_hash`
and refuses a request whose members do not reproduce it with
`E_RUNTIME_HASH_MISMATCH`. To run the session under another auto-reset policy,
add `auto_reset_policy`. §3a describes the members a re-open adds.

Request (`RuntimeOpenRequest`):

```json
{
  "schema_version": 5,
  "ccm_ref": "out/model/ccm",
  "model_hash": "eedbc0b3567b39d729bdd8c19574f5cbad36788a404b8ca58072ae33fb401047",
  "resolve_hash": "c63104efa83a8115335f7b828cd807497e4b3af220d89afc90938cdb81bfda1e",
  "scope": "all",
  "resolved_output": {
    "...": "elided"
  },
  "resolved_component_dependencies": {
    "all": {
      "encoder_interface": [],
      "motion_controller": [
        "encoder_interface",
        "motor_drive"
      ],
      "motor_drive": [],
      "safety_monitor": [
        "motor_drive"
      ]
    }
  },
  "resolved_artifacts": {
    "absolute_encoder_driver": {
      "name": "absolute_encoder_driver",
      "version": "1.5.2",
      "hash": "sha256-absolute-encoder",
      "source": "artifact://encoder/absolute.so",
      "target": "/opt/configflux/encoder/absolute.so",
      "doc": "Absolute position encoder driver"
    },
    "foc_driver": {
      "name": "foc_driver",
      "version": "3.1.0",
      "hash": "sha256-foc-driver",
      "source": "artifact://motor/foc_driver.so",
      "target": "/opt/configflux/motor/foc_driver.so",
      "doc": "Field-oriented control motor driver"
    },
    "incremental_encoder_driver": {
      "name": "incremental_encoder_driver",
      "version": "1.3.0",
      "hash": "sha256-incremental-encoder",
      "source": "artifact://encoder/incremental.so",
      "target": "/opt/configflux/encoder/incremental.so",
      "doc": "Incremental encoder driver"
    },
    "trapz_driver": {
      "name": "trapz_driver",
      "version": "2.4.0",
      "hash": "sha256-trapz-driver",
      "source": "artifact://motor/trapz_driver.so",
      "target": "/opt/configflux/motor/trapz_driver.so",
      "doc": "Trapezoidal commutation motor driver"
    }
  },
  "choices": {
    "encoder_type": "absolute",
    "power_rating": "high"
  },
  "defaulted_choices": {
    "motor_class": "brushless_dc"
  },
  "closed_facet_domains": {
    "encoder_type": [
      "absolute",
      "incremental"
    ],
    "motor_class": [
      "brushed_dc",
      "brushless_dc"
    ],
    "power_rating": [
      "high",
      "standard"
    ]
  }
}
```

Response (`RuntimeOpenResult`):

```json
{
  "schema_version": 5,
  "status": "ok",
  "model_hash": "eedbc0b3567b39d729bdd8c19574f5cbad36788a404b8ca58072ae33fb401047",
  "resolve_hash": "c63104efa83a8115335f7b828cd807497e4b3af220d89afc90938cdb81bfda1e",
  "scope": "all",
  "runtime_snapshot": {
    "...": "elided"
  },
  "applied_resets": [],
  "auto_reset_policy": {
    "enabled": true,
    "default_timeout_ms": 30000,
    "per_path_overrides": {},
    "policy_revision": 0
  },
  "error_count": 0,
  "warning_count": 0,
  "diagnostics": {
    "schema_version": 5,
    "diagnostics": [],
    "error_count": 0,
    "warning_count": 0
  }
}
```

`auto_reset_policy` echoes the policy the session runs under: the shipped
default here, because the request named none (§5).

### 10.2 `get-scope-metadata` <a id="get-scope-metadata"></a>
`scope_root` names a root of `resolved_output`: `all` for a session resolved at
scope `all`, and the component id for one resolved at `component:<id>`.

Request (`GetScopeMetadataRequest`):

```json
{
  "schema_version": 5,
  "runtime_snapshot": {
    "...": "elided"
  },
  "scope_root": "all"
}
```

Response (`GetScopeMetadataResult`):

```json
{
  "schema_version": 5,
  "status": "ok",
  "model_hash": "eedbc0b3567b39d729bdd8c19574f5cbad36788a404b8ca58072ae33fb401047",
  "resolve_hash": "c63104efa83a8115335f7b828cd807497e4b3af220d89afc90938cdb81bfda1e",
  "scope": "all",
  "scope_root": "all",
  "metadata": {
    "component_count": 4,
    "parameter_count": 7,
    "artifact_count": 2
  },
  "error_count": 0,
  "warning_count": 0,
  "diagnostics": {
    "schema_version": 5,
    "diagnostics": [],
    "error_count": 0,
    "warning_count": 0
  }
}
```

### 10.3 `list-parameters` <a id="list-parameters"></a>
The sorted `component.<component_id>.param.<param_key>` paths in one scope
root, whatever their lifecycle. The `lifecycle` a `get-parameter` response
reports says whether a write at runtime is allowed.

Request (`ListParametersRequest`):

```json
{
  "schema_version": 5,
  "runtime_snapshot": {
    "...": "elided"
  },
  "scope_root": "all"
}
```

Response (`ListParametersResult`):

```json
{
  "schema_version": 5,
  "status": "ok",
  "model_hash": "eedbc0b3567b39d729bdd8c19574f5cbad36788a404b8ca58072ae33fb401047",
  "resolve_hash": "c63104efa83a8115335f7b828cd807497e4b3af220d89afc90938cdb81bfda1e",
  "scope": "all",
  "scope_root": "all",
  "parameter_paths": [
    "component.encoder_interface.param.encoder_driver",
    "component.encoder_interface.param.encoder_mode",
    "component.motion_controller.param.pid_gain_trim",
    "component.motor_drive.param.control_mode",
    "component.motor_drive.param.current_limit",
    "component.motor_drive.param.motor_driver",
    "component.motor_drive.param.pwm_frequency"
  ],
  "error_count": 0,
  "warning_count": 0,
  "diagnostics": {
    "schema_version": 5,
    "diagnostics": [],
    "error_count": 0,
    "warning_count": 0
  }
}
```

### 10.4 `get-parameter` <a id="get-parameter"></a>
One parameter's value and metadata. `path` is one of the paths
`list-parameters` returns. The payload carries `facet` only for a parameter
that is a facet's declared handle.

Request (`GetParameterRequest`):

```json
{
  "schema_version": 5,
  "runtime_snapshot": {
    "...": "elided"
  },
  "path": "component.motion_controller.param.pid_gain_trim"
}
```

Response (`GetParameterResult`):

```json
{
  "schema_version": 5,
  "status": "ok",
  "model_hash": "eedbc0b3567b39d729bdd8c19574f5cbad36788a404b8ca58072ae33fb401047",
  "resolve_hash": "c63104efa83a8115335f7b828cd807497e4b3af220d89afc90938cdb81bfda1e",
  "scope": "all",
  "path": "component.motion_controller.param.pid_gain_trim",
  "parameter": {
    "path": "component.motion_controller.param.pid_gain_trim",
    "component_id": "motion_controller",
    "param_key": "pid_gain_trim",
    "type": "float",
    "value": 0.1,
    "unit": "ratio",
    "safety": "q_m",
    "lifecycle": "runtime",
    "access": "technician",
    "doc": "Runtime PID gain trim for field tuning"
  },
  "error_count": 0,
  "warning_count": 0,
  "diagnostics": {
    "schema_version": 5,
    "diagnostics": [],
    "error_count": 0,
    "warning_count": 0
  }
}
```

`get-parameter` also reads one field of a delivered catalogue entry (ADR-0057
§D7) at `component.<component_id>.requires.<slot>.<field>`. The reply is the
same payload shape plus a `requires` block naming the slot, the binding and the
entry the value came from. This example reads the model in
`examples/06-catalogue-polyrepo`, resolved at scope `component:vision_service`
with the choices its `environments.json` gives site `factory_a`:

Request (`GetParameterRequest`):

```json
{
  "schema_version": 5,
  "runtime_snapshot": {
    "...": "elided"
  },
  "path": "component.vision_service.requires.container.width_mm"
}
```

Response (`GetParameterResult`):

```json
{
  "schema_version": 5,
  "status": "ok",
  "model_hash": "d3fddf3818efdfef3ae34b92e7021137a7c4fe97bea7a7eac70fc8a29c027459",
  "resolve_hash": "e5e93b54d7fc53e9c0f7bc78a41eb86358640ee9cc1bd2f5c95bf7fe814c0e9c",
  "scope": "component:vision_service",
  "path": "component.vision_service.requires.container.width_mm",
  "parameter": {
    "path": "component.vision_service.requires.container.width_mm",
    "component_id": "vision_service",
    "param_key": "width_mm",
    "type": "integer",
    "value": 800,
    "safety": "q_m",
    "lifecycle": "construction",
    "access": "super_user",
    "requires": {
      "slot": "container",
      "binding": "line_container",
      "entry": "c1"
    }
  },
  "error_count": 0,
  "warning_count": 0,
  "diagnostics": {
    "schema_version": 5,
    "diagnostics": [],
    "error_count": 0,
    "warning_count": 0
  }
}
```

These paths are **read-only**: the value was decided at resolve time, so
`set-parameter` and `set-parameters-atomically` refuse them with
`E_RUNTIME_UNKNOWN_PATH`, the same code any path outside the writable parameter
grammar gets. They are likewise **not** listed by `list-parameters`, which lists
only `param` paths; a service that wants its requirements reads its own
`requires` block out of the snapshot.

### 10.5 `set-parameter` <a id="set-parameter"></a>
Write one parameter. The write stays dirty until `commit-configuration` commits
it or `rollback-dirty` discards it, and the auto-reset policy reverts it once
its deadline has passed
([runtime v2 contract](runtime-v2-contract.md#auto-reset-policy) §6.7).
`intent`, `actor` and `reason` are optional: `intent` is `experimental` or
`compensating` and defaults to `experimental`, and all three are recorded in
the write's dirty metadata.

Request (`SetParameterRequest`):

```json
{
  "schema_version": 5,
  "runtime_snapshot": {
    "...": "elided"
  },
  "path": "component.motion_controller.param.pid_gain_trim",
  "value": 0.42,
  "intent": "experimental",
  "actor": "field-technician",
  "reason": "field tuning"
}
```

Response (`SetParameterResult`):

```json
{
  "schema_version": 5,
  "status": "ok",
  "model_hash": "eedbc0b3567b39d729bdd8c19574f5cbad36788a404b8ca58072ae33fb401047",
  "resolve_hash": "c63104efa83a8115335f7b828cd807497e4b3af220d89afc90938cdb81bfda1e",
  "scope": "all",
  "path": "component.motion_controller.param.pid_gain_trim",
  "runtime_snapshot": {
    "...": "elided"
  },
  "applied_resets": [],
  "parameter": {
    "path": "component.motion_controller.param.pid_gain_trim",
    "component_id": "motion_controller",
    "param_key": "pid_gain_trim",
    "type": "float",
    "value": 0.42,
    "unit": "ratio",
    "safety": "q_m",
    "lifecycle": "runtime",
    "access": "technician",
    "doc": "Runtime PID gain trim for field tuning"
  },
  "error_count": 0,
  "warning_count": 0,
  "diagnostics": {
    "schema_version": 5,
    "diagnostics": [],
    "error_count": 0,
    "warning_count": 0
  }
}
```

The `runtime_snapshot` a successful write returns replaces the one the request
sent. A refused write returns none. A write that breaks a constraint the model
declares is refused with `E_SELECTION_CONFLICT` and an `unsat_core`; the
[runtime v2 contract](runtime-v2-contract.md#constraint-enforcement) §6.12
shows one.

A malformed request envelope fails closed with `E_RUNTIME_CLI_REQUEST_INVALID`
(exit `1`) and the diagnostic names the offending field — for example a request
that omits `scope_root` reports a missing required `scope_root` field. A request
carrying a field the contract does not declare is refused the same way,
including inside an individual `writes[]` entry, where the diagnostic names the
class rather than the key so a guard sent to the wrong place is reported instead
of ignored. Field *values* are never echoed (§7).
