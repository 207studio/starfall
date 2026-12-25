use crate::locate::{Locator, resolve_in};
use crate::text::{count, cut, in_row, jlen, line, norm, path, q, row_line, shown_name, tail};
use crate::{Node, Tree, is_leaf};
use std::collections::HashSet;

fn inline<H>(t: &Tree<H>, i: usize) -> Option<String> {
    let kids = t.kids(i);
    if kids.len() < 3 {
        return None;
    }
    let role = t.role(kids[0]);
    let small = |k: usize| {
        t.role(k) == role
            && !t.name(k).is_empty()
            && jlen(t.name(k)) <= 16
            && t.kids(k).is_empty()
            && t.value(k).is_none_or(str::is_empty)
    };
    if !is_leaf(role) || !kids.iter().all(|&k| small(k)) {
        return None;
    }
    let names: Vec<String> = kids
        .iter()
        .map(|&k| {
            format!(
                "{}{}",
                t.name(k),
                if t.state(k).selected || t.state(k).checked == Some(true) {
                    "*"
                } else {
                    ""
                }
            )
        })
        .collect();
    let name = if t.name(i).is_empty() {
        String::new()
    } else {
        format!(" {}", q(t.name(i)))
    };
    let text = format!(
        "{}{} {} {}s: {}",
        t.role(i),
        name,
        kids.len(),
        role,
        names.join(", ")
    );
    (jlen(&text) <= 220).then_some(text)
}

fn folded<H>(t: &Tree<H>, i: usize) -> String {
    let mut labels = Vec::new();
    for k in t.walk(i).skip(1) {
        if t.name(k).is_empty() {
            continue;
        }
        if t.role(k) == "row" || (is_leaf(t.role(k)) && !in_row(t, k, i)) {
            labels.push(cut(t.name(k), 16));
        }
        if labels.len() > 3 {
            break;
        }
    }
    let rows = t.kids(i).iter().filter(|&&k| t.role(k) == "row").count();
    let what = if rows >= 3 {
        format!("{rows} rows")
    } else {
        format!("{} controls", count(t, i))
    };
    let shown = labels
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let name = if t.name(i).is_empty() {
        String::new()
    } else {
        format!(" {}", q(&cut(t.name(i), 40)))
    };
    let more = if labels.len() > 3 { ", …" } else { "" };
    let listed = if shown.is_empty() {
        String::new()
    } else {
        format!(": {shown}{more}")
    };
    format!("{}{} ({what}{listed})", t.role(i), name)
}

fn render<H>(t: &Tree<H>, i: usize, depth: usize, closed: &HashSet<usize>, out: &mut Vec<String>) {
    let pad = " ".repeat(depth);
    if t.kids(i).is_empty() {
        return out.push(format!("{pad}{}", line(t, i)));
    }
    if t.role(i) == "row" {
        return out.push(format!("{pad}{}", row_line(t, i)));
    }
    if closed.contains(&i) {
        return out.push(format!("{pad}{}", folded(t, i)));
    }
    if let Some(one) = inline(t, i) {
        return out.push(format!("{pad}{one}"));
    }
    out.push(format!(
        "{pad}{}{}{}",
        t.role(i),
        shown_name(t, i, 40),
        tail(t, i, 60)
    ));
    for &k in t.kids(i) {
        render(t, k, depth + 1, closed, out);
    }
}

fn depth_of<H>(t: &Tree<H>, i: usize, top: usize) -> usize {
    1 + t.ancestors(i).take_while(|&p| p != top).count()
}

pub fn outline<H>(root: &Node<H>, budget: usize, scope: Option<&Locator>) -> String {
    let t = Tree::new(root);
    outline_in(&t, budget, scope)
}

pub(crate) fn outline_in<H>(t: &Tree<H>, budget: usize, scope: Option<&Locator>) -> String {
    let mut top = 0;
    if let Some(scope) = scope {
        match resolve_in(t, scope) {
            Err(why) => return why.to_string(),
            Ok((node, _)) => top = node,
        }
        while t.kids(top).is_empty() {
            match t.parent(top) {
                Some(p) => top = p,
                None => break,
            }
        }
    } else if let Some(front) = t
        .walk(0)
        .find(|&n| t.role(n) == "dialog" && t.state(n).modal)
    {
        top = front;
    }
    let mut closed = HashSet::new();
    loop {
        let mut out = Vec::new();
        render(t, top, 0, &closed, &mut out);
        let text = out.join("\n");
        let length = jlen(&text);
        if length <= budget {
            return text;
        }
        let over = (length - budget) as i64;
        let (mut worst, mut best, mut enough, mut least) = (None, -1i64, None, i64::MAX);
        for n in t.walk(top) {
            if n == top || t.kids(n).is_empty() || closed.contains(&n) || t.role(n) == "row" {
                continue;
            }
            if t.ancestors(n).any(|a| closed.contains(&a)) {
                continue;
            }
            let mut part = Vec::new();
            render(t, n, 0, &closed, &mut part);
            let saves = jlen(&part.join("\n")) as i64
                + (part.len() as i64 - 1) * depth_of(t, n, top) as i64
                - jlen(&folded(t, n)) as i64;
            if saves >= over && saves < least {
                enough = Some(n);
                least = saves;
            }
            if saves > best {
                worst = Some(n);
                best = saves;
            }
        }
        let pick = enough.or(worst);
        match pick {
            Some(n) if best > 0 => {
                closed.insert(n);
            }
            _ => return cut(&text, budget),
        }
    }
}

pub fn find<H>(root: &Node<H>, words: &str, k: usize) -> String {
    let t = Tree::new(root);
    find_in(&t, words, k)
}

pub(crate) fn find_in<H>(t: &Tree<H>, words: &str, k: usize) -> String {
    let terms: Vec<String> = norm(words)
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let mut hits: Vec<(f64, usize)> = Vec::new();
    for n in t.walk(0).skip(1) {
        let role = t.role(n);
        if !is_leaf(role) && role != "text" && role != "row" && role != "dialog" {
            continue;
        }
        let hay = norm(&format!("{} {}", t.name(n), t.value(n).unwrap_or("")));
        let mut score = 0.0;
        for term in &terms {
            if norm(t.name(n)) == *term {
                score += 4.0;
            } else if hay.contains(term.as_str()) {
                score += 2.0;
            } else if role == term {
                score += 1.0;
            } else {
                score = 0.0;
                break;
            }
        }
        if score != 0.0 {
            hits.push((score + if is_leaf(role) { 0.5 } else { 0.0 }, n));
        }
    }
    hits.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    if hits.is_empty() {
        return format!("find {}: nothing", q(words));
    }
    let shown: Vec<String> = hits
        .iter()
        .take(k)
        .enumerate()
        .map(|(i, &(_, n))| {
            let said = if t.role(n) == "row" {
                row_line(t, n)
            } else {
                line(t, n)
            };
            let p = path(t, n);
            format!(
                "{} {said}{}",
                i + 1,
                if p.is_empty() {
                    String::new()
                } else {
                    format!(" — {p}")
                }
            )
        })
        .collect();
    let more = if hits.len() > k {
        format!("\n+{} more; use more words", hits.len() - k)
    } else {
        String::new()
    };
    format!(
        "find {}: {}\n{}{more}",
        q(words),
        hits.len(),
        shown.join("\n")
    )
}
