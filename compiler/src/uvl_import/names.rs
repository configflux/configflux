// SPDX-License-Identifier: BUSL-1.1

//! Design section 8: UVL names to facet ids, with both corrections of the
//! section.

use std::collections::HashSet;

/// The facet id a name maps to before collisions are resolved.
pub(super) fn map_name(name: &str) -> String {
    let mut id = String::with_capacity(name.len());
    for c in name.to_ascii_lowercase().chars() {
        let c = if c.is_ascii_lowercase() || c.is_ascii_digit() {
            c
        } else {
            '_'
        };
        if c != '_' || !id.ends_with('_') {
            id.push(c);
        }
    }
    let id = id.strip_prefix('_').unwrap_or(&id);
    let needs_prefix = id.is_empty()
        || id.starts_with(|c: char| c.is_ascii_digit())
        || id == "true"
        || id == "false";
    if needs_prefix {
        format!("f_{id}")
    } else {
        id.to_string()
    }
}

/// The facet ids of `names`, in the order given (file order): output `i` is
/// the id of `names[i]`. A feature whose mapped id is free keeps it; the rest
/// take the first free `<id>_<k>` (`<id><k>` when `<id>` ends in `_`) for
/// `k = 2, 3, ...`.
pub(super) fn assign_ids(names: &[&str]) -> Vec<String> {
    let mapped: Vec<String> = names.iter().map(|n| map_name(n)).collect();
    let mut taken: HashSet<String> = HashSet::new();
    let mut ids: Vec<Option<String>> = mapped
        .iter()
        .map(|id| taken.insert(id.clone()).then(|| id.clone()))
        .collect();
    for (slot, id) in ids.iter_mut().zip(&mapped) {
        if slot.is_some() {
            continue;
        }
        let joint = if id.ends_with('_') { "" } else { "_" };
        let free = (2usize..)
            .map(|k| format!("{id}{joint}{k}"))
            .find(|candidate| !taken.contains(candidate))
            .expect("an unbounded range always yields a free candidate");
        taken.insert(free.clone());
        *slot = Some(free);
    }
    ids.into_iter()
        .map(|id| id.expect("every feature has an id"))
        .collect()
}
