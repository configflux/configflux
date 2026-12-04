# ROS 2 SDK

The ConfigFlux ROS 2 packages connect a ROS 2 node to the ConfigFlux runtime:
ROS parameters backed by the runtime's configuration, runtime-control services
and an action, lifecycle gating, and a diagnostics bridge. They build on the
C++ SDK's `RuntimeSession`, which links the runtime into your process through
its C ABI.

Supported distributions: ROS 2 Jazzy and Kilted, on Linux x86_64 and aarch64.

## Build and test from a release

The packages ship as source at each release tag. You build them with `colcon`
against two assets of the same release:

- The SDK tarball, `configflux-sdk-v<version>-<platform>.tar.gz`, holds the
  runtime C ABI as a static library with its headers and its CMake package.
  The build finds it through `CMAKE_PREFIX_PATH`.
- The binaries tarball, `configflux-v<version>-<platform>.tar.gz`, holds the
  `compiler` and `interpreter` the tests run to generate a runtime-open
  request. The link-proof test opens a live runtime session over that request.
  The build finds the binaries through `CONFIGFLUX_BIN_DIR`.

The checkout and both tarballs must come from the same release. If the SDK
tarball belongs to another release, configure stops with an error that names
both versions.

Run the steps in a shell on a machine with ROS 2 Jazzy or Kilted installed, or
inside the `ros:jazzy-ros-base` or `ros:kilted-ros-base` container image. Step 1
needs network access and step 2 does not.

### 1. Fetch the release

Set the release and your platform, download and unpack both tarballs, and clone
the release tag. Check the downloads before you unpack them, as the
[Verify](../../README.md#2-verify) section of the main README shows. The
release's `SHA256SUMS` covers both tarballs.

```bash
CONFIGFLUX_VERSION=X.Y.Z                 # the release to build, without the leading v
CONFIGFLUX_PLATFORM="$(uname -m)-linux"  # x86_64-linux or aarch64-linux
release="https://github.com/configflux/configflux/releases/download/v${CONFIGFLUX_VERSION}"
curl -fsSLO "${release}/configflux-v${CONFIGFLUX_VERSION}-${CONFIGFLUX_PLATFORM}.tar.gz"
curl -fsSLO "${release}/configflux-sdk-v${CONFIGFLUX_VERSION}-${CONFIGFLUX_PLATFORM}.tar.gz"
tar -xzf "configflux-v${CONFIGFLUX_VERSION}-${CONFIGFLUX_PLATFORM}.tar.gz"
tar -xzf "configflux-sdk-v${CONFIGFLUX_VERSION}-${CONFIGFLUX_PLATFORM}.tar.gz"
export CONFIGFLUX_BIN_DIR="$PWD/configflux-v${CONFIGFLUX_VERSION}-${CONFIGFLUX_PLATFORM}"
export CONFIGFLUX_SDK_PREFIX="$PWD/configflux-sdk-v${CONFIGFLUX_VERSION}-${CONFIGFLUX_PLATFORM}"
git clone --depth 1 --branch "v${CONFIGFLUX_VERSION}" https://github.com/configflux/configflux.git
cd configflux
```

The two variables hold absolute paths to the unpacked top-level directories,
because the build reads them from inside `sdk/ros2`. The `ros:*-ros-base`
images set `ROS_DISTRO`. On a native install it stays unset until a ROS setup
script is sourced, so set it to `jazzy` or `kilted` before step 2.

### 2. Build and test

Run this from the root of the checkout:

<!-- customer-seat: begin -->
```bash
source /opt/ros/$ROS_DISTRO/setup.bash
cd sdk/ros2
colcon build --merge-install --cmake-args -DBUILD_TESTING=ON -DCMAKE_PREFIX_PATH="$CONFIGFLUX_SDK_PREFIX" -DCONFIGFLUX_BIN_DIR="$CONFIGFLUX_BIN_DIR"
colcon test --merge-install
colcon test-result --verbose
```
<!-- customer-seat: end -->

The build produces two packages. `configflux_sdk_cpp` is the C++ SDK compiled
from `sdk/cpp`, and `configflux_ros2_sdk` holds the adapters. The last command
prints a summary with `0 errors, 0 failures` when every test passed, and exits
non-zero otherwise.

The link-proof test, `configflux_ros2_link_proof_test`, links every adapter
library, the SDK and the runtime library into one executable. It then opens a
live runtime session and logs each request an adapter sends, with the status
the runtime answered, as a line containing
`LINK_PROOF_RESPONSE <adapter> <runtime command> status ok`. `colcon test`
writes those lines to `log/latest_test/configflux_ros2_sdk/stdout_stderr.log`.
Without
`-DCONFIGFLUX_BIN_DIR`, that live half of the test is skipped. Add
`-DCONFIGFLUX_REQUIRE_RUNTIME_FIXTURE=ON` to make configure fail instead.

`-DBUILD_TESTING=ON` also installs the link-proof executable as
`install/lib/configflux_ros2_sdk/configflux_ros2_link_proof_test`. It is a test
program, not part of the SDK. For an install you deploy, build with
`-DBUILD_TESTING=OFF`. Run it with `--serve <runtime-open request>` to host the
runtime-control services over a live runtime session and call them with
`ros2 service call`. `--help` prints the usage.

Keep the workspace at `sdk/ros2` inside the full checkout. The packages reach
`sdk/cpp`, `sdk/cpp/tests/make_open_request.sh` and
`examples/03-motor-controller` by relative paths.

## Use the packages from your own package

Declare the dependency in your package's `package.xml`:

```xml
<depend>configflux_ros2_sdk</depend>
```

Link the adapters you use in its `CMakeLists.txt`:

```cmake
find_package(configflux_ros2_sdk REQUIRED)
add_executable(my_node src/my_node.cc)
target_link_libraries(my_node PRIVATE
  configflux_ros2_sdk::configflux_ros2_runtime_parameter_node_adapter)
```

The exported targets are namespaced `configflux_ros2_sdk::`. They are
`configflux_ros2_runtime_parameter_path`,
`configflux_ros2_runtime_parameter_adapter`,
`configflux_ros2_runtime_parameter_node_adapter`,
`configflux_ros2_runtime_control_adapter`,
`configflux_ros2_runtime_control_node_adapter`,
`configflux_ros2_runtime_lifecycle_mode` and
`configflux_ros2_runtime_diagnostics_bridge`. Each one except
`configflux_ros2_runtime_parameter_path` links the SDK,
`configflux::sdk_cpp`, and the runtime library, `configflux::runtime_c_abi`.

Build your package in its own workspace on top of this one. The runtime
library's CMake package lives only in the SDK tarball, so keep the unpacked
tarball of the same release on `CMAKE_PREFIX_PATH`. From `sdk/ros2`, after
step 2:

```bash
source install/setup.bash
cd ~/my_ws   # your workspace, with your package under src/
colcon build --merge-install --cmake-args -DCMAKE_PREFIX_PATH="$CONFIGFLUX_SDK_PREFIX"
```

## Which requests carry the compare-and-swap guard

`RuntimeControlNodeAdapter::StartServers` registers its services under
`configflux/runtime_control/` by default: `commit_configuration`,
`set_parameters_atomically`, `rollback_dirty`, `get_sync_status` and
`export_pending_sync_bundle`, plus the action `pull_updates`.

Two of the services carry a compare-and-swap guard, and each guard has a
presence flag:

| Service | Guard | Presence flag | The runtime refuses the request unless the guard equals |
|---|---|---|---|
| `commit_configuration` | `expected_base_configuration_id` | `has_expected_base_configuration_id` | the session's committed configuration identity |
| `set_parameters_atomically` | `expected_working_configuration_id` | `has_expected_working_configuration_id` | the session's working configuration identity |

The flag, not the id, says whether a request carries a guard:

- With the flag set, the adapter forwards the id exactly as sent. The runtime
  refuses an empty or malformed id instead of treating it as no guard.
- With the flag unset and the id empty, the request runs without a guard.
- With the flag unset and the id non-empty, the adapter refuses the request
  and does not call the runtime. The result has `successful` false and a
  `reason` that names both fields.

A write in a `set_parameters_atomically` request is a ROS parameter name and a
value. The `before_leaf_hash` and `after_leaf_hash` fields of its
`PullUpdateWrite` belong to `pull_updates`, and the adapter refuses a write
that sets either one.

The parameter-callback path carries no guard. A ROS parameter write that
`RuntimeParameterNodeAdapter` handles reaches the runtime as an atomic set,
`set-parameters-atomically`, with no expected configuration id, because an
rclcpp parameter request has no field to carry one. Send a write that needs
the guard through the `set_parameters_atomically` service instead.

No request carries the runtime snapshot, and no reply returns it. The session
keeps the snapshot and supplies it to every call. An application that needs
it reads `RuntimeSession::SnapshotJson()` in its own process.

### Access control

The SDK does not check who calls. Any participant that can reach the node can
call every runtime-control service (`commit_configuration`,
`set_parameters_atomically`, `rollback_dirty`, `get_sync_status` and
`export_pending_sync_bundle`) and the `pull_updates` action, and so can:

- change the runtime's configuration, through `commit_configuration`,
  `set_parameters_atomically`, `rollback_dirty` and `pull_updates`;
- make the sync status report a successful sync, through `pull_updates`
  (see below);
- read the sync status, through `get_sync_status`, and the pending audit
  events, through `export_pending_sync_bundle`, the only reply that carries
  them;
- record any `actor` name: the runtime writes the `actor` a request carries
  into the audit trail.

What a call can do once it is made does not depend on access control:

- No reply carries the runtime snapshot. A result's `response_json` is the
  operation's own result, and a commit lists the before and after values of
  the paths it moved. An application that needs more reads
  `RuntimeSession::SnapshotJson()` in its own process.
- No call can mark audit events as uploaded or record a write as coming from
  the backend. There is no update-check or upload-acknowledgement service,
  and a `pull_updates` goal is a direct push. The transport owner that uploads
  the audit events acknowledges them in its own process, through
  `RuntimeSession::PushAuditEvents`.
- A `pull_updates` goal cannot be canceled. The runtime call cannot be
  interrupted, so the node refuses the cancel request and the goal reports
  the runtime's result. `RuntimeControlNodeAdapter::StopServers`, and the
  adapter's destructor, wait for every goal already running to report its
  result; a goal that arrives once `StopServers` has started is aborted
  without calling the runtime.
- Every write, a `pull_updates` goal included, is checked against the
  model's declared constraints, and a refused write changes nothing. A pull
  is checked against the configuration it commits as well as the live one.
  A refused goal aborts, and its result carries the runtime's refusal.
- `rollback_dirty` writes no new value and is not checked. With no parameter
  names it returns to the committed configuration, which every commit and
  every pull is checked to keep valid. A call that names only some dirty
  parameters, or an auto-reset that reverts only some writes, can leave a
  live configuration that breaks a constraint. That configuration cannot be
  committed, and rolling back the remaining dirty parameters restores the
  committed one.

A `pull_updates` goal does change the sync status, as every pull does, with or
without writes. The sync state becomes idle, even after the transport owner
found the backend offline, and the goal's time becomes the last successful
sync. The pending-update summary and the offline warning are cleared, and a
goal without writes adds nothing to the audit trail. Only access control
protects the sync status: grant `pull_updates` only to the enclaves you trust.

A node that uses `RuntimeParameterNodeAdapter` also serves the runtime's
parameters through the standard ROS parameter services under its name, such as
`<node>/get_parameters` and `<node>/set_parameters`. Any caller can read them,
and once the node calls `RegisterSetParametersCallback`, a write through those
services reaches the runtime. Before that call, and after
`ClearSetParametersCallback`, the node refuses such a write with a reason and
keeps the parameter's value. `RuntimeLifecycleMode` registers the callback on
configure and clears it on cleanup and shutdown. The compare-and-swap guard
above is concurrency control, not authorization.

By default, rclcpp also publishes the name and value of every parameter the
node declares or changes on the shared `/parameter_events` topic, so any
participant that subscribes to it can read the runtime's parameter values. To
stop that, construct the node with
`rclcpp::NodeOptions().start_parameter_event_publisher(false)`; the adapters do
not use parameter events.

Only SROS2 (DDS Security) with the `Enforce` strategy restricts which callers
the node accepts. Set `ROS_SECURITY_ENABLE=true` and
`ROS_SECURITY_STRATEGY=Enforce`, and grant the runtime-control services, the
action and the node's parameter services only to the enclaves you trust. While
the node publishes parameter events, grant subscription to `/parameter_events`
only to those enclaves as well. On Jazzy, every rclcpp node subscribes to that
topic and fails to start without the grant, so turn the node's parameter events
off there instead.

The permissions that `ros2 security create_enclave` writes allow every topic,
service and action, so under `Enforce` an enclave keeps that access until you
replace its permissions with ones that grant only what it needs. The
ROS 2 [access-control tutorial](https://docs.ros.org/en/jazzy/Tutorials/Advanced/Security/Access-Controls.html)
shows how to write those permissions. Without `Enforce`, a node whose security
files are missing starts without security. Even with SROS2, the `actor` an
audit event records is the name the request carries, not the caller's enclave.

A private `ROS_DOMAIN_ID` and `ROS_AUTOMATIC_DISCOVERY_RANGE=LOCALHOST` reduce
exposure, but they do not restrict callers. A domain ID is not a secret, and
any participant that sets it joins the domain. `LOCALHOST` limits discovery,
not connections: a remote host that lists this host in `ROS_STATIC_PEERS` still
reaches the node. `ROS_LOCALHOST_ONLY` is deprecated on Jazzy, where it maps to
`LOCALHOST`, and has no effect on Kilted. Without SROS2, limit who can reach the
node with a host firewall or an isolated network; every process on a host that
can reach it can still call it.

The `ROS_SECURITY_*` and discovery-range variables configure a DDS middleware.
`rmw_zenoh_cpp` takes its access control from its Zenoh configuration instead,
which its `zenoh_security_tools` package generates from an SROS2 policy.

Never run a link-proof `--serve` binary, which a `-DBUILD_TESTING=ON` build
installs (see above), on a production domain.

## Develop in this repository

Inside this repository, Bazel orchestrates the same colcon build through the
internal wrapper `//tools:run_ros2_colcon`, which compiles with clang and passes
the arguments after its second `--` to `colcon build`. It is internal
orchestration, not a customer prerequisite, and it only builds. The adapter
logic also has Bazel unit tests:

```bash
bazel test //sdk/ros2:runtime_parameter_path_test
bazel test //sdk/ros2:runtime_parameter_adapter_test
bazel test //sdk/ros2:runtime_control_adapter_test
bazel test //sdk/ros2:runtime_diagnostics_bridge_test
```

Build policy:

1. ROS 2 packages use `ament_cmake` and build with plain `colcon`, as above.
2. Inside this repository, Bazel runs that colcon build through
   `//tools:run_ros2_colcon`.
3. SDK implementation remains outside `runtime/`.

See [docs/ros2-bazel-colcon-guidelines.md](../../docs/ros2-bazel-colcon-guidelines.md).

Packages:

- `src/configflux_sdk_cpp`: the ament package that builds the C++ SDK from
  `sdk/cpp` for this workspace
  - `CMakeLists.txt`
  - `package.xml`
- `src/configflux_ros2_sdk`: the adapters
  - `action/PullUpdates.action`
  - `msg/PullUpdateWrite.msg`
  - `msg/RuntimeControlResult.msg`
  - `srv/CommitConfiguration.srv`
  - `srv/ExportPendingSyncBundle.srv`
  - `srv/GetSyncStatus.srv`
  - `srv/RollbackDirty.srv`
  - `srv/SetParametersAtomically.srv`
  - `include/configflux/ros2/runtime_parameter_path.h`
  - `include/configflux/ros2/runtime_parameter_adapter.h`
  - `include/configflux/ros2/runtime_parameter_node_adapter.h`
  - `include/configflux/ros2/runtime_control_adapter.h`
  - `include/configflux/ros2/runtime_control_node_adapter.h`
  - `include/configflux/ros2/runtime_lifecycle_mode.h`
  - `include/configflux/ros2/runtime_diagnostics_bridge.h`
  - `src/runtime_parameter_adapter.cc`
  - `src/runtime_parameter_node_adapter.cc`
  - `src/runtime_control_adapter.cc`
  - `src/runtime_control_node_adapter.cc`
  - `src/runtime_lifecycle_mode.cc`
  - `src/runtime_diagnostics_bridge.cc`
  - `src/runtime_parameter_path.cc`
  - `test/configflux_ros2_link_proof_test.cc`
  - `test/runtime_parameter_node_adapter_test.cc`
  - `test/runtime_control_node_adapter_test.cc`
  - `test/runtime_lifecycle_mode_test.cc`
  - `CMakeLists.txt`
  - `package.xml`
