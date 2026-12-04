// SPDX-License-Identifier: BUSL-1.1

//! Child test module of `multi_part`: `emit_partition_telemetry`
//! writes to the process's stderr, which an in-process test cannot observe
//! (the harness captures `eprintln!`). The tests re-run this test binary as a
//! child process with `--nocapture` and assert on the child's stderr.

use super::*;
use std::process::{Command, Output};

const CASE_ENV: &str = "CONFIGFLUX_TELEMETRY_TEST_CASE";
const PROFILE_ENV: &str = "CONFIGFLUX_CUDD_BUILDER_PROFILE";

/// Child entry point. A no-op unless the parent set `CASE_ENV`.
#[test]
fn telemetry_child_entry() {
    match std::env::var(CASE_ENV).as_deref() {
        Ok("cluster") => emit_partition_telemetry(Some(3), 7, 42),
        Ok("bridge") => emit_partition_telemetry(None, 5, 9),
        _ => {}
    }
}

fn run_child(case: &str, profile: bool) -> Output {
    let test_name = format!("{}::telemetry_child_entry", module_path!())
        .split_once("::")
        .map(|(_, rest)| rest.to_string())
        .expect("module path has a crate prefix");
    let mut cmd = Command::new(std::env::current_exe().expect("current_exe"));
    cmd.args([test_name.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(CASE_ENV, case)
        .env_remove(PROFILE_ENV);
    if profile {
        cmd.env(PROFILE_ENV, "1");
    }
    let out = cmd.output().expect("spawn child test binary");
    assert!(out.status.success(), "child test run failed: {out:?}");
    out
}

#[test]
fn cluster_partition_line_is_written_to_stderr_when_profile_set() {
    let out = run_child("cluster", true);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.lines().any(|l| l
            == "CUDD-PARTITION: cluster=0003 var_count=7 peak_nodes=42"),
        "missing cluster telemetry line in stderr: {stderr}"
    );
}

#[test]
fn bridge_partition_line_is_written_to_stderr_when_profile_set() {
    let out = run_child("bridge", true);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.lines().any(|l| l
            == "CUDD-PARTITION: cluster=bridge var_count=5 peak_nodes=9"),
        "missing bridge telemetry line in stderr: {stderr}"
    );
}

#[test]
fn nothing_is_written_when_profile_unset() {
    let out = run_child("cluster", false);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("CUDD-PARTITION"),
        "telemetry must stay silent without the profile env var: {stderr}"
    );
}
