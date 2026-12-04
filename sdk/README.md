# SDK

The SDK lets a C++ program or a ROS 2 node run the ConfigFlux runtime in its
own process, through the runtime's C ABI. Its parts come from two places, and
all of them must belong to the same release:

| Part | Where it comes from | What it holds |
|---|---|---|
| SDK tarball | the release asset `configflux-sdk-v<version>-<platform>.tar.gz`, prebuilt | the runtime C ABI as a static library (`lib/libconfigflux_runtime_c_abi.a`), the three headers that declare it, and the CMake package `configflux_runtime` with the target `configflux::runtime_c_abi` |
| `sdk/cpp` | this repository at the release tag, built by you | the C++ SDK source, `RuntimeSession`, built with CMake into `configflux::sdk_cpp` |
| `sdk/ros2` | this repository at the release tag, built by you | the ROS 2 packages `configflux_sdk_cpp` and `configflux_ros2_sdk`, built with colcon |

Pick the path that fits your program:

- To call the C ABI directly, you need only the SDK tarball. See
  [docs/runtime-c-abi.md §8](../docs/runtime-c-abi.md#8-obtaining-the-library).
- To use the C++ SDK, build `sdk/cpp` with plain CMake against the SDK tarball.
  See [sdk/cpp/README.md](cpp/README.md).
- To use the ROS 2 packages, build `sdk/ros2` with plain colcon against the SDK
  tarball. Its tests also need the binaries tarball,
  `configflux-v<version>-<platform>.tar.gz`. See
  [sdk/ros2/README.md](ros2/README.md).

## Layout

ConfigFlux SDK and wrapper code must live under `sdk/`, not `runtime/`.

Directories:

1. `sdk/cpp/`: core C++ SDK.
2. `sdk/ros2/`: ROS2 adapter/wrapper and ROS2-specific integration.

Runtime core logic remains in `runtime/` (Rust).
