// SPDX-License-Identifier: BUSL-1.1

//! Unit tests of the Boolean-level UVL parser: precedence, the model of the
//! worked example, and the text forms the parser must read alike.

use super::*;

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

fn feature(name: &str) -> Expr {
    Expr::Feature(name.to_string())
}

/// The expression of the single constraint of a model that declares a-e.
fn parse_constraint(text: &str) -> Expr {
    let source = format!(
        "features\n    r\n        optional\n            a\n            b\n            c\n            d\n            e\nconstraints\n    {text}\n"
    );
    let mut model = parse_uvl(source.as_bytes()).expect("the model parses");
    assert_eq!(model.constraints.len(), 1);
    model.constraints.remove(0).expr
}

#[test]
fn precedence_and_associativity_follow_the_table() {
    let (a, b, c, d, e) = (
        feature("a"),
        feature("b"),
        feature("c"),
        feature("d"),
        feature("e"),
    );
    assert_eq!(
        parse_constraint("a & b | c => d <=> e"),
        Expr::Equiv(
            Box::new(Expr::Implies(
                Box::new(Expr::Or(vec![
                    Expr::And(vec![a.clone(), b.clone()]),
                    c.clone()
                ])),
                Box::new(d),
            )),
            Box::new(e),
        )
    );
    assert_eq!(
        parse_constraint("a => b => c"),
        Expr::Implies(
            Box::new(Expr::Implies(Box::new(a.clone()), Box::new(b.clone()))),
            Box::new(c.clone()),
        )
    );
    assert_eq!(
        parse_constraint("!a & b"),
        Expr::And(vec![Expr::Not(Box::new(a.clone())), b.clone()])
    );
    assert_eq!(
        parse_constraint("(a | b) & c"),
        Expr::And(vec![Expr::Group(Box::new(Expr::Or(vec![a, b]))), c])
    );
}

#[test]
fn sixty_four_nested_parentheses_parse_with_the_condition_parser() {
    let text = format!("{}a == 'on'{}", "(".repeat(64), ")".repeat(64));
    assert!(crate::conditions::parse_condition_expr(&text).is_ok());
}

#[test]
fn the_shop_example_parses_to_its_model() {
    let model = parse_uvl(SHOP.as_bytes()).expect("the shop example parses");
    assert_eq!(model.namespace.as_deref(), Some("Shop"));
    let names: Vec<&str> = model.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Shop",
            "Payment",
            "Credit Card",
            "Invoice",
            "Web",
            "App",
            "Gift"
        ]
    );
    let parents: Vec<Option<usize>> = model.features.iter().map(|f| f.parent).collect();
    assert_eq!(
        parents,
        [None, Some(0), Some(0), Some(0), Some(0), Some(0), Some(0)]
    );
    assert!(model.features[1..].iter().all(|f| f.groups.is_empty()));
    let groups: Vec<(GroupKind, usize, &[usize])> = model.features[0]
        .groups
        .iter()
        .map(|g| (g.kind, g.line, g.children.as_slice()))
        .collect();
    assert_eq!(
        groups,
        [
            (GroupKind::Mandatory, 4, [1].as_slice()),
            (GroupKind::Alternative, 6, [2, 3].as_slice()),
            (GroupKind::Or, 9, [4, 5].as_slice()),
            (GroupKind::Optional, 12, [6].as_slice()),
        ]
    );
    let lines: Vec<usize> = model.constraints.iter().map(|c| c.line).collect();
    assert_eq!(lines, [15, 16]);
    assert_eq!(
        model.constraints[0].expr,
        Expr::Implies(
            Box::new(feature("Gift")),
            Box::new(Expr::Or(vec![feature("Web"), feature("App")])),
        )
    );
    assert_eq!(
        model.constraints[1].expr,
        Expr::Equiv(
            Box::new(Expr::Not(Box::new(feature("Invoice")))),
            Box::new(feature("Web")),
        )
    );
    assert_eq!(model.constraints[1].expr.depth(), 3);
}

#[test]
fn crlf_bom_tabs_and_comments_parse_like_plain_lines() {
    let plain = parse_uvl(SHOP.as_bytes()).expect("plain text parses");

    // A byte-order mark, CRLF line ends, tab indentation and line comments.
    let mut tabbed = String::from("\u{feff}");
    for line in SHOP.lines() {
        let body = line.trim_start_matches(' ');
        let depth = (line.len() - body.len()) / 4;
        tabbed.push_str(&format!(
            "{}{body} // trailing comment\r\n",
            "\t".repeat(depth)
        ));
    }
    assert_eq!(
        parse_uvl(tabbed.as_bytes()).expect("tabbed text parses"),
        plain
    );

    // A block comment that ends at the start of the next line, which keeps
    // its indentation because every comment character becomes a space.
    let blocked = SHOP.replacen(
        "            Payment\n        alternative\n",
        "            Payment /* start\n*/      alternative\n",
        1,
    );
    assert_ne!(blocked, SHOP);
    assert_eq!(
        parse_uvl(blocked.as_bytes()).expect("block comments parse"),
        plain
    );
}

#[test]
fn an_empty_group_is_kept_with_no_children() {
    let model = parse_uvl(b"features\n    r\n        optional\n        mandatory\n            a\n")
        .expect("an empty group parses");
    let groups = &model.features[0].groups;
    assert_eq!(groups.len(), 2);
    assert_eq!(
        (groups[0].kind, groups[0].children.len()),
        (GroupKind::Optional, 0)
    );
    assert_eq!(
        (groups[1].kind, groups[1].children.as_slice()),
        (GroupKind::Mandatory, [1].as_slice())
    );
}

#[test]
fn include_boolean_levels_are_accepted() {
    let model =
        parse_uvl(b"include\n    Boolean\n    Boolean.group-cardinality\nfeatures\n    r\n")
            .expect("Boolean levels are accepted and ignored");
    assert_eq!(model.features.len(), 1);
}
