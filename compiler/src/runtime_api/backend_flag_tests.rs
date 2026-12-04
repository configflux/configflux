// SPDX-License-Identifier: BUSL-1.1

// ADR-0073 D1 (REQ-RUN-077): `backend_connected` is a fact about the backend
// link, so only a caller that holds that link may assert it. The three sync
// requests that read it (check_for_updates, pull_updates and push_audit_events)
// carry no default for it. A request that omits the field is refused while it is
// deserialized, before any operation runs, and each transport reports the refusal
// as its own request-invalid class: the runtime CLI's
// `E_RUNTIME_CLI_REQUEST_INVALID`, the C ABI's InvalidJson. While the field
// defaulted to `true`, a caller that had never seen a backend marked every
// pending audit event as uploaded by sending a push request with no fields.
//
// The cursor pins then fix what each call may do to `audit_uploaded_sequence`,
// the one value an upload acknowledgement moves. A push with an explicit
// `false`, an export, and a direct-push pull with `false` leave it where it was.
// Only a push with an explicit `true` advances it.
//
// The sync-status pin fixes what a direct push does besides, which ADR-0073's
// negative consequences, SECURITY.md and sdk/ros2/README.md state: like every
// pull it makes the sync status report a successful sync, from offline too, and
// a goal without writes adds no audit event. Only the grant of `pull_updates`
// protects that status, so a change here changes what those documents promise.

use super::tests::driver_fixture_snapshot;
use super::*;

/// The driver fixture's one runtime-writable scalar.
const PATH: &str = "component.ctl.param.threshold";

/// serde's wording for the refusal, which both transports carry in their message.
const MISSING_FLAG: &str = "missing field `backend_connected`";

fn pending_audit_count(snapshot: &RuntimeSnapshot) -> usize {
    snapshot
        .audit_events
        .iter()
        .filter(|event| event.sequence > snapshot.audit_uploaded_sequence)
        .count()
}

/// The driver fixture after one local write: an audit event is pending upload
/// and the upload cursor has not moved.
fn snapshot_with_a_pending_audit_event() -> RuntimeSnapshot {
    let request: SetParameterRequest = serde_json::from_value(serde_json::json!({
        "schema_version": PRODUCT_SCHEMA_VERSION,
        "runtime_snapshot": driver_fixture_snapshot(),
        "path": PATH,
        "value": 5.5,
    }))
    .expect("set_parameter request");
    let result = set_parameter(request);
    assert_eq!(result.status, OperationStatus::Ok, "{:?}", result.diagnostics);
    let snapshot = result
        .runtime_snapshot
        .expect("set_parameter Ok carries a snapshot");
    assert_eq!(snapshot.audit_uploaded_sequence, 0);
    assert!(
        pending_audit_count(&snapshot) > 0,
        "the fixture write must leave an audit event pending upload"
    );
    snapshot
}

/// A request envelope: the schema version and the snapshot, then `fields`.
fn request_json(snapshot: &RuntimeSnapshot, fields: serde_json::Value) -> serde_json::Value {
    let mut request = serde_json::json!({
        "schema_version": PRODUCT_SCHEMA_VERSION,
        "runtime_snapshot": snapshot,
    });
    let envelope = request.as_object_mut().expect("the envelope is an object");
    for (key, value) in fields.as_object().expect("the fields are an object") {
        envelope.insert(key.clone(), value.clone());
    }
    request
}

fn parse<T: serde::de::DeserializeOwned>(request: serde_json::Value) -> T {
    serde_json::from_value(request).expect("a request naming backend_connected parses")
}

fn refusal<T>(request: serde_json::Value) -> String
where
    T: serde::de::DeserializeOwned + std::fmt::Debug,
{
    serde_json::from_value::<T>(request)
        .expect_err("a sync request without backend_connected must be refused")
        .to_string()
}

#[test]
fn sync_requests_without_backend_connected_are_refused_naming_the_field() {
    let snapshot = snapshot_with_a_pending_audit_event();
    let pull_fields = serde_json::json!({
        "actor": "operator",
        "source": "direct_push",
        "full_snapshot": true,
    });
    let refusals = [
        (
            "check_for_updates",
            refusal::<CheckForUpdatesRequest>(request_json(&snapshot, serde_json::json!({}))),
        ),
        (
            "pull_updates",
            refusal::<PullUpdatesRequest>(request_json(&snapshot, pull_fields)),
        ),
        (
            "push_audit_events",
            refusal::<PushAuditEventsRequest>(request_json(
                &snapshot,
                serde_json::json!({ "max_events": 16 }),
            )),
        ),
    ];
    for (command, message) in refusals {
        assert!(
            message.contains(MISSING_FLAG),
            "{command}: the refusal must name backend_connected, got: {message}"
        );
    }
}

#[test]
fn push_with_backend_connected_false_leaves_the_upload_cursor() {
    let snapshot = snapshot_with_a_pending_audit_event();
    let pending = pending_audit_count(&snapshot);
    let result = push_audit_events(parse(request_json(
        &snapshot,
        serde_json::json!({ "backend_connected": false }),
    )));
    assert_eq!(result.status, OperationStatus::Ok, "{:?}", result.diagnostics);
    assert_eq!(result.pushed_count, 0);
    assert!(result.pushed_event_ids.is_empty(), "{:?}", result.pushed_event_ids);
    assert_eq!(result.pending_count as usize, pending);
    assert_eq!(result.last_uploaded_sequence, 0);
    let after = result
        .runtime_snapshot
        .expect("push_audit_events Ok carries a snapshot");
    assert_eq!(after.audit_uploaded_sequence, 0);
    assert_eq!(pending_audit_count(&after), pending);
}

#[test]
fn export_leaves_the_upload_cursor() {
    let snapshot = snapshot_with_a_pending_audit_event();
    let pending = pending_audit_count(&snapshot);
    let result = export_pending_sync_bundle(parse(request_json(&snapshot, serde_json::json!({}))));
    assert_eq!(result.status, OperationStatus::Ok, "{:?}", result.diagnostics);
    // The export hands back no snapshot, so the caller's session keeps its own.
    let reply = serde_json::to_value(&result).expect("export result serializes");
    assert!(reply.get("runtime_snapshot").is_none(), "{reply}");
    let bundle = result.bundle.expect("export Ok carries a bundle");
    assert_eq!(bundle.audit_uploaded_sequence, 0);
    assert_eq!(bundle.pending_audit_count as usize, pending);
    assert_eq!(bundle.pending_audit_events.len(), pending);
}

#[test]
fn direct_push_pull_leaves_the_upload_cursor() {
    let snapshot = snapshot_with_a_pending_audit_event();
    let next_sequence = snapshot.audit_next_sequence;
    let result = pull_updates(parse(request_json(
        &snapshot,
        serde_json::json!({
            "actor": "operator",
            "backend_connected": false,
            "source": "direct_push",
            "full_snapshot": true,
            "writes": [{ "path": PATH, "value": 6.5 }],
        }),
    )));
    assert_eq!(result.status, OperationStatus::Ok, "{:?}", result.diagnostics);
    assert!(result.audit_event_id.is_some(), "the applied pull records an audit event");
    let after = result
        .runtime_snapshot
        .expect("pull_updates Ok carries a snapshot");
    assert_eq!(after.audit_uploaded_sequence, 0);
    assert!(
        after.audit_next_sequence > next_sequence,
        "the pull's own audit event is pending, not acknowledged"
    );
}

/// The status a transport owner leaves when it last found the backend offline,
/// after an earlier check stored what waits upstream. No sync has succeeded.
fn snapshot_after_an_offline_check() -> RuntimeSnapshot {
    let mut snapshot = snapshot_with_a_pending_audit_event();
    for fields in [
        serde_json::json!({ "backend_connected": true, "pending_update_summary": "1 update" }),
        serde_json::json!({ "backend_connected": false }),
    ] {
        let result = check_for_updates(parse(request_json(&snapshot, fields)));
        assert_eq!(result.status, OperationStatus::Ok, "{:?}", result.diagnostics);
        snapshot = result
            .runtime_snapshot
            .expect("check_for_updates Ok carries a snapshot");
    }
    let status = &snapshot.sync_status;
    assert_eq!(status.sync_state, RuntimeSyncState::Offline);
    assert_eq!(status.last_successful_sync_unix_ms, None);
    assert_eq!(status.pending_update_summary.as_deref(), Some("1 update"));
    let codes: Vec<&str> = status.sync_diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, [crate::sync_transport::E_RUNTIME_SYNC_TRANSPORT_DISCONNECTED]);
    snapshot
}

#[test]
fn direct_push_pull_without_writes_marks_the_sync_status_synced_and_records_no_audit_event() {
    let offline = snapshot_after_an_offline_check();
    // What the ROS adapter sends for a goal without writes.
    let result = pull_updates(parse(request_json(
        &offline,
        serde_json::json!({
            "actor": "operator",
            "backend_connected": false,
            "source": "direct_push",
            "writes": [],
            "full_snapshot": true,
        }),
    )));
    assert_eq!(result.status, OperationStatus::Ok, "{:?}", result.diagnostics);
    assert_eq!(result.audit_event_id, None, "a pull without writes records no audit event");
    let after = result
        .runtime_snapshot
        .expect("pull_updates Ok carries a snapshot");
    let status = &after.sync_status;
    assert_eq!(status.sync_state, RuntimeSyncState::Idle, "offline becomes idle");
    assert!(
        status.last_successful_sync_unix_ms.is_some(),
        "the goal's time becomes the last successful sync"
    );
    assert_eq!(status.pending_update_summary, None, "the summary is cleared");
    assert!(
        status.sync_diagnostics.is_empty(),
        "the offline warning is cleared: {:?}",
        status.sync_diagnostics
    );
    assert_eq!(after.audit_events, offline.audit_events);
    assert_eq!(after.audit_next_sequence, offline.audit_next_sequence);
    assert_eq!(after.audit_uploaded_sequence, offline.audit_uploaded_sequence);
}

#[test]
fn push_with_explicit_true_advances_the_upload_cursor() {
    let snapshot = snapshot_with_a_pending_audit_event();
    let newest = snapshot
        .audit_events
        .iter()
        .map(|event| event.sequence)
        .max()
        .expect("the fixture write recorded an audit event");
    let result = push_audit_events(parse(request_json(
        &snapshot,
        serde_json::json!({ "backend_connected": true }),
    )));
    assert_eq!(result.status, OperationStatus::Ok, "{:?}", result.diagnostics);
    assert_eq!(result.last_uploaded_sequence, newest);
    assert_eq!(result.pending_count, 0);
    let after = result
        .runtime_snapshot
        .expect("push_audit_events Ok carries a snapshot");
    assert_eq!(after.audit_uploaded_sequence, newest);
}
