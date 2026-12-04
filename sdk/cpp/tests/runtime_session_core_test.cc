// SPDX-License-Identifier: BUSL-1.1

#include "configflux/sdk/runtime_session.h"

#include <cstdint>
#include <string>

#include "configflux/sdk/protocol_version.h"
#include "support/fake_runtime_c_abi.h"
#include "support/test_checks.h"
#include "support/test_harness.h"

namespace {

using configflux::sdk::kProtocolSchemaVersion;
using configflux::sdk::RuntimeCAbiApi;
using configflux::sdk::RuntimeOperation;
using configflux::sdk::RuntimeSdkStatus;
using configflux::sdk::RuntimeSession;
using configflux::sdk::test_support::FakeApi;
using configflux::sdk::test_support::g_fake_state;
using configflux::sdk::test_support::ResetFakeState;

// The fake ABI never reads a request body, but the bodies still carry the
// header's protocol version, so no stale copy of it survives in the SDK tree.
std::string SyncStatusRequest() {
  return R"({"schema_version":)" + std::to_string(kProtocolSchemaVersion) + "}";
}

uint32_t RuntimeSpeaksANewerProtocol() { return kProtocolSchemaVersion + 1; }

uint32_t RuntimeSpeaksTheSdkProtocol() { return kProtocolSchemaVersion; }

bool TestOpenExecuteSnapshotCloseRoundTrip() {
  ResetFakeState();
  RuntimeSession session(FakeApi());

  auto open_result = session.Open(R"({"open":"ok"})");
  CHECK_TRUE(open_result.ok());
  CHECK_TRUE(open_result.message.empty());
  CHECK_TRUE(session.is_open());

  auto sync_result = session.GetSyncStatus(SyncStatusRequest());
  CHECK_TRUE(sync_result.ok());
  CHECK_TRUE(sync_result.response_json.find("\"operation\":15") !=
             std::string::npos);

  auto snapshot_result = session.SnapshotJson();
  CHECK_TRUE(snapshot_result.ok());
  CHECK_EQ(snapshot_result.response_json, R"({"snapshot":"ok"})");

  CHECK_EQ(session.Close(), RuntimeSdkStatus::kOk);
  CHECK_TRUE(!session.is_open());
  CHECK_EQ(session.Close(), RuntimeSdkStatus::kOk);
  return true;
}

bool TestVersionMismatchAndOpenDomainError() {
  ResetFakeState();
  RuntimeSession session(FakeApi());
  // A client built for C ABI 1.x, whose major ADR-0073 D5 retired.
  auto mismatch_result = session.Open(R"({"open":"ok"})", 1, 0);
  CHECK_EQ(mismatch_result.status, RuntimeSdkStatus::kVersionMismatch);
  CHECK_TRUE(!session.is_open());

  auto domain_error_result = session.Open(R"({"domain_error":true})");
  CHECK_TRUE(domain_error_result.ok());
  CHECK_EQ(domain_error_result.open_response_json,
           R"({"status":"error","code":"E_RUNTIME_OPEN_INVALID"})");
  CHECK_TRUE(!session.is_open());
  return true;
}

// ADR-0065 D5 (REQ-SDK-CPP-005): a runtime that reports a protocol schema other
// than the one this SDK was compiled against is refused at Open, locally and
// before any session exists, with both numbers in the message. Without the
// check the pairing opens and then fails every request with a runtime code the
// caller never chose.
bool TestOpenFailsOnProtocolSchemaMismatch() {
  ResetFakeState();
  RuntimeCAbiApi newer_runtime = FakeApi();
  newer_runtime.protocol_schema_version = &RuntimeSpeaksANewerProtocol;
  CHECK_TRUE(newer_runtime.IsBound());

  RuntimeSession mismatched(newer_runtime);
  auto mismatch = mismatched.Open(R"({"open":"ok"})");
  CHECK_EQ(mismatch.status, RuntimeSdkStatus::kVersionMismatch);
  CHECK_TRUE(!mismatched.is_open());
  CHECK_EQ(mismatch.message, "SDK built for protocol schema " +
                                 std::to_string(kProtocolSchemaVersion) + ", runtime speaks " +
                                 std::to_string(kProtocolSchemaVersion + 1));
  // The fake numbers its sessions from 1, so no session was opened at all.
  CHECK_EQ(g_fake_state.next_session_id.load(), 1);

  // A table that leaves the optional accessor unbound (every table built for a
  // runtime older than ABI 1.4) skips the check and opens as before.
  RuntimeCAbiApi unbound_accessor = FakeApi();
  CHECK_TRUE(unbound_accessor.protocol_schema_version == nullptr);
  RuntimeSession legacy(unbound_accessor);
  CHECK_TRUE(legacy.Open(R"({"open":"ok"})").ok());
  CHECK_TRUE(legacy.is_open());
  CHECK_EQ(legacy.Close(), RuntimeSdkStatus::kOk);

  // A runtime that speaks the SDK's protocol opens normally.
  RuntimeCAbiApi matching_runtime = FakeApi();
  matching_runtime.protocol_schema_version = &RuntimeSpeaksTheSdkProtocol;
  RuntimeSession matching(matching_runtime);
  auto matched = matching.Open(R"({"open":"ok"})");
  CHECK_TRUE(matched.ok());
  CHECK_TRUE(matched.message.empty());
  CHECK_TRUE(matching.is_open());
  CHECK_EQ(matching.Close(), RuntimeSdkStatus::kOk);
  return true;
}

bool TestDeterministicLocalStatusMapping() {
  ResetFakeState();
  RuntimeSession unbound_session(RuntimeCAbiApi{});
  auto unbound_open = unbound_session.Open(R"({"open":"ok"})");
  CHECK_EQ(unbound_open.status, RuntimeSdkStatus::kApiNotBound);

  RuntimeSession session(FakeApi());
  auto open_result = session.Open(R"({"open":"ok"})");
  CHECK_TRUE(open_result.ok());

  std::string invalid_request = SyncStatusRequest();
  invalid_request.push_back('\0');
  invalid_request.push_back('x');
  auto invalid_result =
      session.Execute(RuntimeOperation::kGetSyncStatus, invalid_request);
  CHECK_EQ(invalid_result.status, RuntimeSdkStatus::kInvalidArgument);

  auto runtime_error_result =
      session.Execute(RuntimeOperation::kGetSyncStatus,
                      R"({"return_invalid_json":true})");
  CHECK_EQ(runtime_error_result.status, RuntimeSdkStatus::kInvalidJson);

  CHECK_EQ(session.Close(), RuntimeSdkStatus::kOk);
  auto closed_result =
      session.Execute(RuntimeOperation::kGetSyncStatus, SyncStatusRequest());
  CHECK_EQ(closed_result.status, RuntimeSdkStatus::kSessionClosed);
  return true;
}

}  // namespace

namespace configflux::sdk::test_support {

void RegisterRuntimeSessionCoreTests(std::vector<TestCase>* tests) {
  tests->push_back({"open_execute_snapshot_close_round_trip",
                    &TestOpenExecuteSnapshotCloseRoundTrip});
  tests->push_back({"version_mismatch_and_open_domain_error",
                    &TestVersionMismatchAndOpenDomainError});
  tests->push_back({"open_fails_on_protocol_schema_mismatch",
                    &TestOpenFailsOnProtocolSchemaMismatch});
  tests->push_back({"deterministic_local_status_mapping",
                    &TestDeterministicLocalStatusMapping});
}

}  // namespace configflux::sdk::test_support
