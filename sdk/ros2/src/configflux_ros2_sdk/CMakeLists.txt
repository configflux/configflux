cmake_minimum_required(VERSION 3.16)
project(configflux_ros2_sdk LANGUAGES C CXX)

find_package(ament_cmake REQUIRED)
find_package(rclcpp REQUIRED)
find_package(rclcpp_action REQUIRED)
find_package(rcl_interfaces REQUIRED)
find_package(rosidl_default_generators REQUIRED)
# The C++ SDK built from sdk/cpp by the configflux_sdk_cpp package: defines
# configflux::sdk_cpp (RuntimeSession) and, through it,
# configflux::runtime_c_abi from the SDK tarball on CMAKE_PREFIX_PATH.
find_package(configflux_sdk_cpp REQUIRED)

set(configflux_ros2_interface_files
  "msg/RuntimeControlResult.msg"
  "msg/PullUpdateWrite.msg"
  "srv/CommitConfiguration.srv"
  "srv/SetParametersAtomically.srv"
  "srv/RollbackDirty.srv"
  "srv/GetSyncStatus.srv"
  "srv/ExportPendingSyncBundle.srv"
  "action/PullUpdates.action"
)

rosidl_generate_interfaces(${PROJECT_NAME}
  ${configflux_ros2_interface_files}
)
rosidl_get_typesupport_target(cpp_typesupport_target ${PROJECT_NAME} "rosidl_typesupport_cpp")

add_library(configflux_ros2_runtime_parameter_path STATIC
  src/runtime_parameter_path.cc
)
target_include_directories(configflux_ros2_runtime_parameter_path
  PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(configflux_ros2_runtime_parameter_path PUBLIC cxx_std_20)

add_library(configflux_ros2_runtime_parameter_adapter STATIC
  src/runtime_parameter_adapter.cc
)
target_include_directories(configflux_ros2_runtime_parameter_adapter
  PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(configflux_ros2_runtime_parameter_adapter PUBLIC cxx_std_20)
ament_target_dependencies(configflux_ros2_runtime_parameter_adapter PUBLIC rclcpp rcl_interfaces)
target_link_libraries(configflux_ros2_runtime_parameter_adapter
  PUBLIC
    configflux_ros2_runtime_parameter_path
    configflux::sdk_cpp
)

add_library(configflux_ros2_runtime_parameter_node_adapter STATIC
  src/runtime_parameter_node_adapter.cc
)
target_include_directories(configflux_ros2_runtime_parameter_node_adapter
  PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(configflux_ros2_runtime_parameter_node_adapter PUBLIC cxx_std_20)
ament_target_dependencies(configflux_ros2_runtime_parameter_node_adapter PUBLIC rclcpp rcl_interfaces)
target_link_libraries(configflux_ros2_runtime_parameter_node_adapter
  PUBLIC
    configflux_ros2_runtime_parameter_adapter
    configflux::sdk_cpp
)

add_library(configflux_ros2_runtime_control_adapter STATIC
  src/runtime_control_adapter.cc
)
target_include_directories(configflux_ros2_runtime_control_adapter
  PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(configflux_ros2_runtime_control_adapter PUBLIC cxx_std_20)
ament_target_dependencies(configflux_ros2_runtime_control_adapter PUBLIC rclcpp)
target_link_libraries(configflux_ros2_runtime_control_adapter
  PUBLIC
    configflux_ros2_runtime_parameter_path
    configflux::sdk_cpp
)

add_library(configflux_ros2_runtime_control_node_adapter STATIC
  src/runtime_control_node_adapter.cc
)
target_include_directories(configflux_ros2_runtime_control_node_adapter
  PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<BUILD_INTERFACE:${CMAKE_CURRENT_BINARY_DIR}/rosidl_generator_cpp>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(configflux_ros2_runtime_control_node_adapter PUBLIC cxx_std_20)
ament_target_dependencies(configflux_ros2_runtime_control_node_adapter
  PUBLIC
  rclcpp
  rclcpp_action
)
target_link_libraries(configflux_ros2_runtime_control_node_adapter
  PUBLIC
    configflux_ros2_runtime_control_adapter
    configflux::sdk_cpp
    "${cpp_typesupport_target}"
)
add_dependencies(configflux_ros2_runtime_control_node_adapter
  ${PROJECT_NAME}__rosidl_generator_cpp
)

add_library(configflux_ros2_runtime_lifecycle_mode STATIC
  src/runtime_lifecycle_mode.cc
)
target_include_directories(configflux_ros2_runtime_lifecycle_mode
  PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<BUILD_INTERFACE:${CMAKE_CURRENT_BINARY_DIR}/rosidl_generator_cpp>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(configflux_ros2_runtime_lifecycle_mode PUBLIC cxx_std_20)
ament_target_dependencies(configflux_ros2_runtime_lifecycle_mode
  PUBLIC
  rclcpp
  rclcpp_action
  rcl_interfaces
)
target_link_libraries(configflux_ros2_runtime_lifecycle_mode
  PUBLIC
    configflux_ros2_runtime_parameter_node_adapter
    configflux_ros2_runtime_control_node_adapter
    configflux::sdk_cpp
)
add_dependencies(configflux_ros2_runtime_lifecycle_mode
  ${PROJECT_NAME}__rosidl_generator_cpp
)

add_library(configflux_ros2_runtime_diagnostics_bridge STATIC
  src/runtime_diagnostics_bridge.cc
)
target_include_directories(configflux_ros2_runtime_diagnostics_bridge
  PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(configflux_ros2_runtime_diagnostics_bridge PUBLIC cxx_std_20)
ament_target_dependencies(configflux_ros2_runtime_diagnostics_bridge PUBLIC rclcpp)
target_link_libraries(configflux_ros2_runtime_diagnostics_bridge
  PUBLIC
    configflux::sdk_cpp
)

install(
  TARGETS configflux_ros2_runtime_parameter_path
          configflux_ros2_runtime_parameter_adapter
          configflux_ros2_runtime_parameter_node_adapter
          configflux_ros2_runtime_control_adapter
          configflux_ros2_runtime_control_node_adapter
          configflux_ros2_runtime_lifecycle_mode
          configflux_ros2_runtime_diagnostics_bridge
  EXPORT export_configflux_ros2_sdk
  ARCHIVE DESTINATION lib
  LIBRARY DESTINATION lib
  RUNTIME DESTINATION bin
)

install(
  DIRECTORY include/
  DESTINATION include
)

ament_export_include_directories(include)
ament_export_targets(export_configflux_ros2_sdk HAS_LIBRARY_TARGET)
ament_export_dependencies(
  rclcpp
  rclcpp_action
  rcl_interfaces
  rosidl_default_runtime
  configflux_sdk_cpp
)

if(BUILD_TESTING)
  find_package(ament_cmake_gtest REQUIRED)

  # The live-runtime half of the link proof (ADR-0065 D7) runs over a
  # runtime-open request that the shipped binaries generate at test time.
  set(CONFIGFLUX_BIN_DIR "" CACHE PATH
    "Directory holding the shipped compiler and interpreter; enables the live-runtime half of configflux_ros2_link_proof_test")
  option(CONFIGFLUX_REQUIRE_RUNTIME_FIXTURE
    "Fail configure when CONFIGFLUX_BIN_DIR is not given, so the link proof cannot skip its live-runtime half"
    OFF)
  get_filename_component(_configflux_repo_dir "${CMAKE_CURRENT_SOURCE_DIR}/../../../.." ABSOLUTE)
  set(_configflux_make_open_request "${_configflux_repo_dir}/sdk/cpp/tests/make_open_request.sh")
  set(_configflux_example_dir "${_configflux_repo_dir}/examples/03-motor-controller")
  set(_configflux_fixture_dir "${CMAKE_CURRENT_BINARY_DIR}/link_proof_fixture")
  set(_configflux_link_proof_env "")
  if(CONFIGFLUX_BIN_DIR)
    foreach(_configflux_required IN ITEMS
        "${CONFIGFLUX_BIN_DIR}/compiler"
        "${CONFIGFLUX_BIN_DIR}/interpreter"
        "${_configflux_make_open_request}"
        "${_configflux_example_dir}/00_definitions.json"
        "${_configflux_example_dir}/10_components.json")
      if(NOT EXISTS "${_configflux_required}" OR IS_DIRECTORY "${_configflux_required}")
        message(FATAL_ERROR
          "The link-proof fixture needs ${_configflux_required}, which does not "
          "exist. CONFIGFLUX_BIN_DIR (${CONFIGFLUX_BIN_DIR}) must be the directory "
          "holding the shipped compiler, interpreter and runtime binaries, and "
          "the package must build from a ConfigFlux checkout (sdk/ and examples/).")
      endif()
    endforeach()
    find_program(CONFIGFLUX_BASH_EXECUTABLE bash)
    if(NOT CONFIGFLUX_BASH_EXECUTABLE)
      message(FATAL_ERROR "bash not found; the link-proof fixture script needs it")
    endif()
    set(_configflux_link_proof_env
      ENV "CONFIGFLUX_LINK_PROOF_OPEN_REQUEST=${_configflux_fixture_dir}/ropen.req.json")
  elseif(CONFIGFLUX_REQUIRE_RUNTIME_FIXTURE)
    message(FATAL_ERROR
      "CONFIGFLUX_REQUIRE_RUNTIME_FIXTURE is ON but CONFIGFLUX_BIN_DIR is not set. "
      "Pass -DCONFIGFLUX_BIN_DIR=<directory holding the shipped compiler, "
      "interpreter and runtime binaries> so the link proof drives the live "
      "runtime.")
  endif()

  ament_add_gtest(configflux_ros2_runtime_parameter_node_adapter_test
    test/runtime_parameter_node_adapter_test.cc
  )
  if(TARGET configflux_ros2_runtime_parameter_node_adapter_test)
    target_include_directories(configflux_ros2_runtime_parameter_node_adapter_test
      PRIVATE
        ${CMAKE_CURRENT_SOURCE_DIR}/include
    )
    target_compile_features(configflux_ros2_runtime_parameter_node_adapter_test
      PRIVATE cxx_std_20
    )
    ament_target_dependencies(configflux_ros2_runtime_parameter_node_adapter_test
      rclcpp
      rcl_interfaces
    )
    target_link_libraries(configflux_ros2_runtime_parameter_node_adapter_test
      configflux_ros2_runtime_parameter_adapter
      configflux_ros2_runtime_parameter_node_adapter
    )
  endif()

  ament_add_gtest(configflux_ros2_runtime_control_node_adapter_test
    test/runtime_control_node_adapter_test.cc
  )
  if(TARGET configflux_ros2_runtime_control_node_adapter_test)
    target_include_directories(configflux_ros2_runtime_control_node_adapter_test
      PRIVATE
        ${CMAKE_CURRENT_SOURCE_DIR}/include
        ${CMAKE_CURRENT_BINARY_DIR}/rosidl_generator_cpp
    )
    target_compile_features(configflux_ros2_runtime_control_node_adapter_test
      PRIVATE cxx_std_20
    )
    ament_target_dependencies(configflux_ros2_runtime_control_node_adapter_test
      rclcpp
      rclcpp_action
    )
    target_link_libraries(configflux_ros2_runtime_control_node_adapter_test
      configflux_ros2_runtime_control_adapter
      configflux_ros2_runtime_control_node_adapter
      "${cpp_typesupport_target}"
    )
    add_dependencies(configflux_ros2_runtime_control_node_adapter_test
      ${PROJECT_NAME}__rosidl_generator_cpp
    )
  endif()

  ament_add_gtest(configflux_ros2_runtime_lifecycle_mode_test
    test/runtime_lifecycle_mode_test.cc
  )
  if(TARGET configflux_ros2_runtime_lifecycle_mode_test)
    target_include_directories(configflux_ros2_runtime_lifecycle_mode_test
      PRIVATE
        ${CMAKE_CURRENT_SOURCE_DIR}/include
        ${CMAKE_CURRENT_BINARY_DIR}/rosidl_generator_cpp
    )
    target_compile_features(configflux_ros2_runtime_lifecycle_mode_test
      PRIVATE cxx_std_20
    )
    ament_target_dependencies(configflux_ros2_runtime_lifecycle_mode_test
      rclcpp
      rclcpp_action
      rcl_interfaces
    )
    target_link_libraries(configflux_ros2_runtime_lifecycle_mode_test
      configflux_ros2_runtime_parameter_adapter
      configflux_ros2_runtime_parameter_node_adapter
      configflux_ros2_runtime_control_adapter
      configflux_ros2_runtime_control_node_adapter
      configflux_ros2_runtime_lifecycle_mode
      "${cpp_typesupport_target}"
    )
    add_dependencies(configflux_ros2_runtime_lifecycle_mode_test
      ${PROJECT_NAME}__rosidl_generator_cpp
    )
  endif()

  # Link proof (ADR-0065 D7): every adapter library, the SDK and the runtime C
  # ABI archive in one executable. Installed, so `nm -u` can inspect the
  # binary a customer's build produced. It has its own main: with --serve it
  # is the link-proof node, hosting the runtime-control services over a live
  # session for `ros2 service call` (ADR-0065 D10); --help prints the usage.
  ament_add_gtest(configflux_ros2_link_proof_test
    test/configflux_ros2_link_proof_test.cc
    SKIP_LINKING_MAIN_LIBRARIES
    TIMEOUT 120
    ${_configflux_link_proof_env}
  )
  if(TARGET configflux_ros2_link_proof_test)
    target_include_directories(configflux_ros2_link_proof_test
      PRIVATE
        ${CMAKE_CURRENT_SOURCE_DIR}/include
        ${CMAKE_CURRENT_BINARY_DIR}/rosidl_generator_cpp
    )
    target_compile_features(configflux_ros2_link_proof_test
      PRIVATE cxx_std_20
    )
    ament_target_dependencies(configflux_ros2_link_proof_test
      rclcpp
      rclcpp_action
      rcl_interfaces
    )
    target_link_libraries(configflux_ros2_link_proof_test
      configflux_ros2_runtime_parameter_path
      configflux_ros2_runtime_parameter_adapter
      configflux_ros2_runtime_parameter_node_adapter
      configflux_ros2_runtime_control_adapter
      configflux_ros2_runtime_control_node_adapter
      configflux_ros2_runtime_lifecycle_mode
      configflux_ros2_runtime_diagnostics_bridge
      configflux::sdk_cpp
      configflux::runtime_c_abi
      "${cpp_typesupport_target}"
    )
    add_dependencies(configflux_ros2_link_proof_test
      ${PROJECT_NAME}__rosidl_generator_cpp
    )
    install(TARGETS configflux_ros2_link_proof_test
      DESTINATION lib/${PROJECT_NAME}
    )

    if(CONFIGFLUX_BIN_DIR)
      # The fixture: sdk/cpp/tests/make_open_request.sh drives the shipped
      # compiler and interpreter over example 03 and writes the runtime-open
      # request the live half opens. CTest runs it first and skips the link
      # proof, reporting it failed, when it fails.
      ament_add_test(configflux_ros2_link_proof_open_request
        GENERATE_RESULT_FOR_RETURN_CODE_ZERO
        TIMEOUT 300
        COMMAND
          "${CONFIGFLUX_BASH_EXECUTABLE}" "${_configflux_make_open_request}"
          "${CONFIGFLUX_BIN_DIR}/compiler" "${CONFIGFLUX_BIN_DIR}/interpreter"
          "${_configflux_example_dir}" "${_configflux_fixture_dir}"
      )
      set_tests_properties(configflux_ros2_link_proof_open_request
        PROPERTIES FIXTURES_SETUP configflux_ros2_link_proof_open_request
      )
      set_tests_properties(configflux_ros2_link_proof_test
        PROPERTIES FIXTURES_REQUIRED configflux_ros2_link_proof_open_request
      )
    endif()
  endif()
endif()

ament_package()
