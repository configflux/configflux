// SPDX-License-Identifier: BUSL-1.1

#pragma once

#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include "rcl_interfaces/msg/set_parameters_result.hpp"
#include "rclcpp/rclcpp.hpp"

#include "configflux/ros2/runtime_parameter_adapter.h"

namespace configflux::ros2 {

class RuntimeParameterNodeAdapter {
 public:
  using CallbackHandle =
      rclcpp::node_interfaces::OnSetParametersCallbackHandle::SharedPtr;

  RuntimeParameterNodeAdapter(rclcpp::Node* node,
                              RuntimeParameterAdapter* runtime_adapter);

  // Installs the set-parameters callback before the first declare, so the
  // node never takes a write that did not pass it (ADR-0073 D7). Until
  // RegisterSetParametersCallback binds the actor, the callback refuses every
  // write but the adapter's own declares.
  AdapterResult DeclareParameters(std::string_view scope_root);

  bool GetParameter(std::string_view ros_parameter_name,
                    rclcpp::Parameter* out_parameter) const;

  // Binds the actor and reason the callback forwards writes to the runtime
  // under, installing the callback if DeclareParameters has not.
  CallbackHandle RegisterSetParametersCallback(
      std::string actor = "ros2.set_callback",
      std::optional<std::string> reason = std::nullopt);

  void SetMutationsEnabled(bool enabled);
  bool mutations_enabled() const;

  // Stops forwarding writes to the runtime. The callback stays installed and
  // refuses them, so the node keeps no value the runtime did not take.
  void ClearSetParametersCallback();

 private:
  void InstallSetParametersCallback();
  rcl_interfaces::msg::SetParametersResult OnSetParameters(
      const std::vector<rclcpp::Parameter>& parameters);

  static bool ToRuntimeParameterValue(const rclcpp::Parameter& parameter,
                                      ParameterValue* out_value);
  static rclcpp::ParameterValue ToRosParameterValue(const ParameterValue& value);
  static std::string ParameterTypeName(rclcpp::ParameterType type);

  rclcpp::Node* node_ = nullptr;
  RuntimeParameterAdapter* runtime_adapter_ = nullptr;
  std::string actor_ = "ros2.set_callback";
  std::optional<std::string> reason_;
  bool mutations_enabled_ = true;
  bool bypass_callback_ = false;
  bool callback_bound_ = false;
  CallbackHandle callback_handle_;
};

}  // namespace configflux::ros2
