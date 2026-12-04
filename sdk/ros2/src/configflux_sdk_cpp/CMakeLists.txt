# SPDX-License-Identifier: BUSL-1.1
#
# ament wrapper around the C++ SDK (ADR-0065 D4). sdk/cpp is the one copy of
# the SDK; this package builds it as a subproject, so `colcon build` inside
# sdk/ros2 finds both ConfigFlux packages without --base-paths. The SDK's own
# CMake installs configflux::sdk_cpp (package configflux_sdk), which needs
# configflux_runtime from the SDK tarball on CMAKE_PREFIX_PATH.
cmake_minimum_required(VERSION 3.16)
project(configflux_sdk_cpp LANGUAGES CXX)

find_package(ament_cmake REQUIRED)

# colcon hands one set of --cmake-args to every package in the workspace. The
# link-proof options belong to configflux_ros2_sdk; reading them here keeps
# CMake from reporting them as unused in this package.
set(_configflux_workspace_options
  "${CONFIGFLUX_BIN_DIR}" "${CONFIGFLUX_REQUIRE_RUNTIME_FIXTURE}")

add_subdirectory(${CMAKE_CURRENT_SOURCE_DIR}/../../../cpp configflux_sdk)

# Dependent packages call find_package(configflux_sdk_cpp), which finds these
# two in turn and so defines configflux::sdk_cpp and configflux::runtime_c_abi.
ament_export_dependencies(configflux_sdk configflux_runtime)
ament_package()
