// SPDX-License-Identifier: BUSL-1.1

#pragma once

#include <atomic>
#include <list>
#include <memory>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>

#include "rclcpp/rclcpp.hpp"
#include "rclcpp_action/rclcpp_action.hpp"

#include "configflux/ros2/runtime_control_adapter.h"
#include "configflux_ros2_sdk/action/pull_updates.hpp"
#include "configflux_ros2_sdk/msg/runtime_control_result.hpp"
#include "configflux_ros2_sdk/srv/commit_configuration.hpp"
#include "configflux_ros2_sdk/srv/export_pending_sync_bundle.hpp"
#include "configflux_ros2_sdk/srv/get_sync_status.hpp"
#include "configflux_ros2_sdk/srv/rollback_dirty.hpp"
#include "configflux_ros2_sdk/srv/set_parameters_atomically.hpp"

namespace configflux::ros2 {

// Set these fields by name. ADR-0073 D2 removed two fields from the middle of
// this struct, so a positional initializer written for an earlier layout now
// sets different fields.
struct RuntimeControlLifecyclePolicy {
  bool allow_commit_configuration_while_inactive = false;
  bool allow_rollback_dirty_while_inactive = false;
  bool allow_get_sync_status_while_inactive = true;
  bool allow_export_pending_sync_bundle_while_inactive = false;
  bool allow_pull_updates_while_inactive = false;
  bool allow_set_parameters_atomically_while_inactive = false;
};

class RuntimeControlNodeAdapter {
 public:
  using CommitConfigurationSrv = configflux_ros2_sdk::srv::CommitConfiguration;
  using SetParametersAtomicallySrv =
      configflux_ros2_sdk::srv::SetParametersAtomically;
  using RollbackDirtySrv = configflux_ros2_sdk::srv::RollbackDirty;
  using GetSyncStatusSrv = configflux_ros2_sdk::srv::GetSyncStatus;
  using ExportPendingSyncBundleSrv =
      configflux_ros2_sdk::srv::ExportPendingSyncBundle;
  using PullUpdatesAction = configflux_ros2_sdk::action::PullUpdates;
  using PullGoalHandle = rclcpp_action::ServerGoalHandle<PullUpdatesAction>;

  RuntimeControlNodeAdapter(rclcpp::Node* node,
                            RuntimeControlAdapter* runtime_adapter);
  // Calls StopServers, so it too waits for every pull_updates goal in flight.
  // It does not wait for a service callback an executor is running, so stop
  // spinning the node first.
  ~RuntimeControlNodeAdapter();

  RuntimeControlNodeAdapter(const RuntimeControlNodeAdapter&) = delete;
  RuntimeControlNodeAdapter& operator=(const RuntimeControlNodeAdapter&) = delete;

  bool StartServers(std::string service_prefix = "configflux/runtime_control");
  // A pull_updates goal runs on a thread this adapter owns and cannot be
  // canceled (ADR-0073 D7). StopServers waits for every goal the adapter
  // accepted to report its result, then removes the services and the action,
  // so once it returns no goal uses the runtime adapter. A goal that arrives
  // once StopServers has started is aborted without calling the runtime.
  void StopServers();

  void SetLifecycleActive(bool active);
  bool lifecycle_active() const;

  void SetLifecyclePolicy(RuntimeControlLifecyclePolicy policy);
  const RuntimeControlLifecyclePolicy& lifecycle_policy() const;

 private:
  using RuntimeControlResultMsg =
      configflux_ros2_sdk::msg::RuntimeControlResult;

  // One accepted goal. The thread sets `finished` as its last act, after it
  // has released the goal handle, so a finished thread joins at once.
  struct PullGoalThread {
    std::thread thread;
    std::atomic<bool> finished{false};
  };

  void HandleCommitConfiguration(
      const std::shared_ptr<CommitConfigurationSrv::Request> request,
      std::shared_ptr<CommitConfigurationSrv::Response> response);
  void HandleSetParametersAtomically(
      const std::shared_ptr<SetParametersAtomicallySrv::Request> request,
      std::shared_ptr<SetParametersAtomicallySrv::Response> response);
  void HandleRollbackDirty(
      const std::shared_ptr<RollbackDirtySrv::Request> request,
      std::shared_ptr<RollbackDirtySrv::Response> response);
  void HandleGetSyncStatus(
      const std::shared_ptr<GetSyncStatusSrv::Request> request,
      std::shared_ptr<GetSyncStatusSrv::Response> response);
  void HandleExportPendingSyncBundle(
      const std::shared_ptr<ExportPendingSyncBundleSrv::Request> request,
      std::shared_ptr<ExportPendingSyncBundleSrv::Response> response);

  rclcpp_action::GoalResponse HandlePullGoal(
      const rclcpp_action::GoalUUID& goal_id,
      std::shared_ptr<const PullUpdatesAction::Goal> goal);
  // Rejects every cancel: the runtime call cannot be interrupted once it
  // starts, so the goal always reports the runtime's result (ADR-0073 D7).
  rclcpp_action::CancelResponse HandlePullCancel(
      const std::shared_ptr<PullGoalHandle> goal_handle);
  void HandlePullAccepted(const std::shared_ptr<PullGoalHandle> goal_handle);
  void ExecutePullGoal(const std::shared_ptr<PullGoalHandle> goal_handle);
  // Joins and drops the goal threads that have finished. Requires
  // pull_goal_mutex_.
  void ReapFinishedPullGoals();

  static bool PopulatePullUpdateWrite(
      const configflux_ros2_sdk::msg::PullUpdateWrite& write_msg,
      PullUpdateWrite* out_write, std::string* out_reason);
  static void PopulateResult(const RuntimeControlResult& result,
                             RuntimeControlResultMsg* out_result);
  static std::string ComposeName(const std::string& prefix,
                                 const std::string& suffix);
  bool IsOperationAllowedWhileInactive(
      std::string_view operation_name) const;
  static RuntimeControlResult BuildLifecycleInactiveResult(
      std::string operation_name);

  rclcpp::Node* node_ = nullptr;
  RuntimeControlAdapter* runtime_adapter_ = nullptr;
  std::string service_prefix_;
  bool lifecycle_active_ = true;
  RuntimeControlLifecyclePolicy lifecycle_policy_;

  rclcpp::Service<CommitConfigurationSrv>::SharedPtr commit_service_;
  rclcpp::Service<SetParametersAtomicallySrv>::SharedPtr
      set_parameters_atomically_service_;
  rclcpp::Service<RollbackDirtySrv>::SharedPtr rollback_service_;
  rclcpp::Service<GetSyncStatusSrv>::SharedPtr get_sync_status_service_;
  rclcpp::Service<ExportPendingSyncBundleSrv>::SharedPtr
      export_pending_sync_bundle_service_;

  rclcpp_action::Server<PullUpdatesAction>::SharedPtr pull_updates_action_server_;

  // Guards the two members below. A goal thread never takes it.
  std::mutex pull_goal_mutex_;
  bool accepting_pull_goals_ = false;
  // A list, so the address of each `finished` flag stays fixed while the
  // thread that sets it runs.
  std::list<PullGoalThread> pull_goal_threads_;
};

}  // namespace configflux::ros2
