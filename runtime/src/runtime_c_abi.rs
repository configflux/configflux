// SPDX-License-Identifier: BUSL-1.1
//
// Runtime C ABI surface for ConfigFlux runtime-core operations.
//
// # Where this lives and why (ADR-0003 §2, ADR-0030 D2 Amendment 1)
//
// This module was moved out of the compiler crate. The exported
// `configflux_runtime_session_open` symbol must enforce the ADR-0030 D2
// open-time `.ccm` solver-model precondition, and that check requires the
// `solver` crate (`Session::load_ccm`). The compiler crate may NEVER import
// `solver` (ADR-0003 §2, mechanically enforced via the crate graph), so the
// C ABI cannot live there and still fail closed. The runtime crate already
// depends on both `compiler` and `solver`, so the open entrypoint delegates to
// `crate::solver_validation::runtime_open_with_solver_validation` — the SAME
// enforcement point the runtime CLI handler uses. CLI and ABI opens now apply
// the precondition uniformly; an SDK-driven open (C++/ROS2) can no longer
// bypass D2.
//
// # Caller obligations (ADR-0072 D1)
//
// docs/runtime-c-abi.md §3 and §3.1 state every obligation a C caller of this
// ABI carries. The Safety section on each `unsafe fn` below repeats the ones
// that apply to it and states none the doc does not, so an obligation found
// missing enters the doc first, in the same change.

use crate::solver_validation::runtime_open_with_solver_validation;
use crate::write_enforcement::{
    commit_configuration_with_solver_validation, pull_updates_with_solver_validation,
    set_parameter_with_solver_validation, set_parameters_atomically_with_solver_validation,
};
use compiler::product_api::{OperationStatus, PRODUCT_SCHEMA_VERSION};
use compiler::runtime_api::{
    check_for_updates, export_pending_sync_bundle, get_auto_reset_policy,
    get_configuration_identity, get_dirty_metadata, get_parameter, get_scope_metadata,
    get_sync_status, list_dirty_parameters, list_parameters, push_audit_events,
    rollback_dirty, set_auto_reset_policy, subscribe_events,
    CheckForUpdatesRequest, CheckForUpdatesResult, CommitConfigurationRequest,
    CommitConfigurationResult, ExportPendingSyncBundleRequest, ExportPendingSyncBundleResult,
    GetAutoResetPolicyRequest, GetAutoResetPolicyResult, GetConfigurationIdentityRequest,
    GetConfigurationIdentityResult, GetDirtyMetadataRequest, GetDirtyMetadataResult,
    GetParameterRequest, GetParameterResult, GetScopeMetadataRequest, GetScopeMetadataResult,
    GetSyncStatusRequest, GetSyncStatusResult, ListDirtyParametersRequest,
    ListDirtyParametersResult, ListParametersRequest, ListParametersResult, PullUpdatesRequest,
    PullUpdatesResult, PushAuditEventsRequest, PushAuditEventsResult, RollbackDirtyRequest,
    RollbackDirtyResult, RuntimeOpenRequest, RuntimeSnapshot, SetAutoResetPolicyRequest,
    SetAutoResetPolicyResult, SetParameterRequest, SetParameterResult,
    SetParametersAtomicallyRequest, SetParametersAtomicallyResult, SubscribeEventsRequest,
    SubscribeEventsResult,
};
use std::ffi::{c_char, CStr, CString};
use std::ptr;

mod session_snapshot;
use session_snapshot::execute_with_snapshot;

// ABI version 2.1 (ADR-0074 D4): every symbol and C signature is unchanged
// from 2.0. `PullUpdates` now checks a pull's writes against the model's
// declared constraints and refuses a pull whose result breaks one, which 2.0
// accepted. The minor is the only channel that advertises it, so a client that
// relies on the check asks for `expected_minor` 1.
//
// ABI version 2.0 (ADR-0073 D5): no response carries `runtime_snapshot`. Open
// and execute still update the session behind the handle, and
// `configflux_runtime_session_snapshot_json` is the one read of it, so a host
// that relays a response to a remote caller has no snapshot to relay. Every
// symbol and C signature is unchanged, but a dropped response field is not
// additive: a 1.x client read the snapshot from the response. The major moves
// and the minor restarts, so the handshake refuses every major-1 client.
//
// ABI version 1.4 (ADR-0065 D5): one export is new,
// `configflux_runtime_protocol_schema_version`, which reports the protocol
// `schema_version` this runtime accepts. Every 1.3 symbol and C signature is
// unchanged, so the change is additive: a 1.3 client never calls it, and a 1.4
// client compares it after the handshake with the version it was compiled
// against, refusing a mismatched runtime at open rather than at its first
// request.
//
// ABI version 1.3 (ADR-0064 D5.5): the exported symbols and their C signatures
// are byte-identical to 1.2. Two behaviours are new, and the minor is the only
// channel that advertises them: (a) `configflux_runtime_session_snapshot_json`
// output may carry a `facet` key inside a resolved parameter, naming the facet
// that parameter is the declared runtime handle for, and (b) constraint
// enforcement on the write path follows those DECLARED bindings — a parameter
// that merely shares a facet's name is no longer treated as that facet, and is
// therefore no longer constraint-checked. `PRODUCT_SCHEMA_VERSION` deliberately
// stays 5: the field is additive and `#[serde(default)]`, so no existing payload
// changes meaning and no golden pre-image moves.
//
// ABI version 1.2 (ADR-0060 D5): the exported symbols and
// their C signatures are byte-identical to 1.1, but the runtime now (a) honours
// a `closed_facet_domains` key on the open payload, (b) emits that key from
// `configflux_runtime_session_snapshot_json`, and (c) FAILS the open with
// `E_RUNTIME_OPEN_FACET_DOMAIN_UNKNOWN` when a supplied table names a facet or
// value the bound `.ccm` does not carry. The minor is the only channel that
// advertises those three; a CLI client gets the same behaviour with no version
// signal, because `PRODUCT_SCHEMA_VERSION` deliberately stays put (both
// additions are `#[serde(default)]`, so no existing payload's meaning changes
// and no golden pre-image moves).
//
// ABI version 1.1: the exported symbols and their C
// signatures were byte-identical to 1.0, but `configflux_runtime_session_open`
// began enforcing the ADR-0030 D2 `.ccm` precondition and can fail closed with
// an `E_RUNTIME_OPEN_SOLVER_MODEL_UNAVAILABLE` envelope where 1.0 always
// returned a snapshot for any loadable request.
//
// The four 1.x changes were additive, so the minor moved while the major stayed
// 1: the handshake rule (`expected_minor <= ABI minor`) kept existing
// `expected_minor` 0 through 3 clients passing while advertising each change
// honestly.
pub const CONFIGFLUX_RUNTIME_C_ABI_VERSION_MAJOR: u32 = 2;
pub const CONFIGFLUX_RUNTIME_C_ABI_VERSION_MINOR: u32 = 1;
pub const CONFIGFLUX_RUNTIME_C_ABI_VERSION_PATCH: u32 = 0;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigFluxRuntimeAbiVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFluxRuntimeAbiStatus {
    Ok = 0,
    NullPointer = 1,
    InvalidUtf8 = 2,
    InvalidJson = 3,
    VersionMismatch = 4,
    InvalidHandle = 5,
    UnsupportedOperation = 6,
    InternalError = 7,
    CStringContainsNul = 8,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFluxRuntimeOperation {
    GetScopeMetadata = 1,
    ListParameters = 2,
    GetParameter = 3,
    SetParameter = 4,
    SetParametersAtomically = 5,
    ListDirtyParameters = 6,
    GetDirtyMetadata = 7,
    RollbackDirty = 8,
    CommitConfiguration = 9,
    GetConfigurationIdentity = 10,
    SetAutoResetPolicy = 11,
    GetAutoResetPolicy = 12,
    CheckForUpdates = 13,
    PullUpdates = 14,
    GetSyncStatus = 15,
    SubscribeEvents = 16,
    PushAuditEvents = 17,
    ExportPendingSyncBundle = 18,
}

impl TryFrom<u32> for ConfigFluxRuntimeOperation {
    type Error = ConfigFluxRuntimeAbiStatus;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::GetScopeMetadata),
            2 => Ok(Self::ListParameters),
            3 => Ok(Self::GetParameter),
            4 => Ok(Self::SetParameter),
            5 => Ok(Self::SetParametersAtomically),
            6 => Ok(Self::ListDirtyParameters),
            7 => Ok(Self::GetDirtyMetadata),
            8 => Ok(Self::RollbackDirty),
            9 => Ok(Self::CommitConfiguration),
            10 => Ok(Self::GetConfigurationIdentity),
            11 => Ok(Self::SetAutoResetPolicy),
            12 => Ok(Self::GetAutoResetPolicy),
            13 => Ok(Self::CheckForUpdates),
            14 => Ok(Self::PullUpdates),
            15 => Ok(Self::GetSyncStatus),
            16 => Ok(Self::SubscribeEvents),
            17 => Ok(Self::PushAuditEvents),
            18 => Ok(Self::ExportPendingSyncBundle),
            _ => Err(ConfigFluxRuntimeAbiStatus::UnsupportedOperation),
        }
    }
}

impl ConfigFluxRuntimeOperation {
    /// The runtime CLI command that runs this operation. A refused request
    /// names it, so the ABI and the CLI report one text (ADR-0066 D4).
    fn command_name(self) -> &'static str {
        match self {
            Self::GetScopeMetadata => "get-scope-metadata",
            Self::ListParameters => "list-parameters",
            Self::GetParameter => "get-parameter",
            Self::SetParameter => "set-parameter",
            Self::SetParametersAtomically => "set-parameters-atomically",
            Self::ListDirtyParameters => "list-dirty-parameters",
            Self::GetDirtyMetadata => "get-dirty-metadata",
            Self::RollbackDirty => "rollback-dirty",
            Self::CommitConfiguration => "commit-configuration",
            Self::GetConfigurationIdentity => "get-configuration-identity",
            Self::SetAutoResetPolicy => "set-auto-reset-policy",
            Self::GetAutoResetPolicy => "get-auto-reset-policy",
            Self::CheckForUpdates => "check-for-updates",
            Self::PullUpdates => "pull-updates",
            Self::GetSyncStatus => "get-sync-status",
            Self::SubscribeEvents => "subscribe-events",
            Self::PushAuditEvents => "push-audit-events",
            Self::ExportPendingSyncBundle => "export-pending-sync-bundle",
        }
    }
}

#[repr(C)]
pub struct ConfigFluxRuntimeSessionHandle {
    _private: [u8; 0],
}

struct RuntimeSessionState {
    snapshot: RuntimeSnapshot,
}

/// A Rust panic must never unwind into the C caller: on rustc >= 1.81 that
/// unwind is a defined process abort, which would kill the embedding host
/// (C++ SDK, ROS 2 node) instead of returning a status. Every exported entry
/// point below routes its body through this guard so an unexpected panic
/// surfaces as `InternalError` and the host keeps running.
fn abi_panic_guard(
    body: impl FnOnce() -> ConfigFluxRuntimeAbiStatus,
) -> ConfigFluxRuntimeAbiStatus {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(status) => status,
        Err(_) => ConfigFluxRuntimeAbiStatus::InternalError,
    }
}

#[no_mangle]
pub extern "C" fn configflux_runtime_abi_version() -> ConfigFluxRuntimeAbiVersion {
    ConfigFluxRuntimeAbiVersion {
        major: CONFIGFLUX_RUNTIME_C_ABI_VERSION_MAJOR,
        minor: CONFIGFLUX_RUNTIME_C_ABI_VERSION_MINOR,
        patch: CONFIGFLUX_RUNTIME_C_ABI_VERSION_PATCH,
    }
}

/// # Safety
///
/// `out_version` is null, which returns `NullPointer`, or valid for a write of
/// one `ConfigFluxRuntimeAbiVersion`.
#[no_mangle]
pub unsafe extern "C" fn configflux_runtime_abi_handshake(
    expected_major: u32,
    expected_minor: u32,
    out_version: *mut ConfigFluxRuntimeAbiVersion,
) -> ConfigFluxRuntimeAbiStatus {
    abi_panic_guard(|| {
        if out_version.is_null() {
            return ConfigFluxRuntimeAbiStatus::NullPointer;
        }
        *out_version = configflux_runtime_abi_version();
        if expected_major != CONFIGFLUX_RUNTIME_C_ABI_VERSION_MAJOR
            || expected_minor > CONFIGFLUX_RUNTIME_C_ABI_VERSION_MINOR
        {
            return ConfigFluxRuntimeAbiStatus::VersionMismatch;
        }
        ConfigFluxRuntimeAbiStatus::Ok
    })
}

/// The protocol `schema_version` this runtime accepts on every request (ABI
/// 1.4, ADR-0065 D5), read from `PRODUCT_SCHEMA_VERSION` rather than restated.
/// Like `configflux_runtime_abi_version` it returns a constant and cannot
/// panic, so it needs no `abi_panic_guard`.
#[no_mangle]
pub extern "C" fn configflux_runtime_protocol_schema_version() -> u32 {
    PRODUCT_SCHEMA_VERSION
}

/// # Safety
///
/// - `runtime_open_request_json` is null or a NUL-terminated string that stays
///   valid and unchanged until the call returns.
/// - `out_handle` and `out_response_json` are each null or valid for a write
///   of one pointer.
/// - A handle written to `out_handle` is owned by the caller, who passes it to
///   `configflux_runtime_session_close` exactly once and does not use it after.
/// - A string written to `out_response_json` is owned by the ABI and is
///   released only with `configflux_runtime_string_free`.
#[no_mangle]
pub unsafe extern "C" fn configflux_runtime_session_open(
    runtime_open_request_json: *const c_char,
    out_handle: *mut *mut ConfigFluxRuntimeSessionHandle,
    out_response_json: *mut *mut c_char,
) -> ConfigFluxRuntimeAbiStatus {
    abi_panic_guard(|| {
        if out_handle.is_null() || out_response_json.is_null() {
            return ConfigFluxRuntimeAbiStatus::NullPointer;
        }
        *out_handle = ptr::null_mut();
        *out_response_json = ptr::null_mut();

        let request_json = match c_string_to_rust(runtime_open_request_json) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let request: RuntimeOpenRequest = match serde_json::from_str(&request_json) {
            Ok(value) => value,
            Err(_) => return ConfigFluxRuntimeAbiStatus::InvalidJson,
        };

        // ADR-0030 D2: go through the runtime-crate validation
        // wrapper, NOT bare `runtime_open`. This is the same fail-closed `.ccm`
        // precondition the runtime CLI handler enforces, so an SDK-driven open
        // cannot accept a snapshot without a loadable, symbol-bearing `.ccm`. A
        // failed precondition is surfaced as a domain error in the response JSON
        // (`status=error` + `E_RUNTIME_OPEN_SOLVER_MODEL_UNAVAILABLE`) and yields no
        // session handle, mirroring every other runtime-domain rejection.
        let mut response = runtime_open_with_solver_validation(request);
        // ADR-0073 D5: the handle keeps the snapshot; the response drops it.
        let snapshot = response.runtime_snapshot.take();
        let response_json = match serde_json::to_string(&response) {
            Ok(value) => value,
            Err(_) => return ConfigFluxRuntimeAbiStatus::InternalError,
        };
        let status = write_rust_string_to_c(out_response_json, response_json);
        if status != ConfigFluxRuntimeAbiStatus::Ok {
            return status;
        }

        if response.status == OperationStatus::Ok {
            if let Some(snapshot) = snapshot {
                let state = Box::new(RuntimeSessionState { snapshot });
                *out_handle = Box::into_raw(state) as *mut ConfigFluxRuntimeSessionHandle;
            }
        }

        ConfigFluxRuntimeAbiStatus::Ok
    })
}

/// # Safety
///
/// - `handle` is null or a handle `configflux_runtime_session_open` returned
///   that has not been closed.
/// - The handle is single-threaded: no other call may use it while this one
///   runs, from another thread or reentrantly (docs/runtime-c-abi.md §3.1).
/// - `request_json` is null or a NUL-terminated string that stays valid and
///   unchanged until the call returns.
/// - `out_response_json` is null or valid for a write of one pointer.
/// - A string written to `out_response_json` is owned by the ABI and is
///   released only with `configflux_runtime_string_free`.
#[no_mangle]
pub unsafe extern "C" fn configflux_runtime_session_execute_json(
    handle: *mut ConfigFluxRuntimeSessionHandle,
    operation: u32,
    request_json: *const c_char,
    out_response_json: *mut *mut c_char,
) -> ConfigFluxRuntimeAbiStatus {
    abi_panic_guard(|| {
        if out_response_json.is_null() {
            return ConfigFluxRuntimeAbiStatus::NullPointer;
        }
        *out_response_json = ptr::null_mut();

        let session = match session_from_handle(handle) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let op = match ConfigFluxRuntimeOperation::try_from(operation) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let request_payload = match c_string_to_rust(request_json) {
            Ok(value) => value,
            Err(status) => return status,
        };

        macro_rules! dispatch {
            ($request_ty:ty, $response_ty:ty, $handler:path) => {
                execute_with_snapshot::<$request_ty, $response_ty, _>(
                    session,
                    op.command_name(),
                    &request_payload,
                    $handler,
                )
            };
        }

        let response_json = match op {
            ConfigFluxRuntimeOperation::GetScopeMetadata => {
                dispatch!(GetScopeMetadataRequest, GetScopeMetadataResult, get_scope_metadata)
            }
            ConfigFluxRuntimeOperation::ListParameters => {
                dispatch!(ListParametersRequest, ListParametersResult, list_parameters)
            }
            ConfigFluxRuntimeOperation::GetParameter => {
                dispatch!(GetParameterRequest, GetParameterResult, get_parameter)
            }
            // ADR-0017 amendment D7: the write arms go
            // through the runtime-crate validation wrappers, NOT the raw
            // `compiler::runtime_api` entry points. Until this change they
            // dispatched straight to the compiler, so every C++/ROS2 SDK write
            // ran with no solver check at all — not even the `choices`-based one
            // the CLI already had. That is the same split already closed
            // for open, and it is closed here for the same reason: enforcement
            // that a caller can sidestep by picking a transport is not
            // enforcement. There are four: these two, `CommitConfiguration`
            // and, since ADR-0074 D3, `PullUpdates`.
            ConfigFluxRuntimeOperation::SetParameter => dispatch!(
                SetParameterRequest,
                SetParameterResult,
                set_parameter_with_solver_validation
            ),
            ConfigFluxRuntimeOperation::SetParametersAtomically => dispatch!(
                SetParametersAtomicallyRequest,
                SetParametersAtomicallyResult,
                set_parameters_atomically_with_solver_validation
            ),
            ConfigFluxRuntimeOperation::ListDirtyParameters => {
                dispatch!(ListDirtyParametersRequest, ListDirtyParametersResult, list_dirty_parameters)
            }
            ConfigFluxRuntimeOperation::GetDirtyMetadata => {
                dispatch!(GetDirtyMetadataRequest, GetDirtyMetadataResult, get_dirty_metadata)
            }
            ConfigFluxRuntimeOperation::RollbackDirty => {
                dispatch!(RollbackDirtyRequest, RollbackDirtyResult, rollback_dirty)
            }
            ConfigFluxRuntimeOperation::CommitConfiguration => dispatch!(
                CommitConfigurationRequest,
                CommitConfigurationResult,
                commit_configuration_with_solver_validation
            ),
            ConfigFluxRuntimeOperation::GetConfigurationIdentity => dispatch!(
                GetConfigurationIdentityRequest,
                GetConfigurationIdentityResult,
                get_configuration_identity
            ),
            ConfigFluxRuntimeOperation::SetAutoResetPolicy => {
                dispatch!(SetAutoResetPolicyRequest, SetAutoResetPolicyResult, set_auto_reset_policy)
            }
            ConfigFluxRuntimeOperation::GetAutoResetPolicy => {
                dispatch!(GetAutoResetPolicyRequest, GetAutoResetPolicyResult, get_auto_reset_policy)
            }
            ConfigFluxRuntimeOperation::CheckForUpdates => {
                dispatch!(CheckForUpdatesRequest, CheckForUpdatesResult, check_for_updates)
            }
            ConfigFluxRuntimeOperation::PullUpdates => dispatch!(
                PullUpdatesRequest,
                PullUpdatesResult,
                pull_updates_with_solver_validation
            ),
            ConfigFluxRuntimeOperation::GetSyncStatus => {
                dispatch!(GetSyncStatusRequest, GetSyncStatusResult, get_sync_status)
            }
            ConfigFluxRuntimeOperation::SubscribeEvents => {
                dispatch!(SubscribeEventsRequest, SubscribeEventsResult, subscribe_events)
            }
            ConfigFluxRuntimeOperation::PushAuditEvents => {
                dispatch!(PushAuditEventsRequest, PushAuditEventsResult, push_audit_events)
            }
            ConfigFluxRuntimeOperation::ExportPendingSyncBundle => dispatch!(
                ExportPendingSyncBundleRequest,
                ExportPendingSyncBundleResult,
                export_pending_sync_bundle
            ),
        };

        match response_json {
            Ok(payload) => write_rust_string_to_c(out_response_json, payload),
            // A refused request hands back its diagnostic with the status; the
            // status stands even if the diagnostic cannot be written.
            Err((status, diagnostic)) => {
                if let Some(diagnostic) = diagnostic {
                    let _ = write_rust_string_to_c(out_response_json, diagnostic);
                }
                status
            }
        }
    })
}

/// # Safety
///
/// - `handle` is null or a handle `configflux_runtime_session_open` returned
///   that has not been closed, and no other call may use it while this one
///   runs (docs/runtime-c-abi.md §3.1).
/// - `out_snapshot_json` is null or valid for a write of one pointer.
/// - A string written to `out_snapshot_json` is owned by the ABI and is
///   released only with `configflux_runtime_string_free`.
#[no_mangle]
pub unsafe extern "C" fn configflux_runtime_session_snapshot_json(
    handle: *const ConfigFluxRuntimeSessionHandle,
    out_snapshot_json: *mut *mut c_char,
) -> ConfigFluxRuntimeAbiStatus {
    abi_panic_guard(|| {
        if out_snapshot_json.is_null() {
            return ConfigFluxRuntimeAbiStatus::NullPointer;
        }
        *out_snapshot_json = ptr::null_mut();

        if handle.is_null() {
            return ConfigFluxRuntimeAbiStatus::InvalidHandle;
        }
        let session = &*(handle as *const RuntimeSessionState);
        let snapshot_json = match serde_json::to_string(&session.snapshot) {
            Ok(value) => value,
            Err(_) => return ConfigFluxRuntimeAbiStatus::InternalError,
        };
        write_rust_string_to_c(out_snapshot_json, snapshot_json)
    })
}

/// # Safety
///
/// `handle` is null, which returns `InvalidHandle`, or a handle
/// `configflux_runtime_session_open` returned that has not already been
/// closed, and no other call may be using it (docs/runtime-c-abi.md §3.1).
/// The handle must not be used after this call.
#[no_mangle]
pub unsafe extern "C" fn configflux_runtime_session_close(
    handle: *mut ConfigFluxRuntimeSessionHandle,
) -> ConfigFluxRuntimeAbiStatus {
    abi_panic_guard(|| {
        if handle.is_null() {
            return ConfigFluxRuntimeAbiStatus::InvalidHandle;
        }
        drop(Box::from_raw(handle as *mut RuntimeSessionState));
        ConfigFluxRuntimeAbiStatus::Ok
    })
}

/// # Safety
///
/// `value` is null or a string this ABI returned that has not already been
/// freed, and its length has not changed since: this call recomputes the
/// length through `CString::from_raw`, so a NUL written inside the string, or
/// its terminating NUL overwritten, makes the release undefined behaviour. The
/// string must not be released with any other allocator, and must not be used
/// after this call.
#[no_mangle]
pub unsafe extern "C" fn configflux_runtime_string_free(value: *mut c_char) {
    // Returns no status, so a panic here can only be swallowed — the guard
    // still must exist to stop the unwind-into-C abort.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if value.is_null() {
            return;
        }
        let _ = CString::from_raw(value);
    }));
}

/// # Safety
///
/// `handle` is null or a live handle from `configflux_runtime_session_open`.
/// The returned `&mut` must not outlive the handle and must not alias another
/// reference to the same session (the single-thread rule,
/// docs/runtime-c-abi.md §3.1).
unsafe fn session_from_handle<'a>(
    handle: *mut ConfigFluxRuntimeSessionHandle,
) -> Result<&'a mut RuntimeSessionState, ConfigFluxRuntimeAbiStatus> {
    if handle.is_null() {
        return Err(ConfigFluxRuntimeAbiStatus::InvalidHandle);
    }
    Ok(&mut *(handle as *mut RuntimeSessionState))
}

/// # Safety
///
/// `ptr` is null or a NUL-terminated string that stays valid for reads and
/// unchanged for the duration of the call.
unsafe fn c_string_to_rust(ptr: *const c_char) -> Result<String, ConfigFluxRuntimeAbiStatus> {
    if ptr.is_null() {
        return Err(ConfigFluxRuntimeAbiStatus::NullPointer);
    }
    CStr::from_ptr(ptr)
        .to_str()
        .map(|value| value.to_string())
        .map_err(|_| ConfigFluxRuntimeAbiStatus::InvalidUtf8)
}

/// # Safety
///
/// `out` is null or valid for a write of one pointer.
unsafe fn write_rust_string_to_c(
    out: *mut *mut c_char,
    value: String,
) -> ConfigFluxRuntimeAbiStatus {
    if out.is_null() {
        return ConfigFluxRuntimeAbiStatus::NullPointer;
    }
    let c_string = match CString::new(value) {
        Ok(value) => value,
        Err(_) => return ConfigFluxRuntimeAbiStatus::CStringContainsNul,
    };
    *out = c_string.into_raw();
    ConfigFluxRuntimeAbiStatus::Ok
}

#[cfg(test)]
mod abi_panic_guard_tests {
    use super::*;

    #[test]
    fn passes_through_the_body_status() {
        let status = abi_panic_guard(|| ConfigFluxRuntimeAbiStatus::VersionMismatch);
        assert_eq!(status, ConfigFluxRuntimeAbiStatus::VersionMismatch);
    }

    #[test]
    fn maps_a_panicking_body_to_internal_error() {
        // The deliberate panic prints one message to the captured test log;
        // touching the process-global panic hook to silence it would race
        // with parallel tests, which is worse than the noise.
        let status = abi_panic_guard(|| panic!("deliberate panic for the guard test"));
        assert_eq!(status, ConfigFluxRuntimeAbiStatus::InternalError);
    }
}
