// SPDX-License-Identifier: BUSL-1.1
//
// The execute step that hands the session snapshot to the session instead of
// the response, and which operation results carry one (ADR-0073 D5), split out
// of `runtime_c_abi.rs` (at its line budget). `super::*` reaches the session
// state and the result types the parent's dispatch already names.

use super::*;
use crate::request_diagnostic::{describe_request_parse_error, REQUEST_INVALID_CODE};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value as JsonValue;

/// Why `execute_with_snapshot` produced no response: the boundary status and,
/// for a request its operation's envelope refuses, the diagnostic to hand back
/// as the response JSON instead.
pub(super) type ExecuteFailure = (ConfigFluxRuntimeAbiStatus, Option<String>);

/// An internal failure: the status alone, with no response.
fn internal_error<E>(_: E) -> ExecuteFailure {
    (ConfigFluxRuntimeAbiStatus::InternalError, None)
}

/// A request that is not a JSON object, or that its operation's envelope
/// refuses, is `InvalidJson`, and its response carries the code and the text the
/// runtime CLI prints for the same request (ADR-0066 D4).
fn request_refused(command_name: &str, err: &serde_json::Error) -> ExecuteFailure {
    let diagnostic = serde_json::json!({
        "status": "error",
        "code": REQUEST_INVALID_CODE,
        "message": describe_request_parse_error(command_name, err),
    });
    (ConfigFluxRuntimeAbiStatus::InvalidJson, Some(diagnostic.to_string()))
}

/// Runs one execute operation: the request gets the session's snapshot, and
/// the snapshot its result carries goes back to the session, not into the
/// response.
pub(super) fn execute_with_snapshot<Req, Res, F>(
    session: &mut RuntimeSessionState,
    command_name: &str,
    request_json: &str,
    handler: F,
) -> Result<String, ExecuteFailure>
where
    Req: DeserializeOwned,
    Res: Serialize + SessionSnapshotCarrier,
    F: FnOnce(Req) -> Res,
{
    let mut request_obj: serde_json::Map<String, JsonValue> = serde_json::from_str(request_json)
        .map_err(|err| request_refused(command_name, &err))?;
    let snapshot_value = serde_json::to_value(&session.snapshot).map_err(internal_error)?;
    request_obj.insert("runtime_snapshot".to_string(), snapshot_value);

    let request: Req = serde_json::from_value(JsonValue::Object(request_obj))
        .map_err(|err| request_refused(command_name, &err))?;
    let mut response = handler(request);

    if let Some(snapshot) = response.take_runtime_snapshot() {
        session.snapshot = snapshot;
    }
    serde_json::to_string(&response).map_err(internal_error)
}

/// ADR-0073 D5: no response carries the session snapshot. A result that can
/// carry one hands it to the session instead, so the field is absent when the
/// response is serialized. Every result the dispatch returns implements this,
/// so a new operation states which kind its result is or does not build.
pub(super) trait SessionSnapshotCarrier {
    /// Moves the snapshot the result carries, if any, out of it.
    fn take_runtime_snapshot(&mut self) -> Option<RuntimeSnapshot>;
}

/// Results that carry the snapshot their operation left the session in.
macro_rules! carries_snapshot {
    ($($result:ty),+ $(,)?) => {$(
        impl SessionSnapshotCarrier for $result {
            fn take_runtime_snapshot(&mut self) -> Option<RuntimeSnapshot> {
                self.runtime_snapshot.take()
            }
        }
    )+};
}

/// Results that have no snapshot field.
macro_rules! carries_no_snapshot {
    ($($result:ty),+ $(,)?) => {$(
        impl SessionSnapshotCarrier for $result {
            fn take_runtime_snapshot(&mut self) -> Option<RuntimeSnapshot> {
                None
            }
        }
    )+};
}

carries_snapshot!(
    SetParameterResult, SetParametersAtomicallyResult, RollbackDirtyResult,
    CommitConfigurationResult, SetAutoResetPolicyResult, CheckForUpdatesResult,
    PullUpdatesResult, PushAuditEventsResult,
);

carries_no_snapshot!(
    GetScopeMetadataResult, ListParametersResult, GetParameterResult,
    ListDirtyParametersResult, GetDirtyMetadataResult, GetConfigurationIdentityResult,
    GetAutoResetPolicyResult, GetSyncStatusResult, SubscribeEventsResult,
    ExportPendingSyncBundleResult,
);
