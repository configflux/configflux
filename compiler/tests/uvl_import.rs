// SPDX-License-Identifier: BUSL-1.1

//! The UVL parser refuses every construct outside the Boolean level, and every
//! parser limit, by name and line (ADR-0079 D3, D6, D7). Each committed
//! fixture pairs a `.uvl` input with the exact message it must print.

use compiler::uvl_import::{limits, parse_uvl};

macro_rules! fixture {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!("fixtures/uvl/", $name, ".uvl")).as_slice(),
            include_str!(concat!("fixtures/uvl/", $name, ".txt")),
        )
    };
}

/// The refusal message of `bytes` rendered for the file `<name>.uvl`.
fn rendered(name: &str, bytes: &[u8]) -> String {
    let refusal = parse_uvl(bytes).expect_err("the input must be refused");
    refusal.render(&format!("{name}.uvl"))
}

/// The tree-depth input: `features`, then line `i` is `i + 1` spaces and a
/// feature (even `i`) or a group (odd `i`), for `i` in `0..=last`.
fn deep_tree(last: usize) -> Vec<u8> {
    let mut text = String::from("features\n");
    for i in 0..=last {
        text.push_str(&" ".repeat(i + 1));
        if i % 2 == 0 {
            text.push_str(&format!("f{i}\n"));
        } else {
            text.push_str("optional\n");
        }
    }
    text.into_bytes()
}

#[test]
fn every_refusal_fixture_prints_its_pinned_message() {
    let fixtures = [
        fixture!("refuse_imports"),
        fixture!("refuse_include_level"),
        fixture!("refuse_group_cardinality"),
        fixture!("refuse_feature_cardinality"),
        fixture!("refuse_typed_feature"),
        fixture!("refuse_arithmetic"),
        fixture!("refuse_comparison"),
        fixture!("refuse_aggregate"),
        fixture!("refuse_mixed_indentation"),
        fixture!("refuse_bad_dedent"),
        fixture!("refuse_undeclared_feature"),
        fixture!("limit_identifier_length"),
        fixture!("limit_expression_depth"),
    ];
    assert_eq!(fixtures.len(), 13);
    for (name, bytes, expected) in fixtures {
        assert_eq!(rendered(name, bytes) + "\n", expected, "fixture {name}");
    }
}

#[test]
fn every_parser_limit_is_refused_by_name_without_exhausting_the_stack() {
    // (a) one level past the tree-depth limit, at the line that exceeds it.
    let expected = include_str!("fixtures/uvl/limit_tree_depth.txt");
    assert_eq!(
        rendered("limit_tree_depth", &deep_tree(256)) + "\n",
        expected
    );

    // (b) one byte past the input-size limit, refused at line 1 first.
    let expected = include_str!("fixtures/uvl/limit_input_size.txt");
    let oversized = vec![b' '; limits::MAX_INPUT_BYTES + 1];
    assert_eq!(rendered("limit_input_size", &oversized) + "\n", expected);

    // (c) exactly at each limit is accepted.
    let at_ident = format!("features\n    {}\n", "a".repeat(limits::MAX_IDENT_BYTES));
    assert!(parse_uvl(at_ident.as_bytes()).is_ok());
    let at_expr = format!(
        "features\n    a\nconstraints\n    {}a{}\n",
        "(".repeat(limits::MAX_EXPR_DEPTH),
        ")".repeat(limits::MAX_EXPR_DEPTH)
    );
    assert!(parse_uvl(at_expr.as_bytes()).is_ok());
    assert!(parse_uvl(&deep_tree(limits::MAX_TREE_DEPTH - 1)).is_ok());

    // (d) pathological nesting is refused by name, never by a stack overflow.
    let mut parens = b"features\n    a\nconstraints\n    ".to_vec();
    parens.extend(std::iter::repeat(b'(').take(100_000));
    parens.extend_from_slice(b"a\n");
    let refusal = parse_uvl(&parens).expect_err("100 000 open parentheses");
    assert_eq!(
        refusal.render("deep.uvl"),
        "deep.uvl:4: UVL limit exceeded: expression depth"
    );
    // Strictly deeper indentation at every level costs n(n+1)/2 bytes, so a
    // 100 000-level tree cannot fit under the input-size limit at all: the
    // deepest input that does is a 10 000-level one (about 50 MB), which is
    // refused at the line that passes the tree-depth limit.
    let refusal = parse_uvl(&deep_tree(10_000)).expect_err("a 10 000-level tree");
    assert_eq!(
        refusal.render("deep.uvl"),
        "deep.uvl:258: UVL limit exceeded: tree depth"
    );
}
