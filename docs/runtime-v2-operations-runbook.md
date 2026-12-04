# Runtime v2 Operations Runbook (Operator + SDK)

Status: guide  
Date: 2026-02-18  

## 1. Purpose

This runbook defines day-2 operating procedures for Runtime v2:

1. commissioning with direct push (offline-capable),
2. backend sync mode operation,
3. telemetry/audit sink handling,
4. deterministic failure triage,
5. C++ and ROS2 SDK integration checkpoints.

Use this document together with:

1. [`docs/runtime-v2-contract.md`](runtime-v2-contract.md)
2. [`docs/runtime-v2-sync-transport.md`](runtime-v2-sync-transport.md)
3. [`docs/runtime-v2-security-envelope.md`](runtime-v2-security-envelope.md)

## 2. Operating Modes

Runtime v2 supports two primary apply paths:

1. Direct push commissioning (`source = direct_push`, `backend_connected = false`)
2. Backend sync apply (`source = backend`, `backend_connected = true`)

Both paths must preserve:

1. deterministic diagnostics and exit behavior,
2. hash-lineage continuity (`model_hash`, `resolve_hash`, configuration IDs),
3. audit event generation and replayability.

## 3. Direct-Push Commissioning (Offline-Capable)

### 3.1 Preconditions

1. Runtime snapshot opened successfully with `runtime-open`.
2. Technician payload already converted to path/value writes.
3. Delta preconditions available (`base_configuration_id`, `before_leaf_hash` for changed paths).

### 3.2 Commissioning Apply

Run:

```bash
bazel run //runtime:runtime -- pull-updates --request-file /tmp/direct_push.request.json --response-file /tmp/direct_push.response.json
```

`/tmp/direct_push.request.json` must include:

1. `schema_version` (use the current product schema expected by the runtime binary),
2. `runtime_snapshot`,
3. `actor` and optional `reason`,
4. `backend_connected = false`,
5. `source = "direct_push"`,
6. `writes[]` with `path`, `value`, `before_leaf_hash`, `after_leaf_hash`,
7. `base_configuration_id`,
8. `target_configuration_id`,
9. `full_snapshot` (`false` for normal delta-first commissioning).

Expected response checks:

1. `status = ok`,
2. `applied_paths[]` contains all changed canonical paths,
3. `audit_event_id` is present.

### 3.3 Reconciliation Export

When backend is unavailable, export pending sync/audit material:

```bash
bazel run //runtime:runtime -- export-pending-sync-bundle --request-file /tmp/export_pending.request.json --response-file /tmp/export_pending.response.json
```

Expected response checks:

1. `bundle.bundle_id` is present,
2. `bundle.pending_audit_count >= 1` after direct push,
3. `bundle.pending_audit_events[]` contains direct-push lineage events.

Reference verification coverage:

1. `REQ-RUN-030` (`//runtime:runtime_v2_direct_push_gate_test`)
2. `REQ-RUN-036` (`//runtime:runtime_v2_audit_replay_gate_test`)

## 4. Backend Sync Mode

No concrete MQTT client is part of the current distribution;
[`docs/runtime-v2-sync-transport.md`](runtime-v2-sync-transport.md) says what
ships.

### 4.1 Normal Cycle

1. Check for updates:
   - `check-for-updates`
2. Pull/apply updates:
   - `pull-updates` with `source = backend`, `backend_connected = true`
3. Verify sync state:
   - `get-sync-status`
4. Upload audit queue:
   - `push-audit-events` (online mode drains pending queue)

### 4.2 Conflict and Delta Preconditions

Runtime enforces:

1. `base_configuration_id` precondition checks,
2. per-path `before_leaf_hash` checks,
3. upstream-authoritative apply for changed keys,
4. unchanged-path preservation outside `changed_paths`.

Reference verification coverage:

1. `REQ-RUN-029` (`//runtime:runtime_v2_sync_delta_gate_test`)
2. `REQ-RUN-026` (`//runtime:runtime_cli_test`, sync command surface)

## 5. Telemetry and Audit Sink Operations

Telemetry and audit share the same offline-first operational posture:

1. online: push/flush via transport,
2. offline: pending audit events stay in the caller-held `runtime_snapshot`,
   and they survive a restart only if the caller stores that snapshot,
3. reconnect: `push-audit-events` uploads the deferred events in sequence order.

Operational checks:

1. `push-audit-events` with `backend_connected = false`:
   - expect `pushed_count = 0`
   - expect `pending_count > 0` if events exist
2. `push-audit-events` with `backend_connected = true`:
   - expect monotonic `last_uploaded_sequence`
   - expect eventual `pending_count = 0` after drains
3. `export-pending-sync-bundle`:
   - verify pending state can be handed to reconciliation tooling

Reference verification coverage:

1. `REQ-RUN-027` (`//runtime:runtime_cli_test`)
2. `REQ-RUN-036` (`//runtime:runtime_v2_audit_replay_gate_test`)

## 6. Failure Triage Runbook

### 6.1 First Response

1. Capture request and response JSON payloads.
2. Record Bazel invocation ID and command used.
3. Preserve runtime snapshot if reproducibility requires replay.

### 6.2 Diagnostic Family Routing

1. `E_RUNTIME_CLI_*`: input/transport/I/O misuse (`request-file`, malformed JSON, size bounds).
2. `E_RUNTIME_SYNC_*`: backend connectivity, delta preconditions, or conflict handling.
3. `E_RUNTIME_SECURITY_*`: authn/authz/TLS/security envelope failures (fail closed).
4. A refusal of a stored `runtime_snapshot`, on a command or on a re-open.
   The runtime keeps no files of its own; the snapshot durability guide
   ([`docs/runtime-v2-persistence.md`](runtime-v2-persistence.md) §6 and §7) lists what it refuses, what it
   cannot detect and how to re-open.
   - `E_RUNTIME_HASH_MISMATCH` on a re-open: when the stored snapshot is
     unmodified, the re-open body most likely lacks the resolve result's
     `defaulted_choices` and `implied_choices`, which the snapshot does not
     carry. Add them as top-level members of the body. When the body already
     carries the maps the resolve result has, the snapshot's resolved output,
     selection or `resolve_hash`, or one of the maps, was edited.
   - `E_RUNTIME_OPEN_SOLVER_MODEL_UNAVAILABLE` on a re-open: the compiled model
     directory the snapshot's `ccm_ref` names was moved or is missing.
   - `E_RUNTIME_UNSUPPORTED_SCHEMA_VERSION` or `E_RUNTIME_OPEN_INVALID`: the
     snapshot was written for another protocol version, or damaged or edited
     in storage.
5. `E_RUNTIME_EVENT_INVALID` or `E_RUNTIME_AUDIT_INVALID`: malformed event/audit state.

### 6.3 Required Escalation Process

1. Open an issue for unresolved defects.
2. Attach:
   - minimal reproducer payloads,
   - invocation IDs,
   - observed diagnostics.

## 7. SDK Integration Guidance

### 7.1 C++ SDK (runtime C ABI wrapper)

1. Follow ABI handshake + session ownership rules in [docs/runtime-c-abi.md](runtime-c-abi.md).
   The library comes from the release's SDK tarball
   ([docs/runtime-c-abi.md §8](runtime-c-abi.md#8-obtaining-the-library)).
2. Use `RuntimeSession` (`sdk/cpp/include/configflux/sdk/runtime_session.h`) as the default integration boundary.
3. Build and test the SDK with plain CMake, from a checkout of the release tag
   with the SDK tarball of the same release unpacked at `$CONFIGFLUX_SDK_PREFIX`
   ([sdk/cpp/README.md](../sdk/cpp/README.md) has the full sequence):

```bash
cmake -S sdk/cpp -B build -DCMAKE_PREFIX_PATH="$CONFIGFLUX_SDK_PREFIX" -DBUILD_TESTING=ON && cmake --build build && ctest --test-dir build
```

4. Inside this repository, validate with Bazel:
   - `bazel test //sdk/cpp:runtime_sdk_core_test`
   - `bazel test //sdk/cpp:runtime_sdk_core_linked_abi_test`

Relevant requirements:

1. `REQ-SDK-CPP-001` .. `REQ-SDK-CPP-004`
2. `REQ-REL-004`

### 7.2 ROS2 SDK (ament_cmake + colcon)

1. Keep implementation under `sdk/ros2` and outside `runtime/`.
2. Build and test the packages with plain colcon on ROS2 Jazzy or Kilted, from
   the root of a checkout of the release tag. `$CONFIGFLUX_SDK_PREFIX` and
   `$CONFIGFLUX_BIN_DIR` are the unpacked SDK and binaries tarballs of the same
   release ([sdk/ros2/README.md](../sdk/ros2/README.md) has the full sequence):

```bash
source /opt/ros/$ROS_DISTRO/setup.bash
cd sdk/ros2
colcon build --merge-install --cmake-args -DBUILD_TESTING=ON -DCMAKE_PREFIX_PATH="$CONFIGFLUX_SDK_PREFIX" -DCONFIGFLUX_BIN_DIR="$CONFIGFLUX_BIN_DIR"
colcon test --merge-install
colcon test-result --verbose
```

3. Inside this repository, validate adapter behavior with:
   - `bazel test //sdk/ros2:runtime_parameter_adapter_test`
   - `bazel test //sdk/ros2:runtime_control_adapter_test`
   - `bazel test //sdk/ros2:runtime_diagnostics_bridge_test`
4. Inside this repository, Bazel orchestrates the same package-level colcon
   build through the internal wrapper `//tools:run_ros2_colcon`, which passes
   the arguments after its second `--` to `colcon build`.

Relevant requirements:

1. `REQ-SDK-ROS2-001` .. `REQ-SDK-ROS2-004`
2. `REQ-REL-005` .. `REQ-REL-008`

## 8. References

1. [`docs/runtime-v2-contract.md`](runtime-v2-contract.md)
2. [`docs/runtime-v2-state-machine.md`](runtime-v2-state-machine.md)
3. [`docs/runtime-v2-persistence.md`](runtime-v2-persistence.md) (snapshot durability guide)
4. [`docs/runtime-v2-sync-transport.md`](runtime-v2-sync-transport.md)
5. [`docs/runtime-v2-security-envelope.md`](runtime-v2-security-envelope.md)
6. [`docs/runtime-c-abi.md`](runtime-c-abi.md)
7. `sdk/cpp/README.md`
8. `sdk/ros2/README.md`
