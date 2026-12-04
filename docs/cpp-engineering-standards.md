# C++ Engineering Standards

Status: normative
Scope: all first-party C++ code in ConfigFlux (`sdk/cpp`, `sdk/ros2`, and related tests/tools)

## 1. Non-Negotiable Rules

1. Language is C++ only for first-party wrappers/SDK:
   - Do not add first-party `*.c` files.
   - A C-compatible ABI boundary is allowed where required, but implementation remains
     Rust/C++.
2. Modern C++ baseline:
   - Minimum standard: C++20.
   - Prefer standard-library facilities over ad-hoc utilities.
3. Compiler:
   - First-party C++ must compile with `clang`/`clang++` (clang-only policy).
   - Bazel C++ builds must use `--config=clang_cpp`.
4. Style:
   - Follow Google C++ style.
   - Formatting uses repository `.clang-format` (Google-based).

## 2. Repository Layout and Ownership

1. Runtime core logic belongs in `runtime/` (Rust).
2. C++ SDK code belongs in `sdk/cpp/`.
3. ROS2 wrapper code belongs in `sdk/ros2/`.
4. Do not place SDK implementation under `runtime/`.

## 2.1 Toolchain Wrapper Contract

1. Use the ConfigFlux clang wrapper (`tools/clang_wrapper.sh --compiler clang|clang++`) when
   wiring first-party C++ toolchains through scripts.
2. The optional local clang bundle lives in `CONFIGFLUX_CLANG_TOOLCHAIN_DIR` when that is set,
   else in `$XDG_CACHE_HOME/configflux/clang-toolchain` when `XDG_CACHE_HOME` is an absolute
   path, else in `$HOME/.cache/configflux/clang-toolchain`. Never point it at a shared
   directory such as `/tmp`.
3. The wrapper and `tools/install_clang_toolchain.sh` use a bundle directory only when the
   current user owns it and neither group nor others can write it, and only through its
   canonical path, with every symlink resolved. The wrapper ignores any other bundle with a
   warning and falls back to `PATH` and the system compilers, skipping any `PATH` entry
   inside that bundle; the installer refuses it.
4. `--config=clang_cpp` searches only `/usr/local/bin:/usr/bin:/bin` for clang. To build with
   the bundle, add the three `build:clang_cpp` PATH lines the installer prints to
   `$HOME/.bazelrc`. Bazel reads that file after the workspace `.bazelrc`, so its search path
   wins.
5. Wrapper/runtime library path resolution must stay architecture-aware; do not hardcode
   architecture-specific library directories in multiple scripts.

## 3. Design and API Expectations

1. Use RAII and explicit ownership.
2. Avoid owning raw pointers in public APIs.
3. Prefer value semantics, `std::unique_ptr`, and `std::shared_ptr` when ownership sharing
   is required.
4. Keep exceptions from crossing FFI/boundary layers.
5. Expose deterministic error/status mapping for runtime-facing operations.

## 4. Embedded-System Constraints

1. Keep allocations bounded and predictable in hot paths.
2. Avoid hidden global state and nondeterministic behavior.
3. Define thread-safety contracts per API surface.
4. Preserve deterministic event ordering where callbacks are exposed.

## 5. Verification Expectations

1. All new C++ behavior needs Bazel-mapped tests.
2. ROS2 wrapper behavior also requires colcon build validation via Bazel orchestration.
3. Requirement IDs and test mappings must be updated in `docs/requirement-test-matrix.tsv`.
