# C++ SDK

The ConfigFlux C++ SDK wraps the runtime C ABI in `RuntimeSession`, a
thread-safe RAII session object. It ships as source at each release tag. You
compile it with CMake against the runtime C ABI library in the SDK tarball of
the same release, `configflux-sdk-v<version>-<platform>.tar.gz`, whose CMake
package exports the target `configflux::runtime_c_abi`
([docs/runtime-c-abi.md §8](../../docs/runtime-c-abi.md#8-obtaining-the-library)).
The build produces the static library `configflux::sdk_cpp`.

## Build with CMake (no build tool)

This path needs only CMake 3.20 or newer and a C++20 compiler, on Linux x86_64
or aarch64 with glibc 2.28 or newer. The repository's own build system is not
involved. On Ubuntu 24.04, install them with the download tools, as root or
with `sudo`:

```bash
apt-get update
apt-get install -y ca-certificates curl git cmake g++ make
```

Fetch the SDK tarball and clone the same release tag. Check the tarball before
you unpack it, as the [Verify](../../README.md#2-verify) section of the main
README shows.

```bash
CONFIGFLUX_VERSION=X.Y.Z                 # the release to build, without the leading v
CONFIGFLUX_PLATFORM="$(uname -m)-linux"  # x86_64-linux or aarch64-linux
curl -fsSLO "https://github.com/configflux/configflux/releases/download/v${CONFIGFLUX_VERSION}/configflux-sdk-v${CONFIGFLUX_VERSION}-${CONFIGFLUX_PLATFORM}.tar.gz"
tar -xzf "configflux-sdk-v${CONFIGFLUX_VERSION}-${CONFIGFLUX_PLATFORM}.tar.gz"
export CONFIGFLUX_SDK_PREFIX="$PWD/configflux-sdk-v${CONFIGFLUX_VERSION}-${CONFIGFLUX_PLATFORM}"
git clone --depth 1 --branch "v${CONFIGFLUX_VERSION}" https://github.com/configflux/configflux.git
cd configflux
```

Configure, build and test from the root of the checkout:

```bash
cmake -S sdk/cpp -B build -DCMAKE_PREFIX_PATH="$CONFIGFLUX_SDK_PREFIX" -DBUILD_TESTING=ON && cmake --build build && ctest --test-dir build
```

`ctest` runs two tests. `runtime_sdk_core_test` drives the SDK against a test
double of the C ABI, and `runtime_sdk_core_linked_abi_test` drives it against
the runtime library from the tarball.

The tarball and the checkout must be the same release. The checkout's `VERSION`
file names its release, and configure refuses an SDK tarball of any other
release with an error that starts
`SDK tarball v<tarball version> vs checkout v<checkout version>`. Configure also
compares the three ABI headers in the tarball with the checkout's copies and
refuses any difference. When `CMAKE_PREFIX_PATH` holds no SDK, configure stops
with `configflux_runtime <version> (the ConfigFlux runtime C ABI) not found` and
names the tarball to unpack.

## Use the SDK from your CMake project

Install the SDK into a prefix of your choice:

```bash
export CONFIGFLUX_SDK_CPP_PREFIX="$PWD/sdk-install"
cmake --install build --prefix "$CONFIGFLUX_SDK_CPP_PREFIX"
```

Link it in your project's `CMakeLists.txt`:

```cmake
find_package(configflux_sdk CONFIG REQUIRED)
target_link_libraries(your_program PRIVATE configflux::sdk_cpp)
```

`configflux::sdk_cpp` links `configflux::runtime_c_abi`, which comes from the
SDK tarball rather than from the install, so configure your project with both
prefixes:

```bash
cmake -S your_project -B your_build -DCMAKE_PREFIX_PATH="$CONFIGFLUX_SDK_CPP_PREFIX;$CONFIGFLUX_SDK_PREFIX"
```

The target carries a C++20 requirement, so your program compiles as C++20 or
newer. Name a version, as in `find_package(configflux_sdk X.Y.Z CONFIG
REQUIRED)`, to accept only that release of the installed SDK. The installed
package does not check the tarball's release again, so keep the tarball of the
same release on `CMAKE_PREFIX_PATH`. At run time, `RuntimeSession::Open` refuses
a runtime whose C ABI major version or protocol schema version differs from the
SDK's.

## Integration Example

The C++ SDK wraps the runtime C ABI with a thread-safe RAII session object.
`RuntimeSession` serializes all ABI calls for a handle and maps ABI/local failures to
deterministic `RuntimeSdkStatus` values. `MakeLinkedRuntimeCAbiApi()` binds the
functions of the runtime library that `configflux::sdk_cpp` links,
`configflux::runtime_c_abi` from the SDK tarball.

Every request carries the protocol `schema_version`. Take it from
`kProtocolSchemaVersion` in `configflux/sdk/protocol_version.h`, which is generated
from the runtime's own constant, and never write the number by hand. `Open` compares
it with the version the linked runtime reports and fails with `kVersionMismatch`,
naming both versions, when they differ.

```cpp
#include <string>

#include "configflux/sdk/protocol_version.h"
#include "configflux/sdk/runtime_linked_c_abi.h"
#include "configflux/sdk/runtime_session.h"

namespace cfg = configflux::sdk;

cfg::RuntimeSession session(cfg::MakeLinkedRuntimeCAbiApi());
cfg::RuntimeOpenResult open = session.Open(runtime_open_request_json);
if (!open.ok()) {
  // Handle deterministic SDK/ABI boundary failure; open.message says why.
}

const std::string request_json =
    R"({"schema_version":)" + std::to_string(cfg::kProtocolSchemaVersion) +
    R"(,"path":"component.motion_controller.param.pid_gain_trim"})";
cfg::RuntimeCallResult result = session.GetParameter(request_json);
```

## Event Callbacks

`RuntimeSession` can fan out `subscribe_events` responses to typed callback channels:

1. parameter changed
2. dirty state changed
3. auto-reset occurred
4. commit applied
5. sync events (`sync_state_changed`, conflicts, apply-completed)

```cpp
auto subscription = session.SubscribeEventChannel(
    cfg::RuntimeEventChannel::kParameterChanged,
    [](const cfg::RuntimeEventNotification& event) {
      // Process event.event_kind / event.event_json payload.
      return cfg::RuntimeCallbackAction::kKeepSubscription;
    });

cfg::RuntimeEventDispatchResult dispatch = session.PollAndDispatchEvents(
    /*from_sequence=*/0, /*max_events=*/256);
if (!dispatch.ok()) {
  // Handle transport/parse failure.
}
```

## Develop in this repository

Rules for SDK code in this repository:

1. Modern C++ (C++20+) only.
2. The repository's own Bazel build compiles it with clang/clang++. The CMake
   path above builds it with any C++20 compiler.
3. Google C++ style.
4. No first-party C sources.

See [docs/cpp-engineering-standards.md](../../docs/cpp-engineering-standards.md).

### Core Targets

1. `//sdk/cpp:runtime_sdk_core`
2. `//sdk/cpp:runtime_sdk_core_minimal`
3. `//sdk/cpp:runtime_sdk_core_test`

Build with clang policy:

```bash
tools/install_clang_toolchain.sh  # needed only when host clang is unavailable
bazel build --config=clang_cpp //sdk/cpp:runtime_sdk_core
bazel test --config=clang_cpp //sdk/cpp:runtime_sdk_core_test
```

If you install the clang bundle, first add the three `build:clang_cpp` lines
the installer prints to `$HOME/.bazelrc`. Otherwise `--config=clang_cpp` uses
the system clang.

### Minimal Footprint Profile

Use `//sdk/cpp:runtime_sdk_core_minimal` when binary size is the priority:

1. Compiles with `CONFIGFLUX_SDK_MINIMAL_PROFILE=1`.
2. Keeps only generic `Execute`/`SnapshotJson` APIs.
3. Removes per-operation convenience wrappers to reduce symbol surface.
