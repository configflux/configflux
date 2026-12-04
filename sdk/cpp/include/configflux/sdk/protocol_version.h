// SPDX-License-Identifier: BUSL-1.1
//
// GENERATED FILE. Do not edit it by hand.
//
// Rendered from PRODUCT_SCHEMA_VERSION in compiler/src/product_api.rs by
// sdk/cpp/tools/protocol_version_header.py. Refresh it with
//   bazel run //sdk/cpp:regen_protocol_version_header
// //sdk/cpp:protocol_version_header_parity_test fails while this copy differs
// from what that constant renders.

#pragma once

#include <cstdint>

namespace configflux::sdk {

// The protocol `schema_version` every runtime request carries. Build request
// JSON from this constant rather than restating the number.
// RuntimeSession::Open compares it with the version the linked runtime reports
// and refuses a runtime that speaks a different one.
inline constexpr uint32_t kProtocolSchemaVersion = 5;

}  // namespace configflux::sdk
