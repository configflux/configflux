# SPDX-License-Identifier: BUSL-1.1
#
# The ConfigFlux C++ SDK as a plain CMake package (ADR-0065 D3).
#
# sdk/cpp ships as source at the release tag and is compiled by the consumer's
# CMake against the runtime C ABI archive in the SDK tarball of the same
# release, configflux-sdk-v<release>-<platform>.tar.gz:
#
#   cmake -S sdk/cpp -B build -DCMAKE_PREFIX_PATH=<unpacked SDK tarball>
#   cmake --build build && ctest --test-dir build
#
# It builds and installs the static library configflux_sdk_cpp, exported as
# configflux::sdk_cpp, with its headers and the package configflux_sdk:
#
#   find_package(configflux_sdk CONFIG REQUIRED)
#   target_link_libraries(your_program PRIVATE configflux::sdk_cpp)
#
# The ROS 2 workspace builds this same directory through the ament wrapper in
# sdk/ros2/src/configflux_sdk_cpp (ADR-0065 D4).
cmake_minimum_required(VERSION 3.16)

# The release this checkout is: the repository's /VERSION, a final
# MAJOR.MINOR.PATCH or a beta MAJOR.MINOR.PATCH-beta.N. The grammar is the
# release version grammar, held verbatim in a bracket argument, which CMake
# reads without escape processing.
set(_configflux_sdk_version_file "${CMAKE_CURRENT_LIST_DIR}/../../VERSION")
if(NOT EXISTS "${_configflux_sdk_version_file}")
  message(FATAL_ERROR
    "${_configflux_sdk_version_file} not found: sdk/cpp builds from a checkout "
    "of the ConfigFlux repository, whose VERSION file names the release.")
endif()
file(STRINGS "${_configflux_sdk_version_file}" _configflux_sdk_release LIMIT_COUNT 1)
string(STRIP "${_configflux_sdk_release}" _configflux_sdk_release)
set(_configflux_version_ere [=[[0-9]+\.[0-9]+\.[0-9]+(-beta\.[1-9][0-9]*)?]=])
if(NOT _configflux_sdk_release MATCHES "^${_configflux_version_ere}$")
  message(FATAL_ERROR
    "${_configflux_sdk_version_file} must hold MAJOR.MINOR.PATCH or "
    "MAJOR.MINOR.PATCH-beta.N, got '${_configflux_sdk_release}'")
endif()

# A CMake version is numeric, so the project is the release's numeric core:
# 0.5.0 for 0.5.0-beta.1. The full release names the SDK tarball.
string(REGEX MATCH "^[0-9]+[.][0-9]+[.][0-9]+" _configflux_sdk_version
  "${_configflux_sdk_release}")
project(configflux_sdk VERSION ${_configflux_sdk_version} LANGUAGES CXX)

# Standalone, this is the top-level project and owns BUILD_TESTING. Under the
# ament wrapper, ament_cmake has already defined it and enabled testing.
if(CMAKE_SOURCE_DIR STREQUAL PROJECT_SOURCE_DIR)
  include(CTest)
endif()

# The runtime C ABI from the SDK tarball, which must be the same release as
# this checkout. The lookup is required: it fails configure either way below,
# with the ADR-0065 D3 wording when the SDK found is another release. The
# package version is the numeric core, so EXACT matches a beta and its final
# alike; the release check after it tells them apart.
find_package(configflux_runtime ${PROJECT_VERSION} EXACT CONFIG QUIET)
if(NOT configflux_runtime_FOUND)
  if(configflux_runtime_CONSIDERED_VERSIONS
     AND NOT PROJECT_VERSION IN_LIST configflux_runtime_CONSIDERED_VERSIONS)
    list(JOIN configflux_runtime_CONSIDERED_VERSIONS ", v" _configflux_other_versions)
    list(JOIN configflux_runtime_CONSIDERED_CONFIGS "\n    " _configflux_other_configs)
    message(FATAL_ERROR
      "SDK tarball v${_configflux_other_versions} vs checkout v${_configflux_sdk_release}: "
      "the ConfigFlux SDK on CMAKE_PREFIX_PATH is another release\n"
      "    ${_configflux_other_configs}\n"
      "Use configflux-sdk-v${_configflux_sdk_release}-<platform>.tar.gz, the SDK "
      "tarball of the release this checkout is.")
  endif()
  message(FATAL_ERROR
    "configflux_runtime ${PROJECT_VERSION} (the ConfigFlux runtime C ABI) not "
    "found. Unpack configflux-sdk-v${_configflux_sdk_release}-<platform>.tar.gz "
    "and pass its top-level directory as -DCMAKE_PREFIX_PATH=<dir>. "
    "${configflux_runtime_NOT_FOUND_MESSAGE}")
endif()

# The same release, not just the same core: a beta SDK tarball refuses a final
# checkout and the reverse (ADR-0065 D3). The package config sets
# CONFIGFLUX_RUNTIME_RELEASE to the full release it was staged for.
if(DEFINED CONFIGFLUX_RUNTIME_RELEASE)
  if(NOT CONFIGFLUX_RUNTIME_RELEASE STREQUAL _configflux_sdk_release)
    message(FATAL_ERROR
      "SDK tarball v${CONFIGFLUX_RUNTIME_RELEASE} vs checkout v${_configflux_sdk_release}: "
      "the ConfigFlux SDK on CMAKE_PREFIX_PATH is another release\n"
      "    ${configflux_runtime_CONFIG}\n"
      "Use configflux-sdk-v${_configflux_sdk_release}-<platform>.tar.gz, the SDK "
      "tarball of the release this checkout is.")
  endif()
  set(_configflux_runtime_release "${CONFIGFLUX_RUNTIME_RELEASE}")
else()
  set(_configflux_runtime_release "${configflux_runtime_VERSION}")
endif()

# Header parity (ADR-0065 D3). The version comparison above cannot see a
# tarball and a checkout that carry one version string but different ABI
# headers, such as a development tree edited without a version bump, so the
# three headers the tarball ships must equal this checkout's copies byte for
# byte.
get_target_property(_configflux_runtime_include_dirs
  configflux::runtime_c_abi INTERFACE_INCLUDE_DIRECTORIES)
foreach(_configflux_header IN ITEMS
    runtime_c_abi.h runtime_linked_c_abi.h protocol_version.h)
  set(_configflux_checkout_header
    "${CMAKE_CURRENT_SOURCE_DIR}/include/configflux/sdk/${_configflux_header}")
  set(_configflux_tarball_header "")
  foreach(_configflux_dir IN LISTS _configflux_runtime_include_dirs)
    if(EXISTS "${_configflux_dir}/configflux/sdk/${_configflux_header}")
      set(_configflux_tarball_header
        "${_configflux_dir}/configflux/sdk/${_configflux_header}")
      break()
    endif()
  endforeach()
  # The indented lines are printed as written, so each names its file whole.
  if(NOT _configflux_tarball_header)
    message(FATAL_ERROR
      "SDK tarball v${_configflux_runtime_release} vs checkout v${_configflux_sdk_release}: "
      "a header is missing from the SDK\n"
      "    missing:  configflux/sdk/${_configflux_header}\n"
      "    searched: ${_configflux_runtime_include_dirs}\n"
      "Use the unpacked configflux-sdk-v${_configflux_sdk_release}-<platform>.tar.gz "
      "as it shipped.")
  endif()
  file(SHA256 "${_configflux_checkout_header}" _configflux_checkout_sha256)
  file(SHA256 "${_configflux_tarball_header}" _configflux_tarball_sha256)
  if(NOT _configflux_checkout_sha256 STREQUAL _configflux_tarball_sha256)
    message(FATAL_ERROR
      "SDK tarball v${_configflux_runtime_release} vs checkout v${_configflux_sdk_release}: "
      "a header differs\n"
      "    differs:  configflux/sdk/${_configflux_header}\n"
      "    tarball:  ${_configflux_tarball_header}\n"
      "              sha256 ${_configflux_tarball_sha256}\n"
      "    checkout: ${_configflux_checkout_header}\n"
      "              sha256 ${_configflux_checkout_sha256}\n"
      "Build this checkout against the SDK tarball of the same release.")
  endif()
endforeach()

add_library(configflux_sdk_cpp STATIC
  src/runtime_session_core.cc
  src/runtime_session_event_dispatch.cc
  src/runtime_session_event_json.cc
  src/runtime_session_status.cc
)
add_library(configflux::sdk_cpp ALIAS configflux_sdk_cpp)
# This checkout's headers come first; the runtime's include directory, which
# carries identical copies of the C ABI headers, follows through the link.
target_include_directories(configflux_sdk_cpp
  PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(configflux_sdk_cpp PUBLIC cxx_std_20)
target_link_libraries(configflux_sdk_cpp PUBLIC configflux::runtime_c_abi)
set_target_properties(configflux_sdk_cpp PROPERTIES
  CXX_EXTENSIONS OFF
  POSITION_INDEPENDENT_CODE ON
  EXPORT_NAME sdk_cpp
)

include(CMakePackageConfigHelpers)
install(TARGETS configflux_sdk_cpp
  EXPORT export_configflux_sdk
  ARCHIVE DESTINATION lib
  LIBRARY DESTINATION lib
  RUNTIME DESTINATION bin
  INCLUDES DESTINATION include
)
install(DIRECTORY include/ DESTINATION include)
install(EXPORT export_configflux_sdk
  NAMESPACE configflux::
  FILE configflux_sdkTargets.cmake
  DESTINATION lib/cmake/configflux_sdk
)
configure_package_config_file(
  "${CMAKE_CURRENT_SOURCE_DIR}/cmake/configflux_sdkConfig.cmake.in"
  "${CMAKE_CURRENT_BINARY_DIR}/configflux_sdkConfig.cmake"
  INSTALL_DESTINATION lib/cmake/configflux_sdk
)
write_basic_package_version_file(
  "${CMAKE_CURRENT_BINARY_DIR}/configflux_sdkConfigVersion.cmake"
  VERSION ${PROJECT_VERSION}
  COMPATIBILITY ExactVersion
)
install(FILES
  "${CMAKE_CURRENT_BINARY_DIR}/configflux_sdkConfig.cmake"
  "${CMAKE_CURRENT_BINARY_DIR}/configflux_sdkConfigVersion.cmake"
  DESTINATION lib/cmake/configflux_sdk
)

if(BUILD_TESTING)
  # The fake-ABI unit tests, //sdk/cpp:runtime_sdk_core_test under Bazel: the
  # four sources share one harness whose main runs every registered case.
  add_executable(runtime_sdk_core_test
    tests/runtime_session_test.cc
    tests/runtime_session_core_test.cc
    tests/runtime_session_events_test.cc
    tests/runtime_session_threading_test.cc
    tests/support/fake_runtime_c_abi.cc
  )
  target_link_libraries(runtime_sdk_core_test PRIVATE configflux::sdk_cpp)
  add_test(NAME runtime_sdk_core_test COMMAND runtime_sdk_core_test)

  # The SDK against the real runtime archive from the SDK tarball,
  # //sdk/cpp:runtime_sdk_core_linked_abi_test under Bazel.
  add_executable(runtime_sdk_core_linked_abi_test
    tests/runtime_session_linked_abi_test.cc
  )
  target_link_libraries(runtime_sdk_core_linked_abi_test PRIVATE configflux::sdk_cpp)
  add_test(NAME runtime_sdk_core_linked_abi_test COMMAND runtime_sdk_core_linked_abi_test)
endif()
