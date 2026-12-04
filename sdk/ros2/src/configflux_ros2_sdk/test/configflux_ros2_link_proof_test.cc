// SPDX-License-Identifier: BUSL-1.1

// The colcon-built package links, and the live runtime accepts what its
// adapters build (ADR-0065 D7, REQ-SEAT-004).
//
// This executable links every adapter library the package builds, the SDK's
// RuntimeSession (configflux::sdk_cpp, compiled from sdk/cpp by the
// configflux_sdk_cpp package) and the runtime C ABI archive from the SDK
// tarball (configflux::runtime_c_abi). There is no test double on any path.
// It proves the two claims the customer-seat evaluation found broken:
//
//   It links. Every adapter library is referenced below, so the linker has to
//   resolve each library's configflux::sdk:: calls against the SDK library
//   and the SDK's C ABI calls against the archive. `nm -C -u` on the
//   installed binary lists no configflux::sdk:: symbol.
//
//   The runtime accepts what the adapters build. When
//   CONFIGFLUX_LINK_PROOF_OPEN_REQUEST names a runtime-open request produced
//   by the shipped binaries (sdk/cpp/tests/make_open_request.sh, which CTest
//   runs as this test's fixture), the test opens a real session and drives
//   one parameter-adapter request and one control-adapter request through
//   it. The runtime must answer status ok to each.
//
// Every adapter request the runtime must accept is logged on one line, followed
// by the status the runtime answered with (a request a test expects the
// runtime to refuse is never logged under this prefix):
//
//   LINK_PROOF_REQUEST <adapter> <runtime command> <request json>
//   LINK_PROOF_RESPONSE <adapter> <runtime command> status <status>
//
// No request carries a runtime snapshot (ADR-0073 D4). A replay of the control
// adapter's commit-configuration request through the stateless runtime binary
// adds the `runtime_snapshot` that `runtime runtime-open` returns for the same
// runtime-open request: `runtime commit-configuration --request-file <file>`.
//
// With `--serve <runtime-open request>` the executable runs no test. It is the
// link-proof node, hosting the runtime-control services over a live session so
// `ros2 service call` can drive them, compare-and-swap guards included
// (ADR-0065 D10). `--help` prints both usages.

#include <unistd.h>

#include <cctype>
#include <chrono>
#include <cstdint>
#include <cstdlib>
#include <fstream>
#include <iostream>
#include <iterator>
#include <memory>
#include <sstream>
#include <string>
#include <string_view>
#include <utility>
#include <variant>
#include <vector>

#include "configflux/ros2/runtime_control_adapter.h"
#include "configflux/ros2/runtime_control_node_adapter.h"
#include "configflux/ros2/runtime_diagnostics_bridge.h"
#include "configflux/ros2/runtime_lifecycle_mode.h"
#include "configflux/ros2/runtime_parameter_adapter.h"
#include "configflux/ros2/runtime_parameter_node_adapter.h"
#include "configflux/ros2/runtime_parameter_path.h"
#include "configflux/sdk/protocol_version.h"
#include "configflux/sdk/runtime_linked_c_abi.h"
#include "configflux/sdk/runtime_session.h"
#include "gtest/gtest.h"
#include "rclcpp/rclcpp.hpp"

namespace {

using configflux::ros2::AdapterResult;
using configflux::ros2::CommitConfigurationServiceRequest;
using configflux::ros2::ParameterValue;
using configflux::ros2::PullUpdatesActionRequest;
using configflux::ros2::RuntimeBackedParameter;
using configflux::ros2::RuntimeControlAdapter;
using configflux::ros2::RuntimeControlNodeAdapter;
using configflux::ros2::RuntimeControlResult;
using configflux::ros2::RuntimeDiagnosticsBridge;
using configflux::ros2::RuntimeLifecycleMode;
using configflux::ros2::RuntimeLifecycleState;
using configflux::ros2::RuntimeParameterAdapter;
using configflux::ros2::RuntimeParameterNodeAdapter;
using configflux::ros2::SetParametersAtomicallyServiceRequest;
using configflux::sdk::kProtocolSchemaVersion;
using configflux::sdk::MakeLinkedRuntimeCAbiApi;
using configflux::sdk::RuntimeAbiStatus;
using configflux::sdk::RuntimeAbiVersion;
using configflux::sdk::RuntimeCAbiApi;
using configflux::sdk::RuntimeCallResult;
using configflux::sdk::RuntimeOpenResult;
using configflux::sdk::RuntimeOperation;
using configflux::sdk::RuntimeSdkStatus;
using configflux::sdk::RuntimeSession;
using configflux::sdk::RuntimeSessionHandle;
using RuntimeControlResultMsg = configflux_ros2_sdk::msg::RuntimeControlResult;
using SetParametersAtomicallySrv = RuntimeControlNodeAdapter::SetParametersAtomicallySrv;

constexpr char kOpenRequestEnv[] = "CONFIGFLUX_LINK_PROOF_OPEN_REQUEST";

// Example 03's runtime-writable float (lifecycle=runtime), addressed by the
// ROS parameter name the adapters map to its runtime path.
constexpr char kRosParameterName[] = "motion_controller.pid_gain_trim";
constexpr char kRuntimeParameterPath[] = "component.motion_controller.param.pid_gain_trim";
constexpr double kNewValue = 0.42;
constexpr char kActor[] = "configflux_ros2_link_proof";

// The runtime CLI subcommand that takes the same request, indexed by
// RuntimeOperation (docs/runtime-c-abi.md, docs/runtime-cli-contract.md).
constexpr const char* kRuntimeCommands[] = {
    "",
    "get-scope-metadata",
    "list-parameters",
    "get-parameter",
    "set-parameter",
    "set-parameters-atomically",
    "list-dirty-parameters",
    "get-dirty-metadata",
    "rollback-dirty",
    "commit-configuration",
    "get-configuration-identity",
    "set-auto-reset-policy",
    "get-auto-reset-policy",
    "check-for-updates",
    "pull-updates",
    "get-sync-status",
    "subscribe-events",
    "push-audit-events",
    "export-pending-sync-bundle",
};

std::string RuntimeCommandName(uint32_t operation) {
  if (operation == 0 || operation >= std::size(kRuntimeCommands)) {
    return "operation-" + std::to_string(operation);
  }
  return kRuntimeCommands[operation];
}

// One C ABI call an adapter made, as the tap saw it.
struct TappedCall {
  uint32_t operation = 0;
  std::string request_json;
  RuntimeAbiStatus status = RuntimeAbiStatus::kOk;
  std::string response_json;
};

std::vector<TappedCall>& TappedCalls() {
  static std::vector<TappedCall> calls;
  return calls;
}

// Forwards to the linked runtime unchanged and records the request and the
// response. RuntimeSession serializes calls per session, so no lock is needed.
RuntimeAbiStatus TapExecuteJson(RuntimeSessionHandle* handle, uint32_t operation,
                                const char* request_json, char** out_response_json) {
  const RuntimeAbiStatus status =
      ::configflux_runtime_session_execute_json(handle, operation, request_json, out_response_json);
  TappedCall call;
  call.operation = operation;
  call.request_json = request_json == nullptr ? "" : request_json;
  call.status = status;
  if (status == RuntimeAbiStatus::kOk && out_response_json != nullptr &&
      *out_response_json != nullptr) {
    call.response_json = *out_response_json;
  }
  TappedCalls().push_back(std::move(call));
  return status;
}

// The linked C ABI with the tap in front of execute_json. Every other entry
// point, the version handshake and the protocol accessor included, is the
// archive's own.
RuntimeCAbiApi MakeTappedLinkedApi() {
  RuntimeCAbiApi api = MakeLinkedRuntimeCAbiApi();
  api.session_execute_json = &TapExecuteJson;
  return api;
}

size_t SkipString(std::string_view json, size_t open_quote) {
  size_t cursor = open_quote + 1;
  while (cursor < json.size() && json[cursor] != '"') {
    cursor += json[cursor] == '\\' ? 2 : 1;
  }
  return cursor;
}

size_t SkipSpace(std::string_view json, size_t cursor) {
  while (cursor < json.size() && std::isspace(static_cast<unsigned char>(json[cursor])) != 0) {
    ++cursor;
  }
  return cursor;
}

// The value of a string or number field of the outermost JSON object, or ""
// when the object has none. It tracks nesting, so a nested `status` (a verify
// report, a diagnostic) never stands in for the envelope's own.
std::string TopLevelField(std::string_view json, std::string_view field) {
  int depth = 0;
  for (size_t cursor = 0; cursor < json.size(); ++cursor) {
    const char ch = json[cursor];
    if (ch == '{' || ch == '[') {
      ++depth;
    } else if (ch == '}' || ch == ']') {
      --depth;
    } else if (ch == '"') {
      const size_t close = SkipString(json, cursor);
      const std::string_view token = json.substr(cursor + 1, close - cursor - 1);
      cursor = close;
      if (depth != 1 || token != field) {
        continue;
      }
      size_t value = SkipSpace(json, close + 1);
      if (value >= json.size() || json[value] != ':') {
        continue;
      }
      value = SkipSpace(json, value + 1);
      if (value < json.size() && json[value] == '"') {
        const size_t value_close = SkipString(json, value);
        return std::string(json.substr(value + 1, value_close - value - 1));
      }
      size_t end = value;
      while (end < json.size() && std::isdigit(static_cast<unsigned char>(json[end])) != 0) {
        ++end;
      }
      return std::string(json.substr(value, end - value));
    }
  }
  return "";
}

bool ReadFile(const std::string& path, std::string* out) {
  std::ifstream stream(path, std::ios::binary);
  if (!stream) {
    return false;
  }
  std::ostringstream buffer;
  buffer << stream.rdbuf();
  *out = buffer.str();
  return true;
}

// The first string field named `field` in `json`, at any depth, or "". For
// ids and hashes, which hold no escapes.
std::string FirstStringField(const std::string& json, std::string_view field) {
  const std::string key = "\"" + std::string(field) + "\":\"";
  const size_t at = json.find(key);
  if (at == std::string::npos) {
    return "";
  }
  const size_t begin = at + key.size();
  return json.substr(begin, json.find('"', begin) - begin);
}

// One id of the session's configuration identity, `committed_configuration_id`
// or `working_configuration_id`, as get-configuration-identity reports it; ""
// when the runtime reports none.
std::string ConfigurationId(RuntimeSession* session, std::string_view which) {
  const RuntimeCallResult identity = session->GetConfigurationIdentity(
      R"({"schema_version":)" + std::to_string(kProtocolSchemaVersion) + "}");
  return identity.ok() ? FirstStringField(identity.response_json, which) : "";
}

// The session's upload cursor, `audit_uploaded_sequence`, through
// SnapshotJson(), the one read of the snapshot (ADR-0073 D5); "" when the
// read fails.
std::string UploadCursor(const RuntimeSession& session) {
  const RuntimeCallResult snapshot = session.SnapshotJson();
  return snapshot.ok() ? TopLevelField(snapshot.response_json, "audit_uploaded_sequence") : "";
}

// Logs every call made since `first`, one line each for the black-box replay,
// and requires the runtime to have answered status ok to each.
void ExpectTappedCallsOk(std::string_view adapter, size_t first) {
  const std::vector<TappedCall>& calls = TappedCalls();
  ASSERT_LT(first, calls.size()) << adapter << " made no C ABI call";
  for (size_t index = first; index < calls.size(); ++index) {
    const TappedCall& call = calls[index];
    const std::string command = RuntimeCommandName(call.operation);
    const std::string status = TopLevelField(call.response_json, "status");
    std::cout << "LINK_PROOF_REQUEST " << adapter << " " << command << " " << call.request_json
              << std::endl;
    std::cout << "LINK_PROOF_RESPONSE " << adapter << " " << command << " status "
              << (status.empty() ? "<none>" : status) << std::endl;
    EXPECT_EQ(call.status, RuntimeAbiStatus::kOk)
        << adapter << " " << command << ": " << configflux::sdk::RuntimeAbiStatusName(call.status);
    EXPECT_EQ(status, "ok") << adapter << " " << command
                            << " was not accepted by the runtime: " << call.response_json;
  }
}

// REQ-SEAT-004: opens a real session over the fixture's runtime-open request
// and drives one parameter-adapter request and one control-adapter request
// through the linked runtime. The runtime must answer status ok to each.
void DriveAdapterRequestsAgainstLiveRuntime(const std::string& open_request_path) {
  std::string open_request_json;
  ASSERT_TRUE(ReadFile(open_request_path, &open_request_json))
      << "cannot read " << open_request_path;

  TappedCalls().clear();
  RuntimeSession session(MakeTappedLinkedApi());
  const RuntimeOpenResult opened = session.Open(open_request_json);
  ASSERT_TRUE(opened.ok()) << configflux::sdk::RuntimeSdkStatusName(opened.status) << ": "
                           << opened.message;
  ASSERT_TRUE(session.is_open()) << "the runtime refused the open request: "
                                 << opened.open_response_json;
  EXPECT_EQ(TopLevelField(opened.open_response_json, "status"), "ok");

  // Parameter adapter: a runtime-lifecycle write, by ROS parameter name.
  RuntimeParameterAdapter parameter_adapter(&session);
  RuntimeBackedParameter written;
  const size_t parameter_calls = TappedCalls().size();
  const AdapterResult set =
      parameter_adapter.SetParameter(kRosParameterName, ParameterValue{kNewValue}, &written);
  // First, so the request is logged even when the runtime refused it.
  ExpectTappedCallsOk("parameter_adapter", parameter_calls);
  EXPECT_EQ(set.status, RuntimeSdkStatus::kOk) << set.reason;
  EXPECT_TRUE(set.successful) << set.reason;
  EXPECT_EQ(written.runtime_path, kRuntimeParameterPath);
  ASSERT_TRUE(std::holds_alternative<double>(written.value));
  EXPECT_DOUBLE_EQ(std::get<double>(written.value), kNewValue);

  // Control adapter: commit that write. No changed-path hint: a hint names a
  // dirty path, and a replay after the runtime's auto-reset window would find
  // none, while a hint-free commit replays as status ok at any time.
  RuntimeControlAdapter control_adapter(&session);
  CommitConfigurationServiceRequest commit;
  commit.context.actor = kActor;
  const size_t control_calls = TappedCalls().size();
  const RuntimeControlResult committed = control_adapter.CommitConfiguration(commit);
  ExpectTappedCallsOk("control_adapter", control_calls);
  EXPECT_EQ(committed.status, RuntimeSdkStatus::kOk) << committed.reason;
  EXPECT_TRUE(committed.successful) << committed.reason << ": " << committed.response_json;
  EXPECT_EQ(committed.runtime_status, "ok");

  EXPECT_EQ(session.Close(), RuntimeSdkStatus::kOk);
}

class ConfigfluxRos2LinkProofTest : public ::testing::Test {
 protected:
  static void SetUpTestSuite() {
    if (!rclcpp::ok()) {
      rclcpp::init(0, nullptr);
    }
  }

  static void TearDownTestSuite() {
    if (rclcpp::ok()) {
      rclcpp::shutdown();
    }
  }
};

// The archive exports C ABI 2.x, any minor: 2.0 stopped returning the runtime
// snapshot from open and execute, so a client that asks for major 1 is
// refused (ADR-0073 D5). It still exports the protocol accessor this SDK
// binds, which 1.4 added (ADR-0065 D5).
TEST_F(ConfigfluxRos2LinkProofTest, LinkedRuntimeHandshakesAtAbiTwoAndRefusesOne) {
  const RuntimeCAbiApi api = MakeLinkedRuntimeCAbiApi();
  ASSERT_TRUE(api.IsBound());
  const RuntimeAbiVersion version = api.abi_version();
  EXPECT_EQ(version.major, 2u);

  RuntimeAbiVersion negotiated{0, 0, 0};
  EXPECT_EQ(api.abi_handshake(1, 4, &negotiated), RuntimeAbiStatus::kVersionMismatch);
  EXPECT_EQ(api.abi_handshake(2, 0, &negotiated), RuntimeAbiStatus::kOk);
  EXPECT_EQ(negotiated.major, version.major);
  EXPECT_EQ(negotiated.minor, version.minor);

  ASSERT_NE(api.protocol_schema_version, nullptr);
  EXPECT_EQ(api.protocol_schema_version(), kProtocolSchemaVersion);
}

// Every adapter library the package builds, over a real node and the linked
// runtime. Constructing each one makes the linker pull it in and resolve its
// SDK and C ABI references: the link the evaluation found broken.
TEST_F(ConfigfluxRos2LinkProofTest, EveryAdapterLibraryLinksAgainstTheSdk) {
  auto node = std::make_shared<rclcpp::Node>("configflux_ros2_link_proof");
  RuntimeSession session(MakeLinkedRuntimeCAbiApi());
  RuntimeParameterAdapter parameter_adapter(&session);
  RuntimeControlAdapter control_adapter(&session);
  RuntimeParameterNodeAdapter parameter_node_adapter(node.get(), &parameter_adapter);
  RuntimeControlNodeAdapter control_node_adapter(node.get(), &control_adapter);
  RuntimeLifecycleMode lifecycle_mode(&parameter_node_adapter, &control_node_adapter);
  RuntimeDiagnosticsBridge diagnostics_bridge;

  std::string runtime_path;
  EXPECT_TRUE(
      configflux::ros2::parameter_path::RosNameToRuntimePath(kRosParameterName, &runtime_path));
  EXPECT_EQ(runtime_path, kRuntimeParameterPath);
  EXPECT_FALSE(session.is_open());
  EXPECT_TRUE(parameter_node_adapter.mutations_enabled());
  EXPECT_TRUE(control_node_adapter.lifecycle_active());
  EXPECT_EQ(lifecycle_mode.state(), RuntimeLifecycleState::kUnconfigured);
  EXPECT_TRUE(diagnostics_bridge.Snapshot().statuses.empty());
}

TEST_F(ConfigfluxRos2LinkProofTest, AdapterRequestsAreAcceptedByTheLiveRuntime) {
  const char* open_request_path = std::getenv(kOpenRequestEnv);
  if (open_request_path == nullptr || *open_request_path == '\0') {
    GTEST_SKIP() << kOpenRequestEnv << " is not set: configure with "
                 << "-DCONFIGFLUX_BIN_DIR=<directory holding the shipped "
                 << "compiler and interpreter> to run the live half";
  }
  DriveAdapterRequestsAgainstLiveRuntime(open_request_path);
}

// REQ-SDK-ROS2-007 (ADR-0065 D10): SetParametersAtomically.srv carries the
// working-configuration guard with presence, through a real node to the live
// runtime. A current guard is forwarded and the write lands. The same guard is
// then stale, because that write moved the working configuration, and the
// runtime refuses it. An id without its presence flag never reaches the
// runtime. Only the landed call is logged as a LINK_PROOF_RESPONSE line: those
// lines must each read status ok.
TEST_F(ConfigfluxRos2LinkProofTest, AtomicSetGuardIsForwarded) {
  const char* open_request_path = std::getenv(kOpenRequestEnv);
  if (open_request_path == nullptr || *open_request_path == '\0') {
    GTEST_SKIP() << kOpenRequestEnv << " is not set: configure with "
                 << "-DCONFIGFLUX_BIN_DIR=<directory holding the shipped "
                 << "compiler and interpreter> to run the live half";
  }
  std::string open_request_json;
  ASSERT_TRUE(ReadFile(open_request_path, &open_request_json))
      << "cannot read " << open_request_path;
  TappedCalls().clear();
  RuntimeSession session(MakeTappedLinkedApi());
  ASSERT_TRUE(session.Open(open_request_json).ok());
  ASSERT_TRUE(session.is_open());
  const std::string guard = ConfigurationId(&session, "working_configuration_id");
  ASSERT_EQ(guard.size(), 64u) << "the runtime reported no working configuration id";

  // A prefix of this process's own, so no other process on the ROS domain
  // answers these calls.
  const std::string prefix =
      "/configflux_link_proof_" + std::to_string(::getpid()) + "/runtime_control";
  auto server_node = std::make_shared<rclcpp::Node>("configflux_ros2_link_proof_server");
  auto client_node = std::make_shared<rclcpp::Node>("configflux_ros2_link_proof_client");
  RuntimeControlAdapter control_adapter(&session);
  RuntimeControlNodeAdapter node_adapter(server_node.get(), &control_adapter);
  ASSERT_TRUE(node_adapter.StartServers(prefix));
  rclcpp::executors::SingleThreadedExecutor executor;
  executor.add_node(server_node);
  executor.add_node(client_node);
  auto client =
      client_node->create_client<SetParametersAtomicallySrv>(prefix + "/set_parameters_atomically");
  ASSERT_TRUE(client->wait_for_service(std::chrono::seconds(10)));

  const auto set = [&](bool has_guard) {
    auto request = std::make_shared<SetParametersAtomicallySrv::Request>();
    request->actor = kActor;
    configflux_ros2_sdk::msg::PullUpdateWrite write;
    write.ros_parameter_name = kRosParameterName;
    write.value_type = configflux_ros2_sdk::msg::PullUpdateWrite::VALUE_TYPE_DOUBLE;
    write.double_value = kNewValue;
    request->writes.push_back(write);
    request->has_expected_working_configuration_id = has_guard;
    request->expected_working_configuration_id = guard;
    auto future = client->async_send_request(request);
    if (executor.spin_until_future_complete(future, std::chrono::seconds(30)) !=
        rclcpp::FutureReturnCode::SUCCESS) {
      ADD_FAILURE() << "set_parameters_atomically did not answer";
      return RuntimeControlResultMsg{};
    }
    return future.get()->result;
  };

  const size_t landed_calls = TappedCalls().size();
  const RuntimeControlResultMsg landed = set(true);
  ExpectTappedCallsOk("control_node_adapter", landed_calls);
  EXPECT_TRUE(landed.successful) << landed.reason << ": " << landed.response_json;
  ASSERT_EQ(TappedCalls().size(), landed_calls + 1) << "the guarded write never reached the runtime";
  EXPECT_NE(TappedCalls().back().request_json.find(
                R"("expected_working_configuration_id":")" + guard + "\""),
            std::string::npos);

  const size_t stale_calls = TappedCalls().size();
  const RuntimeControlResultMsg stale = set(true);
  EXPECT_EQ(TappedCalls().size(), stale_calls + 1) << "the stale guard never reached the runtime";
  EXPECT_FALSE(stale.successful);
  EXPECT_EQ(stale.runtime_status, "error");
  EXPECT_EQ(stale.runtime_code, "E_RUNTIME_DIRTY_INVALID");
  EXPECT_NE(stale.response_json.find("working configuration mismatch"), std::string::npos)
      << stale.response_json;

  const size_t flagless_calls = TappedCalls().size();
  const RuntimeControlResultMsg flagless = set(false);
  EXPECT_EQ(TappedCalls().size(), flagless_calls)
      << "an id without its presence flag reached the runtime";
  EXPECT_FALSE(flagless.successful);
  EXPECT_NE(flagless.reason.find("has_expected_working_configuration_id"), std::string::npos)
      << flagless.reason;

  node_adapter.StopServers();
  EXPECT_EQ(session.Close(), RuntimeSdkStatus::kOk);
}

// REQ-SDK-ROS2-011 (ADR-0073 D3, D5, D6): through the control adapter, over the
// live runtime. A direct-push pull acknowledges no upload: the upload cursor,
// read through SnapshotJson(), does not move, and the audit event the pull
// records is still pending. No reply carries the runtime snapshot, and the
// export reply is the only one that carries audit events.
TEST_F(ConfigfluxRos2LinkProofTest, PullLeavesTheUploadCursorAndOnlyTheExportCarriesAuditEvents) {
  const char* open_request_path = std::getenv(kOpenRequestEnv);
  if (open_request_path == nullptr || *open_request_path == '\0') {
    GTEST_SKIP() << kOpenRequestEnv << " is not set: configure with "
                 << "-DCONFIGFLUX_BIN_DIR=<directory holding the shipped "
                 << "compiler and interpreter> to run the live half";
  }
  std::string open_request_json;
  ASSERT_TRUE(ReadFile(open_request_path, &open_request_json))
      << "cannot read " << open_request_path;
  TappedCalls().clear();
  RuntimeSession session(MakeTappedLinkedApi());
  const RuntimeOpenResult opened = session.Open(open_request_json);
  ASSERT_TRUE(opened.ok() && session.is_open()) << opened.message << opened.open_response_json;
  EXPECT_EQ(opened.open_response_json.find("\"runtime_snapshot\""), std::string::npos);

  // A committed write gives the pull its base configuration and leaf hash.
  RuntimeControlAdapter control_adapter(&session);
  SetParametersAtomicallyServiceRequest set;
  set.context.actor = kActor;
  set.writes.push_back({kRosParameterName, kNewValue});
  ASSERT_TRUE(control_adapter.SetParametersAtomically(set).successful);
  CommitConfigurationServiceRequest commit;
  commit.context.actor = kActor;
  const RuntimeControlResult committed = control_adapter.CommitConfiguration(commit);
  const std::string committed_id =
      TopLevelField(committed.response_json, "target_configuration_id");
  ASSERT_EQ(committed_id.size(), 64u) << committed.response_json;

  // A direct push of the committed value: the committed configuration is both
  // the pull's base and its target.
  PullUpdatesActionRequest pull;
  pull.context.actor = kActor;
  pull.writes.push_back(
      {kRosParameterName, kNewValue, FirstStringField(committed.response_json, "after_leaf_hash")});
  pull.base_configuration_id = committed_id;
  pull.target_configuration_id = committed_id;
  const std::string cursor = UploadCursor(session);
  ASSERT_FALSE(cursor.empty()) << "SnapshotJson() reported no audit_uploaded_sequence";
  const RuntimeControlResult pulled = control_adapter.PullUpdatesAction(pull);
  EXPECT_EQ(UploadCursor(session), cursor) << "a direct-push pull moved the upload cursor";
  EXPECT_TRUE(control_adapter.GetSyncStatus({}).successful);
  const RuntimeControlResult exported = control_adapter.ExportPendingSyncBundle({});
  EXPECT_EQ(UploadCursor(session), cursor) << "an export moved the upload cursor";
  ExpectTappedCallsOk("control_adapter", 0);

  const std::string pushed_event = FirstStringField(pulled.response_json, "audit_event_id");
  ASSERT_FALSE(pushed_event.empty())
      << "the pull recorded no audit event: " << pulled.response_json;
  EXPECT_NE(exported.response_json.find("\"event_id\":\"" + pushed_event + "\""), std::string::npos)
      << "the pull's audit event is not pending: " << exported.response_json;
  for (const TappedCall& call : TappedCalls()) {
    const std::string command = RuntimeCommandName(call.operation);
    EXPECT_EQ(call.response_json.find("\"runtime_snapshot\""), std::string::npos) << command;
    if (call.operation != static_cast<uint32_t>(RuntimeOperation::kExportPendingSyncBundle)) {
      EXPECT_EQ(call.response_json.find("\"event_id\":\"audit-"), std::string::npos)
          << command << " carried an audit event: " << call.response_json;
    }
  }
  EXPECT_EQ(session.Close(), RuntimeSdkStatus::kOk);
}

constexpr char kServeUsage[] =
    "usage: configflux_ros2_link_proof_test [gtest flags]\n"
    "         Runs the link proof as a gtest program, as `colcon test` does.\n"
    "       configflux_ros2_link_proof_test --serve <runtime-open request>\n"
    "         Opens a live runtime session over the request and hosts the\n"
    "         runtime-control services under /configflux/runtime_control/,\n"
    "         commit_configuration and set_parameters_atomically among them,\n"
    "         until interrupted. It prints the session's\n"
    "         committed_configuration_id and working_configuration_id, then a\n"
    "         line starting `ready`. With CONFIGFLUX_BIN_DIR configured, `colcon\n"
    "         test` writes a request to\n"
    "         build/configflux_ros2_sdk/link_proof_fixture/ropen.req.json.\n";

// --serve: the link-proof node hosts the runtime-control services over a live
// session until interrupted, for `ros2 service call` by hand.
int ServeRuntimeControl(const char* open_request_path) {
  std::string open_request_json;
  if (!ReadFile(open_request_path, &open_request_json)) {
    std::cerr << "cannot read the runtime-open request " << open_request_path << std::endl;
    return 2;
  }
  RuntimeSession session(MakeLinkedRuntimeCAbiApi());
  const RuntimeOpenResult opened = session.Open(open_request_json);
  if (!opened.ok() || !session.is_open()) {
    std::cerr << "the runtime opened no session: "
              << configflux::sdk::RuntimeSdkStatusName(opened.status) << " " << opened.message
              << " " << opened.open_response_json << std::endl;
    return 1;
  }
  const std::string prefix = "configflux/runtime_control";
  rclcpp::init(0, nullptr);
  auto node = std::make_shared<rclcpp::Node>("configflux_ros2_link_proof");
  RuntimeControlAdapter control_adapter(&session);
  RuntimeControlNodeAdapter node_adapter(node.get(), &control_adapter);
  const bool serving = node_adapter.StartServers(prefix);
  if (serving) {
    std::cout << "committed_configuration_id "
              << ConfigurationId(&session, "committed_configuration_id") << "\n"
              << "working_configuration_id "
              << ConfigurationId(&session, "working_configuration_id") << "\n"
              << "serving /" << prefix << "/commit_configuration\n"
              << "serving /" << prefix << "/set_parameters_atomically\n"
              << "ready: answering until interrupted" << std::endl;
    rclcpp::spin(node);
  } else {
    std::cerr << "the runtime-control services did not start" << std::endl;
  }
  node_adapter.StopServers();
  rclcpp::shutdown();
  return serving && session.Close() == RuntimeSdkStatus::kOk ? 0 : 1;
}

}  // namespace

// The link proof is a gtest program with its own main: `--serve` makes it the
// link-proof node instead, and `--help` adds that usage to gtest's own.
int main(int argc, char** argv) {
  if (argc > 1 && std::string_view(argv[1]) == "--serve") {
    if (argc != 3) {
      std::cerr << kServeUsage;
      return 2;
    }
    return ServeRuntimeControl(argv[2]);
  }
  for (int index = 1; index < argc; ++index) {
    const std::string_view arg(argv[index]);
    if (arg == "--help" || arg == "-h" || arg == "-?" || arg == "/?") {
      std::cout << kServeUsage << std::endl;
      break;
    }
  }
  ::testing::InitGoogleTest(&argc, argv);
  return RUN_ALL_TESTS();
}
