// SPDX-License-Identifier: BUSL-1.1

//! Pins section 10 of `docs/runtime-cli-contract.md` to the shipped runtime
//! request and response structs in `compiler/src/runtime_api/contracts.rs`
//! (ADR-0067 D3).
//!
//! Section 10 holds the worked examples of the five v1 commands that section 2
//! links; the v2 commands link the v2 contract's section 6, which
//! `runtime_v2_contract_doc_section6.rs` pins. This file is that test's mirror
//! for the CLI doc: every ```json fence under a `### 10.N` heading is
//! introduced by `Request (`T`)` or `Response (`T`)`, `T` belongs to the
//! command the heading names, and the fence round-trips through `T`.
//!
//! It differs from the section 6 test twice. A request may leave out a member
//! its struct defaults: `runtime-open` declares all session state as optional
//! members for a re-open, and a first open sends none of it. So a request is
//! checked in one direction, every member it shows surviving the round-trip,
//! and a response in both, as in section 6. And the CLI doc elides in place, as
//! `{ "...": "elided" }`, only `runtime_snapshot` and the `runtime-open`
//! request's `resolved_output`: the test substitutes a minimal snapshot for the
//! first and keeps the free-form second as it is.

use compiler::product_api::PRODUCT_SCHEMA_VERSION;
use compiler::runtime_api::{
    GetParameterRequest, GetParameterResult, GetScopeMetadataRequest, GetScopeMetadataResult,
    ListParametersRequest, ListParametersResult, RuntimeOpenRequest, RuntimeOpenResult,
    SetParameterRequest, SetParameterResult,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Map, Value};

/// The contract document, compiled in so the test binary carries the exact
/// bytes under review. `compile_data` in the BUILD target supplies it.
const CLI_DOC: &str = include_str!("../../docs/runtime-cli-contract.md");

const SECTION_HEADING: &str = "\n## 10. ";

const SNAPSHOT_KEY: &str = "runtime_snapshot";

/// The members section 10 may elide. Each holds [`elision_marker`] when it is.
const ELIDABLE_KEYS: &[&str] = &[SNAPSHOT_KEY, "resolved_output"];

fn elision_marker() -> Value {
    json!({ "...": "elided" })
}

/// The smallest `RuntimeSnapshot` that deserializes: every other field of that
/// struct carries a serde default. Substituted for an elided snapshot.
fn minimal_snapshot() -> Value {
    json!({
        "schema_version": PRODUCT_SCHEMA_VERSION,
        "model_hash": "0000000000000000000000000000000000000000000000000000000000000000",
        "resolve_hash": "1111111111111111111111111111111111111111111111111111111111111111",
        "scope": "all",
        "resolved_output": {},
    })
}

/// Which side of a command a documented example shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Request,
    Response,
}

/// One documented example: the command its heading names, the side, the struct
/// its introducing line names, and the JSON body of its fence.
struct Example {
    command: String,
    side: Side,
    type_name: String,
    body: String,
}

/// Every example section 10 must carry, in document order: the command its
/// heading names, the word its introducing line opens with, and the struct that
/// line names. Deleting a fence, or moving one under another command, fails.
const EXPECTED: &[(&str, &str, &str)] = &[
    ("runtime-open", "Request", "RuntimeOpenRequest"),
    ("runtime-open", "Response", "RuntimeOpenResult"),
    ("get-scope-metadata", "Request", "GetScopeMetadataRequest"),
    ("get-scope-metadata", "Response", "GetScopeMetadataResult"),
    ("list-parameters", "Request", "ListParametersRequest"),
    ("list-parameters", "Response", "ListParametersResult"),
    ("get-parameter", "Request", "GetParameterRequest"),
    ("get-parameter", "Response", "GetParameterResult"),
    // The read of one field of a delivered catalogue entry (ADR-0057 §D7).
    ("get-parameter", "Request", "GetParameterRequest"),
    ("get-parameter", "Response", "GetParameterResult"),
    ("set-parameter", "Request", "SetParameterRequest"),
    ("set-parameter", "Response", "SetParameterResult"),
];

/// Section 10's text, to the next `## ` heading. A renamed heading fails closed.
fn section_10() -> &'static str {
    let start = CLI_DOC
        .find(SECTION_HEADING)
        .unwrap_or_else(|| panic!("runtime-cli-contract.md must keep a '## 10. ' section"));
    let rest = &CLI_DOC[start + SECTION_HEADING.len()..];
    let end = rest.find("\n## ").unwrap_or(rest.len());
    &rest[..end]
}

/// The side and struct an introducing line names: `Request (`T`):`.
fn introducing_line(line: &str) -> Option<(Side, String)> {
    let (word, rest) = line.split_once(" (`")?;
    let side = match word {
        "Request" => Side::Request,
        "Response" => Side::Response,
        _ => return None,
    };
    let (type_name, _) = rest.split_once("`)")?;
    (!type_name.is_empty()).then(|| (side, type_name.to_string()))
}

/// The command a `### 10.N` heading names: its first backticked token.
fn heading_command(line: &str) -> String {
    line.split('`')
        .nth(1)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| panic!("section 10's heading '{line}' names no command in backticks"))
        .to_string()
}

/// Every documented example in section 10, in document order. Stricter than
/// section 6's extractor: a ```json fence with no introducing line fails rather
/// than passing as prose, because every JSON fence here is an example.
fn documented_examples() -> Vec<Example> {
    let mut examples = Vec::new();
    let mut command: Option<String> = None;
    let mut pending: Option<(Side, String)> = None;
    let mut open: Option<Example> = None;
    let mut in_other_fence = false;

    for line in section_10().lines() {
        let fence = line.strip_prefix("```").map(str::trim);
        if in_other_fence {
            in_other_fence = fence.is_none();
            continue;
        }
        if let Some(block) = open.as_mut() {
            if fence.is_some() {
                examples.push(open.take().expect("fence is open"));
            } else {
                if !block.body.is_empty() {
                    block.body.push('\n');
                }
                block.body.push_str(line);
            }
            continue;
        }
        match fence {
            Some(info) if info == "json" || pending.is_some() => {
                let (side, type_name) = pending.take().unwrap_or_else(|| {
                    panic!(
                        "a ```json fence under section 10 has no `Request (`T`)` or \
                         `Response (`T`)` line introducing it; every JSON fence there is one"
                    )
                });
                assert_eq!(
                    info, "json",
                    "the fence documenting `{type_name}` must be ```json"
                );
                let command = command.clone().unwrap_or_else(|| {
                    panic!("the `{type_name}` example sits under no `### 10.N` command heading")
                });
                open = Some(Example {
                    command,
                    side,
                    type_name,
                    body: String::new(),
                });
            }
            Some(_) => in_other_fence = true,
            None if line.starts_with("### ") => {
                command = Some(heading_command(line));
                pending = None;
            }
            None => {
                if let Some(found) = introducing_line(line) {
                    pending = Some(found);
                }
            }
        }
    }

    assert!(
        open.is_none() && !in_other_fence,
        "section 10 has an unterminated code fence"
    );
    examples
}

/// Deserialize a documented example into the shipped struct and serialize it
/// back. A response must come back equal; a request must keep every member it
/// shows, and may gain only the members its struct defaults.
fn round_trip<T>(example: &Example)
where
    T: Serialize + DeserializeOwned,
{
    let what = format!(
        "section 10's `{}` example of `{}`",
        example.type_name, example.command
    );
    let mut documented: Map<String, Value> = serde_json::from_str(&example.body)
        .unwrap_or_else(|error| panic!("{what} must be a JSON object: {error}"));
    let mut input = documented.clone();
    if let Some(snapshot) = input.get_mut(SNAPSHOT_KEY) {
        *snapshot = minimal_snapshot();
    }
    let parsed: T = serde_json::from_value(Value::Object(input)).unwrap_or_else(|error| {
        panic!("{what} must deserialize into the shipped struct of that name: {error}")
    });
    let mut round_tripped = match serde_json::to_value(&parsed) {
        Ok(Value::Object(map)) => map,
        other => panic!(
            "`{}` must serialize to a JSON object, got {other:?}",
            example.type_name
        ),
    };
    documented.remove(SNAPSHOT_KEY);
    round_tripped.remove(SNAPSHOT_KEY);

    match example.side {
        Side::Response => assert_eq!(
            Value::Object(round_tripped),
            Value::Object(documented),
            "{what} must round-trip through the shipped struct unchanged. A member the document \
             names but the struct does not have is dropped here; a member the runtime always \
             writes but the document omits appears here. Take the response from the binary's \
             real output, as section 10 says it is"
        ),
        Side::Request => {
            for (key, value) in &documented {
                assert_eq!(
                    round_tripped.get(key),
                    Some(value),
                    "{what} shows `{key}` with a value the shipped struct does not keep"
                );
            }
        }
    }
}

/// Dispatch one documented example to the shipped struct it names.
///
/// An unrecognized name fails closed: a document that invents a payload type,
/// or renames one out from under this list, must not pass silently.
fn check(example: &Example) {
    match example.type_name.as_str() {
        "RuntimeOpenRequest" => round_trip::<RuntimeOpenRequest>(example),
        "RuntimeOpenResult" => round_trip::<RuntimeOpenResult>(example),
        "GetScopeMetadataRequest" => round_trip::<GetScopeMetadataRequest>(example),
        "GetScopeMetadataResult" => round_trip::<GetScopeMetadataResult>(example),
        "ListParametersRequest" => round_trip::<ListParametersRequest>(example),
        "ListParametersResult" => round_trip::<ListParametersResult>(example),
        "GetParameterRequest" => round_trip::<GetParameterRequest>(example),
        "GetParameterResult" => round_trip::<GetParameterResult>(example),
        "SetParameterRequest" => round_trip::<SetParameterRequest>(example),
        "SetParameterResult" => round_trip::<SetParameterResult>(example),
        other => panic!(
            "section 10 documents `{other}`, which this test does not know how to check. Add an \
             arm binding it to the shipped struct of that name"
        ),
    }
}

/// Every value in an example, at any depth, whose member name satisfies
/// `wanted`, with the JSON pointer that reaches it.
fn members_where(example: &Example, wanted: &dyn Fn(&str) -> bool) -> Vec<(String, Value)> {
    type Found = Vec<(String, Value)>;
    fn walk(value: &Value, pointer: &str, wanted: &dyn Fn(&str) -> bool, found: &mut Found) {
        if let Value::Object(fields) = value {
            for (key, child) in fields {
                let child_pointer = format!("{pointer}/{key}");
                if wanted(key) {
                    found.push((child_pointer.clone(), child.clone()));
                }
                walk(child, &child_pointer, wanted, found);
            }
        } else if let Value::Array(items) = value {
            for (index, item) in items.iter().enumerate() {
                walk(item, &format!("{pointer}/{index}"), wanted, found);
            }
        }
    }
    let documented: Value =
        serde_json::from_str(&example.body).expect("checked for validity by the round-trip test");
    let mut found = Vec::new();
    walk(&documented, "", wanted, &mut found);
    found
}

#[test]
fn section_10_documents_a_request_and_a_response_per_v1_command() {
    let found: Vec<String> = documented_examples()
        .into_iter()
        .map(|example| {
            format!(
                "{} {:?} {}",
                example.command, example.side, example.type_name
            )
        })
        .collect();
    let expected: Vec<String> = EXPECTED
        .iter()
        .map(|(command, side, type_name)| format!("{command} {side} {type_name}"))
        .collect();
    assert_eq!(
        found, expected,
        "section 10 must carry these examples in this order, each under the `### 10.N` heading \
         of its command and introduced by a `Request (`T`)` or `Response (`T`)` line"
    );
}

#[test]
fn section_10_examples_round_trip_through_the_shipped_structs() {
    let examples = documented_examples();
    assert!(
        !examples.is_empty(),
        "section 10 must document the v1 commands with fenced json examples"
    );
    for example in &examples {
        check(example);
    }
}

/// Only a top-level [`ELIDABLE_KEYS`] member may be elided, and only with the
/// one marker. A `runtime_snapshot` is always elided: the document shows where
/// it goes, never what an opaque session holds.
#[test]
fn section_10_elides_only_the_snapshot_and_the_resolved_output() {
    let marker = elision_marker();
    for example in documented_examples() {
        let name = &example.type_name;
        for (pointer, _) in members_where(&example, &|key| key == "...") {
            assert!(
                ELIDABLE_KEYS
                    .iter()
                    .any(|key| pointer == format!("/{key}/...")),
                "section 10's `{name}` example elides `{pointer}`; only a top-level \
                 {ELIDABLE_KEYS:?} member may be elided"
            );
        }
        for (pointer, value) in members_where(&example, &|key| ELIDABLE_KEYS.contains(&key)) {
            let elided = pointer.ends_with(SNAPSHOT_KEY) || value.get("...").is_some();
            assert!(
                !elided || value == marker,
                "section 10's `{name}` example must show `{pointer}` as exactly {marker}"
            );
        }
    }
}

#[test]
fn section_10_examples_pin_the_current_product_schema_version() {
    for example in documented_examples() {
        for (pointer, version) in members_where(&example, &|key| key == "schema_version") {
            assert_eq!(
                version,
                Value::from(PRODUCT_SCHEMA_VERSION),
                "section 10's `{}` example states `{pointer}` as {version}; the runtime rejects \
                 any value but the current product schema version ({PRODUCT_SCHEMA_VERSION}) \
                 with E_RUNTIME_UNSUPPORTED_SCHEMA_VERSION",
                example.type_name
            );
        }
    }
}

/// Every hash an example shows is the full SHA-256 the runtime writes, 64
/// lowercase hex characters. A placeholder such as `<from snapshot>` is a value
/// no session produces, so a response carrying one was not taken from the
/// binary.
#[test]
fn section_10_hash_literals_are_sha256_hex() {
    let mut checked = 0usize;
    for example in documented_examples() {
        for (pointer, literal) in members_where(&example, &|key| key.ends_with("_hash")) {
            let text = literal.as_str().unwrap_or_default();
            let hex = text
                .chars()
                .all(|ch| ch.is_ascii_digit() || ('a'..='f').contains(&ch));
            assert!(
                text.len() == 64 && hex,
                "section 10's `{}` example shows `{pointer}` as {literal}; the runtime writes \
                 every hash as 64 lowercase hex characters",
                example.type_name
            );
            checked += 1;
        }
    }
    assert!(
        checked >= 14,
        "section 10 must keep showing the model and resolve hash of the runtime-open request and \
         of every response; found only {checked}"
    );
}
