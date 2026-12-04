// SPDX-License-Identifier: BUSL-1.1
//
// ADR-0074 (REQ-RUN-079): a pull's writes are checked against the model's
// declared constraints, as the writes of `set-parameter`,
// `set-parameters-atomically` and `commit-configuration` are (ADR-0017's
// 2026-08-03 amendment).
//
// `pull-updates` and the C ABI's `PullUpdates` handed a pull straight to
// `compiler::runtime_api::pull_updates`, which checks each write for path, type
// and limits only. A pull that set `cpu=highperf` and `cooling=air` on
// `s_labeled_mus` committed the configuration `highperf_requires_liquid`
// forbids, and a ROS 2 `pull_updates` goal, a direct push of the caller's writes
// (ADR-0073 D3), reached that path through the C ABI.
//
// Each pull below is a direct push (`source: direct_push`,
// `backend_connected: false`, `full_snapshot: true`) unless the case says
// otherwise.

use super::c_abi_snapshot_tests::{c_abi_close, c_abi_snapshot};
use super::*;
use compiler::runtime_api::{PullUpdateWrite, SyncApplySource};

/// Two writes, each legal on its own, that together break
/// `highperf_requires_liquid`.
const VIOLATING_PULL: [(&str, &str); 2] = [
    (LABELED_MUS_CPU_WRITE_PATH, "highperf"),
    (LABELED_MUS_COOLING_WRITE_PATH, "air"),
];

/// A direct push of `writes` onto `snapshot`. A full snapshot needs no
/// configuration ids or leaf hashes.
fn direct_push(snapshot: RuntimeSnapshot, writes: &[(&str, &str)]) -> PullUpdatesRequest {
    PullUpdatesRequest {
        schema_version: PRODUCT_SCHEMA_VERSION,
        runtime_snapshot: snapshot,
        actor: "run-079".to_string(),
        reason: None,
        backend_connected: false,
        source: SyncApplySource::DirectPush,
        writes: writes
            .iter()
            .map(|(path, value)| PullUpdateWrite {
                path: path.to_string(),
                value: Value::String(value.to_string()),
                before_leaf_hash: None,
                after_leaf_hash: None,
            })
            .collect(),
        base_configuration_id: None,
        full_snapshot: true,
        pending_update_summary: None,
        target_configuration_id: None,
    }
}

/// Runs `request` through the CLI's `pull-updates`.
fn pull(request: &PullUpdatesRequest) -> (RunOutput, PullUpdatesResult) {
    run_json_command(&["pull-updates"], request)
}

/// The refusal of D2: `status: error`, the one diagnostic naming the violated
/// constraint, its labeled core, and none of what an applied pull returns.
fn assert_refusal(label: &str, response: &PullUpdatesResult) {
    assert_eq!(
        response.status,
        OperationStatus::Error,
        "{label}: the pull must be refused; {:?}",
        response.diagnostics.diagnostics
    );
    let [diagnostic] = response.diagnostics.diagnostics.as_slice() else {
        panic!("{label}: one diagnostic; got {:?}", response.diagnostics.diagnostics);
    };
    assert_eq!(diagnostic.code, E_SELECTION_CONFLICT, "{label}: {diagnostic:?}");
    assert_eq!(
        diagnostic.entity_path.as_deref(),
        Some("constraints/highperf_requires_liquid"),
        "{label}: the refusal attributes to the declared constraint (ADR-0054 §6)"
    );
    assert_eq!(response.error_count, 1, "{label}");
    let core = response
        .unsat_core
        .as_ref()
        .unwrap_or_else(|| panic!("{label}: the refusal carries the labeled core"));
    assert!(
        core.conflicting_constraints.iter().any(|constraint| {
            constraint.constraint_id.as_deref() == Some(LABELED_MUS_CONSTRAINT_ID)
        }),
        "{label}: the core names the constraint; got {:?}",
        core.conflicting_constraints
    );
    assert!(
        response.runtime_snapshot.is_none(),
        "{label}: a refused pull returns no snapshot"
    );
    assert!(
        response.applied_paths.is_empty()
            && response.conflict_paths.is_empty()
            && response.applied_resets.is_empty(),
        "{label}: a refused pull applies nothing"
    );
    assert!(
        response.base_configuration_id.is_none()
            && response.target_configuration_id.is_none()
            && response.sync_status.is_none()
            && response.audit_event_id.is_none(),
        "{label}: a refused pull records no sync"
    );
}

/// The CLI's form of the refusal: exit 2 and the envelope of `assert_refusal`.
fn assert_pull_refused(label: &str, output: &RunOutput, response: &PullUpdatesResult) {
    assert_eq!(
        output.exit_code, EXIT_COMMAND_ERROR,
        "{label}: a refused pull is a domain rejection (exit 2); stderr={}",
        output.stderr
    );
    assert_refusal(label, response);
}

/// Case (a), the defect: the compiler pull accepted the pair and committed the
/// configuration the constraint forbids.
#[test]
fn run_079_pull_refuses_writes_that_break_a_declared_constraint() {
    let cmp_dir = emitted_labeled_mus_fixture_dir();
    let snapshot = open_labeled_mus_session(&cmp_dir);
    let (model_hash, resolve_hash, scope) = (
        snapshot.model_hash.clone(),
        snapshot.resolve_hash.clone(),
        snapshot.scope.clone(),
    );

    let (output, response) = pull(&direct_push(snapshot, &VIOLATING_PULL));
    assert_pull_refused("cpu=highperf with cooling=air", &output, &response);
    assert_eq!(
        (response.model_hash, response.resolve_hash, response.scope),
        (model_hash, resolve_hash, scope),
        "the refusal echoes the identity of the snapshot it was sent"
    );
}

/// Case (b): an accepted pull commits its value, and the next pull is checked
/// against it.
#[test]
fn run_079_pull_is_checked_against_an_earlier_accepted_pull() {
    let cmp_dir = emitted_labeled_mus_fixture_dir();
    let snapshot = open_labeled_mus_session(&cmp_dir);

    let (output, accepted) =
        pull(&direct_push(snapshot, &[(LABELED_MUS_CPU_WRITE_PATH, "highperf")]));
    assert_eq!(
        output.exit_code, EXIT_OK,
        "cpu=highperf alone is legal; {:?}",
        accepted.diagnostics.diagnostics
    );
    assert!(accepted.unsat_core.is_none(), "an accepted pull carries no core");
    let committed = accepted
        .runtime_snapshot
        .expect("an accepted pull returns its snapshot");

    let (output, refused) =
        pull(&direct_push(committed, &[(LABELED_MUS_COOLING_WRITE_PATH, "air")]));
    assert_pull_refused("cooling=air on a pulled cpu=highperf", &output, &refused);
}

/// Case (c): the assignment ranks dirty over committed (amendment D2), so a
/// dirty value on a path the pull does not write counts.
#[test]
fn run_079_pull_counts_a_dirty_value_it_does_not_write() {
    let cmp_dir = emitted_labeled_mus_fixture_dir();
    let snapshot = open_labeled_mus_session(&cmp_dir);
    let dirty = accept_labeled_mus_write(snapshot, LABELED_MUS_COOLING_WRITE_PATH, "air");

    let (output, response) =
        pull(&direct_push(dirty, &[(LABELED_MUS_CPU_WRITE_PATH, "highperf")]));
    assert_pull_refused("cpu=highperf over a dirty cooling=air", &output, &response);
}

/// Case (d): a pull that writes the dirty path overrides it, as every pull
/// does, so its result holds the pulled value and is accepted.
#[test]
fn run_079_pull_that_overrides_the_dirty_value_is_accepted() {
    let cmp_dir = emitted_labeled_mus_fixture_dir();
    let snapshot = open_labeled_mus_session(&cmp_dir);
    let dirty = accept_labeled_mus_write(snapshot, LABELED_MUS_COOLING_WRITE_PATH, "air");

    let request = direct_push(
        dirty,
        &[
            (LABELED_MUS_CPU_WRITE_PATH, "highperf"),
            (LABELED_MUS_COOLING_WRITE_PATH, "liquid"),
        ],
    );
    let (output, response) = pull(&request);
    assert_eq!(
        output.exit_code, EXIT_OK,
        "the pulled configuration is legal; stderr={}; {:?}",
        output.stderr, response.diagnostics.diagnostics
    );
    assert_eq!(response.status, OperationStatus::Ok);
    assert_eq!(
        response.conflict_paths,
        vec![format!("rig/{LABELED_MUS_COOLING_WRITE_PATH}")],
        "the pull overrode the dirty cooling value"
    );
    assert!(response.unsat_core.is_none(), "an accepted pull carries no core");
    assert!(response.runtime_snapshot.is_some());
}

/// Case (e): the compiler's own refusals run first and report as themselves
/// (D1 step 2). Case (a) with an `after_leaf_hash` that does not match its
/// value is refused for the hash.
#[test]
fn run_079_pull_hash_refusal_reports_as_itself() {
    let cmp_dir = emitted_labeled_mus_fixture_dir();
    let snapshot = open_labeled_mus_session(&cmp_dir);
    let mut request = direct_push(snapshot, &VIOLATING_PULL);
    request.writes[0].after_leaf_hash = Some("0".repeat(64));

    let (output, response) = pull(&request);
    assert_eq!(output.exit_code, EXIT_COMMAND_ERROR, "stderr={}", output.stderr);
    assert_eq!(response.status, OperationStatus::Error);
    assert_eq!(
        response.diagnostics.diagnostics[0].code,
        compiler::runtime_api::E_RUNTIME_SYNC_TARGET_HASH_MISMATCH,
        "{:?}",
        response.diagnostics.diagnostics
    );
    assert!(response.unsat_core.is_none(), "a hash refusal carries no core");
    assert!(response.runtime_snapshot.is_none());
}

/// Case (f): a pull without writes changes no value and is not checked (D1
/// step 3), so a session that already breaks a constraint still records a sync.
/// The snapshot is hand-built, as a pull made before ADR-0074 could leave it.
#[test]
fn run_079_pull_without_writes_is_not_checked() {
    let cmp_dir = emitted_labeled_mus_fixture_dir();
    let mut snapshot = open_labeled_mus_session(&cmp_dir);
    let committed = snapshot.committed_overlay.entry("rig".to_string()).or_default();
    for (path, value) in VIOLATING_PULL {
        committed.insert(path.to_string(), Value::String(value.to_string()));
    }

    // Precondition: the violation is real. A pull that writes a bound parameter
    // and leaves it in place is refused, and the core names the session's own
    // facet rather than the pull's write (amendment D5).
    let (output, refused) =
        pull(&direct_push(snapshot.clone(), &[(LABELED_MUS_PSU_WRITE_PATH, "gold")]));
    assert_eq!(output.exit_code, EXIT_COMMAND_ERROR, "stderr={}", output.stderr);
    assert_eq!(refused.diagnostics.diagnostics[0].code, E_SELECTION_CONFLICT);
    let core = refused
        .unsat_core
        .expect("the pre-existing violation carries a core");
    assert_eq!(core.rejected.facet, "cpu", "the core names the pre-existing facet");

    let (output, accepted) = pull(&direct_push(snapshot, &[]));
    assert_eq!(
        output.exit_code, EXIT_OK,
        "a pull without writes is not checked; stderr={}; {:?}",
        output.stderr, accepted.diagnostics.diagnostics
    );
    assert_eq!(accepted.status, OperationStatus::Ok);
    assert!(accepted.unsat_core.is_none());
    assert!(accepted.sync_status.is_some(), "the pull records the sync");
}

/// Case (g): `source` and `backend_connected` are what the caller asserts, so a
/// pull that names the backend is checked too.
#[test]
fn run_079_pull_from_the_backend_is_checked_too() {
    let cmp_dir = emitted_labeled_mus_fixture_dir();
    let snapshot = open_labeled_mus_session(&cmp_dir);
    let mut request = direct_push(snapshot, &VIOLATING_PULL);
    request.source = SyncApplySource::Backend;
    request.backend_connected = true;

    let (output, response) = pull(&request);
    assert_pull_refused("source: backend", &output, &response);
}

/// Case (h): a pull writes the committed configuration, and a dirty value on a
/// path it does not write hides that configuration from the live check. Under a
/// pulled `cooling=air` masked by a dirty `cooling=liquid`, `cpu=highperf` is
/// legal live and forbidden committed, where `rollback-dirty` would make it
/// live. Committing the dirty value first lets the same pull through.
#[test]
fn run_079_pull_is_checked_against_the_committed_configuration_it_leaves() {
    let cmp_dir = emitted_labeled_mus_fixture_dir();
    let snapshot = open_labeled_mus_session(&cmp_dir);
    let (output, pulled) =
        pull(&direct_push(snapshot, &[(LABELED_MUS_COOLING_WRITE_PATH, "air")]));
    assert_eq!(output.exit_code, EXIT_OK, "stderr={}", output.stderr);
    let pulled = pulled.runtime_snapshot.expect("an accepted pull returns its snapshot");
    let masked = accept_labeled_mus_write(pulled, LABELED_MUS_COOLING_WRITE_PATH, "liquid");
    let highperf = [(LABELED_MUS_CPU_WRITE_PATH, "highperf")];

    let (output, refused) = pull(&direct_push(masked.clone(), &highperf));
    assert_pull_refused("cpu=highperf over a masked cooling=air", &output, &refused);
    let hint = refused.diagnostics.diagnostics[0].hint.clone().unwrap_or_default();
    assert!(hint.contains("commit-configuration"), "the hint names the recovery: {hint}");

    let commit = CommitConfigurationRequest {
        schema_version: PRODUCT_SCHEMA_VERSION,
        runtime_snapshot: masked,
        actor: "run-079".to_string(),
        reason: None,
        expected_base_configuration_id: None,
        changed_paths_hint: Vec::new(),
    };
    let (output, committed): (RunOutput, CommitConfigurationResult) =
        run_json_command(&["commit-configuration"], &commit);
    assert_eq!(output.exit_code, EXIT_OK, "{:?}", committed.diagnostics.diagnostics);
    let committed = committed.runtime_snapshot.expect("commit returns a snapshot");
    let (output, accepted) = pull(&direct_push(committed, &highperf));
    assert_eq!(output.exit_code, EXIT_OK, "{:?}", accepted.diagnostics.diagnostics);
}

/// Case (i): a dirty value the pull does not write stays dirty, and the pull is
/// accepted when the live and the committed configuration both satisfy the model.
#[test]
fn run_079_pull_keeps_a_dirty_value_both_configurations_allow() {
    let cmp_dir = emitted_labeled_mus_fixture_dir();
    let snapshot = open_labeled_mus_session(&cmp_dir);
    let dirty = accept_labeled_mus_write(snapshot, LABELED_MUS_COOLING_WRITE_PATH, "air");

    let (output, accepted) =
        pull(&direct_push(dirty, &[(LABELED_MUS_PSU_WRITE_PATH, "bronze")]));
    assert_eq!(output.exit_code, EXIT_OK, "{:?}", accepted.diagnostics.diagnostics);
    let snapshot = accepted.runtime_snapshot.expect("an accepted pull returns its snapshot");
    assert_eq!(
        snapshot.dirty_overlay["rig"].get(LABELED_MUS_COOLING_WRITE_PATH),
        Some(&Value::String("air".to_string())),
        "the pull keeps the dirty value it does not write"
    );
}

/// A labeled-MUS session opened through the C ABI, the way run_057 opens one.
/// The caller closes the handle once, with `c_abi_close`.
fn c_abi_open_labeled_mus(cmp_dir: &TempDirGuard) -> *mut ConfigFluxRuntimeSessionHandle {
    let mut open_request =
        runtime_open_request_from_resolve(&resolve_labeled_mus_fixture_base(cmp_dir));
    open_request.ccm_ref = cmp_dir.path.join("ccm").to_string_lossy().into_owned();
    let open =
        CString::new(serde_json::to_string(&open_request).expect("open request")).expect("cstring");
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
    unsafe { configflux_runtime_string_free(response) };
    handle
}

/// The C ABI runs the same check (D3): case (a) through `PullUpdates` returns
/// the CLI's refusal, and the session behind the handle is unchanged.
#[test]
fn run_079_pull_through_the_c_abi_leaves_the_session_unchanged() {
    let cmp_dir = emitted_labeled_mus_fixture_dir();
    let handle = c_abi_open_labeled_mus(&cmp_dir);
    let before = c_abi_snapshot(handle);

    let writes: Vec<serde_json::Value> = VIOLATING_PULL
        .iter()
        .map(|(path, value)| serde_json::json!({ "path": path, "value": value }))
        .collect();
    let request = serde_json::json!({
        "schema_version": PRODUCT_SCHEMA_VERSION,
        "actor": "run-079",
        "backend_connected": false,
        "source": "direct_push",
        "full_snapshot": true,
        "writes": writes,
    });
    let (status, body) = c_abi_execute(handle, ConfigFluxRuntimeOperation::PullUpdates, &request);
    assert_eq!(
        status,
        ConfigFluxRuntimeAbiStatus::Ok,
        "a refusal is the operation's result, not a boundary failure: {body:?}"
    );
    let body = body.expect("PullUpdates responds");
    let response: PullUpdatesResult = serde_json::from_str(&body).expect("PullUpdates JSON");
    assert_refusal("C ABI", &response);

    assert_eq!(
        c_abi_snapshot(handle),
        before,
        "a refused pull changes nothing in the session"
    );
    c_abi_close(handle);
}
