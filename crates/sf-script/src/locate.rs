use crate::text::{QUOTED, line, norm, path, unquote};
use crate::{Node, ROLES, Tree, is_leaf};
use regex::Regex;
use std::collections::HashSet;
use std::fmt;
use std::num::NonZeroUsize;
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

const ALIASES: [(&str, &str); 5] = [
    ("default button", "button"),
    ("text field", "field"),
    ("text area", "field"),
    ("search field", "field"),
    ("sheet", "dialog"),
];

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

static LOCATOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?:([a-z]+)\s*)?(?:{QUOTED})?(?:\s+in\s+{QUOTED})?(?:\s+#(\d+))?$"
    ))
    .expect("locator pattern")
});

pub fn parse_locator(text: &str) -> Option<Locator> {
    let text = text.trim();
    let (body, default) = canonical(text);
    let m = LOCATOR.captures(&body)?;
    let role = m.get(1).map(|r| r.as_str().to_string());
    let name = m.get(2).map(|n| unquote(n.as_str()));
    if role.is_none() && name.is_none() {
        return None;
    }
    if role.as_deref().is_some_and(|r| !ROLES.contains(&r)) {
        return None;
    }
    let nth = match m.get(4) {
        Some(n) => Some(n.as_str().parse::<NonZeroUsize>().ok()?.get()),
        None => None,
    };
    Some(Locator {
        role,
        name,
        within: m.get(3).map(|w| unquote(w.as_str())),
        nth,
        default,
        text: text.to_string(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: Vec<usize>,
    pub said: String,
    pub line: String,
    pub took: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocateError {
    Missing {
        what: String,
        near: Vec<String>,
    },
    Ambiguous {
        what: String,
        count: usize,
        shown: Vec<String>,
    },
    OutOfRange {
        what: String,
        count: usize,
    },
}

impl fmt::Display for LocateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing { what, near } if near.is_empty() => write!(f, "no {what}"),
            Self::Missing { what, near } => write!(f, "no {what}; nearest: {}", near.join(", ")),
            Self::Ambiguous { what, count, shown } => write!(
                f,
                "{count} match {what}: {}. Add in \"…\" or #n",
                shown.join("; ")
            ),
            Self::OutOfRange { what, count } => write!(f, "only {count} match {what}"),
        }
    }
}

impl std::error::Error for LocateError {}

pub fn resolve<H>(root: &Node<H>, loc: &Locator) -> Result<Found, LocateError> {
    let t = Tree::new(root);
    let (i, took) = resolve_in(&t, loc)?;
    let said = if t.name(i).is_empty() {
        t.role(i).to_string()
    } else {
        format!("{} {}", t.role(i), crate::text::q(t.name(i)))
    };
    Ok(Found {
        path: child_path(&t, i),
        said,
        line: line(&t, i),
        took,
    })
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

pub(crate) fn named(have: &str, want: &str, exact: bool) -> bool {
    let (held, sought) = (norm(have), norm(want));
    if sought.is_empty() {
        have.trim() == want.trim()
    } else if exact {
        held == sought
    } else {
        held.contains(&sought)
    }
}

fn fits<H>(t: &Tree<H>, loc: &Locator, n: usize, exact: bool) -> bool {
    if loc.role.as_deref().is_some_and(|r| r != t.role(n)) || loc.default && !t.state(n).default {
        return false;
    }
    if loc
        .name
        .as_deref()
        .is_some_and(|name| !named(t.name(n), name, exact))
    {
        return false;
    }
    if loc
        .within
        .as_deref()
        .is_some_and(|within| !t.ancestors(n).any(|a| named(t.name(a), within, false)))
    {
        return false;
    }
    n != 0
}

fn candidates<H>(t: &Tree<H>, loc: &Locator, layer: usize) -> (Vec<usize>, bool) {
    for exact in [true, false] {
        let got: Vec<usize> = t.walk(layer).filter(|&n| fits(t, loc, n, exact)).collect();
        if !got.is_empty() {
            return (got, exact);
        }
    }
    (Vec::new(), false)
}

fn numbered(got: &[usize], nth: usize) -> Option<usize> {
    nth.checked_sub(1).and_then(|i| got.get(i)).copied()
}

pub fn matches<H>(root: &Node<H>, loc: &Locator) -> Vec<Vec<usize>> {
    let t = Tree::new(root);
    let (got, _) = candidates(&t, loc, 0);
    let got = match loc.nth {
        Some(nth) => numbered(&got, nth).into_iter().collect(),
        None => got,
    };
    got.into_iter().map(|n| child_path(&t, n)).collect()
}

pub(crate) fn resolve_in<H>(
    t: &Tree<H>,
    loc: &Locator,
) -> Result<(usize, Option<String>), LocateError> {
    if loc.role.as_deref() == Some("window")
        && loc.within.is_none()
        && loc.nth.is_none()
        && loc
            .name
            .as_deref()
            .is_none_or(|name| named(t.name(0), name, true))
    {
        return Ok((0, None));
    }
    let mut layers = Vec::new();
    if let Some(&dialog) = t
        .walk(0)
        .filter(|&n| t.role(n) == "dialog" && t.state(n).modal)
        .collect::<Vec<_>>()
        .last()
    {
        layers.push(dialog);
    }
    if let Some(&list) = t
        .walk(0)
        .filter(|&n| matches!(t.role(n), "list" | "menu") && t.state(n).popup)
        .collect::<Vec<_>>()
        .last()
    {
        layers.insert(0, list);
    }
    layers.push(0);
    for layer in layers {
        let (got, exact) = candidates(t, loc, layer);
        if got.is_empty() {
            continue;
        }
        if let Some(nth) = loc.nth {
            return numbered(&got, nth)
                .map(|n| (n, None))
                .ok_or_else(|| LocateError::OutOfRange {
                    what: loc.text.clone(),
                    count: got.len(),
                });
        }
        if got.len() == 1 {
            return Ok((got[0], if exact { None } else { Some(line(t, got[0])) }));
        }
        let acting: Vec<usize> = got
            .iter()
            .copied()
            .filter(|&n| is_leaf(t.role(n)))
            .collect();
        if acting.len() == 1 {
            return Ok((acting[0], Some(line(t, acting[0]))));
        }
        let shown = got
            .iter()
            .take(4)
            .map(|&n| {
                let p = path(t, n);
                format!(
                    "{}{}",
                    line(t, n),
                    if p.is_empty() {
                        String::new()
                    } else {
                        format!(" ({p})")
                    }
                )
            })
            .collect();
        return Err(LocateError::Ambiguous {
            what: loc.text.clone(),
            count: got.len(),
            shown,
        });
    }
    let mut near: Vec<(f64, usize)> = t
        .walk(0)
        .filter(|&n| {
            !t.name(n).is_empty()
                && (is_leaf(t.role(n)) || t.role(n) == "text" || t.role(n) == "row")
        })
        .map(|n| {
            (
                similar(t.name(n), loc.name.as_deref().unwrap_or(""))
                    + if loc.role.as_deref() == Some(t.role(n)) {
                        0.3
                    } else {
                        0.0
                    },
                n,
            )
        })
        .collect();
    near.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut lines: Vec<String> = Vec::new();
    for (_, n) in near.into_iter().filter(|(s, _)| *s > 0.3).take(6) {
        let l = line(t, n);
        if !lines.contains(&l) {
            lines.push(l);
        }
    }
    Err(LocateError::Missing {
        what: loc.text.clone(),
        near: lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(names: &[&str]) -> Node {
        let mut window = Node::new("window", "w");
        window.kids = names.iter().map(|name| Node::new("button", name)).collect();
        window
    }

    #[test]
    fn a_punctuation_only_name_is_compared_literally() {
        let root = window(&["Delete", "…", "..."]);
        for (text, path) in [("button \"…\"", 1), ("button \"...\"", 2)] {
            let loc = parse_locator(text).unwrap();
            assert_eq!(matches(&root, &loc), [vec![path]], "{text}");
            assert_eq!(
                resolve(&root, &loc).map(|found| found.path),
                Ok(vec![path]),
                "{text}"
            );
        }
        for text in [
            "button \":\"",
            "button \"\"",
            "button \"Delete\" in \"...\"",
        ] {
            let loc = parse_locator(text).unwrap();
            assert!(matches(&root, &loc).is_empty(), "{text}");
            assert!(
                matches!(resolve(&root, &loc), Err(LocateError::Missing { .. })),
                "{text}"
            );
        }
    }

    #[test]
    fn a_number_counts_from_one() {
        assert_eq!(parse_locator("button \"a\" #0"), None);
        let root = window(&["a", "a"]);
        let second = parse_locator("button \"a\" #2").unwrap();
        assert_eq!(matches(&root, &second), [vec![1]]);
        let third = parse_locator("button \"a\" #3").unwrap();
        assert!(matches(&root, &third).is_empty());
        assert!(matches!(
            resolve(&root, &third),
            Err(LocateError::OutOfRange { count: 2, .. })
        ));
    }
}
