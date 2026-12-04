// SPDX-License-Identifier: BUSL-1.1

//! Every malformed input the parser refuses beyond the committed fixtures,
//! each at its own line and under its own name (design section 7).

use super::*;

const S: &str = "features\n    r\n";

fn refusal(bytes: &[u8]) -> (usize, String) {
    match parse_uvl(bytes) {
        Err(UvlRefusal {
            line,
            kind: RefusalKind::Unsupported(name),
        }) => (line, name),
        other => panic!("expected an unsupported-construct refusal, got {other:?}"),
    }
}

#[test]
fn every_malformed_input_is_refused_at_its_line() {
    let mut non_utf8 = S.as_bytes().to_vec();
    non_utf8.extend_from_slice(b"\xff\n");
    let cases: Vec<(Vec<u8>, usize, &str)> = vec![
        (
            format!("{S}features\n    s\n").into_bytes(),
            3,
            "duplicate section",
        ),
        (
            format!("namespace a b\n{S}").into_bytes(),
            1,
            "unexpected token",
        ),
        (
            b"features\n    r {doc 'x}\n".to_vec(),
            2,
            "unterminated string",
        ),
        (
            b"features\n    r /* open\n".to_vec(),
            2,
            "unterminated comment",
        ),
        (
            b"features\n    r {abstract\n".to_vec(),
            2,
            "unterminated attributes",
        ),
        (non_utf8, 3, "non-UTF-8 input"),
        (
            format!("{S}    s\n").into_bytes(),
            3,
            "multiple root features",
        ),
        (
            format!("{S}        a\n").into_bytes(),
            3,
            "feature without group",
        ),
        (
            b"features\n    optional\n".to_vec(),
            2,
            "group without feature",
        ),
        (
            format!("{S}        optional\n            mandatory\n").into_bytes(),
            4,
            "group without feature",
        ),
        (b"namespace n\n".to_vec(), 1, "missing root feature"),
        (
            format!("{S}        optional\n            a\n            a\n").into_bytes(),
            5,
            "duplicate feature",
        ),
        (
            format!("    x\n{S}").into_bytes(),
            1,
            "inconsistent indentation",
        ),
        (format!("{S}foo\n").into_bytes(), 3, "foo"),
        (
            format!("{S}        optional a\n").into_bytes(),
            3,
            "unexpected token",
        ),
        (
            format!("{S}constraints\n    r &\n").into_bytes(),
            4,
            "unexpected token",
        ),
        (
            format!("{S}constraints\n    (r\n").into_bytes(),
            4,
            "unexpected token",
        ),
        (
            format!("{S}constraints\n    r, r\n").into_bytes(),
            4,
            "unexpected token",
        ),
    ];
    for (input, line, name) in cases {
        let shown = String::from_utf8_lossy(&input).into_owned();
        assert_eq!(refusal(&input), (line, name.to_string()), "input {shown:?}");
    }
}
