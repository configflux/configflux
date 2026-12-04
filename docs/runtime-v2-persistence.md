# Snapshot durability guide for integrators

Status: guide
Date: 2026-09-25
Depends on: [docs/runtime-cli-contract.md](runtime-cli-contract.md), [docs/runtime-v2-contract.md](runtime-v2-contract.md)

## 1. Scope

The runtime persists nothing ([runtime CLI contract](runtime-cli-contract.md)
§3a). Session state lives in the `runtime_snapshot` object that responses
carry, and it outlives the process only if the caller stores it. This guide
covers storing that snapshot, and the two resolve maps a re-open also needs,
so that a committed configuration survives a crash or a restart.

This is a guide. Where it disagrees with the runtime CLI contract or the
[runtime v2 contract](runtime-v2-contract.md), those documents win.

## 2. What to Store

Store the whole `runtime_snapshot` object from the last response that carried
one. `runtime-open` returns one, and so does every command that can change
session state on success (CLI contract §3a lists them, and the one refusal that
also returns a snapshot). Whenever a response carries a `runtime_snapshot`, that
snapshot replaces the stored one. A response without one leaves the stored
snapshot as it is.

Store the object itself, not the response file that carried it: a response is
an envelope around the snapshot, not a snapshot.
[Interface contracts](interface-contracts.md) §5.6 lists the snapshot's
members. Store the object whole and pass it back unchanged.

Next to the snapshot, store the `defaulted_choices` and `implied_choices` maps
from the resolve result the session was opened from. The snapshot does not
carry them, and a re-open needs them (section 7). A resolve result carries
`defaulted_choices` when the resolve auto-bound a facet default, and
`implied_choices` when it recorded an implied choice. A resolve result with
neither map needs nothing extra. The two maps stay the same for the whole
session, so store them once.

The snapshot's `ccm_ref` names the compiled model directory the session was
opened with. Keep that directory at the same path and unmodified. A re-open
whose `ccm_ref` no longer resolves to a usable compiled model fails with
`E_RUNTIME_OPEN_SOLVER_MODEL_UNAVAILABLE`.

## 3. Write-Ahead Ordering

For every command that returns a snapshot:

1. Run the command with the stored snapshot as its `runtime_snapshot`.
2. Store the returned snapshot durably, as sections 4 and 5 describe.
3. Only then act on the change: apply it to the system the parameters control,
   or acknowledge it to whoever asked for it.

A crash between the response and the durable write loses that change, and a
new process continues from the previous stored snapshot. Because the change was
neither acted on nor acknowledged, nothing outside the integration depends on
it.

Run commands against one stored snapshot one at a time. Two commands started
from the same snapshot fork it: each returns a successor that lacks the other's
change, and both successors reuse the same next event, audit and commit ids.

## 4. Atomic Replace

Replace the stored snapshot so that a reader sees either the old file or the
new one, never a partial write:

1. Write the new snapshot to a temporary file in the same directory as the
   stored file.
2. fsync the temporary file.
3. Rename the temporary file over the stored file.
4. fsync the directory, so that the rename itself is durable.

Never point `--response-file` at the stored snapshot. The runtime truncates and
rewrites that path in place, with no temporary file, rename or fsync. A command
refused with exit status `2` overwrites it too, leaving an error response where
the snapshot was. Read the response from stdout or from a separate response
file, and store the snapshot it carries as above.

## 5. fsync Boundaries

A change is durable only after the file fsync, the rename and the directory
fsync have all completed. Before that, a crash or power loss can leave the
previous snapshot in place.

Batching the writes, for example storing only every tenth snapshot or skipping
the fsyncs, trades durability for throughput: a crash loses every change since
the last durable write. Keep the write-ahead rule inside a batch, and act on a
change only after the write that holds it is durable. The runtime has no
durability setting, so this trade is the integrator's to make.

## 6. Corruption and Tampering

The runtime refuses a snapshot that is damaged in form, whether it arrives as a
command's `runtime_snapshot` or as a re-open body:

| What is wrong | Exit status | Code |
|---|---|---|
| Malformed or truncated JSON, a missing required member, or a member of the wrong JSON type | `1` | `E_RUNTIME_CLI_REQUEST_INVALID` |
| A `schema_version` other than the one this runtime speaks | `2` | `E_RUNTIME_UNSUPPORTED_SCHEMA_VERSION` |
| A malformed value, such as a `model_hash` that is not a 64-character lowercase hex digest, or a `persistence_format_version` of `0` | `2` | `E_RUNTIME_OPEN_INVALID` |
| An overlay entry naming a scope or parameter path the resolved output does not have, or holding a value of the wrong type | `2` | `E_RUNTIME_UNKNOWN_SCOPE`, `E_RUNTIME_UNKNOWN_PATH` or `E_RUNTIME_TYPE_MISMATCH` |
| An overlay value outside the limits its parameter declares | `2` | `E_RUNTIME_LIMIT_VIOLATION` |
| An artifact-typed overlay entry naming an artifact that is not in the snapshot's `resolved_artifacts` | `2` | `E_RUNTIME_ARTIFACT_UNKNOWN` |

`explain-rejection` is the exception. It refuses only the damage in the first
row and answers from the snapshot as given.

Two more values are refused by some commands and reset by the others. Six
commands refuse an `event_bus` whose `buffer_capacity` is `0` with
`E_RUNTIME_EVENT_INVALID`, and an `audit_next_sequence` of `0` with
`E_RUNTIME_AUDIT_INVALID` (exit status `2`): `get-scope-metadata`,
`list-parameters`, `get-parameter`, `get-configuration-identity`,
`get-auto-reset-policy` and `get-sync-status`. Every other command except
`explain-rejection`, and a re-open, accepts both values and resets them:
`buffer_capacity` to its default of 512, and `audit_next_sequence` to one past
the last audit record, or to 1 when there is none. A snapshot such a command
returns carries the reset values.

A re-open also checks what the snapshot claims:

1. the `resolve_hash` against the resolved output and the selection it was
   resolved from: the snapshot's `context_tags` and `choices`, and the
   resolve result's `defaulted_choices` and `implied_choices`, which the
   re-open body adds (section 7). An edited resolved value, selection, map or
   hash is refused with `E_RUNTIME_HASH_MISMATCH`. So is an unmodified
   snapshot re-opened without a map its resolve result carries;
2. the compiled model `ccm_ref` names, refused with
   `E_RUNTIME_OPEN_SOLVER_MODEL_UNAVAILABLE`.

Other commands do not repeat these two checks.

The runtime accepts any other edit that leaves the snapshot well formed. A
changed overlay value of the right type and within its parameter's limits, or
an edited audit record, goes through, and reads return the edited value. A
state member that is missing altogether is treated as empty: a snapshot that
lost its `committed_overlay` is accepted, and reads return the resolved values.
The runtime therefore cannot tell you that a stored snapshot was damaged or
altered in a way that stays well formed. Protect the stored file yourself:

1. Keep a checksum, such as a SHA-256 digest, stored beside the file, and
   verify it before every use. A plain checksum catches accidental damage.
   Against deliberate edits, keep the file where only the integration can write
   it, or use a keyed MAC.
2. Keep the previous generation of the file, and fall back to it when the
   current one fails its check. Falling back loses the changes stored after
   that generation.
3. As a last resort, open a new session from the resolve output with no state.
   This loses every committed change.

## 7. Recovery

To resume after a crash or a restart, read the stored snapshot and verify its
checksum. Then either pass it as the `runtime_snapshot` of the next command, or
re-open: send it, unchanged, as the `runtime-open` request body, with the
stored `defaulted_choices` and `implied_choices` maps (section 2) added as
top-level members. A resolve result with neither map needs nothing extra. A
re-open that leaves out a map the resolve result carries is refused with
`E_RUNTIME_HASH_MISMATCH` (exit status `2`), even when the snapshot is
unmodified.

A re-open keeps the committed and dirty values, the configuration identity,
the auto-reset policy and deadlines, and the event, audit and commit id
sequences. It also applies any auto-reset whose deadline passed while no
process ran: the reverted write is listed in the response's `applied_resets`
with cause `timeout`, and its dirty value is gone. A read command handed the
same snapshot applies no reset. Runtime v2 contract §6.7 says which commands
apply one.

A re-open can instead start from the original open request and add only some
of the stored members:

1. `committed_overlay` restores the committed values and the configuration
   identity.
2. `dirty_overlay` restores the uncommitted writes as dirty. Each one gets a
   new auto-reset deadline counted from the re-open, under the
   `auto_reset_policy` the request carries, or under the shipped default when
   it carries none. A write whose deadline had already passed comes back dirty
   with a new deadline instead of being reset.

A re-open that leaves out the other state members restarts the event, audit
and commit id sequences, so ids the earlier session issued can repeat.

## 8. Upgrades

A stored snapshot is tied to its `schema_version`. A runtime that speaks a
different protocol version refuses it with
`E_RUNTIME_UNSUPPORTED_SCHEMA_VERSION` (exit status `2`), in a command and in a
re-open alike. The runtime has no migration for stored snapshots.
`configflux-runtime --version` prints the protocol `schema_version` a runtime
speaks, so check it before you replace the binary.

`runtime-open` also refuses a snapshot member it does not declare, with
`E_RUNTIME_CLI_REQUEST_INVALID` (exit status `1`), although other commands
accept one. A snapshot written by a newer runtime release can therefore fail to
re-open on an older one even when the `schema_version` matches.

## 9. C ABI

A [C ABI](runtime-c-abi.md) session keeps its snapshot in the calling
process's memory and persists nothing.
`configflux_runtime_session_snapshot_json` exports the current snapshot as a
JSON string. Export and store it by the rules above after every call that
changes the session, and keep the two resolve maps section 2 describes next to
it.

A new process restores the session by passing the stored string to
`configflux_runtime_session_open`, with the stored `defaulted_choices` and
`implied_choices` maps added as top-level members, as for a re-open through
the CLI (section 7). Without a map the resolve result carries, the open
reports `E_RUNTIME_HASH_MISMATCH` in its response and returns no session
handle. There is no separate restore call. Snapshots move between the C ABI
and the CLI in both directions, with the same two maps added.
`configflux_runtime_session_open` refuses a snapshot member it does not declare
with `InvalidJson` and returns no response.

## 10. Snapshot Size

A snapshot grows with the session's history:

1. `event_bus` holds at most `buffer_capacity` events, 512 by default. A new
   event beyond that drops the oldest one and counts it in `dropped_events`.
2. `audit_events` keeps every audit record, including one for each write,
   rollback and commit. `push-audit-events` advances `audit_uploaded_sequence`
   but removes nothing.
3. Every CLI request is bounded to 8 MiB (CLI contract §3). A snapshot that
   outgrows the bound makes every command that carries it fail with
   `E_RUNTIME_CLI_REQUEST_TOO_LARGE` (exit status `1`).

Watch the stored file's size. After the audit log has been pushed, a re-open
from the original open request with the stored overlays (section 7) starts a
new history, with the id restart that section describes.
