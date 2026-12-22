
use crate::text::{line, norm, path};
use crate::{Node, ROLES, Tree, is_leaf};
use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locator {
    pub role: Option<String>,
    pub name: Option<String>,
    pub within: Option<String>,
    pub nth: Option<usize>,
    pub default: bool,
    pub text: String,
}

const ALIASES: [(&str, &str); 5] = [("default button", "button"), ("text field", "field"), ("text area", "field"), ("search field", "field"), ("sheet", "dialog")];

fn canonical(text: &str) -> (String, bool) {
    for (alias, role) in ALIASES {
        if let Some(rest) = text.strip_prefix(alias)
            && (rest.is_empty() || rest.starts_with([' ', '"']))
        {
            return (format!("{role}{rest}"), alias == "default button");
        }
    }
    (text.to_string(), false)
}

static LOCATOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^(?:([a-z]+)\s*)?(?:"([^"]*)")?(?:\s+in\s+"([^"]*)")?(?:\s+#(\d+))?$"#).expect("locator pattern"));

pub fn parse_locator(text: &str) -> Option<Locator> {
    let text = text.trim();
    let (body, default) = canonical(text);
    let m = LOCATOR.captures(&body)?;
    let role = m.get(1).map(|r| r.as_str().to_string());
    let name = m.get(2).map(|n| n.as_str().to_string());
    if role.is_none() && name.is_none() {
        return None;
    }
    if role.as_deref().is_some_and(|r| !ROLES.contains(&r)) {
        return None;
    }
    let nth = match m.get(4) {
        Some(n) => Some(n.as_str().parse().ok()?),
        None => None,
    };
    Some(Locator { role, name, within: m.get(3).map(|w| w.as_str().to_string()), nth, default, text: text.to_string() })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: Vec<usize>,
    pub said: String,
    pub line: String,
    pub took: Option<String>,
}

pub fn resolve<H>(root: &Node<H>, loc: &Locator) -> Result<Found, String> {
    let t = Tree::new(root);
    let (i, took) = resolve_in(&t, loc)?;
    let said = if t.name(i).is_empty() { t.role(i).to_string() } else { format!("{} {}", t.role(i), crate::text::q(t.name(i))) };
    Ok(Found { path: child_path(&t, i), said, line: line(&t, i), took })
}

pub(crate) fn child_path<H>(t: &Tree<H>, i: usize) -> Vec<usize> {
    let mut path = Vec::new();
    let mut at = i;
    while let Some(p) = t.parent(at) {
        path.push(t.kids(p).iter().position(|&k| k == at).unwrap_or(0));
        at = p;
    }
    path.reverse();
    path
}

pub(crate) fn at_path<'a, H>(root: &'a Node<H>, path: &[usize]) -> Option<&'a Node<H>> {
    path.iter().try_fold(root, |n, &k| n.kids.get(k))
}

fn similar(a: &str, b: &str) -> f64 {
    let (x, y) = (norm(a), norm(b));
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    let xs: HashSet<char> = x.chars().collect();
    let ys: HashSet<char> = y.chars().collect();
    let same = xs.iter().filter(|c| y.contains(**c)).count();
    same as f64 / xs.len().max(ys.len()) as f64
}

fn fits<H>(t: &Tree<H>, loc: &Locator, n: usize, exact: bool) -> bool {
    if loc.role.as_deref().is_some_and(|r| r != t.role(n)) || loc.default && !t.state(n).default {
        return false;
    }
    if let Some(name) = &loc.name {
        let (have, want) = (norm(t.name(n)), norm(name));
        if exact && have != want || !exact && !have.contains(want.as_str()) {
            return false;
        }
    }
    if let Some(within) = &loc.within {
        let want = norm(within);
        if !t.ancestors(n).any(|a| norm(t.name(a)).contains(want.as_str())) {
            return false;
        }
    }
    n != 0
}

pub fn matches<H>(root: &Node<H>, loc: &Locator) -> Vec<Vec<usize>> {
    let t = Tree::new(root);
    for exact in [true, false] {
        let got: Vec<usize> = t.walk(0).filter(|&n| fits(&t, loc, n, exact)).collect();
        if !got.is_empty() {
            return match loc.nth {
                Some(nth) => got.get(nth.saturating_sub(1)).map(|&n| vec![child_path(&t, n)]).unwrap_or_default(),
                None => got.into_iter().map(|n| child_path(&t, n)).collect(),
            };
        }
    }
    Vec::new()
}

pub(crate) fn resolve_in<H>(t: &Tree<H>, loc: &Locator) -> Result<(usize, Option<String>), String> {
    if loc.role.as_deref() == Some("window") && loc.within.is_none() && loc.nth.is_none() && loc.name.as_deref().is_none_or(|name| norm(name) == norm(t.name(0))) {
        return Ok((0, None));
    }
    let mut layers = Vec::new();
    if let Some(&dialog) = t.walk(0).filter(|&n| t.role(n) == "dialog" && t.state(n).modal).collect::<Vec<_>>().last() {
        layers.push(dialog);
    }
    if let Some(&list) = t.walk(0).filter(|&n| matches!(t.role(n), "list" | "menu") && t.state(n).popup).collect::<Vec<_>>().last() {
        layers.insert(0, list);
    }
    layers.push(0);
    let fits = |n: usize, exact: bool| fits(t, loc, n, exact);
    for layer in layers {
        for exact in [true, false] {
            let got: Vec<usize> = t.walk(layer).filter(|&n| fits(n, exact)).collect();
            if got.is_empty() {
                continue;
            }
            if let Some(nth) = loc.nth {
                return match nth.checked_sub(1).and_then(|i| got.get(i)) {
                    Some(&n) => Ok((n, None)),
                    None => Err(format!("only {} match {}", got.len(), loc.text)),
                };
            }
            if got.len() == 1 {
                return Ok((got[0], if exact { None } else { Some(line(t, got[0])) }));
            }
            let acting: Vec<usize> = got.iter().copied().filter(|&n| is_leaf(t.role(n))).collect();
            if acting.len() == 1 {
                return Ok((acting[0], Some(line(t, acting[0]))));
            }
            let said: Vec<String> = got
                .iter()
                .take(4)
                .map(|&n| {
                    let p = path(t, n);
                    format!("{}{}", line(t, n), if p.is_empty() { String::new() } else { format!(" ({p})") })
                })
                .collect();
            return Err(format!("{} match {}: {}. Add in \"…\" or #n", got.len(), loc.text, said.join("; ")));
        }
    }
    let mut near: Vec<(f64, usize)> = t
        .walk(0)
        .filter(|&n| !t.name(n).is_empty() && (is_leaf(t.role(n)) || t.role(n) == "text" || t.role(n) == "row"))
        .map(|n| (similar(t.name(n), loc.name.as_deref().unwrap_or("")) + if loc.role.as_deref() == Some(t.role(n)) { 0.3 } else { 0.0 }, n))
        .collect();
    near.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut lines: Vec<String> = Vec::new();
    for (_, n) in near.into_iter().filter(|(s, _)| *s > 0.3).take(6) {
        let l = line(t, n);
        if !lines.contains(&l) {
            lines.push(l);
        }
    }
    Err(format!("no {}{}", loc.text, if lines.is_empty() { String::new() } else { format!("; nearest: {}", lines.join(", ")) }))
}
