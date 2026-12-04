// SPDX-License-Identifier: BUSL-1.1

#include "configflux/ros2/runtime_control_node_adapter.h"

#include <cstdint>
#include <optional>
#include <string>
#include <thread>
#include <utility>

namespace configflux::ros2 {
namespace {

constexpr uint32_t kDefaultMaxAuditEvents = 256;

using PullUpdateWriteMsg = configflux_ros2_sdk::msg::PullUpdateWrite;

RuntimeControlResult BuildInvalidArgumentResult(std::string reason) {
  RuntimeControlResult result;
  result.status = sdk::RuntimeSdkStatus::kInvalidArgument;
  result.outcome = RuntimeControlOutcome::kTransportError;
  result.successful = false;
  result.reason = std::move(reason);
  return result;
}

// ADR-0065 D10: a compare-and-swap guard crosses a ROS 2 service as a presence
// flag and an id, because one string cannot tell "no guard" from an empty
// guard. A set flag forwards the id exactly as sent, blank included, and the
// runtime refuses a blank one. An unset flag with an empty id sends no guard.
// An id without its flag is refused here, before any runtime call: dropping it
// would run the request without a guard the caller believes it sent.
bool MapGuard(std::string_view operation, std::string_view field, bool present,
              const std::string& id, std::optional<std::string>* out_guard,
              RuntimeControlResult* out_refusal) {
  if (present) {
    *out_guard = id;
    return true;
  }
  if (id.empty()) {
    out_guard->reset();
    return true;
  }
  const std::string flag = "has_" + std::string(field);
  *out_refusal = BuildInvalidArgumentResult(
      std::string(operation) + ": " + std::string(field) + " is set but " + flag +
      " is false; set " + flag + " to send the guard, or clear " + std::string(field) +
      " to send none");
  return false;
}

bool ToPullUpdateValue(const PullUpdateWriteMsg& write_msg, PullUpdateValue* out_value) {
  switch (write_msg.value_type) {
    case PullUpdateWriteMsg::VALUE_TYPE_BOOL:
      *out_value = write_msg.bool_value;
      return true;
    case PullUpdateWriteMsg::VALUE_TYPE_INT64:
      *out_value = write_msg.int_value;
      return true;
    case PullUpdateWriteMsg::VALUE_TYPE_DOUBLE:
      *out_value = write_msg.double_value;
      return true;
    case PullUpdateWriteMsg::VALUE_TYPE_STRING:
      *out_value = write_msg.string_value;
      return true;
    default:
      return false;
  }
}

// An atomic set writes a parameter name and a value. The leaf hashes a
// PullUpdateWrite also carries are pull_updates' per-write guard, which an
// atomic set has no field for, so a write that sets one is refused rather than
// sent without it.
bool ToAtomicParameterWrite(const PullUpdateWriteMsg& write_msg,
                            AtomicParameterWrite* out_write, std::string* out_reason) {
  if (write_msg.ros_parameter_name.empty()) {
    *out_reason = "set_parameters_atomically write requires ros_parameter_name";
    return false;
  }
  const char* hash_field = !write_msg.before_leaf_hash.empty()  ? "before_leaf_hash"
                           : !write_msg.after_leaf_hash.empty() ? "after_leaf_hash"
                                                                : nullptr;
  if (hash_field != nullptr) {
    *out_reason = "set_parameters_atomically write '" + write_msg.ros_parameter_name +
                  "' sets " + hash_field + ", which only pull_updates takes";
    return false;
  }
  out_write->ros_parameter_name = write_msg.ros_parameter_name;
  if (!ToPullUpdateValue(write_msg, &out_write->value)) {
    *out_reason = "set_parameters_atomically write has unknown value_type";
    return false;
  }
  return true;
}

}  // namespace

RuntimeControlNodeAdapter::RuntimeControlNodeAdapter(
    rclcpp::Node* node, RuntimeControlAdapter* runtime_adapter)
    : node_(node), runtime_adapter_(runtime_adapter) {}

RuntimeControlNodeAdapter::~RuntimeControlNodeAdapter() { StopServers(); }

bool RuntimeControlNodeAdapter::StartServers(std::string service_prefix) {
  if (node_ == nullptr || runtime_adapter_ == nullptr) {
    return false;
  }
  {
    std::lock_guard<std::mutex> lock(pull_goal_mutex_);
    accepting_pull_goals_ = true;
  }

  service_prefix_ =
      service_prefix.empty() ? "configflux/runtime_control" : std::move(service_prefix);

  commit_service_ = node_->create_service<CommitConfigurationSrv>(
      ComposeName(service_prefix_, "commit_configuration"),
      [this](const std::shared_ptr<CommitConfigurationSrv::Request> request,
             std::shared_ptr<CommitConfigurationSrv::Response> response) {
        HandleCommitConfiguration(request, response);
      });

  set_parameters_atomically_service_ =
      node_->create_service<SetParametersAtomicallySrv>(
          ComposeName(service_prefix_, "set_parameters_atomically"),
          [this](const std::shared_ptr<SetParametersAtomicallySrv::Request> request,
                 std::shared_ptr<SetParametersAtomicallySrv::Response> response) {
            HandleSetParametersAtomically(request, response);
          });

  rollback_service_ = node_->create_service<RollbackDirtySrv>(
      ComposeName(service_prefix_, "rollback_dirty"),
      [this](const std::shared_ptr<RollbackDirtySrv::Request> request,
             std::shared_ptr<RollbackDirtySrv::Response> response) {
        HandleRollbackDirty(request, response);
      });

  get_sync_status_service_ = node_->create_service<GetSyncStatusSrv>(
      ComposeName(service_prefix_, "get_sync_status"),
      [this](const std::shared_ptr<GetSyncStatusSrv::Request> request,
             std::shared_ptr<GetSyncStatusSrv::Response> response) {
        HandleGetSyncStatus(request, response);
      });

  export_pending_sync_bundle_service_ =
      node_->create_service<ExportPendingSyncBundleSrv>(
          ComposeName(service_prefix_, "export_pending_sync_bundle"),
          [this](
              const std::shared_ptr<ExportPendingSyncBundleSrv::Request> request,
              std::shared_ptr<ExportPendingSyncBundleSrv::Response> response) {
            HandleExportPendingSyncBundle(request, response);
          });

  pull_updates_action_server_ = rclcpp_action::create_server<PullUpdatesAction>(
      node_, ComposeName(service_prefix_, "pull_updates"),
      [this](const rclcpp_action::GoalUUID& goal_id,
             std::shared_ptr<const PullUpdatesAction::Goal> goal) {
        return HandlePullGoal(goal_id, std::move(goal));
      },
      [this](const std::shared_ptr<PullGoalHandle> goal_handle) {
        return HandlePullCancel(goal_handle);
      },
      [this](const std::shared_ptr<PullGoalHandle> goal_handle) {
        HandlePullAccepted(goal_handle);
      });

  return commit_service_ != nullptr &&
         set_parameters_atomically_service_ != nullptr &&
         rollback_service_ != nullptr && get_sync_status_service_ != nullptr &&
         export_pending_sync_bundle_service_ != nullptr &&
         pull_updates_action_server_ != nullptr;
}

void RuntimeControlNodeAdapter::StopServers() {
  // A goal cannot be canceled (ADR-0073 D7), so stopping waits for it. The
  // action server stays up until the last goal has reported its result.
  std::list<PullGoalThread> in_flight;
  {
    std::lock_guard<std::mutex> lock(pull_goal_mutex_);
    accepting_pull_goals_ = false;
    in_flight.splice(in_flight.end(), pull_goal_threads_);
  }
  for (PullGoalThread& goal_thread : in_flight) {
    if (goal_thread.thread.joinable()) {
      goal_thread.thread.join();
    }
  }

  pull_updates_action_server_.reset();
  export_pending_sync_bundle_service_.reset();
  get_sync_status_service_.reset();
  rollback_service_.reset();
  set_parameters_atomically_service_.reset();
  commit_service_.reset();
}

void RuntimeControlNodeAdapter::SetLifecycleActive(bool active) {
  lifecycle_active_ = active;
}

bool RuntimeControlNodeAdapter::lifecycle_active() const {
  return lifecycle_active_;
}

void RuntimeControlNodeAdapter::SetLifecyclePolicy(
    RuntimeControlLifecyclePolicy policy) {
  lifecycle_policy_ = policy;
}

const RuntimeControlLifecyclePolicy&
RuntimeControlNodeAdapter::lifecycle_policy() const {
  return lifecycle_policy_;
}

void RuntimeControlNodeAdapter::HandleCommitConfiguration(
    const std::shared_ptr<CommitConfigurationSrv::Request> request,
    std::shared_ptr<CommitConfigurationSrv::Response> response) {
  if (runtime_adapter_ == nullptr) {
    PopulateResult(BuildInvalidArgumentResult("runtime adapter is null"),
                   &response->result);
    return;
  }
  if (!IsOperationAllowedWhileInactive("commit_configuration")) {
    PopulateResult(
        BuildLifecycleInactiveResult("commit_configuration"),
        &response->result);
    return;
  }

  CommitConfigurationServiceRequest mapped_request;
  RuntimeControlResult refusal;
  if (!MapGuard("commit_configuration", "expected_base_configuration_id",
                request->has_expected_base_configuration_id,
                request->expected_base_configuration_id,
                &mapped_request.expected_base_configuration_id, &refusal)) {
    PopulateResult(refusal, &response->result);
    return;
  }
  mapped_request.context.actor = request->actor;
  if (!request->reason.empty()) {
    mapped_request.context.reason = request->reason;
  }
  mapped_request.changed_ros_parameter_hints = request->changed_ros_parameter_hints;

  PopulateResult(runtime_adapter_->CommitConfiguration(mapped_request),
                 &response->result);
}

void RuntimeControlNodeAdapter::HandleSetParametersAtomically(
    const std::shared_ptr<SetParametersAtomicallySrv::Request> request,
    std::shared_ptr<SetParametersAtomicallySrv::Response> response) {
  if (runtime_adapter_ == nullptr) {
    PopulateResult(BuildInvalidArgumentResult("runtime adapter is null"),
                   &response->result);
    return;
  }
  if (!IsOperationAllowedWhileInactive("set_parameters_atomically")) {
    PopulateResult(BuildLifecycleInactiveResult("set_parameters_atomically"),
                   &response->result);
    return;
  }

  SetParametersAtomicallyServiceRequest mapped_request;
  RuntimeControlResult refusal;
  if (!MapGuard("set_parameters_atomically", "expected_working_configuration_id",
                request->has_expected_working_configuration_id,
                request->expected_working_configuration_id,
                &mapped_request.expected_working_configuration_id, &refusal)) {
    PopulateResult(refusal, &response->result);
    return;
  }
  mapped_request.context.actor = request->actor;
  if (!request->reason.empty()) {
    mapped_request.context.reason = request->reason;
  }
  mapped_request.writes.reserve(request->writes.size());
  for (const auto& write_msg : request->writes) {
    AtomicParameterWrite write;
    std::string reason;
    if (!ToAtomicParameterWrite(write_msg, &write, &reason)) {
      PopulateResult(BuildInvalidArgumentResult(std::move(reason)), &response->result);
      return;
    }
    mapped_request.writes.push_back(std::move(write));
  }

  PopulateResult(runtime_adapter_->SetParametersAtomically(mapped_request),
                 &response->result);
}

void RuntimeControlNodeAdapter::HandleRollbackDirty(
    const std::shared_ptr<RollbackDirtySrv::Request> request,
    std::shared_ptr<RollbackDirtySrv::Response> response) {
  if (runtime_adapter_ == nullptr) {
    PopulateResult(BuildInvalidArgumentResult("runtime adapter is null"),
                   &response->result);
    return;
  }
  if (!IsOperationAllowedWhileInactive("rollback_dirty")) {
    PopulateResult(BuildLifecycleInactiveResult("rollback_dirty"),
                   &response->result);
    return;
  }

  RollbackDirtyServiceRequest mapped_request;
  mapped_request.context.actor = request->actor;
  if (!request->reason.empty()) {
    mapped_request.context.reason = request->reason;
  }
  mapped_request.rollback_ros_parameter_names =
      request->rollback_ros_parameter_names;

  PopulateResult(runtime_adapter_->RollbackDirty(mapped_request),
                 &response->result);
}

void RuntimeControlNodeAdapter::HandleGetSyncStatus(
    const std::shared_ptr<GetSyncStatusSrv::Request> /*request*/,
    std::shared_ptr<GetSyncStatusSrv::Response> response) {
  if (runtime_adapter_ == nullptr) {
    PopulateResult(BuildInvalidArgumentResult("runtime adapter is null"),
                   &response->result);
    return;
  }
  if (!IsOperationAllowedWhileInactive("get_sync_status")) {
    PopulateResult(BuildLifecycleInactiveResult("get_sync_status"),
                   &response->result);
    return;
  }

  PopulateResult(runtime_adapter_->GetSyncStatus(GetSyncStatusServiceRequest{}),
                 &response->result);
}

void RuntimeControlNodeAdapter::HandleExportPendingSyncBundle(
    const std::shared_ptr<ExportPendingSyncBundleSrv::Request> request,
    std::shared_ptr<ExportPendingSyncBundleSrv::Response> response) {
  if (runtime_adapter_ == nullptr) {
    PopulateResult(BuildInvalidArgumentResult("runtime adapter is null"),
                   &response->result);
    return;
  }
  if (!IsOperationAllowedWhileInactive("export_pending_sync_bundle")) {
    PopulateResult(
        BuildLifecycleInactiveResult("export_pending_sync_bundle"),
        &response->result);
    return;
  }

  ExportPendingSyncBundleServiceRequest mapped_request;
  mapped_request.max_audit_events =
      request->max_audit_events == 0 ? kDefaultMaxAuditEvents
                                     : request->max_audit_events;

  PopulateResult(runtime_adapter_->ExportPendingSyncBundle(mapped_request),
                 &response->result);
}

rclcpp_action::GoalResponse RuntimeControlNodeAdapter::HandlePullGoal(
    const rclcpp_action::GoalUUID& goal_id,
    std::shared_ptr<const PullUpdatesAction::Goal> goal) {
  (void)goal_id;
  if (runtime_adapter_ == nullptr || goal == nullptr) {
    return rclcpp_action::GoalResponse::REJECT;
  }
  if (!IsOperationAllowedWhileInactive("pull_updates")) {
    return rclcpp_action::GoalResponse::REJECT;
  }
  return rclcpp_action::GoalResponse::ACCEPT_AND_EXECUTE;
}

rclcpp_action::CancelResponse RuntimeControlNodeAdapter::HandlePullCancel(
    const std::shared_ptr<PullGoalHandle> goal_handle) {
  (void)goal_handle;
  return rclcpp_action::CancelResponse::REJECT;
}

void RuntimeControlNodeAdapter::HandlePullAccepted(
    const std::shared_ptr<PullGoalHandle> goal_handle) {
  {
    std::lock_guard<std::mutex> lock(pull_goal_mutex_);
    if (accepting_pull_goals_) {
      ReapFinishedPullGoals();
      PullGoalThread& goal_thread = pull_goal_threads_.emplace_back();
      goal_thread.thread = std::thread(
          [this, handle = goal_handle, finished = &goal_thread.finished]() mutable {
            ExecutePullGoal(std::move(handle));
            finished->store(true, std::memory_order_release);
          });
      return;
    }
  }
  // StopServers has started and would not wait for a new thread.
  auto action_result = std::make_shared<PullUpdatesAction::Result>();
  PopulateResult(BuildInvalidArgumentResult("operation 'pull_updates' did not run: the "
                                            "node adapter is stopping its servers"),
                 &action_result->result);
  goal_handle->abort(action_result);
}

void RuntimeControlNodeAdapter::ReapFinishedPullGoals() {
  for (auto it = pull_goal_threads_.begin(); it != pull_goal_threads_.end();) {
    // A thread whose constructor threw never started, and is dropped too.
    if (it->thread.joinable() && !it->finished.load(std::memory_order_acquire)) {
      ++it;
      continue;
    }
    if (it->thread.joinable()) {
      it->thread.join();
    }
    it = pull_goal_threads_.erase(it);
  }
}

void RuntimeControlNodeAdapter::ExecutePullGoal(
    const std::shared_ptr<PullGoalHandle> goal_handle) {
  auto action_result = std::make_shared<PullUpdatesAction::Result>();
  if (runtime_adapter_ == nullptr) {
    PopulateResult(BuildInvalidArgumentResult("runtime adapter is null"),
                   &action_result->result);
    goal_handle->abort(action_result);
    return;
  }
  if (!IsOperationAllowedWhileInactive("pull_updates")) {
    PopulateResult(BuildLifecycleInactiveResult("pull_updates"),
                   &action_result->result);
    goal_handle->abort(action_result);
    return;
  }

  const std::shared_ptr<const PullUpdatesAction::Goal> goal = goal_handle->get_goal();
  if (goal == nullptr) {
    PopulateResult(BuildInvalidArgumentResult("pull goal is null"),
                   &action_result->result);
    goal_handle->abort(action_result);
    return;
  }

  PullUpdatesActionRequest mapped_request;
  mapped_request.context.actor = goal->actor;
  if (!goal->reason.empty()) {
    mapped_request.context.reason = goal->reason;
  }
  mapped_request.full_snapshot = goal->full_snapshot;
  if (!goal->base_configuration_id.empty()) {
    mapped_request.base_configuration_id = goal->base_configuration_id;
  }
  if (!goal->target_configuration_id.empty()) {
    mapped_request.target_configuration_id = goal->target_configuration_id;
  }

  mapped_request.writes.reserve(goal->writes.size());
  for (const auto& write_msg : goal->writes) {
    PullUpdateWrite write;
    std::string reason;
    if (!PopulatePullUpdateWrite(write_msg, &write, &reason)) {
      PopulateResult(BuildInvalidArgumentResult(reason), &action_result->result);
      goal_handle->abort(action_result);
      return;
    }
    mapped_request.writes.push_back(std::move(write));
  }

  auto feedback = std::make_shared<PullUpdatesAction::Feedback>();
  feedback->stage = "runtime_call_started";
  goal_handle->publish_feedback(feedback);

  const RuntimeControlResult result = runtime_adapter_->PullUpdatesAction(mapped_request);
  PopulateResult(result, &action_result->result);

  feedback->stage = result.successful ? "runtime_call_completed"
                                      : "runtime_call_failed";
  goal_handle->publish_feedback(feedback);

  if (result.successful) {
    goal_handle->succeed(action_result);
    return;
  }
  goal_handle->abort(action_result);
}

bool RuntimeControlNodeAdapter::PopulatePullUpdateWrite(
    const configflux_ros2_sdk::msg::PullUpdateWrite& write_msg,
    PullUpdateWrite* out_write, std::string* out_reason) {
  if (out_write == nullptr || out_reason == nullptr) {
    return false;
  }

  if (write_msg.ros_parameter_name.empty()) {
    *out_reason = "pull write requires ros_parameter_name";
    return false;
  }

  out_write->ros_parameter_name = write_msg.ros_parameter_name;
  if (!ToPullUpdateValue(write_msg, &out_write->value)) {
    *out_reason = "pull write has unknown value_type";
    return false;
  }

  if (!write_msg.before_leaf_hash.empty()) {
    out_write->before_leaf_hash = write_msg.before_leaf_hash;
  }
  if (!write_msg.after_leaf_hash.empty()) {
    out_write->after_leaf_hash = write_msg.after_leaf_hash;
  }
  return true;
}

void RuntimeControlNodeAdapter::PopulateResult(
    const RuntimeControlResult& result, RuntimeControlResultMsg* out_result) {
  if (out_result == nullptr) {
    return;
  }
  out_result->sdk_status = static_cast<uint32_t>(result.status);
  out_result->outcome = static_cast<uint8_t>(result.outcome);
  out_result->successful = result.successful;
  out_result->runtime_status = result.runtime_status;
  out_result->runtime_code = result.runtime_code;
  out_result->response_json = result.response_json;
  out_result->reason = result.reason;
}

std::string RuntimeControlNodeAdapter::ComposeName(const std::string& prefix,
                                                   const std::string& suffix) {
  if (prefix.empty()) {
    return suffix;
  }
  if (!suffix.empty() && suffix.front() == '/') {
    return prefix + suffix;
  }
  if (prefix.back() == '/') {
    return prefix + suffix;
  }
  return prefix + "/" + suffix;
}

bool RuntimeControlNodeAdapter::IsOperationAllowedWhileInactive(
    std::string_view operation_name) const {
  if (lifecycle_active_) {
    return true;
  }
  if (operation_name == "commit_configuration") {
    return lifecycle_policy_.allow_commit_configuration_while_inactive;
  }
  if (operation_name == "set_parameters_atomically") {
    return lifecycle_policy_.allow_set_parameters_atomically_while_inactive;
  }
  if (operation_name == "rollback_dirty") {
    return lifecycle_policy_.allow_rollback_dirty_while_inactive;
  }
  if (operation_name == "get_sync_status") {
    return lifecycle_policy_.allow_get_sync_status_while_inactive;
  }
  if (operation_name == "export_pending_sync_bundle") {
    return lifecycle_policy_.allow_export_pending_sync_bundle_while_inactive;
  }
  if (operation_name == "pull_updates") {
    return lifecycle_policy_.allow_pull_updates_while_inactive;
  }
  return false;
}

RuntimeControlResult RuntimeControlNodeAdapter::BuildLifecycleInactiveResult(
    std::string operation_name) {
  RuntimeControlResult result;
  result.status = sdk::RuntimeSdkStatus::kInvalidArgument;
  result.outcome = RuntimeControlOutcome::kTransportError;
  result.successful = false;
  result.reason =
      "operation '" + std::move(operation_name) +
      "' is paused in lifecycle inactive state";
  return result;
}

}  // namespace configflux::ros2
