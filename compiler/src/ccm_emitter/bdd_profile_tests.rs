// SPDX-License-Identifier: BUSL-1.1

//! Child test module of `tests`: `BddBuilder::dump_profile`
//! writes to the process's stderr, which an in-process test cannot observe
//! (the harness captures `eprintln!`). The tests re-run this test binary as a
//! child process with `--nocapture` and assert on the child's stderr.

use crate::ccm_emitter::bdd::BddBuilder;
use std::process::{Command, Output};

const CASE_ENV: &str = "CONFIGFLUX_BDD_PROFILE_TEST_CASE";
const PROFILE_ENV: &str = "CONFIGFLUX_BDD_BUILDER_PROFILE";

/// Child entry point. A no-op unless the parent set `CASE_ENV`.
#[test]
fn bdd_profile_child_entry() {
    if std::env::var(CASE_ENV).as_deref() == Ok("profile") {
        let mut builder = BddBuilder::default();
        let a = builder.var(0);
        let b = builder.var(1);
        let _ = builder.and(a, b);
        builder.clear_memos();
        builder.dump_profile();
    }
}

fn run_child(profile: bool) -> Output {
    let test_name = format!("{}::bdd_profile_child_entry", module_path!())
        .split_once("::")
        .map(|(_, rest)| rest.to_string())
        .expect("module path has a crate prefix");
    let mut cmd = Command::new(std::env::current_exe().expect("current_exe"));
    cmd.args([test_name.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(CASE_ENV, "profile")
        .env_remove(PROFILE_ENV)
        .env_remove("CONFIGFLUX_BDD_BUILDER_PROFILE_CHECKPOINT");
    if profile {
        cmd.env(PROFILE_ENV, "1");
    }
    let out = cmd.output().expect("spawn child test binary");
    assert!(out.status.success(), "child test run failed: {out:?}");
    out
}

#[test]
fn profile_block_is_written_to_stderr_when_profile_set() {
    let out = run_child(true);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.lines().any(|l| l == "BDD-PROFILE:"),
        "missing BDD-PROFILE header in stderr: {stderr}"
    );
    assert!(
        stderr.contains("clause_count          = 1\n"),
        "profile must report the recorded clause count: {stderr}"
    );
    assert!(
        stderr.contains("clear_memos_count     = 1\n"),
        "profile must report the recorded clear_memos count: {stderr}"
    );
}

#[test]
fn nothing_is_written_when_profile_unset() {
    let out = run_child(false);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("BDD-PROFILE"),
        "dump_profile must stay silent without the profile env var: {stderr}"
    );
}
