// SPDX-License-Identifier: BUSL-1.1
//
// ADR-0073 pins on the runtime's two transports, the CLI and the C ABI.
//
// D1 (REQ-RUN-077): the three sync commands that read `backend_connected` carry
// no default for it. A request that omits the field is refused by both
// transports in one text that names it, and it changes nothing in the session.
// While the flag defaulted to `true`, a C ABI caller that had never seen a
// backend acknowledged every pending audit event as uploaded by sending a
// push-audit-events request with no fields.
//
// D5 (REQ-RUN-078): the C ABI keeps the session snapshot behind the handle.
// Open and execute still update it, but no response carries it, so an SDK host
// that relays a reply to a remote caller has no snapshot to relay.
// `configflux_runtime_session_snapshot_json` is the one read. Dropping a
// response field is not additive, so the major moved and a major-1 client is
// refused at the handshake. The CLI keeps the snapshot in every response,
// because its caller owns the session and hands it back on each request.
//
// run_045, the handshake's version contract, moved here from `tests.rs` with
// that major bump.

use super::*;

/// The three commands that read `backend_connected`: the CLI name, the C ABI
/// operation that runs it, and the fields of a request that names every other
/// field the command needs.
fn sync_commands() -> [(&'static str, ConfigFluxRuntimeOperation, serde_json::Value); 3] {
    use ConfigFluxRuntimeOperation as Op;
    [
        ("check-for-updates", Op::CheckForUpdates, serde_json::json!({})),
        (
            "pull-updates",
            Op::PullUpdates,
            serde_json::json!({
                "actor": "run-077",
                "source": "direct_push",
                "full_snapshot": true,
            }),
        ),
        ("push-audit-events", Op::PushAuditEvents, serde_json::json!({})),
    ]
}

fn missing_backend_flag(command: &str) -> String {
    format!("Request for '{command}' command is missing required field 'backend_connected'")
}

/// An S1-smoke session opened through the CLI: the snapshot its response carries.
fn cli_open_snapshot() -> serde_json::Value {
    let open = runtime_open_request_from_resolve(&resolved_fixture(&S1_SMOKE_SPEC));
    let open = serde_json::to_value(open).expect("open request");
    let (code, opened) = run_raw_command("runtime-open", &open);
    assert_eq!(code, EXIT_OK, "{opened}");
    returned_snapshot("runtime-open", &opened)
}

/// An S1-smoke session opened through the C ABI: the handle and the text of the
/// open response. The caller closes the handle once, with `c_abi_close`.
fn c_abi_open() -> (*mut ConfigFluxRuntimeSessionHandle, String) {
    let open = runtime_open_request_from_resolve(&resolved_fixture(&S1_SMOKE_SPEC));
    let open = CString::new(serde_json::to_string(&open).expect("open request")).expect("cstring");
    let mut handle: *mut ConfigFluxRuntimeSessionHandle = ptr::null_mut();
    let mut response: *mut c_char = ptr::null_mut();
    // SAFETY: `open` is a NUL-terminated string that outlives the call, and
    // `handle` and `response` are locals, each valid for a write of one pointer.
    // The handle goes to the caller, and the string is freed below.
    let status =
        unsafe { configflux_runtime_session_open(open.as_ptr(), &mut handle, &mut response) };
    assert_eq!(status, ConfigFluxRuntimeAbiStatus::Ok);
    assert!(!handle.is_null() && !response.is_null(), "a usable open returns a session");
    // SAFETY: the open succeeded, so `response` is a non-null, NUL-terminated
    // string the ABI allocated, and nothing else frees it.
    (handle, unsafe { take_c_string(response) })
}

/// The snapshot the session behind `handle` holds, read through the ABI.
/// `handle` is an open session, from `c_abi_open` or a sibling module's open,
/// that has not been closed.
pub(super) fn c_abi_snapshot(handle: *mut ConfigFluxRuntimeSessionHandle) -> RuntimeSnapshot {
    let mut snapshot: *mut c_char = ptr::null_mut();
    // SAFETY: `handle` is an open session no other call uses while this one
    // runs (each test opens its own), and `snapshot` is a local valid for a
    // write of one pointer.
    let status = unsafe { configflux_runtime_session_snapshot_json(handle, &mut snapshot) };
    assert_eq!(status, ConfigFluxRuntimeAbiStatus::Ok);
    // SAFETY: the read succeeded, so `snapshot` is a non-null, NUL-terminated
    // string the ABI allocated, and nothing else frees it.
    serde_json::from_str(&unsafe { take_c_string(snapshot) }).expect("session snapshot")
}

/// Closes a handle from `c_abi_open` or a sibling module's open. Each test
/// calls it once, last.
pub(super) fn c_abi_close(handle: *mut ConfigFluxRuntimeSessionHandle) {
    // SAFETY: `handle` came from a successful open, has not been closed, and is
    // not used after this call.
    let status = unsafe { configflux_runtime_session_close(handle) };
    assert_eq!(status, ConfigFluxRuntimeAbiStatus::Ok);
}

/// A local write through the ABI, which leaves an audit event pending upload.
/// Returns the text of its response.
fn c_abi_local_write(handle: *mut ConfigFluxRuntimeSessionHandle) -> String {
    let path = S1_SMOKE_SPEC.mutable_path.expect("mutable path");
    let request = serde_json::json!({
        "schema_version": PRODUCT_SCHEMA_VERSION,
        "path": path,
        "value": 0.44,
    });
    let (status, body) = c_abi_execute(handle, ConfigFluxRuntimeOperation::SetParameter, &request);
    assert_eq!(status, ConfigFluxRuntimeAbiStatus::Ok, "{body:?}");
    let body = body.expect("set-parameter responds");
    let response: serde_json::Value = serde_json::from_str(&body).expect("set-parameter JSON");
    assert_eq!(response["status"], "ok", "{body}");
    body
}

fn assert_no_snapshot(label: &str, response: &str) {
    let value: serde_json::Value = serde_json::from_str(response)
        .unwrap_or_else(|error| panic!("{label}: the response is not JSON: {error}"));
    assert!(
        value.get("runtime_snapshot").is_none(),
        "{label}: a C ABI response must not carry the session snapshot: {response}"
    );
}

#[test]
fn run_077_sync_requests_require_backend_connected() {
    // The CLI refuses each request as a transport error, before the command runs.
    let snapshot = cli_open_snapshot();
    for (command, _, fields) in sync_commands() {
        let request = raw_request(&snapshot, fields);
        let output = run_cli(&[command], &serde_json::to_vec(&request).expect("request"));
        assert_eq!(output.exit_code, EXIT_TRANSPORT_ERROR, "{command}: {}", output.stderr);
        assert!(output.stdout.is_empty(), "{command}: a refused request emits no envelope");
        let refusal = format!("{E_RUNTIME_CLI_REQUEST_INVALID}: {}", missing_backend_flag(command));
        assert!(output.stderr.starts_with(&refusal), "{command}: {}", output.stderr);
    }

    // The C ABI refuses each one as InvalidJson in the CLI's words. The session
    // holds a pending audit event, so a request that acknowledged it would show.
    let (handle, _) = c_abi_open();
    c_abi_local_write(handle);
    let before = c_abi_snapshot(handle);
    assert!(
        before.audit_events.iter().any(|event| event.sequence > before.audit_uploaded_sequence),
        "the write must leave an audit event pending upload"
    );
    for (command, op, mut request) in sync_commands() {
        request["schema_version"] = serde_json::json!(PRODUCT_SCHEMA_VERSION);
        let (status, body) = c_abi_execute(handle, op, &request);
        assert_eq!(status, ConfigFluxRuntimeAbiStatus::InvalidJson, "{command}: {body:?}");
        let body = body.unwrap_or_else(|| panic!("{command}: the refusal carries its diagnostic"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&body).expect("diagnostic JSON"),
            serde_json::json!({
                "status": "error",
                "code": E_RUNTIME_CLI_REQUEST_INVALID,
                "message": missing_backend_flag(command),
            }),
            "{command}: the ABI reports what the CLI prints"
        );
    }
    let after = c_abi_snapshot(handle);
    assert_eq!(after.audit_uploaded_sequence, before.audit_uploaded_sequence);
    assert_eq!(after, before, "a refused request changes nothing in the session");
    c_abi_close(handle);
}

#[test]
fn run_078_c_abi_responses_carry_no_runtime_snapshot() {
    // Open binds the snapshot to the handle and does not hand it back.
    let (handle, opened) = c_abi_open();
    assert_no_snapshot("runtime-open", &opened);
    let before = c_abi_snapshot(handle);

    // A write updates the session, which only `snapshot_json` reads.
    let written = c_abi_local_write(handle);
    assert_no_snapshot("set-parameter", &written);
    let after = c_abi_snapshot(handle);
    assert!(
        after.audit_next_sequence > before.audit_next_sequence,
        "the session recorded the write"
    );
    assert_ne!(after.dirty_overlay, before.dirty_overlay, "the session holds the write");

    // Every operation's response, each request naming its declared fields only.
    for (command, op, _, mut request) in strict_envelope_rows(&S1_SMOKE_SPEC) {
        let Some(op) = op else { continue };
        request["schema_version"] = serde_json::json!(PRODUCT_SCHEMA_VERSION);
        let (status, body) = c_abi_execute(handle, op, &request);
        assert_eq!(status, ConfigFluxRuntimeAbiStatus::Ok, "{command}: {body:?}");
        assert_no_snapshot(command, &body.unwrap_or_else(|| panic!("{command}: no response")));
    }
    c_abi_close(handle);

    // The CLI's caller owns its session, so the CLI's responses keep it.
    let snapshot = cli_open_snapshot();
    let path = S1_SMOKE_SPEC.mutable_path.expect("mutable path");
    let write = raw_request(&snapshot, serde_json::json!({ "path": path, "value": 0.44 }));
    let (code, written) = run_raw_command("set-parameter", &write);
    assert_eq!(code, EXIT_OK, "{written}");
    returned_snapshot("set-parameter", &written);

    // The major moved for the dropped field, so a major-1 client of any minor
    // is refused, and the handshake reports the version it would have needed.
    for expected_minor in 0..=4 {
        let mut seen = ConfigFluxRuntimeAbiVersion {
            major: 0,
            minor: 0,
            patch: 0,
        };
        // SAFETY: `seen` is a local valid for a write of one version.
        let status = unsafe { configflux_runtime_abi_handshake(1, expected_minor, &mut seen) };
        assert_eq!(
            status,
            ConfigFluxRuntimeAbiStatus::VersionMismatch,
            "a 1.{expected_minor} client must be refused"
        );
        assert_eq!((seen.major, seen.minor), (2, 1));
    }
}

/// The handshake rejects a major-version mismatch and reports the current ABI
/// version (2.1 after ADR-0074 D4, 2.0 after ADR-0073 D5; 1.4 after ADR-0065
/// D5, 1.3 after ADR-0064 D5.5, 1.2 after ADR-0060 D5, 1.1
/// after the runtime-open precondition fix).
/// A minor bump keeps lower-`expected_minor` clients of the same major
/// compatible (`expected_minor <= ABI minor`); a major bump refuses every older
/// client. The assertions below are symbolic and stay green across a bump.
#[test]
fn run_045_ffi_handshake_version_contract() {
    let mut version = ConfigFluxRuntimeAbiVersion {
        major: 0,
        minor: 0,
        patch: 0,
    };
    // SAFETY: `version` is a local valid for a write of one version.
    let status = unsafe { configflux_runtime_abi_handshake(99, 0, &mut version) };
    assert_eq!(status, ConfigFluxRuntimeAbiStatus::VersionMismatch);
    assert_eq!(version.major, CONFIGFLUX_RUNTIME_C_ABI_VERSION_MAJOR);
    assert_eq!(version.minor, CONFIGFLUX_RUNTIME_C_ABI_VERSION_MINOR);

    // ADR-0073 D5: responses stopped carrying the session snapshot, which no
    // older client can be told about additively, so the major moved 1 -> 2 and
    // the minor reset 4 -> 0. The 1.4 protocol-schema accessor is unchanged.
    // ADR-0074 D4: `PullUpdates` refuses a pull that breaks a declared
    // constraint, which 2.0 accepted, so the minor moved 0 -> 1.
    assert_eq!(
        (CONFIGFLUX_RUNTIME_C_ABI_VERSION_MAJOR, CONFIGFLUX_RUNTIME_C_ABI_VERSION_MINOR),
        (2, 1),
        "constraint-checked pulls are advertised as ABI 2.1"
    );
    assert_eq!(
        configflux_runtime_protocol_schema_version(),
        PRODUCT_SCHEMA_VERSION,
        "the accessor must report the protocol schema the runtime enforces"
    );

    // Every minor up to and including the current one still handshakes Ok, so
    // no existing client is invalidated by the bump.
    for expected_minor in 0..=CONFIGFLUX_RUNTIME_C_ABI_VERSION_MINOR {
        let mut seen = ConfigFluxRuntimeAbiVersion {
            major: 0,
            minor: 0,
            patch: 0,
        };
        // SAFETY: `seen` is a local valid for a write of one version.
        let ok = unsafe {
            configflux_runtime_abi_handshake(
                CONFIGFLUX_RUNTIME_C_ABI_VERSION_MAJOR,
                expected_minor,
                &mut seen,
            )
        };
        assert_eq!(
            ok,
            ConfigFluxRuntimeAbiStatus::Ok,
            "an expected_minor={expected_minor} client must remain compatible with ABI 2.1"
        );
        assert_eq!(seen.minor, CONFIGFLUX_RUNTIME_C_ABI_VERSION_MINOR);
    }

    // A client expecting a minor this build does not implement is refused.
    let mut future = ConfigFluxRuntimeAbiVersion {
        major: 0,
        minor: 0,
        patch: 0,
    };
    // SAFETY: `future` is a local valid for a write of one version.
    let mismatch = unsafe {
        configflux_runtime_abi_handshake(
            CONFIGFLUX_RUNTIME_C_ABI_VERSION_MAJOR,
            CONFIGFLUX_RUNTIME_C_ABI_VERSION_MINOR + 1,
            &mut future,
        )
    };
    assert_eq!(
        mismatch,
        ConfigFluxRuntimeAbiStatus::VersionMismatch,
        "expected_minor above the ABI minor must be refused"
    );
}
