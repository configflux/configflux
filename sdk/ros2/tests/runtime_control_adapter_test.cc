// SPDX-License-Identifier: BUSL-1.1

#include "configflux/ros2/runtime_control_adapter.h"

#include <cctype>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <limits>
#include <string>
#include <vector>

#include "configflux/sdk/protocol_version.h"

namespace {

using configflux::ros2::AtomicParameterWrite;
using configflux::ros2::CommitConfigurationServiceRequest;
using configflux::ros2::ControlOperationContext;
using configflux::ros2::ExportPendingSyncBundleServiceRequest;
using configflux::ros2::GetSyncStatusServiceRequest;
using configflux::ros2::PullUpdatesActionRequest;
using configflux::ros2::PullUpdateWrite;
using configflux::ros2::RollbackDirtyServiceRequest;
using configflux::ros2::RuntimeControlAdapter;
using configflux::ros2::RuntimeControlOutcome;
using configflux::ros2::SetParametersAtomicallyServiceRequest;
using configflux::sdk::MakeRuntimeCAbiApi;
using configflux::sdk::RuntimeAbiStatus;
using configflux::sdk::RuntimeAbiVersion;
using configflux::sdk::RuntimeCAbiApi;
using configflux::sdk::RuntimeOperation;
using configflux::sdk::RuntimeSession;
using configflux::sdk::RuntimeSessionHandle;

struct FakeSession {
  int id;
};

struct FakeRuntimeState {
  int next_session_id = 1;
  uint32_t last_operation = 0;
  std::string last_request_json;
} g_state;

char* AllocateAbiString(const std::string& value) {
  char* buffer = static_cast<char*>(std::malloc(value.size() + 1));
  if (buffer == nullptr) {
    return nullptr;
  }
  std::memcpy(buffer, value.c_str(), value.size() + 1);
  return buffer;
}

RuntimeAbiVersion FakeAbiVersion() { return RuntimeAbiVersion{2, 0, 0}; }

RuntimeAbiStatus FakeAbiHandshake(uint32_t expected_major, uint32_t expected_minor,
                                  RuntimeAbiVersion* out_version) {
  if (out_version == nullptr) {
    return RuntimeAbiStatus::kNullPointer;
  }
  *out_version = FakeAbiVersion();
  if (expected_major != 2 || expected_minor > 0) {
    return RuntimeAbiStatus::kVersionMismatch;
  }
  return RuntimeAbiStatus::kOk;
}

RuntimeAbiStatus FakeSessionOpen(const char* runtime_open_request_json,
                                 RuntimeSessionHandle** out_handle,
                                 char** out_response_json) {
  if (runtime_open_request_json == nullptr || out_handle == nullptr ||
      out_response_json == nullptr) {
    return RuntimeAbiStatus::kNullPointer;
  }
  *out_handle = nullptr;
  *out_response_json = nullptr;

  auto* session = new FakeSession;
  session->id = g_state.next_session_id++;
  *out_handle = reinterpret_cast<RuntimeSessionHandle*>(session);
  *out_response_json = AllocateAbiString(R"({"status":"ok"})");
  if (*out_response_json == nullptr) {
    delete session;
    *out_handle = nullptr;
    return RuntimeAbiStatus::kInternalError;
  }
  return RuntimeAbiStatus::kOk;
}

RuntimeAbiStatus FakeSessionExecuteJson(RuntimeSessionHandle* handle,
                                        uint32_t operation,
                                        const char* request_json,
                                        char** out_response_json) {
  if (handle == nullptr) {
    return RuntimeAbiStatus::kInvalidHandle;
  }
  if (request_json == nullptr || out_response_json == nullptr) {
    return RuntimeAbiStatus::kNullPointer;
  }
  *out_response_json = nullptr;

  const std::string request(request_json);
  g_state.last_operation = operation;
  g_state.last_request_json = request;

  std::string response;
  if (operation == static_cast<uint32_t>(RuntimeOperation::kCommitConfiguration)) {
    if (request.find(R"("actor":"reject.commit")") != std::string::npos) {
      response =
          R"({"status":"error","diagnostics":{"diagnostics":[{"code":"E_RUNTIME_SYNC_BASE_MISMATCH"}]}})";
    } else {
      response = R"({"status":"ok","commit_id":"commit-1"})";
    }
  } else if (operation ==
             static_cast<uint32_t>(RuntimeOperation::kSetParametersAtomically)) {
    response = R"({"status":"ok","applied_count":2})";
  } else if (operation ==
             static_cast<uint32_t>(RuntimeOperation::kRollbackDirty)) {
    response =
        R"({"status":"ok","rolled_back_paths":["component.thermal_control.param.max_rpm"]})";
  } else if (operation == static_cast<uint32_t>(RuntimeOperation::kPullUpdates)) {
    if (request.find("missing_status") != std::string::npos) {
      response = R"({"applied_paths":[]})";
    } else {
      response =
          R"({"status":"ok","applied_paths":["component.thermal_control.param.max_rpm"]})";
    }
  } else if (operation ==
             static_cast<uint32_t>(RuntimeOperation::kGetSyncStatus)) {
    response = R"({"status":"ok","sync_status":{"sync_state":"idle"}})";
  } else if (operation ==
             static_cast<uint32_t>(RuntimeOperation::kExportPendingSyncBundle)) {
    response = R"({"status":"ok","bundle":{"bundle_id":"offline-sync-1"}})";
  } else {
    response = R"({"status":"error","code":"E_RUNTIME_UNSUPPORTED_OPERATION"})";
  }

  *out_response_json = AllocateAbiString(response);
  if (*out_response_json == nullptr) {
    return RuntimeAbiStatus::kInternalError;
  }
  return RuntimeAbiStatus::kOk;
}

RuntimeAbiStatus FakeSessionSnapshotJson(const RuntimeSessionHandle* handle,
                                         char** out_snapshot_json) {
  if (handle == nullptr) {
    return RuntimeAbiStatus::kInvalidHandle;
  }
  if (out_snapshot_json == nullptr) {
    return RuntimeAbiStatus::kNullPointer;
  }
  *out_snapshot_json = AllocateAbiString(R"({"snapshot":"ok"})");
  if (*out_snapshot_json == nullptr) {
    return RuntimeAbiStatus::kInternalError;
  }
  return RuntimeAbiStatus::kOk;
}

RuntimeAbiStatus FakeSessionClose(RuntimeSessionHandle* handle) {
  if (handle == nullptr) {
    return RuntimeAbiStatus::kInvalidHandle;
  }
  delete reinterpret_cast<FakeSession*>(handle);
  return RuntimeAbiStatus::kOk;
}

void FakeStringFree(char* value) { std::free(value); }

RuntimeCAbiApi FakeApi() {
  return MakeRuntimeCAbiApi(
      &FakeAbiVersion, &FakeAbiHandshake, &FakeSessionOpen,
      &FakeSessionExecuteJson, &FakeSessionSnapshotJson, &FakeSessionClose,
      &FakeStringFree);
}

void ResetFakeState() {
  g_state.next_session_id = 1;
  g_state.last_operation = 0;
  g_state.last_request_json.clear();
}

#define CHECK_TRUE(expr)                                                        \
  do {                                                                          \
    if (!(expr)) {                                                              \
      std::cerr << "check failed at " << __FILE__ << ":" << __LINE__ << ": "   \
                << #expr << std::endl;                                          \
      return false;                                                             \
    }                                                                           \
  } while (false)

#define CHECK_EQ(lhs, rhs) CHECK_TRUE((lhs) == (rhs))

// True when the request opens with its own schema_version, as the adapters
// build it, and every schema_version it carries is the header's version.
bool CarriesOnlyTheProtocolSchemaVersion(const std::string& request_json) {
  const std::string key = R"("schema_version":)";
  const std::string expected = std::to_string(configflux::sdk::kProtocolSchemaVersion);
  if (request_json.rfind("{" + key, 0) != 0) {
    return false;
  }
  for (size_t pos = request_json.find(key); pos != std::string::npos;
       pos = request_json.find(key, pos + key.size())) {
    const size_t digits_begin = pos + key.size();
    size_t digits_end = digits_begin;
    while (digits_end < request_json.size() &&
           std::isdigit(static_cast<unsigned char>(request_json[digits_end])) != 0) {
      ++digits_end;
    }
    if (request_json.compare(digits_begin, digits_end - digits_begin, expected) != 0) {
      return false;
    }
  }
  return true;
}

// Prints the request the fake ABI received last on one line, named by the
// runtime CLI command that accepts it, so a black-box check can replay it
// through the runtime binary; then checks its schema_version.
bool LogAndCheckLastRequest(const char* runtime_command) {
  std::cout << "CONTROL_ADAPTER_REQUEST op=" << runtime_command
            << " json=" << g_state.last_request_json << std::endl;
  return CarriesOnlyTheProtocolSchemaVersion(g_state.last_request_json);
}

bool TestCommitConfigurationMapsRuntimeV2Request() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);
  CommitConfigurationServiceRequest request;
  request.context = ControlOperationContext{
      .actor = "ros2.commit_service",
      .reason = std::optional<std::string>("operator commit"),
  };
  request.expected_base_configuration_id = "abc123";
  request.changed_ros_parameter_hints = {
      "thermal_control.max_rpm",
      "component.thermal_control.param.control_driver",
  };

  const auto result = adapter.CommitConfiguration(request);
  CHECK_EQ(result.status, configflux::sdk::RuntimeSdkStatus::kOk);
  CHECK_EQ(result.outcome, RuntimeControlOutcome::kOk);
  CHECK_TRUE(result.successful);
  CHECK_EQ(g_state.last_operation,
           static_cast<uint32_t>(RuntimeOperation::kCommitConfiguration));
  CHECK_TRUE(g_state.last_request_json.find(R"("actor":"ros2.commit_service")") !=
             std::string::npos);
  CHECK_TRUE(g_state.last_request_json.find(R"("expected_base_configuration_id":"abc123")") !=
             std::string::npos);
  CHECK_TRUE(g_state.last_request_json.find(
                 R"("changed_paths_hint":["component.thermal_control.param.max_rpm","component.thermal_control.param.control_driver"])") !=
             std::string::npos);

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

bool TestCommitConfigurationForwardsPresentExpectedBaseIdAsSent() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);
  CommitConfigurationServiceRequest blank_request;
  blank_request.context.actor = "ros2.commit_service";
  blank_request.expected_base_configuration_id = std::string();

  const auto blank_result = adapter.CommitConfiguration(blank_request);
  CHECK_EQ(blank_result.status, configflux::sdk::RuntimeSdkStatus::kOk);
  CHECK_EQ(g_state.last_operation,
           static_cast<uint32_t>(RuntimeOperation::kCommitConfiguration));
  CHECK_TRUE(g_state.last_request_json.find(R"("expected_base_configuration_id":"")") !=
             std::string::npos);

  CommitConfigurationServiceRequest absent_request;
  absent_request.context.actor = "ros2.commit_service";

  const auto absent_result = adapter.CommitConfiguration(absent_request);
  CHECK_EQ(absent_result.status, configflux::sdk::RuntimeSdkStatus::kOk);
  CHECK_EQ(g_state.last_operation,
           static_cast<uint32_t>(RuntimeOperation::kCommitConfiguration));
  CHECK_TRUE(g_state.last_request_json.find("expected_base_configuration_id") ==
             std::string::npos);

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

// ADR-0065 D10 (REQ-SDK-ROS2-007): an atomic set maps each write by ROS
// parameter name to the runtime's path and value, and carries the working
// configuration guard under the commit guard's presence rule: unset sends no
// field, and a set value, blank included, is forwarded exactly as sent.
bool TestSetParametersAtomicallyForwardsPresentGuardAsSent() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);
  SetParametersAtomicallyServiceRequest request;
  request.writes = {
      AtomicParameterWrite{.ros_parameter_name = "thermal_control.max_rpm",
                           .value = int64_t{4700}},
      AtomicParameterWrite{.ros_parameter_name = "thermal_control.mode",
                           .value = std::string("eco")},
  };

  const auto unguarded = adapter.SetParametersAtomically(request);
  CHECK_EQ(unguarded.status, configflux::sdk::RuntimeSdkStatus::kOk);
  CHECK_TRUE(unguarded.successful);
  CHECK_EQ(g_state.last_operation,
           static_cast<uint32_t>(RuntimeOperation::kSetParametersAtomically));
  CHECK_TRUE(g_state.last_request_json.find(
                 R"("writes":[{"path":"component.thermal_control.param.max_rpm","value":4700},{"path":"component.thermal_control.param.mode","value":"eco"}])") !=
             std::string::npos);
  CHECK_TRUE(g_state.last_request_json.find(R"("actor":"ros2.set_parameters_atomically")") !=
             std::string::npos);
  CHECK_TRUE(g_state.last_request_json.find("expected_working_configuration_id") ==
             std::string::npos);

  request.expected_working_configuration_id = std::string();
  CHECK_TRUE(adapter.SetParametersAtomically(request).successful);
  CHECK_TRUE(g_state.last_request_json.find(R"("expected_working_configuration_id":"")") !=
             std::string::npos);

  request.expected_working_configuration_id = "abc123";
  CHECK_TRUE(adapter.SetParametersAtomically(request).successful);
  CHECK_TRUE(g_state.last_request_json.find(R"("expected_working_configuration_id":"abc123")") !=
             std::string::npos);

  // A value the runtime cannot represent never reaches it.
  ResetFakeState();
  request.writes = {AtomicParameterWrite{.ros_parameter_name = "thermal_control.max_rpm",
                                         .value = std::numeric_limits<double>::infinity()}};
  const auto non_finite = adapter.SetParametersAtomically(request);
  CHECK_EQ(non_finite.status, configflux::sdk::RuntimeSdkStatus::kInvalidArgument);
  CHECK_TRUE(!non_finite.successful);
  CHECK_TRUE(non_finite.reason.find("non-finite double") != std::string::npos);
  CHECK_EQ(g_state.last_operation, static_cast<uint32_t>(0));

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

bool TestRollbackDirtySubsetConvertsRosNames() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);
  RollbackDirtyServiceRequest request;
  request.context.actor = "ros2.rollback_service";
  request.rollback_ros_parameter_names = {"thermal_control.max_rpm"};

  const auto result = adapter.RollbackDirty(request);
  CHECK_EQ(result.status, configflux::sdk::RuntimeSdkStatus::kOk);
  CHECK_EQ(result.outcome, RuntimeControlOutcome::kOk);
  CHECK_TRUE(result.successful);
  CHECK_EQ(g_state.last_operation,
           static_cast<uint32_t>(RuntimeOperation::kRollbackDirty));
  CHECK_TRUE(g_state.last_request_json.find(R"("mode":"subset")") !=
             std::string::npos);
  CHECK_TRUE(g_state.last_request_json.find(
                 R"("paths":["component.thermal_control.param.max_rpm"])") !=
             std::string::npos);

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

bool TestGetSyncStatusMapsService() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);
  auto status_result = adapter.GetSyncStatus(GetSyncStatusServiceRequest{});
  CHECK_EQ(status_result.status, configflux::sdk::RuntimeSdkStatus::kOk);
  CHECK_EQ(status_result.outcome, RuntimeControlOutcome::kOk);
  CHECK_TRUE(status_result.successful);
  CHECK_EQ(g_state.last_operation,
           static_cast<uint32_t>(RuntimeOperation::kGetSyncStatus));

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

bool TestPullUpdatesActionSupportsOfflineReconcileShape() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);
  PullUpdatesActionRequest request;
  request.context.reason = "apply offline bundle";
  request.base_configuration_id =
      "base-config-id-11111111111111111111111111111111";
  request.target_configuration_id =
      "target-config-id-222222222222222222222222222222";
  request.writes = {
      PullUpdateWrite{
          .ros_parameter_name = "thermal_control.max_rpm",
          .value = 4700LL,
          .before_leaf_hash = std::optional<std::string>("aabb"),
          .after_leaf_hash = std::optional<std::string>("ccdd"),
      },
  };

  const auto result = adapter.PullUpdatesAction(request);
  CHECK_EQ(result.status, configflux::sdk::RuntimeSdkStatus::kOk);
  CHECK_EQ(result.outcome, RuntimeControlOutcome::kOk);
  CHECK_TRUE(result.successful);
  CHECK_EQ(g_state.last_operation,
           static_cast<uint32_t>(RuntimeOperation::kPullUpdates));
  CHECK_TRUE(g_state.last_request_json.find(R"("actor":"ros2.reconcile_offline")") !=
             std::string::npos);
  CHECK_TRUE(g_state.last_request_json.find(R"("source":"direct_push")") !=
             std::string::npos);
  CHECK_TRUE(g_state.last_request_json.find(
                 R"("path":"component.thermal_control.param.max_rpm")") !=
             std::string::npos);
  CHECK_TRUE(g_state.last_request_json.find(R"("backend_connected":false)") !=
             std::string::npos);

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

bool TestControlCharactersAreEscapedInRequestPayloads() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);

  std::string actor = "ops";
  actor.push_back('\x01');
  actor.append("controller");
  std::string reason = "line";
  reason.push_back('\x1f');
  reason.append("separator");

  CommitConfigurationServiceRequest commit_request;
  commit_request.context.actor = actor;
  commit_request.context.reason = reason;

  const auto commit_result = adapter.CommitConfiguration(commit_request);
  CHECK_EQ(commit_result.status, configflux::sdk::RuntimeSdkStatus::kOk);
  CHECK_EQ(commit_result.outcome, RuntimeControlOutcome::kOk);
  CHECK_TRUE(commit_result.successful);
  CHECK_TRUE(
      g_state.last_request_json.find(R"("actor":"ops\u0001controller")") !=
      std::string::npos);
  CHECK_TRUE(
      g_state.last_request_json.find(R"("reason":"line\u001fseparator")") !=
      std::string::npos);

  std::string control_value = "auto";
  control_value.push_back('\x1e');
  control_value.append("mode");

  PullUpdatesActionRequest pull_request;
  pull_request.writes = {
      PullUpdateWrite{
          .ros_parameter_name = "thermal_control.control_driver",
          .value = control_value,
      },
  };

  const auto pull_result = adapter.PullUpdatesAction(pull_request);
  CHECK_EQ(pull_result.status, configflux::sdk::RuntimeSdkStatus::kOk);
  CHECK_EQ(pull_result.outcome, RuntimeControlOutcome::kOk);
  CHECK_TRUE(pull_result.successful);
  CHECK_TRUE(
      g_state.last_request_json.find(R"("value":"auto\u001emode")") !=
      std::string::npos);

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

bool TestRuntimeErrorClassificationExtractsRuntimeCode() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);
  CommitConfigurationServiceRequest request;
  request.context.actor = "reject.commit";

  const auto result = adapter.CommitConfiguration(request);
  CHECK_EQ(result.status, configflux::sdk::RuntimeSdkStatus::kOk);
  CHECK_EQ(result.outcome, RuntimeControlOutcome::kRuntimeError);
  CHECK_TRUE(!result.successful);
  CHECK_EQ(result.runtime_code, "E_RUNTIME_SYNC_BASE_MISMATCH");

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

bool TestMalformedRuntimePrefixPathHintIsRejected() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);
  CommitConfigurationServiceRequest request;
  request.changed_ros_parameter_hints = {"component.only_prefix"};

  const auto result = adapter.CommitConfiguration(request);
  CHECK_EQ(result.status, configflux::sdk::RuntimeSdkStatus::kInvalidArgument);
  CHECK_EQ(result.outcome, RuntimeControlOutcome::kTransportError);
  CHECK_TRUE(!result.successful);
  CHECK_TRUE(result.reason.find("invalid changed path hint") != std::string::npos);
  CHECK_EQ(g_state.last_operation, static_cast<uint32_t>(0));

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

bool TestInvalidResponseClassificationIsDeterministic() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);
  PullUpdatesActionRequest request;
  request.context.actor = "missing_status";

  const auto result = adapter.PullUpdatesAction(request);
  CHECK_EQ(result.status, configflux::sdk::RuntimeSdkStatus::kInvalidJson);
  CHECK_EQ(result.outcome, RuntimeControlOutcome::kInvalidResponse);
  CHECK_TRUE(!result.successful);

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

bool TestPullUpdatesRejectsNonFiniteDoubles() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);
  PullUpdatesActionRequest request;
  request.writes = {
      PullUpdateWrite{
          .ros_parameter_name = "thermal_control.max_rpm",
          .value = std::numeric_limits<double>::quiet_NaN(),
      },
  };

  const auto nan_result = adapter.PullUpdatesAction(request);
  CHECK_EQ(nan_result.status, configflux::sdk::RuntimeSdkStatus::kInvalidArgument);
  CHECK_EQ(nan_result.outcome, RuntimeControlOutcome::kTransportError);
  CHECK_TRUE(!nan_result.successful);
  CHECK_TRUE(nan_result.reason.find("non-finite double") != std::string::npos);
  CHECK_EQ(g_state.last_operation, static_cast<uint32_t>(0));

  request.writes[0].value = std::numeric_limits<double>::infinity();
  const auto inf_result = adapter.PullUpdatesAction(request);
  CHECK_EQ(inf_result.status, configflux::sdk::RuntimeSdkStatus::kInvalidArgument);
  CHECK_EQ(inf_result.outcome, RuntimeControlOutcome::kTransportError);
  CHECK_TRUE(!inf_result.successful);
  CHECK_TRUE(inf_result.reason.find("non-finite double") != std::string::npos);
  CHECK_EQ(g_state.last_operation, static_cast<uint32_t>(0));

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

bool TestExportPendingSyncBundleMapsOfflineWorkflow() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());

  RuntimeControlAdapter adapter(&session);

  ExportPendingSyncBundleServiceRequest export_request;
  export_request.max_audit_events = 64;
  const auto export_result = adapter.ExportPendingSyncBundle(export_request);
  CHECK_EQ(export_result.status, configflux::sdk::RuntimeSdkStatus::kOk);
  CHECK_EQ(export_result.outcome, RuntimeControlOutcome::kOk);
  CHECK_TRUE(export_result.successful);
  CHECK_EQ(g_state.last_operation,
           static_cast<uint32_t>(RuntimeOperation::kExportPendingSyncBundle));
  CHECK_TRUE(g_state.last_request_json.find(R"("max_audit_events":64)") !=
             std::string::npos);

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

// ADR-0065 D5 (REQ-SDK-ROS2-005): every request the control adapter builds takes
// schema_version from configflux/sdk/protocol_version.h, the header rendered
// from the runtime's own constant. The shipped adapters once carried a copy the
// release runtime no longer accepted, so it rejected every request they built.
bool TestSchemaVersionComesFromProtocolHeader() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());
  RuntimeControlAdapter adapter(&session);

  CommitConfigurationServiceRequest commit_request;
  commit_request.context.actor = "ros2.commit_service";
  CHECK_TRUE(adapter.CommitConfiguration(commit_request).successful);
  CHECK_TRUE(LogAndCheckLastRequest("commit-configuration"));

  SetParametersAtomicallyServiceRequest atomic_request;
  atomic_request.writes = {AtomicParameterWrite{
      .ros_parameter_name = "thermal_control.max_rpm", .value = int64_t{4700}}};
  CHECK_TRUE(adapter.SetParametersAtomically(atomic_request).successful);
  CHECK_TRUE(LogAndCheckLastRequest("set-parameters-atomically"));

  CHECK_TRUE(adapter.RollbackDirty(RollbackDirtyServiceRequest{}).successful);
  CHECK_TRUE(LogAndCheckLastRequest("rollback-dirty"));

  CHECK_TRUE(adapter.PullUpdatesAction(PullUpdatesActionRequest{}).successful);
  CHECK_TRUE(LogAndCheckLastRequest("pull-updates"));

  CHECK_TRUE(adapter.GetSyncStatus(GetSyncStatusServiceRequest{}).successful);
  CHECK_TRUE(LogAndCheckLastRequest("get-sync-status"));

  CHECK_TRUE(adapter.ExportPendingSyncBundle(ExportPendingSyncBundleServiceRequest{}).successful);
  CHECK_TRUE(LogAndCheckLastRequest("export-pending-sync-bundle"));

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

// ADR-0073 D3 (REQ-SDK-ROS2-009): a pull is a direct push and nothing else. The
// adapter tells the runtime no backend was reached, so the writes apply as a
// local push and leave the audit upload cursor where it was.
bool TestPullUpdatesIsDirectPushOnly() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());
  RuntimeControlAdapter adapter(&session);

  PullUpdatesActionRequest request;
  request.full_snapshot = true;
  request.writes = {PullUpdateWrite{.ros_parameter_name = "thermal_control.max_rpm",
                                    .value = int64_t{4700}}};
  CHECK_TRUE(adapter.PullUpdatesAction(request).successful);
  CHECK_EQ(g_state.last_operation, static_cast<uint32_t>(RuntimeOperation::kPullUpdates));
  const std::string& sent = g_state.last_request_json;
  CHECK_TRUE(sent.find(R"(,"backend_connected":false,"source":"direct_push",)") !=
             std::string::npos);
  CHECK_TRUE(sent.find(R"("backend_connected":true)") == std::string::npos);
  CHECK_TRUE(sent.find(R"("source":"backend")") == std::string::npos);
  CHECK_TRUE(sent.find("pending_update_summary") == std::string::npos);
  CHECK_TRUE(sent.find(R"("actor":"ros2.reconcile_offline")") != std::string::npos);
  CHECK_TRUE(sent.find(R"("full_snapshot":true)") != std::string::npos);

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

// ADR-0073 D4 (REQ-SDK-ROS2-010): no request carries a runtime_snapshot key, and
// caller text reaches the runtime only inside an escaped JSON string. The
// session supplies its own snapshot, so the adapter has none to forward, and
// text spliced in raw became request fields of the caller's choosing.
bool TestRequestsCarryNoSnapshotAndOnlyEscapedCallerText() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  CHECK_TRUE(session.Open(R"({"open":"ok"})").ok());
  RuntimeControlAdapter adapter(&session);

  const std::string hostile = R"(ops","intent":"compensating)";
  const std::string escaped = R"(ops\",\"intent\":\"compensating)";
  std::vector<std::string> sent;

  CommitConfigurationServiceRequest commit_request;
  commit_request.context = ControlOperationContext{.actor = hostile, .reason = hostile};
  commit_request.expected_base_configuration_id = hostile;
  CHECK_TRUE(adapter.CommitConfiguration(commit_request).successful);
  sent.push_back(g_state.last_request_json);

  SetParametersAtomicallyServiceRequest atomic_request;
  atomic_request.context = ControlOperationContext{.actor = hostile, .reason = hostile};
  atomic_request.writes = {
      AtomicParameterWrite{.ros_parameter_name = "thermal_control.mode", .value = hostile}};
  atomic_request.expected_working_configuration_id = hostile;
  CHECK_TRUE(adapter.SetParametersAtomically(atomic_request).successful);
  sent.push_back(g_state.last_request_json);

  RollbackDirtyServiceRequest rollback_request;
  rollback_request.context = ControlOperationContext{.actor = hostile, .reason = hostile};
  CHECK_TRUE(adapter.RollbackDirty(rollback_request).successful);
  sent.push_back(g_state.last_request_json);

  PullUpdatesActionRequest pull_request;
  pull_request.context = ControlOperationContext{.actor = hostile, .reason = hostile};
  pull_request.writes = {PullUpdateWrite{.ros_parameter_name = "thermal_control.mode",
                                         .value = hostile,
                                         .before_leaf_hash = hostile,
                                         .after_leaf_hash = hostile}};
  pull_request.base_configuration_id = hostile;
  pull_request.target_configuration_id = hostile;
  CHECK_TRUE(adapter.PullUpdatesAction(pull_request).successful);
  sent.push_back(g_state.last_request_json);

  CHECK_TRUE(adapter.GetSyncStatus(GetSyncStatusServiceRequest{}).successful);
  sent.push_back(g_state.last_request_json);

  ExportPendingSyncBundleServiceRequest export_request;
  export_request.max_audit_events = 8;
  CHECK_TRUE(adapter.ExportPendingSyncBundle(export_request).successful);
  sent.push_back(g_state.last_request_json);
  CHECK_TRUE(sent.back().find(R"("max_audit_events":8)") != std::string::npos);

  for (const std::string& request : sent) {
    CHECK_TRUE(request.find("runtime_snapshot") == std::string::npos);
    CHECK_TRUE(request.find(R"(,"intent")") == std::string::npos);
    CHECK_TRUE(CarriesOnlyTheProtocolSchemaVersion(request));
  }
  // Commit, atomic set, rollback and pull take caller text, and carry it escaped.
  for (size_t i = 0; i < 4; ++i) {
    CHECK_TRUE(sent[i].find(R"("actor":")" + escaped + R"(")") != std::string::npos);
    CHECK_TRUE(sent[i].find(R"("reason":")" + escaped + R"(")") != std::string::npos);
  }

  CHECK_EQ(session.Close(), configflux::sdk::RuntimeSdkStatus::kOk);
  return true;
}

}  // namespace

int main() {
  bool ok = true;
  ok = TestCommitConfigurationMapsRuntimeV2Request() && ok;
  ok = TestCommitConfigurationForwardsPresentExpectedBaseIdAsSent() && ok;
  ok = TestSetParametersAtomicallyForwardsPresentGuardAsSent() && ok;
  ok = TestRollbackDirtySubsetConvertsRosNames() && ok;
  ok = TestGetSyncStatusMapsService() && ok;
  ok = TestPullUpdatesActionSupportsOfflineReconcileShape() && ok;
  ok = TestControlCharactersAreEscapedInRequestPayloads() && ok;
  ok = TestRuntimeErrorClassificationExtractsRuntimeCode() && ok;
  ok = TestMalformedRuntimePrefixPathHintIsRejected() && ok;
  ok = TestInvalidResponseClassificationIsDeterministic() && ok;
  ok = TestPullUpdatesRejectsNonFiniteDoubles() && ok;
  ok = TestExportPendingSyncBundleMapsOfflineWorkflow() && ok;
  ok = TestSchemaVersionComesFromProtocolHeader() && ok;
  ok = TestPullUpdatesIsDirectPushOnly() && ok;
  ok = TestRequestsCarryNoSnapshotAndOnlyEscapedCallerText() && ok;

  if (!ok) {
    std::cerr << "runtime_control_adapter_test failed" << std::endl;
    return 1;
  }
  std::cout << "runtime_control_adapter_test passed" << std::endl;
  return 0;
}
