# ROS2 Integration Guidelines (Bazel + Colcon)

Status: normative
Scope: ConfigFlux ROS2 wrapper under `sdk/ros2/`

## 1. Build Model

1. ROS2 packages must use `ament_cmake`.
2. ROS2 package compilation is done with `colcon`. Plain `colcon`, run in
   `sdk/ros2` against the SDK tarball of the same release (Section 7), is the
   customer path.
3. Inside this repository, Bazel remains the top-level orchestrator and runs the
   same colcon build through the wrapper `//tools:run_ros2_colcon`. The wrapper
   is internal orchestration, not a customer prerequisite.

Customer workflow, from the root of a checkout of the release tag. The full
sequence, including fetching the release, is in
[sdk/ros2/README.md](../sdk/ros2/README.md).

```bash
source /opt/ros/$ROS_DISTRO/setup.bash
cd sdk/ros2
colcon build --merge-install --cmake-args -DBUILD_TESTING=ON -DCMAKE_PREFIX_PATH="$CONFIGFLUX_SDK_PREFIX" -DCONFIGFLUX_BIN_DIR="$CONFIGFLUX_BIN_DIR"
colcon test --merge-install
colcon test-result --verbose
```

The internal wrapper `//tools:run_ros2_colcon` runs `colcon build` in a
workspace and passes the arguments after its second `--` to it. Section 5 is
its contract.

## 2. Required ROS2 Package Metadata

Each ROS2 package must include:

1. `package.xml` with `ament_cmake` build type export.
2. `CMakeLists.txt` using `find_package(ament_cmake REQUIRED)` and `ament_package()`.

Minimum `package.xml` expectations:

```xml
<buildtool_depend>ament_cmake</buildtool_depend>
<export>
  <build_type>ament_cmake</build_type>
</export>
```

## 3. Workspace Layout

1. ROS2 workspace root is `sdk/ros2/`.
2. ROS2 packages live under `sdk/ros2/src/`.
3. Keep package boundaries explicit (`configflux_ros2_sdk`, diagnostics bridge, service
   adapters, etc.).

## 4. Toolchain and Environment

1. Supported distributions: ROS2 Jazzy and Kilted.
2. Source ROS2 environment before colcon build.
3. The internal wrapper build enforces clang/clang++ for first-party C++ compilation
   where supported by package toolchains. The customer path builds with the
   compiler the ROS2 environment provides.
4. Align optional local clang bundle location through
   `CONFIGFLUX_CLANG_TOOLCHAIN_DIR` when using ConfigFlux clang wrappers.

## 5. Bazel Integration Contract

This section applies to the internal wrapper build.

1. Bazel wrapper targets/scripts must:
   - validate workspace path,
   - source ROS2 setup when present,
   - execute deterministic colcon commands.
2. Inside this repository, ROS2 build arguments are passed through the wrapper's extra
   colcon arguments instead of ad-hoc local scripts.

## 6. Runtime/API Expectations

1. ROS2 parameter API should remain standard for users.
2. Commit/sync operations are exposed via ROS2 services/actions.
3. Runtime events are bridged to ROS2 diagnostics with deterministic status semantics.

## 7. SDK Prerequisites

A colcon build of `sdk/ros2` needs these three inputs, all from one release:

1. The SDK tarball, `configflux-sdk-vX.Y.Z-<platform>.tar.gz`. Pass its unpacked
   top-level directory as `-DCMAKE_PREFIX_PATH=<dir>`. The package
   `configflux_sdk_cpp` builds `sdk/cpp` against the CMake package
   `configflux_runtime` in it, and configure refuses a tarball of another
   release. [docs/runtime-c-abi.md §8](runtime-c-abi.md#8-obtaining-the-library)
   lists what the tarball holds.
2. The binaries tarball, `configflux-vX.Y.Z-<platform>.tar.gz`, for the tests.
   Pass its unpacked top-level directory as `-DCONFIGFLUX_BIN_DIR=<dir>` together
   with `-DBUILD_TESTING=ON`. The tests then run its `compiler` and
   `interpreter` to generate a runtime-open request, and the link-proof test
   opens a live runtime session over it. Without the option, that half of the
   link-proof test is skipped. `-DCONFIGFLUX_REQUIRE_RUNTIME_FIXTURE=ON` turns
   the skip into a configure error.
3. A checkout of the release tag, with the workspace left at `sdk/ros2`. The
   packages reach `sdk/cpp`, `sdk/cpp/tests/make_open_request.sh` and
   `examples/03-motor-controller` by relative paths.

A package that depends on `configflux_ros2_sdk` or `configflux_sdk_cpp` also
needs the unpacked SDK tarball on `CMAKE_PREFIX_PATH`, because the colcon
install does not contain the `configflux_runtime` package.
