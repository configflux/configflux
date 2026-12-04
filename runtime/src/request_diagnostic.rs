// SPDX-License-Identifier: BUSL-1.1
//
// The request-parse diagnostic both runtime transports report (ADR-0066 D4).
//
// A request that does not deserialize into its command's envelope is refused
// before the command runs: by the runtime CLI as `E_RUNTIME_CLI_REQUEST_INVALID`
// on stderr, and by the C ABI's `configflux_runtime_session_execute_json` as an
// `InvalidJson` status whose response carries the same code and text. This
// module words that refusal once for both. It is a module of its own, like
// `write_enforcement`, because the C ABI staticlib root (`c_abi_lib.rs`)
// excludes the clap-based `cli_adapter`.

/// `E_RUNTIME_CLI_REQUEST_INVALID` for the C ABI staticlib. The registry
/// declaration stays in `cli_adapter`, which the frozen-registry lint reads and
/// which the staticlib root does not include; a test pins the two equal.
pub(crate) const REQUEST_INVALID_CODE: &str = "E_RUNTIME_CLI_REQUEST_INVALID";

/// Build an `E_RUNTIME_CLI_REQUEST_INVALID` diagnostic that names the offending
/// request field when serde can identify one, without ever echoing a field
/// *value* (`docs/runtime-cli-contract.md` section 7, non-leaky stderr policy).
/// serde embeds the value inline for type/shape errors (e.g.
/// `invalid type: string "..."`), so those are reported by failure category and
/// location only; a missing required field carries no value, so its schema
/// field name is surfaced verbatim to tell the caller what to add. An
/// unrecognized field is in between: its name is the caller's own key, so it
/// stays unreported, but the class is named and so are the
/// fields the envelope does declare (ADR-0066 D4).
///
/// MIRRORED, not shared: the edge-agent subsystem's session module carries a
/// copy of this function so its socket answers the same three classes with the
/// same rules. That subsystem takes no `runtime` dependency —
/// one would pull `solver` into its link graph and break the solver-free
/// property its guard test enforces (ADR-0036 §3, Amendment 1) — so a change to
/// either copy belongs in both.
pub(crate) fn describe_request_parse_error(command_name: &str, err: &serde_json::Error) -> String {
    let location = parse_error_location(err);

    // serde's canonical "missing field `<name>`" text carries only the schema
    // field name (never a user-supplied value), so it is safe to surface.
    if let Some(field) = missing_field_name(&err.to_string()) {
        return format!(
            "Request for '{command_name}' command is missing required field '{field}'{location}"
        );
    }

    // An envelope refuses an undeclared field with serde's
    // canonical "unknown field `<name>`, expected ..." — the same stable wording
    // `missing_field_name` keys off, but here `<name>` is the caller's own key
    // and so is never echoed. The CLASS is compile-time text and worth naming:
    // without it a field this operation does not declare is reported as a type
    // or value fault, sending the operator to inspect a value that is perfectly
    // well formed. The declared names that follow the key are compile-time text
    // too, and they tell the caller what to send instead (ADR-0066 D4). They
    // stand in for the location, so the CLI and the C ABI, which parses a value
    // that has no position, report the refusal in the same words.
    if err.to_string().starts_with("unknown field `") {
        return match declared_field_names(err) {
            Some(names) => format!(
                "Request for '{command_name}' command is invalid: an unrecognized request \
                 field; expected one of: {}",
                names.join(", ")
            ),
            None => format!(
                "Request for '{command_name}' command is invalid: an unrecognized request \
                 field{location}"
            ),
        };
    }

    // Any other error may embed the offending value in serde's own message, so
    // report the failure category and location only — never serde's text.
    let category = if err.is_syntax() {
        "malformed JSON syntax"
    } else if err.is_eof() {
        "truncated or empty JSON request"
    } else if err.is_io() {
        "request I/O error"
    } else {
        // Data error: a field has the wrong type or shape.
        "a request field has an invalid type or value"
    };
    format!("Request for '{command_name}' command is invalid: {category}{location}")
}

/// serde's input position as a trailing " (line L, column C)", or the empty
/// string when it has none. A request parsed from bytes always has one; the C
/// ABI parses an already-parsed JSON value, for which serde reports line 0,
/// column 0 — a position that does not exist and so is not printed.
fn parse_error_location(err: &serde_json::Error) -> String {
    if err.line() == 0 && err.column() == 0 {
        return String::new();
    }
    format!(" (line {}, column {})", err.line(), err.column())
}

/// Extract the field name from serde's canonical "missing field `<name>`"
/// message, returning `None` for any other error text. That wording is defined
/// by `serde::de::Error::missing_field` and is stable across serde versions; the
/// captured name is a compile-time struct field, never user input.
fn missing_field_name(message: &str) -> Option<&str> {
    let rest = message.strip_prefix("missing field `")?;
    let end = rest.find('`')?;
    Some(&rest[..end])
}

/// The declared field names from serde's canonical unknown-field message,
/// "unknown field `<key>`, expected <list>" (`serde::de::Error::unknown_field`),
/// or `None` for any other text. serde writes the struct's compile-time names
/// AFTER the caller's key, as `` `a` ``, `` `a` or `b` `` or
/// `` one of `a`, `b`, ... ``, so only the text after the LAST "`, expected " is
/// read: a key that imitates that separator sits before serde's own and cannot
/// move it. Every name must also be a plain identifier, so nothing the caller
/// sent can pass for one; any other shape yields `None`.
fn declared_field_names(err: &serde_json::Error) -> Option<Vec<String>> {
    let message = err.to_string();
    let position = format!(" at line {} column {}", err.line(), err.column());
    let message = message.strip_suffix(&position).unwrap_or(&message);
    let (_, list) = message
        .strip_prefix("unknown field `")?
        .rsplit_once("`, expected ")?;
    let names: Vec<&str> = match list.strip_prefix("one of ") {
        Some(many) => many.split(", ").collect(),
        None => list.splitn(2, " or ").collect(),
    };
    names
        .into_iter()
        .map(|quoted| {
            let name = quoted.strip_prefix('`')?.strip_suffix('`')?;
            let plain = !name.is_empty()
                && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
            plain.then(|| name.to_string())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::DeserializeOwned;
    use serde::Deserialize;

    // Three envelopes, one per form serde's unknown-field message takes: one
    // declared name is quoted alone, two are joined by "or", and three or more
    // follow "one of". Three shipped requests declare exactly two fields.
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct One {
        only: u32,
    }

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct Two {
        first: u32,
        second: u32,
    }

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct Three {
        alpha: u32,
        beta: u32,
        gamma: u32,
    }

    // A declared name that is not a plain identifier, which no request declares.
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct Renamed {
        #[serde(rename = "odd name")]
        odd: u32,
        plain: u32,
        other: u32,
    }

    const REFUSED: &str = "Request for 'probe' command is invalid: an unrecognized request field";

    fn refusal<T: DeserializeOwned + std::fmt::Debug>(payload: &str) -> String {
        let err = serde_json::from_str::<T>(payload).expect_err("the payload must be refused");
        describe_request_parse_error("probe", &err)
    }

    #[test]
    fn an_unrecognized_field_names_the_declared_fields_in_every_serde_form() {
        assert_eq!(refusal::<One>(r#"{"stray":1}"#), format!("{REFUSED}; expected one of: only"));
        assert_eq!(
            refusal::<Two>(r#"{"stray":1}"#),
            format!("{REFUSED}; expected one of: first, second")
        );
        assert_eq!(
            refusal::<Three>(r#"{"stray":1}"#),
            format!("{REFUSED}; expected one of: alpha, beta, gamma")
        );
    }

    #[test]
    fn a_key_spelled_like_serdes_list_adds_nothing_to_it() {
        // serde writes the caller's key BEFORE its own list, so a key that
        // imitates the list's wording cannot move where the list starts.
        let message = refusal::<Three>(r#"{"x`, expected one of `evil`, `injected":1}"#);
        assert_eq!(message, format!("{REFUSED}; expected one of: alpha, beta, gamma"));
        assert!(!message.contains("evil") && !message.contains("injected"), "{message}");
    }

    #[test]
    fn a_list_holding_a_name_that_is_not_an_identifier_names_only_the_class() {
        let message = refusal::<Renamed>(r#"{"stray":1}"#);
        assert!(message.starts_with(REFUSED), "{message}");
        assert!(!message.contains("expected one of"), "{message}");
    }

    #[test]
    fn a_parsed_value_is_refused_in_the_same_words_as_its_bytes() {
        // The C ABI refuses a `serde_json::Value`, which carries no input
        // position, so the CLI's text for the same request must not depend on
        // one.
        let err = serde_json::from_value::<Three>(serde_json::json!({ "stray": 1 }))
            .expect_err("the value must be refused");
        assert_eq!(
            describe_request_parse_error("probe", &err),
            refusal::<Three>(r#"{"stray":1}"#)
        );
    }

    #[test]
    fn a_parsed_value_reports_no_position_it_does_not_have() {
        let err = serde_json::from_value::<Two>(serde_json::json!({ "first": 1 }))
            .expect_err("the value must be refused");
        assert_eq!(
            describe_request_parse_error("probe", &err),
            "Request for 'probe' command is missing required field 'second'"
        );
    }

    #[test]
    fn the_staticlib_code_is_the_registry_code() {
        assert_eq!(REQUEST_INVALID_CODE, crate::cli_adapter::E_RUNTIME_CLI_REQUEST_INVALID);
    }
}
