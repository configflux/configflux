# Runtime C ABI (v2.1)

Status: frozen
Date: 2026-02-15 (stabilized 2026-07-23)

## 1. Scope

This document defines the first stable C ABI surface for ConfigFlux runtime-core operations.
The ABI is implemented in Rust (`runtime/src/runtime_c_abi.rs`) with no first-party `*.c`
sources. It lives in the runtime crate so the open entrypoint can enforce the
solver-model precondition described in Section 4 (the precondition requires the solver
engine, which the compiler core does not depend on; see ADR-0003 and ADR-0030).

## 2. Version Handshake

Call `configflux_runtime_abi_handshake(expected_major, expected_minor, out_version)` before
session usage.

Compatibility rule:
1. `expected_major` must equal ABI major.
2. `expected_minor` must be `<=` ABI minor.

A v2.x runtime refuses a client that asks for major 1 with `VersionMismatch`
(Section 4.5). After a successful handshake, a v2.x client calls
`configflux_runtime_protocol_schema_version()` to learn the protocol
`schema_version` the runtime accepts (Section 4.4).

### 2.1 Exported functions

| Function | Since | Purpose |
|---|---|---|
| `configflux_runtime_abi_version()` | v1.0 | Returns the ABI version as `major`, `minor`, `patch`. |
| `configflux_runtime_abi_handshake(expected_major, expected_minor, out_version)` | v1.0 | Applies the compatibility rule above and reports the ABI version. |
| `configflux_runtime_protocol_schema_version()` | v1.4 | Returns the protocol `schema_version` every request must carry (Section 4.4). |
| `configflux_runtime_session_open(runtime_open_request_json, out_handle, out_response_json)` | v1.0 | Opens a session over a runtime-open request (Section 4). |
| `configflux_runtime_session_execute_json(handle, operation, request_json, out_response_json)` | v1.0 | Runs one operation against the session (Section 5). |
| `configflux_runtime_session_snapshot_json(handle, out_snapshot_json)` | v1.0 | Exports the session's current snapshot. |
| `configflux_runtime_session_close(handle)` | v1.0 | Destroys a session handle. |
| `configflux_runtime_string_free(value)` | v1.0 | Releases a JSON C string the ABI returned. |

## 3. Ownership Rules

1. Session handles are opaque (`ConfigFluxRuntimeSessionHandle*`).
2. Create with `configflux_runtime_session_open`.
3. Destroy with `configflux_runtime_session_close`.
4. Any returned JSON C string is heap-owned by the ABI and must be released with
   `configflux_runtime_string_free`.
5. Close a handle exactly once, and do not use it after closing it.
6. Release a returned string exactly once, and do not use it after releasing
   it. Do not change its length first: `configflux_runtime_string_free`
   recomputes the length, so a NUL written inside the string, or its
   terminating NUL overwritten, makes the release undefined behaviour.
7. A `const char*` argument is null, which the call reports as `NullPointer`,
   or NUL-terminated and valid and unchanged until the call returns.
8. An out-pointer argument is null, which the call reports as `NullPointer`,
   or valid for one write.

### 3.1 Threading

A session handle is **single-threaded**: it must not be used concurrently from
more than one thread. In particular, `configflux_runtime_session_execute_json`
must not be called concurrently or reentrantly on the same handle — each call
mutates the retained session snapshot in place, so overlapping execute calls on
one handle are undefined. Distinct handles are independent and may be used from
distinct threads without coordination.

## 4. Session Model

1. `session_open` takes a serialized `RuntimeOpenRequest` JSON payload.
2. Runtime state (`runtime_snapshot`) is retained in the opaque session.
3. `session_execute_json` takes operation code + request JSON (without `runtime_snapshot`).
4. The ABI injects the current snapshot, executes runtime-core API, updates the session
   snapshot from the result's `runtime_snapshot` whatever its status, and returns the
   response JSON without `runtime_snapshot` (Section 4.5).
5. `configflux_runtime_session_snapshot_json(handle, out_json)` exports the session's
   current `runtime_snapshot` as a heap-owned JSON C string (release with
   `configflux_runtime_string_free`). It is a read-only accessor and does not mutate
   session state.

### 4.1 Open-time solver-model precondition (since v1.1)

`session_open` enforces the same `.ccm` solver-model precondition the runtime CLI
`runtime-open` enforces (ADR-0030 D2): the snapshot's `ccm_ref` must resolve to a usable
solver model (a loadable artifact with a populated symbol table) that is bound to the
snapshot's own `model_hash`. When it does not — an empty reference, an unloadable
artifact, a symbol-less stub, or an artifact bound to a different model — the open fails
closed:
the response JSON carries `status=error` with diagnostic code
`E_RUNTIME_OPEN_SOLVER_MODEL_UNAVAILABLE`, and **no** session handle is returned
(`out_handle` stays null). The boundary status (Section 6) is still `Ok` because the call
itself was well-formed; the refusal is a runtime-domain rejection in the envelope. This
makes CLI-driven and SDK-driven (C++/ROS2) opens behave identically — there is no open
path that accepts a snapshot lacking a loadable `.ccm`.

### 4.2 Closed-facet domains on the open payload (since v1.2)

The exported symbols and their C signatures are unchanged from v1.1. Three
behaviours are new, and the minor is the only channel that advertises them:

1. `session_open` honours an optional `closed_facet_domains` key on the open
   request JSON — an object of the form `{"<facet>": ["<value>", ...]}` carrying
   the declared values of every **closed** facet, copied from the resolve
   result's field of the same name. Open facets are absent rather than flagged.
   The runtime uses it so a rejection whose explanation mentions a closed facet
   only negatively still names the constraint that was violated, instead of
   reporting the model as over-constrained. Omitting the key is valid and
   preserves v1.1 behaviour exactly; the open still succeeds and the message
   quality degrades.
2. `session_snapshot_json` output gains the same key. It is not
   omitted-when-empty (no snapshot field is), so an unpopulated table appears as
   `"closed_facet_domains":{}`. A client that parses the snapshot strictly must
   tolerate it.
3. A **supplied** table is validated against the bound solver model. If any
   `{facet}.{value}` pair is absent from that model's symbol table, the open
   fails closed exactly as the Section 4.1 precondition does: response JSON with
   `status=error` and diagnostic code `E_RUNTIME_OPEN_FACET_DOMAIN_UNKNOWN`, no
   session handle, boundary status still `Ok`. This is a new way for an open to
   fail, which is why the minor moves. The check verifies that each supplied
   facet and value exists in the bound model; it cannot verify that a facet is
   closed, because the symbol table carries no cardinality.

The handshake rule is unchanged, so `expected_minor = 0` and `expected_minor = 1`
clients keep passing against ABI 1.2.

### 4.3 Declared facet bindings (since v1.3)

The exported symbols and their C signatures are unchanged from v1.2. Two
behaviours are new, and the minor is the only channel that advertises them:

1. `session_snapshot_json` output may carry a `facet` key inside a resolved
   parameter, naming the facet that parameter is the model's declared runtime
   handle for. The key is omitted for a parameter that declares no binding, so
   every payload produced by a model without bindings is byte-identical to
   v1.2. A client that parses the snapshot strictly must tolerate the key.
2. Constraint enforcement on the write path follows those DECLARED bindings.
   A write to a parameter that declares `facet: <name>` is evaluated against
   the model's constraints for `<name>`; a write to a parameter that merely
   shares a facet's name is **not** enforced, and keeps its type, limit and
   lifecycle checks unchanged. Before v1.3 the runtime inferred the facet from
   the parameter path's last segment, so a same-named parameter was enforced
   as if it were the facet's handle.

The handshake rule is unchanged, so `expected_minor` 0, 1 and 2 clients keep
passing against ABI 1.3.

### 4.4 Protocol schema version (since v1.4)

One export is new, and every symbol and C signature from v1.3 is unchanged:

```c
uint32_t configflux_runtime_protocol_schema_version(void);
```

It returns the protocol `schema_version` the runtime accepts on every request,
read from the same constant the runtime enforces. A request that carries any
other value is refused with `E_RUNTIME_UNSUPPORTED_SCHEMA_VERSION`. The call
takes no arguments and cannot fail.

The C++ SDK compiles the version it was built for into
`configflux/sdk/protocol_version.h` as `kProtocolSchemaVersion`, and builds
its requests from that constant. `RuntimeSession::Open` calls this function
after the handshake. When the two versions differ, `Open` fails before any
session exists, returning `kVersionMismatch` with the message
`SDK built for protocol schema N, runtime speaks M`. The SDK's function table
treats the accessor as optional, so a table that does not bind it, such as one
built for an older runtime, skips the check.

The handshake rule is unchanged, so `expected_minor` 0 through 3 clients keep
passing against ABI 1.4. A client that drives the runtime CLI instead reads the
same two versions from `runtime --version`, which prints the protocol schema
version and the C ABI version after the release version.

### 4.5 Responses carry no runtime snapshot (since v2.0)

Every symbol and C signature is unchanged from v1.4. What changes is the
response: the JSON that `session_open` and `session_execute_json` return no
longer carries the `runtime_snapshot` key. Both calls still update the session
behind the handle, and `configflux_runtime_session_snapshot_json` is the one
read of it; the C++ SDK wraps it as `RuntimeSession::SnapshotJson()`. A host
that relays a response to a remote caller therefore has no snapshot to relay.
The runtime CLI is not the C ABI and still returns `runtime_snapshot`.

A dropped response field is not additive, because a v1.x client read the
snapshot from the response. The major moves and the minor restarts, so the
handshake refuses every client that asks for `expected_major = 1` with
`VersionMismatch`. The C++ SDK's `RuntimeSession::Open` asks for major 2 by
default.

### 4.6 Constraint enforcement on pulls (since v2.1)

Every symbol and C signature is unchanged from v2.0. `PullUpdates` now checks
a pull's writes against the model's declared constraints, as `SetParameter`,
`SetParametersAtomically` and `CommitConfiguration` already do, whichever
`source` the request names. A pull writes the committed configuration, so it
is checked against the committed configuration it leaves as well as the live
one, and a dirty value on a path the pull does not write cannot hide a
conflict. A pull whose result breaks a declared constraint in either is
refused: the response carries `status=error`, one `E_SELECTION_CONFLICT`
diagnostic whose `entity_path` is `constraints/<id>`, and an `unsat_core`
naming the constraint. Nothing is applied, so the response names no applied
or conflicting path, no configuration id, no `sync_status` and no
`audit_event_id`, and carries no snapshot, which leaves the session unchanged
(Section 4, item 4). The boundary status (Section 6) is still `Ok`, because
the call itself was well-formed. A pull that carries no writes changes no
value and is not checked.

v2.0 accepted such a pull, so a client that relies on the check asks the
handshake for `expected_minor = 1`. The handshake rule is unchanged, so
`expected_minor` 0 and 1 clients pass against ABI 2.1.

## 5. Operation Codes

`ConfigFluxRuntimeOperation`:
1. `GetScopeMetadata` (1)
2. `ListParameters` (2)
3. `GetParameter` (3)
4. `SetParameter` (4)
5. `SetParametersAtomically` (5)
6. `ListDirtyParameters` (6)
7. `GetDirtyMetadata` (7)
8. `RollbackDirty` (8)
9. `CommitConfiguration` (9)
10. `GetConfigurationIdentity` (10)
11. `SetAutoResetPolicy` (11)
12. `GetAutoResetPolicy` (12)
13. `CheckForUpdates` (13)
14. `PullUpdates` (14)
15. `GetSyncStatus` (15)
16. `SubscribeEvents` (16)
17. `PushAuditEvents` (17)
18. `ExportPendingSyncBundle` (18)

## 6. ABI Status Mapping

`ConfigFluxRuntimeAbiStatus` provides deterministic boundary failures:
1. `Ok`
2. `NullPointer`
3. `InvalidUtf8`
4. `InvalidJson`
5. `VersionMismatch`
6. `InvalidHandle`
7. `UnsupportedOperation`
8. `InternalError`
9. `CStringContainsNul`

Runtime domain rejections remain in the returned JSON envelope (`status=error` + diagnostics).

When `configflux_runtime_session_execute_json` returns `InvalidJson`,
`out_response_json` carries a diagnostic object whose `code` and `message` are
the ones the runtime CLI prints for the same request. Every operation refuses a
top-level request field it does not declare, and the message lists the fields
the operation declares without repeating the caller's (ADR-0066 D4):

```json
{"status":"error","code":"E_RUNTIME_CLI_REQUEST_INVALID","message":"Request for 'get-parameter' command is invalid: an unrecognized request field; expected one of: schema_version, runtime_snapshot, path"}
```

Release the string with `configflux_runtime_string_free`, like every string the
ABI returns. `configflux_runtime_session_open` still reports a malformed open
request by status alone, with no response.

## 7. SDK Placement Rule

Wrapper/SDK implementation remains outside `runtime/`:
1. `sdk/cpp`
2. `sdk/ros2`

The C ABI boundary is allowed, but first-party wrapper code remains Rust/C++ only.

## 8. Obtaining the library

Each release publishes the ABI as a static library in an SDK tarball, one per
platform, next to the binaries tarballs:

- `configflux-sdk-vX.Y.Z-x86_64-linux.tar.gz`
- `configflux-sdk-vX.Y.Z-aarch64-linux.tar.gz`

The library needs Linux with glibc 2.28 or newer, on a 64-bit target. Each
tarball carries a `.sha256` checksum and a `.sig`/`.crt` signature pair, and the
release's signed `SHA256SUMS` covers it. The [Verify](../README.md#2-verify)
section of the README shows how to check them.

The tarball unpacks into one directory, `configflux-sdk-vX.Y.Z-<platform>/`,
which is a CMake install prefix:

| Path | Content |
|---|---|
| `lib/libconfigflux_runtime_c_abi.a` | the runtime C ABI, linked statically into your program |
| `include/configflux/sdk/runtime_c_abi.h` | the ABI's types, status codes and operation codes |
| `include/configflux/sdk/runtime_linked_c_abi.h` | the exported functions of Section 2.1, declared `extern "C"` |
| `include/configflux/sdk/protocol_version.h` | `kProtocolSchemaVersion`, the protocol `schema_version` of this release |
| `lib/cmake/configflux_runtime/` | the CMake package `configflux_runtime` and its version file |
| `share/configflux_runtime/ABI_VERSION` | the C ABI version as `major.minor.patch` |
| `share/configflux_runtime/native-static-libs` | the system libraries the archive needs at link time |
| `LICENSE`, `NOTICE`, `LICENSING.md`, `README.md` | the license terms and a short usage note |

The headers are C++. They declare the ABI's types in the `configflux::sdk`
namespace, so a program that includes them compiles as C++17 or newer.

### 8.1 Linking with CMake

Put the unpacked directory on `CMAKE_PREFIX_PATH` and link the imported target:

```cmake
find_package(configflux_runtime X.Y.Z EXACT CONFIG REQUIRED)
target_link_libraries(your_program PRIVATE configflux::runtime_c_abi)
```

`X.Y.Z` is the release of the tarball. The package accepts only a request for
its own version, so pair it with the binaries and the source tree of the same
release. `configflux::runtime_c_abi` carries the include directory and the whole
link line. Its `INTERFACE_LINK_LIBRARIES` already lists the system libraries
named in `share/configflux_runtime/native-static-libs`, plus `Threads::Threads`,
so nothing else goes on the link line. The package also sets
`configflux_runtime_VERSION`, `configflux_runtime_ABI_VERSION` and
`configflux_runtime_PROTOCOL_SCHEMA_VERSION`.

Without CMake, compile with `-I <dir>/include`, then link
`<dir>/lib/libconfigflux_runtime_c_abi.a` followed by the flags in
`<dir>/share/configflux_runtime/native-static-libs` and `-pthread`.

The C++ SDK links this target for you and wraps the functions in
`RuntimeSession`. See [sdk/cpp/README.md](../sdk/cpp/README.md).

### 8.2 Version handshake at startup

A client built for ABI 2.0 asks the handshake for major 2, minor 0; the
protocol accessor is part of every 2.x runtime. It then compares the runtime's protocol version with the
one its headers were built for:

```cpp
#include <cstdint>
#include <cstdio>

#include "configflux/sdk/protocol_version.h"
#include "configflux/sdk/runtime_linked_c_abi.h"

namespace cfg = configflux::sdk;

int main() {
  cfg::RuntimeAbiVersion abi{};
  if (configflux_runtime_abi_handshake(2, 0, &abi) != cfg::RuntimeAbiStatus::kOk) {
    std::fprintf(stderr, "runtime C ABI %u.%u.%u cannot serve a 2.0 client\n",
                 abi.major, abi.minor, abi.patch);
    return 1;
  }
  const std::uint32_t protocol = configflux_runtime_protocol_schema_version();
  if (protocol != cfg::kProtocolSchemaVersion) {
    std::fprintf(stderr, "built for protocol schema %u, runtime speaks %u\n",
                 cfg::kProtocolSchemaVersion, protocol);
    return 1;
  }
  std::printf("c_abi %u.%u.%u, protocol schema_version %u\n",
              abi.major, abi.minor, abi.patch, protocol);
  return 0;
}
```

Built against one release's tarball, both checks pass and the program prints
the two versions. Every request it then sends carries `kProtocolSchemaVersion`
as its `schema_version`.
