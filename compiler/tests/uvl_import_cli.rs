// SPDX-License-Identifier: BUSL-1.1

//! `configflux-compiler import-uvl`, driven as a subprocess: the chunk is
//! written only on success, and a refusal or an I/O error writes nothing.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

#[path = "temp_dirs.rs"]
mod temp_dirs;

/// The product binary, out of this test's runfiles tree.
fn compiler_binary() -> PathBuf {
    let rlocation = std::env::var("COMPILER_RLOCATION").expect(
        "COMPILER_RLOCATION is not set; it reaches this test through the `env` \
         attribute on //compiler:uvl_import_cli_test",
    );
    let srcdir = std::env::var("TEST_SRCDIR").expect("TEST_SRCDIR is not set; run under bazel test");
    let workspace = std::env::var("TEST_WORKSPACE").unwrap_or_else(|_| "_main".to_string());
    let path = PathBuf::from(&srcdir).join(&workspace).join(&rlocation);
    assert!(
        path.is_file(),
        "compiler binary not in the runfiles tree at {path:?}"
    );
    path
}

fn import(input: &std::path::Path, out: &std::path::Path) -> Output {
    Command::new(compiler_binary())
        .arg("import-uvl")
        .arg("--input")
        .arg(input)
        .arg("--out")
        .arg(out)
        .output()
        .expect("the compiler binary runs")
}

const MINIMAL_CHUNK: &str = r#"{
  "constraints": {
    "root_on": {
      "condition": "r == 'on'"
    }
  },
  "facets": {
    "r": {
      "default": "off",
      "doc": "r",
      "values": [
        "off",
        "on"
      ]
    }
  },
  "package": "m",
  "version": "0.0.0"
}
"#;

#[test]
fn import_uvl_writes_the_chunk_only_on_success() {
    let dir = temp_dirs::unique_temp_dir(
        "configflux-compiler",
        "import_uvl_writes_the_chunk_only_on_success",
    );
    let input = dir.join("m.uvl");
    let out = dir.join("m.json");
    fs::write(&input, "features\n    r\n").unwrap();
    let ok = import(&input, &out);
    assert_eq!(ok.status.code(), Some(0));
    assert!(ok.stdout.is_empty());
    assert!(ok.stderr.is_empty());
    assert_eq!(fs::read_to_string(&out).unwrap(), MINIMAL_CHUNK);

    let bad = dir.join("bad.uvl");
    let bad_out = dir.join("bad.json");
    fs::write(&bad, "imports\n    x.uvl\nfeatures\n    r\n").unwrap();
    let refused = import(&bad, &bad_out);
    assert_eq!(refused.status.code(), Some(1));
    assert!(refused.stdout.is_empty());
    assert_eq!(
        String::from_utf8(refused.stderr).unwrap(),
        format!("{}:1: unsupported UVL construct 'imports'\n", bad.display())
    );
    assert!(!bad_out.exists());
}

#[test]
fn a_missing_input_is_an_input_error() {
    let dir = temp_dirs::unique_temp_dir("configflux-compiler", "a_missing_input_is_an_input_error");
    let out = dir.join("none.json");
    let run = import(&dir.join("absent.uvl"), &out);
    assert_eq!(run.status.code(), Some(1));
    assert!(run.stdout.is_empty());
    let stderr = String::from_utf8(run.stderr).unwrap();
    assert!(
        stderr.starts_with("E_COMPILER_CLI_INPUT: cannot read "),
        "{stderr}"
    );
    assert!(!out.exists());
}

#[test]
fn an_oversized_input_is_refused_at_line_one() {
    let dir = temp_dirs::unique_temp_dir(
        "configflux-compiler",
        "an_oversized_input_is_refused_at_line_one",
    );
    let input = dir.join("big.uvl");
    let out = dir.join("big.json");
    fs::write(&input, vec![b' '; 64 * 1024 * 1024 + 1]).unwrap();
    let run = import(&input, &out);
    assert_eq!(run.status.code(), Some(1));
    assert!(run.stdout.is_empty());
    assert_eq!(
        String::from_utf8(run.stderr).unwrap(),
        format!("{}:1: UVL limit exceeded: input size\n", input.display())
    );
    assert!(!out.exists());
}
