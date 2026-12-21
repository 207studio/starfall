use sf_protocol::{UiDelta, UiNode, UiRole, UiTreeSnapshot};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

pub fn normalize_and_hash(mut snapshot: UiTreeSnapshot) -> UiTreeSnapshot {
    let mut used = HashSet::with_capacity(snapshot.nodes.len());
    for node in &mut snapshot.nodes {
        if node.secure {
            node.value = None;
        }
        if node.ref_id.trim().is_empty() || !used.insert(node.ref_id.clone()) {
            node.ref_id.clear();
        }
    }
    let mut next = 1;
    for node in snapshot
        .nodes
        .iter_mut()
        .filter(|node| node.ref_id.is_empty())
    {
        loop {
            let id = format!("@e{next}");
            next += 1;
            if used.insert(id.clone()) {
                node.ref_id = id;
                break;
            }
        }
    }
    let mut hasher = blake3::Hasher::new();
    serde_json::to_writer(
        &mut hasher,
        &(
            snapshot.epoch,
            &snapshot.app_name,
            snapshot.app_pid,
            &snapshot.window_title,
            &snapshot.display,
            &snapshot.nodes,
        ),
    )
    .expect("serializing UI state into a BLAKE3 hasher");
    snapshot.hash = hasher.finalize().to_hex().to_string();
    snapshot
}

fn normalized(tree: &UiTreeSnapshot) -> Cow<'_, UiTreeSnapshot> {
    if tree.hash.is_empty() || tree.nodes.iter().any(|n| n.secure && n.value.is_some()) {
        Cow::Owned(normalize_and_hash(tree.clone()))
    } else {
        Cow::Borrowed(tree)
    }
}

pub fn diff_trees(prev: &UiTreeSnapshot, next: &UiTreeSnapshot) -> UiDelta {
    let prev = normalized(prev);
    let next = normalized(next);
    if prev.hash == next.hash {
        return UiDelta::Unchanged {
            hash: next.hash.clone(),
            seq: next.seq,
        };
    }
    let mut old: HashMap<_, _> = prev
        .nodes
        .iter()
        .map(|node| (node.ref_id.as_str(), node))
        .collect();
    let mut added = Vec::new();
    let mut updated = Vec::new();
    for node in &next.nodes {
        match old.remove(node.ref_id.as_str()) {
            None => added.push(node),
            Some(before) if before != node => updated.push(node),
            _ => {}
        }
    }
    let shared = next.nodes.len() - added.len();
    let total = prev.nodes.len().max(next.nodes.len());
    if total == 0 || shared * 5 < total * 2 {
        return UiDelta::Full(next.into_owned());
    }
    UiDelta::Patch {
        base_hash: prev.hash.clone(),
        new_hash: next.hash.clone(),
        seq: next.seq,
        added: added.into_iter().cloned().collect(),
        updated: updated.into_iter().cloned().collect(),
        removed: prev
            .nodes
            .iter()
            .filter(|n| old.contains_key(n.ref_id.as_str()))
            .map(|n| n.ref_id.clone())
            .collect(),
        focused_ref: next
            .nodes
            .iter()
            .find(|n| n.focused)
            .map(|n| n.ref_id.clone()),
    }
}

fn render_node(out: &mut String, prefix: &str, node: &UiNode) {
    if !out.is_empty() {
        out.push('\n');
    }
    write!(
        out,
        "{prefix}{} {}",
        node.ref_id.escape_debug(),
        node.role.short_tag()
    )
    .unwrap();
    if !node.name.is_empty() {
        write!(out, " {:?}", node.name).unwrap();
    }
    if node.secure {
        out.push_str(" secure");
    } else if let Some(value) = node.value.as_deref().filter(|v| !v.is_empty()) {
        write!(out, " ={value:?}").unwrap();
    }
    if node.focused {
        out.push_str(" *");
    }
    if !node.enabled {
        out.push_str(" disabled");
    }
    let rect = node.bounds;
    if rect.area() > 0 {
        write!(out, " [{},{},{},{}]", rect.x, rect.y, rect.w, rect.h).unwrap();
    }
}

pub fn render_ir(snapshot: &UiTreeSnapshot) -> String {
    let mut out = String::new();
    for node in &snapshot.nodes {
        render_node(&mut out, "", node);
    }
    out
}

pub fn render_delta(delta: &UiDelta) -> String {
    match delta {
        UiDelta::Unchanged { .. } => "(unchanged)".into(),
        UiDelta::Full(tree) => render_ir(tree),
        UiDelta::Patch {
            added,
            updated,
            removed,
            ..
        } => {
            let mut out = String::new();
            for node in added {
                render_node(&mut out, "+", node);
            }
            for node in updated {
                render_node(&mut out, "~", node);
            }
            for id in removed {
                if !out.is_empty() {
                    out.push('\n');
                }
                write!(out, "-{}", id.escape_debug()).unwrap();
            }
            out
        }
    }
}

pub fn ax_coverage(snapshot: &UiTreeSnapshot) -> f32 {
    let area = snapshot
        .nodes
        .iter()
        .filter(|n| matches!(n.role, UiRole::Window | UiRole::Dialog))
        .map(|n| n.bounds.area())
        .max()
        .unwrap_or(0);
    let area = if area > 0 {
        area as f32
    } else {
        snapshot.display.width_pt * snapshot.display.height_pt
    };
    let mut score = 0.0_f32;
    for node in &snapshot.nodes {
        if matches!(node.role, UiRole::Window | UiRole::Dialog) {
            continue;
        }
        if node.role.is_interactive() {
            score += 0.75;
        }
        if !node.name.trim().is_empty() {
            score += 0.25;
        }
    }
    (score / (area / 128_000.0).max(1.0)).clamp(0.0, 1.0)
}
