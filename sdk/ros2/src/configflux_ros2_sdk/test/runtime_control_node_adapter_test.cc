// SPDX-License-Identifier: BUSL-1.1

#include "configflux/ros2/runtime_control_adapter.h"
#include "configflux/ros2/runtime_control_node_adapter.h"

#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <map>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#include "gtest/gtest.h"
#include "rclcpp/rclcpp.hpp"
#include "rclcpp_action/rclcpp_action.hpp"

namespace {

using configflux::ros2::RuntimeControlAdapter;
using configflux::ros2::RuntimeControlNodeAdapter;
using configflux::sdk::MakeRuntimeCAbiApi;
using configflux::sdk::RuntimeAbiStatus;
using configflux::sdk::RuntimeAbiVersion;
using configflux::sdk::RuntimeCAbiApi;
using configflux::sdk::RuntimeOperation;
using configflux::sdk::RuntimeSdkStatus;
using configflux::sdk::RuntimeSession;
using configflux::sdk::RuntimeSessionHandle;
using RuntimeControlResultMsg = configflux_ros2_sdk::msg::RuntimeControlResult;
using PullUpdateWriteMsg = configflux_ros2_sdk::msg::PullUpdateWrite;

struct FakeSession {
  int id = 0;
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

// The fake runtime's current configuration identity, committed and working.
const std::string kCurrentConfigurationId(64, 'c');

// The runtime's compare-and-swap gates, as far as these tests need them: a
// guard the request carries must be well formed (here: not blank) and equal
// the current identity. Returns the code the runtime refuses with, or "".
std::string GuardRefusalCode(const std::string& request, const std::string& field,
                             const char* malformed_code, const char* mismatch_code) {
  const std::string key = "\"" + field + "\":\"";
  const size_t at = request.find(key);
  if (at == std::string::npos) {
    return "";
  }
  const size_t begin = at + key.size();
  const std::string value = request.substr(begin, request.find('"', begin) - begin);
  if (value.empty()) {
    return malformed_code;
  }
  return value == kCurrentConfigurationId ? "" : mismatch_code;
}

std::string RefusalResponse(const std::string& code) {
  return R"({"status":"error","diagnostics":{"diagnostics":[{"code":")" + code + R"("}]}})";
}

// Holds the fake's pull while armed, so a cancel or a stop arrives with the
// runtime call in flight.
struct PullGate {
  std::mutex mutex;
  std::condition_variable changed;
  bool armed = false;
  bool entered = false;
  bool released = false;
  bool returned = false;
} g_pull_gate;

void ReleasePullGate() {
  std::lock_guard<std::mutex> lock(g_pull_gate.mutex);
  g_pull_gate.released = true;
  g_pull_gate.changed.notify_all();
}

void HoldWhileArmed() {
  std::unique_lock<std::mutex> lock(g_pull_gate.mutex);
  if (!g_pull_gate.armed) {
    return;
  }
  g_pull_gate.entered = true;
  g_pull_gate.changed.notify_all();
  g_pull_gate.changed.wait_for(lock, std::chrono::seconds(10),
                               [] { return g_pull_gate.released; });
  g_pull_gate.returned = true;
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

  g_state.last_operation = operation;
  g_state.last_request_json = request_json;

  std::string response;
  if (operation == static_cast<uint32_t>(RuntimeOperation::kCommitConfiguration)) {
    const std::string code =
        GuardRefusalCode(request_json, "expected_base_configuration_id",
                         "E_RUNTIME_COMMIT_INVALID", "E_RUNTIME_COMMIT_BASE_MISMATCH");
    response = code.empty() ? R"({"status":"ok","commit_id":"commit-1"})"
                            : RefusalResponse(code);
  } else if (operation ==
             static_cast<uint32_t>(RuntimeOperation::kSetParametersAtomically)) {
    // One code for both faults, as the runtime answers this operation.
    const std::string code =
        GuardRefusalCode(request_json, "expected_working_configuration_id",
                         "E_RUNTIME_DIRTY_INVALID", "E_RUNTIME_DIRTY_INVALID");
    response = code.empty() ? R"({"status":"ok","applied_count":1})" : RefusalResponse(code);
  } else if (operation == static_cast<uint32_t>(RuntimeOperation::kRollbackDirty)) {
    response = R"({"status":"ok","rolled_back_paths":["component.thermal_control.param.max_rpm"]})";
  } else if (operation == static_cast<uint32_t>(RuntimeOperation::kPullUpdates)) {
    HoldWhileArmed();
    response = R"({"status":"ok","applied_paths":["component.thermal_control.param.max_rpm"]})";
  } else if (operation == static_cast<uint32_t>(RuntimeOperation::kGetSyncStatus)) {
    response = R"({"status":"ok","sync_status":{"sync_state":"idle"}})";
  } else if (operation ==
             static_cast<uint32_t>(RuntimeOperation::kExportPendingSyncBundle)) {
    response = R"({"status":"ok","bundle":{"bundle_id":"offline-1"}})";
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
  g_pull_gate.armed = false;
  g_pull_gate.entered = false;
  g_pull_gate.released = false;
  g_pull_gate.returned = false;
}

std::shared_ptr<rclcpp::Node> MakeNode(const std::string& name) {
  rclcpp::NodeOptions options;
  options.start_parameter_services(false);
  options.start_parameter_event_publisher(false);
  return std::make_shared<rclcpp::Node>(name, options);
}

class RuntimeControlNodeAdapterTest : public ::testing::Test {
 protected:
  static void SetUpTestSuite() {
    if (rclcpp::ok()) {
      return;
    }
    int argc = 0;
    char** argv = nullptr;
    rclcpp::init(argc, argv);
  }

  static void TearDownTestSuite() {
    if (rclcpp::ok()) {
      rclcpp::shutdown();
    }
  }

  void SetUp() override {
    ResetFakeState();

    session_ = std::make_unique<RuntimeSession>(FakeApi());
    ASSERT_TRUE(session_->Open(R"({"open":"ok"})").ok());

    server_node_ = MakeNode("runtime_control_server");
    client_node_ = MakeNode("runtime_control_client");

    runtime_adapter_ = std::make_unique<RuntimeControlAdapter>(session_.get());
    node_adapter_ = std::make_unique<RuntimeControlNodeAdapter>(
        server_node_.get(), runtime_adapter_.get());

    ASSERT_TRUE(node_adapter_->StartServers("/configflux/runtime_control"));

    executor_.add_node(server_node_);
    executor_.add_node(client_node_);
  }

  void TearDown() override {
    executor_.remove_node(client_node_);
    executor_.remove_node(server_node_);

    node_adapter_.reset();
    runtime_adapter_.reset();

    if (session_ != nullptr) {
      EXPECT_EQ(session_->Close(), RuntimeSdkStatus::kOk);
    }
    session_.reset();

    client_node_.reset();
    server_node_.reset();
  }

  template <typename ClientT>
  void WaitForService(const typename rclcpp::Client<ClientT>::SharedPtr& client) {
    const auto deadline = std::chrono::steady_clock::now() +
                          std::chrono::seconds(2);
    while (!client->wait_for_service(std::chrono::milliseconds(50))) {
      executor_.spin_some();
      ASSERT_LT(std::chrono::steady_clock::now(), deadline)
          << "service did not become available";
    }
  }

  template <typename FutureT>
  void WaitForFuture(FutureT& future) {
    const auto status = executor_.spin_until_future_complete(
        future, std::chrono::seconds(2));
    ASSERT_EQ(status, rclcpp::FutureReturnCode::SUCCESS);
  }

  // One service call; the result it answered, or an empty one once a fatal
  // failure is recorded (so a lost response never blocks on get()).
  template <typename SrvT>
  RuntimeControlResultMsg Call(const typename rclcpp::Client<SrvT>::SharedPtr& client,
                               std::shared_ptr<typename SrvT::Request> request) {
    auto future = client->async_send_request(request);
    WaitForFuture(future);
    if (HasFatalFailure()) {
      return RuntimeControlResultMsg{};
    }
    return future.get()->result;
  }

  // Holds a pull goal's runtime call, runs `stop` on another thread, and
  // checks that `stop` returns only once the call has returned. Runs
  // `while_stopping`, if given, while `stop` waits for the call.
  void StopWhileAPullIsHeld(const std::function<void()>& stop,
                            const std::function<void()>& while_stopping = {}) {
    using PullAction = RuntimeControlNodeAdapter::PullUpdatesAction;
    auto action_client = rclcpp_action::create_client<PullAction>(
        client_node_, "/configflux/runtime_control/pull_updates");
    ASSERT_TRUE(action_client->wait_for_action_server(std::chrono::seconds(2)));
    g_pull_gate.armed = true;
    struct GateRelease {
      ~GateRelease() { ReleasePullGate(); }
    } gate_release;
    auto send_goal_future = action_client->async_send_goal(PullAction::Goal{});
    WaitForFuture(send_goal_future);
    if (HasFatalFailure()) {
      return;
    }
    ASSERT_NE(send_goal_future.get(), nullptr);
    std::unique_lock<std::mutex> lock(g_pull_gate.mutex);
    ASSERT_TRUE(g_pull_gate.changed.wait_for(lock, std::chrono::seconds(5),
                                             [] { return g_pull_gate.entered; }));
    bool stopping = false;
    bool stopped = false;
    bool call_had_returned = false;
    std::thread stopper([&] {
      {
        std::lock_guard<std::mutex> stopper_lock(g_pull_gate.mutex);
        stopping = true;
        g_pull_gate.changed.notify_all();
      }
      stop();
      std::lock_guard<std::mutex> stopper_lock(g_pull_gate.mutex);
      stopped = true;
      call_had_returned = g_pull_gate.returned;
      g_pull_gate.changed.notify_all();
    });
    g_pull_gate.changed.wait(lock, [&] { return stopping; });
    EXPECT_FALSE(g_pull_gate.changed.wait_for(lock, std::chrono::milliseconds(500),
                                              [&] { return stopped; }))
        << "stopping returned while the goal's runtime call was still held";
    if (while_stopping) {
      while_stopping();
    }
    g_pull_gate.released = true;
    g_pull_gate.changed.notify_all();
    EXPECT_TRUE(g_pull_gate.changed.wait_for(lock, std::chrono::seconds(5),
                                             [&] { return stopped; }));
    lock.unlock();
    stopper.join();
    EXPECT_TRUE(call_had_returned) << "stopping returned before the runtime call did";
  }

  std::unique_ptr<RuntimeSession> session_;
  std::unique_ptr<RuntimeControlAdapter> runtime_adapter_;
  std::unique_ptr<RuntimeControlNodeAdapter> node_adapter_;
  std::shared_ptr<rclcpp::Node> server_node_;
  std::shared_ptr<rclcpp::Node> client_node_;
  rclcpp::executors::SingleThreadedExecutor executor_;
};

TEST_F(RuntimeControlNodeAdapterTest, ServicesMapToRuntimeControlOperations) {
  auto commit_client =
      client_node_->create_client<RuntimeControlNodeAdapter::CommitConfigurationSrv>(
          "/configflux/runtime_control/commit_configuration");
  WaitForService<RuntimeControlNodeAdapter::CommitConfigurationSrv>(commit_client);

  auto commit_request =
      std::make_shared<RuntimeControlNodeAdapter::CommitConfigurationSrv::Request>();
  commit_request->actor = "ros2.commit_service";
  commit_request->reason = "operator commit";
  commit_request->has_expected_base_configuration_id = true;
  commit_request->expected_base_configuration_id = kCurrentConfigurationId;
  commit_request->changed_ros_parameter_hints = {"thermal_control.max_rpm"};

  auto commit_future = commit_client->async_send_request(commit_request);
  WaitForFuture(commit_future);
  auto commit_response = commit_future.get();
  ASSERT_TRUE(commit_response->result.successful)
      << commit_response->result.reason;
  EXPECT_EQ(g_state.last_operation,
            static_cast<uint32_t>(RuntimeOperation::kCommitConfiguration));
  EXPECT_NE(g_state.last_request_json.find(R"("actor":"ros2.commit_service")"),
            std::string::npos);

  auto rollback_client =
      client_node_->create_client<RuntimeControlNodeAdapter::RollbackDirtySrv>(
          "/configflux/runtime_control/rollback_dirty");
  WaitForService<RuntimeControlNodeAdapter::RollbackDirtySrv>(rollback_client);

  auto rollback_request =
      std::make_shared<RuntimeControlNodeAdapter::RollbackDirtySrv::Request>();
  rollback_request->actor = "ros2.rollback_service";
  rollback_request->rollback_ros_parameter_names = {"thermal_control.max_rpm"};

  auto rollback_future = rollback_client->async_send_request(rollback_request);
  WaitForFuture(rollback_future);
  auto rollback_response = rollback_future.get();
  ASSERT_TRUE(rollback_response->result.successful)
      << rollback_response->result.reason;
  EXPECT_EQ(g_state.last_operation,
            static_cast<uint32_t>(RuntimeOperation::kRollbackDirty));

  auto sync_status_client =
      client_node_->create_client<RuntimeControlNodeAdapter::GetSyncStatusSrv>(
          "/configflux/runtime_control/get_sync_status");
  WaitForService<RuntimeControlNodeAdapter::GetSyncStatusSrv>(sync_status_client);

  auto sync_status_request =
      std::make_shared<RuntimeControlNodeAdapter::GetSyncStatusSrv::Request>();

  auto sync_status_future =
      sync_status_client->async_send_request(sync_status_request);
  WaitForFuture(sync_status_future);
  auto sync_status_response = sync_status_future.get();
  ASSERT_TRUE(sync_status_response->result.successful)
      << sync_status_response->result.reason;
  EXPECT_EQ(g_state.last_operation,
            static_cast<uint32_t>(RuntimeOperation::kGetSyncStatus));

  auto export_client = client_node_
                           ->create_client<RuntimeControlNodeAdapter::
                                               ExportPendingSyncBundleSrv>(
                               "/configflux/runtime_control/"
                               "export_pending_sync_bundle");
  WaitForService<RuntimeControlNodeAdapter::ExportPendingSyncBundleSrv>(
      export_client);

  auto export_request =
      std::make_shared<RuntimeControlNodeAdapter::ExportPendingSyncBundleSrv::
                           Request>();
  export_request->max_audit_events = 64;

  auto export_future = export_client->async_send_request(export_request);
  WaitForFuture(export_future);
  auto export_response = export_future.get();
  ASSERT_TRUE(export_response->result.successful)
      << export_response->result.reason;
  EXPECT_EQ(g_state.last_operation,
            static_cast<uint32_t>(RuntimeOperation::kExportPendingSyncBundle));
}

// ADR-0065 D10 (REQ-SDK-ROS2-006): over CommitConfiguration.srv the presence
// flag, not the string, says whether the caller sent a compare-and-swap guard.
TEST_F(RuntimeControlNodeAdapterTest, CommitGuardPresenceIsExplicit) {
  using CommitSrv = RuntimeControlNodeAdapter::CommitConfigurationSrv;
  auto client = client_node_->create_client<CommitSrv>(
      "/configflux/runtime_control/commit_configuration");
  WaitForService<CommitSrv>(client);
  const auto commit = [&](bool has_guard, const std::string& guard) {
    ResetFakeState();
    auto request = std::make_shared<CommitSrv::Request>();
    request->actor = "ros2.commit_service";
    request->has_expected_base_configuration_id = has_guard;
    request->expected_base_configuration_id = guard;
    return Call<CommitSrv>(client, request);
  };
  const auto commit_ran = [] {
    return g_state.last_operation ==
           static_cast<uint32_t>(RuntimeOperation::kCommitConfiguration);
  };

  // No flag and no id: an unguarded commit, sent with no guard field.
  const RuntimeControlResultMsg unguarded = commit(false, "");
  EXPECT_TRUE(unguarded.successful) << unguarded.reason;
  EXPECT_TRUE(commit_ran());
  EXPECT_EQ(g_state.last_request_json.find("expected_base_configuration_id"),
            std::string::npos);

  // The flag with an empty id: forwarded as sent, and refused by the runtime.
  const RuntimeControlResultMsg blank = commit(true, "");
  EXPECT_FALSE(blank.successful);
  EXPECT_TRUE(commit_ran());
  EXPECT_NE(g_state.last_request_json.find(R"("expected_base_configuration_id":"")"),
            std::string::npos);
  EXPECT_EQ(blank.runtime_code, "E_RUNTIME_COMMIT_INVALID");

  // An id without the flag: a request error here, naming the field; the
  // runtime is never called, even when the id would have matched.
  const RuntimeControlResultMsg flagless = commit(false, kCurrentConfigurationId);
  EXPECT_FALSE(flagless.successful);
  EXPECT_EQ(g_state.last_operation, 0U);
  EXPECT_EQ(flagless.sdk_status, static_cast<uint32_t>(RuntimeSdkStatus::kInvalidArgument));
  EXPECT_NE(flagless.reason.find("has_expected_base_configuration_id"), std::string::npos)
      << flagless.reason;

  // The flag with a wrong id: forwarded, and refused by the runtime.
  const std::string wrong(64, '0');
  const RuntimeControlResultMsg mismatched = commit(true, wrong);
  EXPECT_FALSE(mismatched.successful);
  EXPECT_NE(g_state.last_request_json.find(R"("expected_base_configuration_id":")" + wrong),
            std::string::npos);
  EXPECT_EQ(mismatched.runtime_code, "E_RUNTIME_COMMIT_BASE_MISMATCH");

  // And the flag with the current id commits.
  const RuntimeControlResultMsg guarded = commit(true, kCurrentConfigurationId);
  EXPECT_TRUE(guarded.successful) << guarded.reason;
}

// ADR-0065 D10 (REQ-SDK-ROS2-007): SetParametersAtomically.srv carries the
// working-configuration guard under the same presence rule, and maps each
// write by ROS parameter name to the runtime's path and value. The live
// runtime's half is AtomicSetGuardIsForwarded in the link proof.
TEST_F(RuntimeControlNodeAdapterTest, AtomicSetGuardPresenceIsExplicit) {
  using AtomicSrv = RuntimeControlNodeAdapter::SetParametersAtomicallySrv;
  auto client = client_node_->create_client<AtomicSrv>(
      "/configflux/runtime_control/set_parameters_atomically");
  WaitForService<AtomicSrv>(client);
  PullUpdateWriteMsg write;
  write.ros_parameter_name = "thermal_control.max_rpm";
  write.value_type = PullUpdateWriteMsg::VALUE_TYPE_INT64;
  write.int_value = 4700;
  const auto set = [&](bool has_guard, const std::string& guard,
                       const PullUpdateWriteMsg& entry) {
    ResetFakeState();
    auto request = std::make_shared<AtomicSrv::Request>();
    request->writes.push_back(entry);
    request->has_expected_working_configuration_id = has_guard;
    request->expected_working_configuration_id = guard;
    return Call<AtomicSrv>(client, request);
  };

  const RuntimeControlResultMsg unguarded = set(false, "", write);
  EXPECT_TRUE(unguarded.successful) << unguarded.reason;
  EXPECT_EQ(g_state.last_operation,
            static_cast<uint32_t>(RuntimeOperation::kSetParametersAtomically));
  EXPECT_NE(g_state.last_request_json.find(
                R"("writes":[{"path":"component.thermal_control.param.max_rpm","value":4700}])"),
            std::string::npos)
      << g_state.last_request_json;
  EXPECT_EQ(g_state.last_request_json.find("expected_working_configuration_id"),
            std::string::npos);

  const RuntimeControlResultMsg current = set(true, kCurrentConfigurationId, write);
  EXPECT_TRUE(current.successful) << current.reason;
  EXPECT_NE(g_state.last_request_json.find(R"("expected_working_configuration_id":")" +
                                           kCurrentConfigurationId + "\""),
            std::string::npos);

  const RuntimeControlResultMsg blank = set(true, "", write);
  EXPECT_FALSE(blank.successful);
  EXPECT_NE(g_state.last_request_json.find(R"("expected_working_configuration_id":"")"),
            std::string::npos);
  EXPECT_EQ(blank.runtime_code, "E_RUNTIME_DIRTY_INVALID");

  const RuntimeControlResultMsg flagless = set(false, kCurrentConfigurationId, write);
  EXPECT_FALSE(flagless.successful);
  EXPECT_EQ(g_state.last_operation, 0U);
  EXPECT_NE(flagless.reason.find("has_expected_working_configuration_id"), std::string::npos)
      << flagless.reason;

  // A leaf hash is pull_updates' per-write guard. An atomic set has no field
  // to carry it, so the write is refused rather than sent without it.
  PullUpdateWriteMsg hashed = write;
  hashed.before_leaf_hash = "aabb";
  const RuntimeControlResultMsg refused = set(false, "", hashed);
  EXPECT_FALSE(refused.successful);
  EXPECT_EQ(g_state.last_operation, 0U);
  EXPECT_NE(refused.reason.find("before_leaf_hash"), std::string::npos) << refused.reason;
}

TEST_F(RuntimeControlNodeAdapterTest, PullActionMapsReconcileFlow) {
  using PullAction = RuntimeControlNodeAdapter::PullUpdatesAction;

  auto action_client = rclcpp_action::create_client<PullAction>(
      client_node_, "/configflux/runtime_control/pull_updates");
  ASSERT_TRUE(action_client->wait_for_action_server(std::chrono::seconds(2)));

  PullAction::Goal goal;
  goal.reason = "apply offline bundle";
  goal.base_configuration_id =
      "base-config-id-11111111111111111111111111111111";
  goal.target_configuration_id =
      "target-config-id-222222222222222222222222222222";

  configflux_ros2_sdk::msg::PullUpdateWrite write;
  write.ros_parameter_name = "thermal_control.max_rpm";
  write.value_type =
      configflux_ros2_sdk::msg::PullUpdateWrite::VALUE_TYPE_INT64;
  write.int_value = 4700;
  write.before_leaf_hash = "aabb";
  write.after_leaf_hash = "ccdd";
  goal.writes.push_back(write);

  auto send_goal_future = action_client->async_send_goal(goal);
  WaitForFuture(send_goal_future);
  auto goal_handle = send_goal_future.get();
  ASSERT_NE(goal_handle, nullptr);

  auto result_future = action_client->async_get_result(goal_handle);
  WaitForFuture(result_future);
  const auto wrapped_result = result_future.get();

  ASSERT_NE(wrapped_result.result, nullptr);
  EXPECT_EQ(wrapped_result.code, rclcpp_action::ResultCode::SUCCEEDED);
  EXPECT_TRUE(wrapped_result.result->result.successful)
      << wrapped_result.result->result.reason;

  EXPECT_EQ(g_state.last_operation,
            static_cast<uint32_t>(RuntimeOperation::kPullUpdates));
  EXPECT_NE(g_state.last_request_json.find(R"("source":"direct_push")"),
            std::string::npos);
  EXPECT_NE(g_state.last_request_json.find(
                R"("path":"component.thermal_control.param.max_rpm")"),
            std::string::npos);
  EXPECT_NE(g_state.last_request_json.find(R"("backend_connected":false)"),
            std::string::npos);
}

// ADR-0073 D2 (REQ-SDK-ROS2-008): the node serves the control services and the
// pull action, and nothing that checks for updates or acknowledges an upload.
TEST_F(RuntimeControlNodeAdapterTest, ServesNoUpdateCheckOrUploadAcknowledgement) {
  const std::string prefix = "/configflux/runtime_control/";
  const std::vector<std::string> served = {
      "commit_configuration", "set_parameters_atomically", "rollback_dirty",
      "get_sync_status", "export_pending_sync_bundle", "pull_updates/_action/send_goal"};
  std::map<std::string, std::vector<std::string>> names;
  const auto all_served = [&] {
    names = client_node_->get_service_names_and_types();
    return std::all_of(served.begin(), served.end(),
                       [&](const std::string& name) { return names.count(prefix + name) != 0; });
  };
  const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(5);
  while (!all_served() && std::chrono::steady_clock::now() < deadline) {
    std::this_thread::sleep_for(std::chrono::milliseconds(50));
  }
  ASSERT_TRUE(all_served());
  for (const auto& entry : names) {
    EXPECT_EQ(entry.first.find("check_for_updates"), std::string::npos) << entry.first;
    EXPECT_EQ(entry.first.find("push_audit_events"), std::string::npos) << entry.first;
  }
}

// ADR-0073 D7 (REQ-SDK-ROS2-012): the runtime call cannot be interrupted once
// it starts, so a cancel is rejected and the goal reports the runtime result.
TEST_F(RuntimeControlNodeAdapterTest, PullCancelIsRejectedAndTheGoalReportsTheRuntimeResult) {
  using PullAction = RuntimeControlNodeAdapter::PullUpdatesAction;
  auto action_client = rclcpp_action::create_client<PullAction>(
      client_node_, "/configflux/runtime_control/pull_updates");
  ASSERT_TRUE(action_client->wait_for_action_server(std::chrono::seconds(2)));
  g_pull_gate.armed = true;
  // Lets the goal thread finish however the test ends.
  struct GateRelease {
    ~GateRelease() { ReleasePullGate(); }
  } gate_release;

  PullAction::Goal goal;
  goal.actor = "ros2.pull_action";
  auto send_goal_future = action_client->async_send_goal(goal);
  WaitForFuture(send_goal_future);
  auto goal_handle = send_goal_future.get();
  ASSERT_NE(goal_handle, nullptr);
  {
    std::unique_lock<std::mutex> lock(g_pull_gate.mutex);
    ASSERT_TRUE(g_pull_gate.changed.wait_for(lock, std::chrono::seconds(5),
                                             [] { return g_pull_gate.entered; }));
  }

  auto cancel_future = action_client->async_cancel_goal(goal_handle);
  WaitForFuture(cancel_future);
  const auto cancel_response = cancel_future.get();
  ASSERT_NE(cancel_response, nullptr);
  EXPECT_EQ(cancel_response->return_code,
            action_msgs::srv::CancelGoal::Response::ERROR_REJECTED);
  EXPECT_TRUE(cancel_response->goals_canceling.empty());

  ReleasePullGate();
  auto result_future = action_client->async_get_result(goal_handle);
  WaitForFuture(result_future);
  const auto wrapped_result = result_future.get();
  ASSERT_NE(wrapped_result.result, nullptr);
  EXPECT_EQ(wrapped_result.code, rclcpp_action::ResultCode::SUCCEEDED);
  EXPECT_TRUE(wrapped_result.result->result.successful) << wrapped_result.result->result.reason;
  EXPECT_EQ(wrapped_result.result->result.runtime_status, "ok");
  EXPECT_NE(wrapped_result.result->result.response_json.find("applied_paths"),
            std::string::npos);
}

// ADR-0073 D7 (REQ-SDK-ROS2-014): a goal runs to its end, so destroying the
// adapter, or stopping its servers, waits for the goal's runtime call.
TEST_F(RuntimeControlNodeAdapterTest, DestroyingTheAdapterWaitsForThePullGoalInFlight) {
  StopWhileAPullIsHeld([this] { node_adapter_.reset(); });
}

TEST_F(RuntimeControlNodeAdapterTest, StopServersWaitsForThePullGoalInFlight) {
  StopWhileAPullIsHeld([this] { node_adapter_->StopServers(); });
}

// StopServers would not wait for a goal that arrives once it has started, so
// the adapter aborts that goal without calling the runtime.
TEST_F(RuntimeControlNodeAdapterTest, AGoalArrivingWhileStopServersWaitsIsAborted) {
  using PullAction = RuntimeControlNodeAdapter::PullUpdatesAction;
  auto late_client = rclcpp_action::create_client<PullAction>(
      client_node_, "/configflux/runtime_control/pull_updates");
  ASSERT_TRUE(late_client->wait_for_action_server(std::chrono::seconds(2)));
  StopWhileAPullIsHeld([this] { node_adapter_->StopServers(); }, [&] {
    SCOPED_TRACE("a goal that arrives while StopServers waits must be aborted at once");
    auto send_goal_future = late_client->async_send_goal(PullAction::Goal{});
    WaitForFuture(send_goal_future);
    if (HasFatalFailure()) {
      return;
    }
    const auto goal_handle = send_goal_future.get();
    ASSERT_NE(goal_handle, nullptr);
    auto result_future = late_client->async_get_result(goal_handle);
    WaitForFuture(result_future);
    if (HasFatalFailure()) {
      return;
    }
    const auto wrapped_result = result_future.get();
    ASSERT_NE(wrapped_result.result, nullptr);
    EXPECT_EQ(wrapped_result.code, rclcpp_action::ResultCode::ABORTED);
    EXPECT_TRUE(wrapped_result.result->result.runtime_status.empty());
    EXPECT_NE(wrapped_result.result->result.reason.find("stopping its servers"),
              std::string::npos);
  });
}

TEST_F(RuntimeControlNodeAdapterTest,
       InactiveLifecycleModePausesMutatingAndSyncSurfaces) {
  node_adapter_->SetLifecycleActive(false);

  auto commit_client =
      client_node_->create_client<RuntimeControlNodeAdapter::CommitConfigurationSrv>(
          "/configflux/runtime_control/commit_configuration");
  WaitForService<RuntimeControlNodeAdapter::CommitConfigurationSrv>(commit_client);

  auto commit_request =
      std::make_shared<RuntimeControlNodeAdapter::CommitConfigurationSrv::Request>();
  auto commit_future = commit_client->async_send_request(commit_request);
  WaitForFuture(commit_future);
  auto commit_response = commit_future.get();
  EXPECT_FALSE(commit_response->result.successful);
  EXPECT_NE(commit_response->result.reason.find("lifecycle inactive state"),
            std::string::npos);
  EXPECT_EQ(g_state.last_operation, 0U);

  using AtomicSrv = RuntimeControlNodeAdapter::SetParametersAtomicallySrv;
  auto atomic_client = client_node_->create_client<AtomicSrv>(
      "/configflux/runtime_control/set_parameters_atomically");
  WaitForService<AtomicSrv>(atomic_client);
  auto atomic_request = std::make_shared<AtomicSrv::Request>();
  const RuntimeControlResultMsg atomic_result = Call<AtomicSrv>(atomic_client, atomic_request);
  EXPECT_FALSE(atomic_result.successful);
  EXPECT_NE(atomic_result.reason.find("lifecycle inactive state"), std::string::npos);
  EXPECT_EQ(g_state.last_operation, 0U);

  auto sync_status_client =
      client_node_->create_client<RuntimeControlNodeAdapter::GetSyncStatusSrv>(
          "/configflux/runtime_control/get_sync_status");
  WaitForService<RuntimeControlNodeAdapter::GetSyncStatusSrv>(sync_status_client);

  auto sync_status_request =
      std::make_shared<RuntimeControlNodeAdapter::GetSyncStatusSrv::Request>();
  auto sync_status_future =
      sync_status_client->async_send_request(sync_status_request);
  WaitForFuture(sync_status_future);
  auto sync_status_response = sync_status_future.get();
  EXPECT_TRUE(sync_status_response->result.successful)
      << sync_status_response->result.reason;
  EXPECT_EQ(g_state.last_operation,
            static_cast<uint32_t>(RuntimeOperation::kGetSyncStatus));

  using PullAction = RuntimeControlNodeAdapter::PullUpdatesAction;
  auto action_client = rclcpp_action::create_client<PullAction>(
      client_node_, "/configflux/runtime_control/pull_updates");
  ASSERT_TRUE(action_client->wait_for_action_server(std::chrono::seconds(2)));

  PullAction::Goal goal;
  auto send_goal_future = action_client->async_send_goal(goal);
  WaitForFuture(send_goal_future);
  EXPECT_EQ(send_goal_future.get(), nullptr);
}

TEST_F(RuntimeControlNodeAdapterTest, LifecyclePolicyCanAllowInactiveCommit) {
  configflux::ros2::RuntimeControlLifecyclePolicy policy;
  policy.allow_commit_configuration_while_inactive = true;
  node_adapter_->SetLifecyclePolicy(policy);
  node_adapter_->SetLifecycleActive(false);

  auto commit_client =
      client_node_->create_client<RuntimeControlNodeAdapter::CommitConfigurationSrv>(
          "/configflux/runtime_control/commit_configuration");
  WaitForService<RuntimeControlNodeAdapter::CommitConfigurationSrv>(commit_client);

  auto commit_request =
      std::make_shared<RuntimeControlNodeAdapter::CommitConfigurationSrv::Request>();
  auto commit_future = commit_client->async_send_request(commit_request);
  WaitForFuture(commit_future);
  auto commit_response = commit_future.get();
  EXPECT_TRUE(commit_response->result.successful)
      << commit_response->result.reason;
  EXPECT_EQ(g_state.last_operation,
            static_cast<uint32_t>(RuntimeOperation::kCommitConfiguration));
}

}  // namespace
