use sf_protocol::{DisplayInfo, Rect, UiDelta, UiNode, UiRole, UiTreeSnapshot};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

const HASH_DOMAIN: &[u8] = b"sf-tree-v2\0";
const REGRESSION_HASH_DOMAIN: &[u8] = b"sf-regression-v1\0";

fn hash_str(hasher: &mut blake3::Hasher, s: &str) {
    hasher.update(&(s.len() as u64).to_le_bytes());
    hasher.update(s.as_bytes());
}

fn hash_f32(hasher: &mut blake3::Hasher, v: f32) {
    let canonical = if v == 0.0 { 0.0_f32 } else { v };
    hasher.update(&canonical.to_le_bytes());
}

fn role_tag(role: UiRole) -> u8 {
    match role {
        UiRole::Window => 0,
        UiRole::Button => 1,
        UiRole::TextField => 2,
        UiRole::TextArea => 3,
        UiRole::SearchField => 4,
        UiRole::Link => 5,
        UiRole::MenuItem => 6,
        UiRole::Tab => 7,
        UiRole::CheckBox => 8,
        UiRole::RadioButton => 9,
        UiRole::ComboBox => 10,
        UiRole::List => 11,
        UiRole::ListItem => 12,
        UiRole::StaticText => 13,
        UiRole::Image => 14,
        UiRole::Group => 15,
        UiRole::ScrollArea => 16,
        UiRole::Toolbar => 17,
        UiRole::Dialog => 18,
        UiRole::Unknown => 19,
    }
}

fn hash_snapshot(snapshot: &UiTreeSnapshot) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(HASH_DOMAIN);
    hasher.update(&snapshot.epoch.to_le_bytes());
    hash_str(&mut hasher, &snapshot.app_name);
    hasher.update(&snapshot.app_pid.to_le_bytes());
    hash_str(&mut hasher, &snapshot.window_title);
    let DisplayInfo {
        id,
        width_px,
        height_px,
        width_pt,
        height_pt,
        scale_factor,
        origin_x,
        origin_y,
    } = snapshot.display;
    hasher.update(&id.to_le_bytes());
    hasher.update(&width_px.to_le_bytes());
    hasher.update(&height_px.to_le_bytes());
    hash_f32(&mut hasher, width_pt);
    hash_f32(&mut hasher, height_pt);
    hash_f32(&mut hasher, scale_factor);
    hasher.update(&origin_x.to_le_bytes());
    hasher.update(&origin_y.to_le_bytes());
    hasher.update(&(snapshot.nodes.len() as u64).to_le_bytes());
    for node in &snapshot.nodes {
        let UiNode {
            ref_id,
            role,
            name,
            value,
            bounds: Rect { x, y, w, h },
            enabled,
            focused,
            secure,
            actions,
            children_count,
            parent,
            depth,
        } = node;
        hash_str(&mut hasher, ref_id);
        hasher.update(&[role_tag(*role)]);
        hash_str(&mut hasher, name);
        match value {
            None => {
                hasher.update(&[0u8]);
            }
            Some(v) => {
                hasher.update(&[1u8]);
                hash_str(&mut hasher, v);
            }
        }
        hasher.update(&x.to_le_bytes());
        hasher.update(&y.to_le_bytes());
        hasher.update(&w.to_le_bytes());
        hasher.update(&h.to_le_bytes());
        hasher.update(&[u8::from(*enabled), u8::from(*focused), u8::from(*secure)]);
        hasher.update(&(actions.len() as u64).to_le_bytes());
        for action in actions {
            hash_str(&mut hasher, action);
        }
        hasher.update(&children_count.to_le_bytes());
        match parent {
            None => {
                hasher.update(&[0u8]);
            }
            Some(p) => {
                hasher.update(&[1u8]);
                hasher.update(&(*p as u64).to_le_bytes());
            }
        }
        hasher.update(&depth.to_le_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

pub fn stable_regression_hash(snapshot: &UiTreeSnapshot) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(REGRESSION_HASH_DOMAIN);
    hash_str(&mut hasher, &snapshot.app_name);
    hash_str(&mut hasher, &snapshot.window_title);
    hasher.update(&(snapshot.nodes.len() as u64).to_le_bytes());
    for node in &snapshot.nodes {
        hash_str(&mut hasher, &node.ref_id);
        hasher.update(&[role_tag(node.role)]);
        hash_str(&mut hasher, &node.name);
        if node.secure {
            hasher.update(&[0u8]);
        } else {
            match &node.value {
                None => {
                    hasher.update(&[0u8]);
                }
                Some(v) => {
                    hasher.update(&[1u8]);
                    hash_str(&mut hasher, v);
                }
            }
        }
        hasher.update(&[
            u8::from(node.enabled),
            u8::from(node.focused),
            u8::from(node.secure),
        ]);
        hasher.update(&(node.actions.len() as u64).to_le_bytes());
        for action in &node.actions {
            hash_str(&mut hasher, action);
        }
        hasher.update(&node.children_count.to_le_bytes());
        match node.parent {
            None => {
                hasher.update(&[0u8]);
            }
            Some(p) => {
                hasher.update(&[1u8]);
                hasher.update(&(p as u64).to_le_bytes());
            }
        }
        hasher.update(&node.depth.to_le_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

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
    snapshot.hash = hash_snapshot(&snapshot);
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
    if prev.app_pid != next.app_pid
        || prev.app_name != next.app_name
        || prev.window_title != next.window_title
        || prev.display != next.display
    {
        return UiDelta::Full(next.into_owned());
    }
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

fn compact_quote(s: &str, max_chars: usize) -> String {
    let mut cleaned = String::new();
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !prev_space {
                cleaned.push(' ');
                prev_space = true;
            }
        } else {
            cleaned.push(ch);
            prev_space = false;
        }
    }
    let trimmed = cleaned.trim();
    let mut out = String::with_capacity(trimmed.len() + 2);
    out.push('"');
    let mut truncated = false;
    for (count, ch) in trimmed.chars().enumerate() {
        if count == max_chars {
            truncated = true;
            break;
        }
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    if truncated {
        out.push('…');
    }
    out.push('"');
    out
}

fn summarize_node(prefix: char, node: &UiNode) -> Option<(bool, String)> {
    let name = node.name.trim();
    let value = if node.secure {
        None
    } else {
        node.value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
    };
    if name.is_empty() && value.is_none() {
        return None;
    }
    let mut item = format!("{prefix}{}", node.ref_id.escape_debug());
    match (name.is_empty(), value) {
        (false, Some(v)) => {
            write!(
                item,
                " {}={}",
                compact_quote(name, 40),
                compact_quote(v, 60)
            )
            .unwrap();
        }
        (false, None) => {
            write!(item, " {}", compact_quote(name, 40)).unwrap();
        }
        (true, Some(v)) => {
            write!(item, " ={}", compact_quote(v, 60)).unwrap();
        }
        (true, None) => unreachable!(),
    }
    Some((value.is_some() || node.focused, item))
}

pub fn summarize_delta(delta: &UiDelta, max_items: usize) -> String {
    if max_items == 0 {
        return String::new();
    }
    match delta {
        UiDelta::Unchanged { .. } => String::new(),
        UiDelta::Full(tree) => {
            let app = compact_quote(&tree.app_name, 40);
            let title = tree.window_title.trim();
            if title.is_empty() {
                format!("full {app} ({} nodes)", tree.nodes.len())
            } else {
                format!(
                    "full {app} {} ({} nodes)",
                    compact_quote(title, 48),
                    tree.nodes.len()
                )
            }
        }
        UiDelta::Patch {
            added,
            updated,
            removed,
            ..
        } => {
            let mut primary = Vec::new();
            let mut secondary = Vec::new();
            for (prefix, nodes) in [('~', updated), ('+', added)] {
                for node in nodes {
                    if let Some((is_primary, text)) = summarize_node(prefix, node) {
                        if is_primary {
                            primary.push(text);
                        } else {
                            secondary.push(text);
                        }
                    }
                }
            }
            let total = primary.len() + secondary.len();
            if total == 0 {
                if removed.is_empty() {
                    return String::new();
                }
                let shown: Vec<String> = removed
                    .iter()
                    .take(max_items)
                    .map(|id| format!("-{}", id.escape_debug()))
                    .collect();
                let mut out = shown.join("; ");
                if removed.len() > max_items {
                    write!(out, " (+{} more)", removed.len() - max_items).unwrap();
                }
                return out;
            }
            let items: Vec<String> = primary
                .into_iter()
                .chain(secondary)
                .take(max_items)
                .collect();
            let mut out = items.join("; ");
            if total > max_items {
                write!(out, " (+{} more)", total - max_items).unwrap();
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
