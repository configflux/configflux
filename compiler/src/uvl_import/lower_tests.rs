// SPDX-License-Identifier: BUSL-1.1

//! Unit tests of the lowering: the name table of design section 8 and the
//! length column of section 9.

use std::collections::BTreeMap;

use super::lower::{emit, emit_len};
use super::names::{assign_ids, map_name};
use super::{parse_uvl, Expr};

/// Section 8's twelve rows: name in file order, then its facet id.
const NAME_TABLE: [(&str, &str); 12] = [
    ("_foo", "foo"),
    ("Foo Bar", "foo_bar"),
    ("1abc", "f_1abc"),
    ("!!!", "f_"),
    ("true", "f_true"),
    ("Ärger", "rger"),
    ("A", "a"),
    ("a", "a_3"),
    ("a_2", "a_2"),
    ("x!", "x_"),
    ("x?", "x_2"),
    ("??", "f_2"),
];

/// The `accept_constraints` fixture: three constraints.
const CONSTRAINTS: &str = "features
    r
        optional
            a
            b
            c
constraints
    a & b | c
    !a => (b <=> c)
    a => b => c
";

/// The `accept_shop` fixture: two constraints.
const SHOP: &str = "namespace Shop
features
    Shop
        mandatory
            Payment
        alternative
            \"Credit Card\"
            Invoice
        or
            Web
            App
        optional
            Gift {abstract, note 'x'}
constraints
    Gift => Web | App
    !Invoice <=> Web
";

#[test]
fn map_name_and_assignment_follow_the_design_table() {
    let names: Vec<&str> = NAME_TABLE.iter().map(|(n, _)| *n).collect();
    let ids = assign_ids(&names);
    let expected: Vec<&str> = NAME_TABLE.iter().map(|(_, id)| *id).collect();
    assert_eq!(ids, expected);
    for id in &ids {
        assert!(crate::link_verify::is_snake_id(id), "{id} is a facet id");
    }
    assert_eq!(map_name("My.Shop"), "my_shop");
}

/// The expressions of the constraint lines of `source`, and the id map of
/// its features.
fn constraints_of(source: &str) -> (Vec<Expr>, BTreeMap<String, String>) {
    let model = parse_uvl(source.as_bytes()).expect("the model parses");
    let names: Vec<&str> = model.features.iter().map(|f| f.name.as_str()).collect();
    let ids = assign_ids(&names);
    let map = names
        .iter()
        .zip(ids)
        .map(|(n, id)| (n.to_string(), id))
        .collect();
    (model.constraints.into_iter().map(|c| c.expr).collect(), map)
}

#[test]
fn emit_len_equals_the_emitted_length() {
    let sources = [CONSTRAINTS, SHOP];
    let mut checked = 0;
    for source in sources {
        let (exprs, ids) = constraints_of(source);
        for expr in &exprs {
            assert_eq!(emit_len(expr, &ids), emit(expr, &ids).len() as u64);
            checked += 1;
        }
    }
    assert_eq!(checked, 5);
}
