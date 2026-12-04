// SPDX-License-Identifier: BUSL-1.1

#pragma once

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <variant>
#include <vector>

#include "configflux/sdk/runtime_session.h"

namespace configflux::ros2 {

enum class RuntimeControlOutcome : uint8_t {
  kOk = 0,
  kRuntimeError = 1,
  kTransportError = 2,
  kInvalidResponse = 3,
};

using PullUpdateValue = std::variant<bool, int64_t, double, std::string>;

struct ControlOperationContext {
  std::string actor;
  std::optional<std::string> reason;
};

struct PullUpdateWrite {
  std::string ros_parameter_name;
  PullUpdateValue value;
  std::optional<std::string> before_leaf_hash;
  std::optional<std::string> after_leaf_hash;
};

// No request carries a runtime snapshot: the session supplies its own, and no
// caller text reaches a request outside an escaped string value (ADR-0073 D4).
struct CommitConfigurationServiceRequest {
  ControlOperationContext context;
  // Unset means no compare-and-swap guard: the field is omitted from the
  // request. Set -- even to an empty string -- is forwarded to the runtime
  // exactly as sent, and the runtime refuses a blank or otherwise malformed
  // expected id instead of treating it as absent.
  std::optional<std::string> expected_base_configuration_id;
  std::vector<std::string> changed_ros_parameter_hints;
};

// One write of an atomic set: the runtime's `AtomicParameterWrite`, a path and
// a value, addressed here by ROS parameter name.
struct AtomicParameterWrite {
  std::string ros_parameter_name;
  PullUpdateValue value;
};

struct SetParametersAtomicallyServiceRequest {
  ControlOperationContext context;
  std::vector<AtomicParameterWrite> writes;
  // The same presence rule as `expected_base_configuration_id` above, against
  // the session's working configuration identity: unset sends no guard, and a
  // set value, blank included, is forwarded exactly as sent.
  std::optional<std::string> expected_working_configuration_id;
};

struct RollbackDirtyServiceRequest {
  ControlOperationContext context;
  std::vector<std::string> rollback_ros_parameter_names;
};

// A direct push: the caller names the configuration it pushes, and the adapter
// always sends backend_connected false and source direct_push, so no write is
// recorded as coming from the backend (ADR-0073 D3). The runtime still updates
// the sync status as for every pull: idle, the last successful sync stamped,
// the summary and the offline warning cleared.
struct PullUpdatesActionRequest {
  ControlOperationContext context;
  std::vector<PullUpdateWrite> writes;
  std::optional<std::string> base_configuration_id;
  bool full_snapshot = false;
  std::optional<std::string> target_configuration_id;
};

struct GetSyncStatusServiceRequest {};

// The one control call whose reply carries audit events (ADR-0073 D6).
struct ExportPendingSyncBundleServiceRequest {
  uint32_t max_audit_events = 256;
};

struct RuntimeControlResult {
  sdk::RuntimeSdkStatus status = sdk::RuntimeSdkStatus::kOk;
  RuntimeControlOutcome outcome = RuntimeControlOutcome::kTransportError;
  bool successful = false;
  std::string runtime_status;
  std::string runtime_code;
  std::string response_json;
  std::string reason;
};

class RuntimeControlAdapter {
 public:
  explicit RuntimeControlAdapter(sdk::RuntimeSession* session);

  RuntimeControlResult CommitConfiguration(
      const CommitConfigurationServiceRequest& request) const;
  RuntimeControlResult SetParametersAtomically(
      const SetParametersAtomicallyServiceRequest& request) const;
  RuntimeControlResult RollbackDirty(
      const RollbackDirtyServiceRequest& request) const;
  RuntimeControlResult PullUpdatesAction(
      const PullUpdatesActionRequest& request) const;
  RuntimeControlResult GetSyncStatus(
      const GetSyncStatusServiceRequest& request) const;
  RuntimeControlResult ExportPendingSyncBundle(
      const ExportPendingSyncBundleServiceRequest& request) const;

 private:
  using RuntimeCall = sdk::RuntimeCallResult (sdk::RuntimeSession::*)(
      std::string_view request_json);

  RuntimeControlResult ExecuteMappedCall(std::string request_json, RuntimeCall call,
                                         std::string_view operation_name) const;

  // Appends `{"path":"<runtime path>","value":<value>` for one write and leaves
  // the object open. False, with *error set and naming `what`, when the name is
  // not a parameter path or the value is a non-finite double.
  static bool AppendWritePathAndValue(std::string_view ros_parameter_name,
                                      const PullUpdateValue& value, std::string_view what,
                                      std::string* payload, RuntimeControlResult* error);
  static bool ExtractJsonStringField(std::string_view json,
                                     std::string_view field_name, std::string* out);
  static bool ExtractRuntimeCode(std::string_view response_json,
                                 std::string* out_code);
  static std::string PullUpdateValueToJson(const PullUpdateValue& value);
  static std::string EscapeJsonString(std::string_view value);

  sdk::RuntimeSession* session_ = nullptr;
};

}  // namespace configflux::ros2
