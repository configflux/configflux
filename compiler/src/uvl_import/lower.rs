// SPDX-License-Identifier: BUSL-1.1

//! Design sections 9-10: the model lowered to one model chunk. Every length
//! is computed first, with saturating arithmetic, and checked against
//! `MAX_CONDITION_BYTES` before any condition text is built.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use super::limits::MAX_CONDITION_BYTES;
use super::names::{assign_ids, map_name};
use super::{limit, Expr, GroupKind, UvlModel, UvlRefusal};

/// The facet id of a feature name; the parser guarantees the name is declared.
fn id_of<'a>(ids: &'a BTreeMap<String, String>, name: &str) -> &'a str {
    ids.get(name)
        .expect("the parser refuses undeclared features")
}

/// The byte length of `emit(e, ids)`, saturating. The `Equiv` constant is 26,
/// the length of the fixed text around its four operand copies; design
/// section 9 prints 27, which is one byte more than that text holds.
pub(super) fn emit_len(e: &Expr, ids: &BTreeMap<String, String>) -> u64 {
    match e {
        Expr::Feature(name) => (id_of(ids, name).len() as u64).saturating_add(8),
        Expr::Group(a) => emit_len(a, ids).saturating_add(2),
        Expr::Not(a) => emit_len(a, ids).saturating_add(3),
        Expr::And(v) | Expr::Or(v) => v
            .iter()
            .fold(0u64, |sum, x| sum.saturating_add(emit_len(x, ids)))
            .saturating_add(4 * (v.len() as u64).saturating_sub(1)),
        Expr::Implies(a, b) => emit_len(a, ids)
            .saturating_add(emit_len(b, ids))
            .saturating_add(9),
        Expr::Equiv(a, b) => {
            let both = emit_len(a, ids).saturating_add(emit_len(b, ids));
            both.saturating_mul(2).saturating_add(26)
        }
    }
}

/// The condition text of `e` (design section 9), which holds only the
/// condition grammar's `&&`, `||`, `!` and parentheses.
pub(super) fn emit(e: &Expr, ids: &BTreeMap<String, String>) -> String {
    match e {
        Expr::Feature(name) => on(id_of(ids, name)),
        Expr::Group(a) => format!("({})", emit(a, ids)),
        Expr::Not(a) => format!("!({})", emit(a, ids)),
        Expr::And(v) => join(v, " && ", ids),
        Expr::Or(v) => join(v, " || ", ids),
        Expr::Implies(a, b) => format!("!({}) || ({})", emit(a, ids), emit(b, ids)),
        Expr::Equiv(a, b) => {
            let (a, b) = (emit(a, ids), emit(b, ids));
            format!("(!({a}) || ({b})) && (!({b}) || ({a}))")
        }
    }
}

fn join(operands: &[Expr], joint: &str, ids: &BTreeMap<String, String>) -> String {
    let texts: Vec<String> = operands.iter().map(|x| emit(x, ids)).collect();
    texts.join(joint)
}

fn on(id: &str) -> String {
    format!("{id} == 'on'")
}

fn constraint(condition: String) -> Value {
    json!({ "condition": condition })
}

/// The condition of a group over `parent`: the parent implies `body`.
fn group_condition(parent: &str, body: &str) -> String {
    format!("!({}) || {body}", on(parent))
}

/// Lower `model` to the chunk of design section 10. The package is the
/// namespace, or `file_stem` when the file has none, mapped by `map_name`.
pub(super) fn lower(model: &UvlModel, file_stem: &str) -> Result<Value, UvlRefusal> {
    let names: Vec<&str> = model.features.iter().map(|f| f.name.as_str()).collect();
    let id_list = assign_ids(&names);
    let ids: BTreeMap<String, String> = names
        .iter()
        .map(|n| n.to_string())
        .zip(id_list.iter().cloned())
        .collect();

    let mut facets = Map::new();
    let mut constraints = Map::new();
    for (feature, id) in model.features.iter().zip(&id_list) {
        facets.insert(
            id.clone(),
            json!({ "default": "off", "doc": feature.name, "values": ["off", "on"] }),
        );
        match feature.parent {
            None => {
                constraints.insert("root_on".to_string(), constraint(on(id)));
            }
            Some(p) => {
                let condition = format!("!({}) || {}", on(id), on(&id_list[p]));
                constraints.insert(format!("tree_{id}"), constraint(condition));
            }
        }
    }

    for (index, feature) in model.features.iter().enumerate() {
        let parent = &id_list[index];
        for (at, group) in feature.groups.iter().enumerate() {
            let number = at + 1;
            let child_ids: Vec<&str> = group
                .children
                .iter()
                .map(|&c| id_list[c].as_str())
                .collect();
            match group.kind {
                GroupKind::Optional => {}
                GroupKind::Mandatory => {
                    for child in &child_ids {
                        let body = on(child);
                        constraints.insert(
                            format!("mand_{child}"),
                            constraint(group_condition(parent, &body)),
                        );
                    }
                }
                GroupKind::Or | GroupKind::Alternative if child_ids.is_empty() => {}
                GroupKind::Or | GroupKind::Alternative => {
                    let (prefix, wrapper) = match group.kind {
                        GroupKind::Or => ("or", "any_of"),
                        _ => ("alt", "exactly_one_of"),
                    };
                    check_len(group_len(parent, &child_ids, wrapper), group.line)?;
                    let atoms: Vec<String> = child_ids.iter().map(|c| on(c)).collect();
                    let body = if atoms.len() == 1 {
                        atoms[0].clone()
                    } else {
                        format!("{wrapper}({})", atoms.join(", "))
                    };
                    let condition = group_condition(parent, &body);
                    constraints
                        .insert(format!("{prefix}_{parent}_{number}"), constraint(condition));
                }
            }
        }
    }

    for (n, c) in model.constraints.iter().enumerate() {
        check_len(emit_len(&c.expr, &ids), c.line)?;
        constraints.insert(format!("ctc_{}", n + 1), constraint(emit(&c.expr, &ids)));
    }

    let package = match &model.namespace {
        Some(namespace) => map_name(namespace),
        None => map_name(file_stem),
    };
    Ok(json!({
        "constraints": constraints,
        "facets": facets,
        "package": package,
        "version": "0.0.0",
    }))
}

/// The byte length of the condition of an `or` or `alternative` group, which
/// is computed before its text is built.
fn group_len(parent: &str, children: &[&str], wrapper: &str) -> u64 {
    let head = (parent.len() as u64).saturating_add(8 + 5);
    if let [only] = children {
        return head.saturating_add(only.len() as u64 + 8);
    }
    let atoms = children
        .iter()
        .fold(0u64, |sum, c| sum.saturating_add(c.len() as u64 + 8));
    let separators = 2 * (children.len() as u64).saturating_sub(1);
    head.saturating_add(wrapper.len() as u64 + 2)
        .saturating_add(atoms)
        .saturating_add(separators)
}

fn check_len(len: u64, line: usize) -> Result<(), UvlRefusal> {
    if len > MAX_CONDITION_BYTES {
        return Err(limit(line, "condition length"));
    }
    Ok(())
}
