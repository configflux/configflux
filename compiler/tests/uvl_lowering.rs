// SPDX-License-Identifier: BUSL-1.1

//! An accepted UVL file imports to one model chunk that equals its pinned
//! bytes, compiles and opens unchanged, and selects as UVL means
//! (ADR-0079 D4, D5, D7). Each committed `.uvl` fixture pairs with the
//! hand-written `.json` chunk it must import to.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use compiler::loader_api::{
    initialize_selection_state, open_model, ApplySelectionRequest, GetSelectionOptionsRequest,
    InitializeSelectionStateRequest, ModelHandle, OpenModelRequest, SelectionDelta, SelectionState,
};
use compiler::product_api::{
    compile_model, CompileModelRequest, OperationStatus, SourceManifestEntry,
    PRODUCT_SCHEMA_VERSION,
};
use compiler::uvl_import::import_uvl;

macro_rules! fixture {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!("fixtures/uvl/", $name, ".uvl")).as_slice(),
            include_bytes!(concat!("fixtures/uvl/", $name, ".json")).as_slice(),
        )
    };
}

macro_rules! uvl {
    ($name:literal) => {
        include_bytes!(concat!("fixtures/uvl/", $name, ".uvl")).as_slice()
    };
}

struct Compiled {
    output_dir: PathBuf,
    handle: ModelHandle,
}

fn compile_fixture(label: &str, name: &str, source: &[u8]) -> Compiled {
    let output_dir = tempdir_for(label);
    let result = compile_model(CompileModelRequest {
        schema_version: PRODUCT_SCHEMA_VERSION,
        source_manifest: vec![SourceManifestEntry {
            source_id: format!("uvl/{name}.json"),
            inline_content: String::from_utf8(source.to_vec()).expect("the chunk is UTF-8"),
        }],
        output_dir: Some(output_dir.to_string_lossy().into_owned()),
        cluster_size: None,
        bdd_node_budget: None,
        budget: None,
        stamp_time: false,
    });
    assert_eq!(
        result.status,
        OperationStatus::Ok,
        "compile must succeed for {name}: {:?}",
        result.verify_report
    );
    let cmp_manifest_ref = result
        .compiled_model_package_ref
        .clone()
        .expect("cmp manifest ref present");
    let open_result = open_model(OpenModelRequest {
        schema_version: PRODUCT_SCHEMA_VERSION,
        cmp_manifest_ref,
    });
    assert_eq!(open_result.status, OperationStatus::Ok, "open_model ok");
    Compiled {
        handle: open_result.model_handle.expect("model handle present"),
        output_dir,
    }
}

fn empty_selection_state(handle: &ModelHandle) -> SelectionState {
    let init = initialize_selection_state(InitializeSelectionStateRequest {
        schema_version: PRODUCT_SCHEMA_VERSION,
        model_handle: handle.clone(),
        scope: "all".to_string(),
        context_tags: BTreeMap::new(),
    });
    assert_eq!(init.status, OperationStatus::Ok, "init selection state ok");
    init.selection_state.expect("selection_state present")
}

/// The state after selecting `option` of `facet`.
fn applied(
    handle: &ModelHandle,
    state: SelectionState,
    facet: &str,
    option: &str,
) -> SelectionState {
    let result = session_compose::apply(ApplySelectionRequest {
        schema_version: PRODUCT_SCHEMA_VERSION,
        model_handle: handle.clone(),
        scope: "all".to_string(),
        selection_state: state,
        selection_delta: SelectionDelta {
            facet: facet.to_string(),
            option: option.to_string(),
        },
    });
    assert_eq!(
        result.status,
        OperationStatus::Ok,
        "apply {facet}={option} must succeed: {:?}",
        result.diagnostics
    );
    result.selection_state.expect("selection_state present")
}

/// The `valid_options` a `cfx options` invocation would print for `facet`
/// under `state`, through the same `session_compose::options` seam.
fn cfx_valid_options(handle: &ModelHandle, state: SelectionState, facet: &str) -> Vec<String> {
    let result = session_compose::options(GetSelectionOptionsRequest {
        schema_version: PRODUCT_SCHEMA_VERSION,
        model_handle: handle.clone(),
        scope: "all".to_string(),
        selection_state: state,
        facet: facet.to_string(),
        include_pruned_reasons: false,
    });
    assert_eq!(
        result.status,
        OperationStatus::Ok,
        "options must succeed for a modeled facet: {:?}",
        result.diagnostics
    );
    let mut opts = result.valid_options;
    opts.sort();
    opts
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}

#[test]
fn every_accepted_fixture_imports_to_its_pinned_chunk() {
    let fixtures = [
        fixture!("accept_namespace"),
        fixture!("accept_no_namespace"),
        fixture!("accept_include_boolean"),
        fixture!("accept_mandatory"),
        fixture!("accept_optional"),
        fixture!("accept_alternative"),
        fixture!("accept_or"),
        fixture!("accept_tabs"),
        fixture!("accept_single_child_groups"),
        fixture!("accept_attributes"),
        fixture!("accept_comments"),
        fixture!("accept_quoted_names"),
        fixture!("accept_constraints"),
        fixture!("accept_shop"),
    ];
    assert_eq!(fixtures.len(), 14);
    for (name, input, pinned) in fixtures {
        let imported = import_uvl(input, name).unwrap_or_else(|r| {
            panic!(
                "fixture {name} must import: {}",
                r.render(&format!("{name}.uvl"))
            )
        });
        assert_eq!(
            String::from_utf8_lossy(&imported),
            String::from_utf8_lossy(pinned),
            "fixture {name}"
        );
        assert_eq!(imported, pinned, "fixture {name}");
        let compiled = compile_fixture(name, name, &imported);
        fs::remove_dir_all(&compiled.output_dir).ok();
    }
}

#[test]
fn imported_groups_and_cross_tree_constraints_keep_their_meaning() {
    // alternative: selecting one child on leaves its sibling only "off".
    let name = "accept_alternative";
    let chunk = import_uvl(uvl!("accept_alternative"), name).expect("imports");
    let compiled = compile_fixture("lower-alt", name, &chunk);
    let h = &compiled.handle;
    let state = applied(h, empty_selection_state(h), "a", "on");
    assert_eq!(cfx_valid_options(h, state, "b"), strings(&["off"]));
    fs::remove_dir_all(&compiled.output_dir).ok();

    // or: with one child off the other must be on.
    let name = "accept_or";
    let chunk = import_uvl(uvl!("accept_or"), name).expect("imports");
    let compiled = compile_fixture("lower-or", name, &chunk);
    let h = &compiled.handle;
    let state = applied(h, empty_selection_state(h), "a", "off");
    assert_eq!(cfx_valid_options(h, state, "b"), strings(&["on"]));
    fs::remove_dir_all(&compiled.output_dir).ok();

    // mandatory: the child is offered only "on" on an empty selection.
    let name = "accept_mandatory";
    let chunk = import_uvl(uvl!("accept_mandatory"), name).expect("imports");
    let compiled = compile_fixture("lower-mand", name, &chunk);
    let h = &compiled.handle;
    assert_eq!(
        cfx_valid_options(h, empty_selection_state(h), "a"),
        strings(&["on"])
    );
    fs::remove_dir_all(&compiled.output_dir).ok();

    // cross-tree implication over quoted names: `"1st" => "x-y"`.
    let name = "accept_quoted_names";
    let chunk = import_uvl(uvl!("accept_quoted_names"), name).expect("imports");
    let compiled = compile_fixture("lower-quoted", name, &chunk);
    let h = &compiled.handle;
    let state = applied(h, empty_selection_state(h), "f_1st", "on");
    assert_eq!(cfx_valid_options(h, state, "x_y"), strings(&["on"]));
    fs::remove_dir_all(&compiled.output_dir).ok();
}

#[test]
fn the_condition_length_limit_is_refused_by_name() {
    let name = "limit_condition_length";
    let input = uvl!("limit_condition_length");
    let expected = include_str!("fixtures/uvl/limit_condition_length.txt");
    let refusal = import_uvl(input, name).expect_err("sixteen operands exceed the limit");
    assert_eq!(
        refusal.render("limit_condition_length.uvl"),
        expected
            .strip_suffix('\n')
            .expect("the message ends in a newline")
    );

    // The same file with fifteen operands is accepted.
    let text = String::from_utf8(input.to_vec()).expect("UTF-8");
    let sixteen = vec!["a"; 16].join(" <=> ");
    let fifteen = vec!["a"; 15].join(" <=> ");
    assert!(text.contains(&sixteen));
    let accepted = text.replace(&sixteen, &fifteen);
    assert!(import_uvl(accepted.as_bytes(), name).is_ok());
}

// Collision-proof temp-dir naming shared across the compiler integration
// tests; see `temp_dirs.rs`.
#[path = "temp_dirs.rs"]
mod temp_dirs;

fn tempdir_for(test_name: &str) -> PathBuf {
    temp_dirs::unique_temp_dir("configflux-compiler", test_name)
}
