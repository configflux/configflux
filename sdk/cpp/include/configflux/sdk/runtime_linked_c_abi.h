// SPDX-License-Identifier: BUSL-1.1

#pragma once

#include <cstdint>

#include "configflux/sdk/runtime_c_abi.h"

// Caller obligations for the functions below (docs/runtime-c-abi.md, sections
// 3, 3.1 and 4):
// - A session handle comes only from configflux_runtime_session_open, is closed
//   exactly once with configflux_runtime_session_close, and is not used after.
// - A handle is single-threaded: no concurrent or reentrant calls on one
//   handle. Distinct handles are independent.
// - Every char* the ABI returns is owned by the ABI. Release it only with
//   configflux_runtime_string_free, never with free() or delete.
//   Release it exactly once and do not use it after. Do not change its length
//   first: configflux_runtime_string_free recomputes the length, so a NUL
//   written inside the string, or its terminating NUL overwritten, makes the
//   release undefined behaviour.
// - Every const char* passed in is NUL-terminated and stays valid until the
//   call returns. Out-pointers are valid for one pointer write.
//   An input string also stays unchanged until the call returns. Either may
//   instead be null, which the call reports as NullPointer.
extern "C" configflux::sdk::RuntimeAbiVersion configflux_runtime_abi_version();
extern "C" configflux::sdk::RuntimeAbiStatus configflux_runtime_abi_handshake(
    uint32_t expected_major, uint32_t expected_minor,
    configflux::sdk::RuntimeAbiVersion* out_version);
extern "C" configflux::sdk::RuntimeAbiStatus configflux_runtime_session_open(
    const char* runtime_open_request_json,
    configflux::sdk::RuntimeSessionHandle** out_handle,
    char** out_response_json);
extern "C" configflux::sdk::RuntimeAbiStatus
configflux_runtime_session_execute_json(
    configflux::sdk::RuntimeSessionHandle* handle, uint32_t operation,
    const char* request_json, char** out_response_json);
extern "C" configflux::sdk::RuntimeAbiStatus
configflux_runtime_session_snapshot_json(
    const configflux::sdk::RuntimeSessionHandle* handle,
    char** out_snapshot_json);
extern "C" configflux::sdk::RuntimeAbiStatus configflux_runtime_session_close(
    configflux::sdk::RuntimeSessionHandle* handle);
extern "C" void configflux_runtime_string_free(char* value);
// ABI 1.4 (ADR-0065 D5).
extern "C" uint32_t configflux_runtime_protocol_schema_version();

namespace configflux::sdk {

// Binds every export, the optional protocol-schema accessor included, so a
// session over the linked runtime checks the protocol version at Open.
inline RuntimeCAbiApi MakeLinkedRuntimeCAbiApi() {
  RuntimeCAbiApi api = MakeRuntimeCAbiApi(
      &::configflux_runtime_abi_version, &::configflux_runtime_abi_handshake,
      &::configflux_runtime_session_open,
      &::configflux_runtime_session_execute_json,
      &::configflux_runtime_session_snapshot_json,
      &::configflux_runtime_session_close, &::configflux_runtime_string_free);
  api.protocol_schema_version = &::configflux_runtime_protocol_schema_version;
  return api;
}

}  // namespace configflux::sdk
