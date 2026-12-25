use crate::{Tree, is_leaf};

pub(crate) fn jlen(s: &str) -> usize {
    s.encode_utf16().count()
}

pub(crate) fn chars(s: &str) -> usize {
    s.chars().count()
}

pub(crate) fn cut(s: &str, n: usize) -> String {
    if jlen(s) <= n {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in s.chars() {
        let w = ch.len_utf16();
        if used + w > n.saturating_sub(1) {
            break;
        }
        out.push(ch);
        used += w;
    }
    format!("{}…", out.trim_end())
}

pub(crate) const QUOTED: &str = r#""((?:[^"\\]|\\.)*)""#;

#[cfg(feature = "execution")]
pub(crate) fn quote(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
    )
}

pub(crate) fn unquote(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body.chars().peekable();
    while let Some(c) = rest.next() {
        let escaped = match (c, rest.peek()) {
            ('\\', Some('n')) => Some('\n'),
            ('\\', Some('r')) => Some('\r'),
            ('\\', Some(&literal @ ('"' | '\\'))) => Some(literal),
            _ => None,
        };
        match escaped {
            Some(plain) => {
                rest.next();
                out.push(plain);
            }
            None => out.push(c),
        }
    }
    out
}

pub(crate) fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "'"))
}

pub fn norm(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let lower = s.nfc().collect::<String>().to_lowercase();
    let stripped = lower.trim_end_matches(['…', ':', '.']);
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn tail<H>(t: &Tree<H>, i: usize, long: usize) -> String {
    let mut out = String::new();
    if let Some(v) = t.value(i).filter(|v| !v.is_empty() && *v != t.name(i)) {
        out.push(' ');
        out.push_str(&if t.role(i) == "popup" {
            cut(v, long)
        } else {
            q(&cut(v, long))
        });
    }
    let st = t.state(i);
    if let Some(on) = st.checked {
        out.push_str(if on { " on" } else { " off" });
    }
    if st.selected {
        out.push_str(" selected");
    }
    if st.expanded {
        out.push_str(" open");
    }
    if st.disabled {
        out.push_str(" disabled");
    }
    out
}

pub(crate) fn line<H>(t: &Tree<H>, i: usize) -> String {
    line_long(t, i, 60)
}

pub(crate) fn line_long<H>(t: &Tree<H>, i: usize, long: usize) -> String {
    format!(
        "{}{}{}",
        t.role(i),
        shown_name(t, i, long),
        tail(t, i, long)
    )
}

pub(crate) fn shown_name<H>(t: &Tree<H>, i: usize, long: usize) -> String {
    let quoted_value = t.role(i) != "popup" && t.value(i).is_some_and(|v| !v.is_empty());
    match t.name(i) {
        "" if quoted_value => " \"\"".into(),
        "" => String::new(),
        name => format!(" {}", q(&cut(name, long))),
    }
}

pub(crate) fn row_line<H>(t: &Tree<H>, i: usize) -> String {
    let mut parts = Vec::new();
    for k in t.walk(i).skip(1) {
        match t.role(k) {
            "check" | "switch" => parts.push(if t.state(k).checked == Some(true) {
                "on".to_string()
            } else {
                "off".to_string()
            }),
            "text" if !t.name(k).is_empty() && norm(t.name(k)) != norm(t.name(i)) => {
                parts.push(cut(t.name(k), 20))
            }
            "popup" => {
                if let Some(v) = t.value(k).filter(|v| !v.is_empty()) {
                    parts.push(cut(v, 20));
                }
            }
            _ => {}
        }
    }
    let shown = if parts.is_empty() {
        String::new()
    } else {
        format!(" {}", parts.join(" · "))
    };
    format!(
        "row {}{}{}",
        q(&cut(t.name(i), 40)),
        shown,
        if t.state(i).selected { " selected" } else { "" }
    )
}

pub(crate) fn count<H>(t: &Tree<H>, i: usize) -> usize {
    t.walk(i).skip(1).filter(|&k| is_leaf(t.role(k))).count()
}

pub(crate) fn in_row<H>(t: &Tree<H>, k: usize, top: usize) -> bool {
    for p in t.ancestors(k) {
        if p == top {
            return false;
        }
        if t.role(p) == "row" {
            return true;
        }
    }
    false
}

pub(crate) fn path<H>(t: &Tree<H>, i: usize) -> String {
    let mut names: Vec<String> = t
        .ancestors(i)
        .filter(|&a| !t.name(a).is_empty() && t.role(a) != "window")
        .map(|a| format!("{} {}", t.role(a), q(&cut(t.name(a), 24))))
        .collect();
    names.reverse();
    let from = names.len().saturating_sub(2);
    names[from..].join(" › ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_counts_as_the_reference_does() {
        assert_eq!(cut("abcdef", 6), "abcdef");
        assert_eq!(cut("abcdef", 4), "abc…");
        assert_eq!(
            cut("ab   cdef", 5),
            "ab…",
            "the end is trimmed before the mark"
        );
        assert_eq!(cut("계산기 결과", 4), "계산기…");
    }

    #[test]
    fn norm_is_the_reference_s() {
        assert_eq!(norm("  Save…  "), "save…");
        assert_eq!(norm("Save…"), "save");
        assert_eq!(norm("Name:"), "name");
        assert_eq!(norm("a   b\tc"), "a b c");
    }

    #[test]
    fn an_unnamed_field_shows_its_value_apart_from_a_name() {
        let field = |name: &str, value: &str| crate::Node::<()> {
            value: Some(value.into()),
            ..crate::Node::new("field", name)
        };
        let mut sheet = crate::Node::<()>::new("dialog", "");
        sheet.kids = vec![
            field("", "/"),
            field("Save As:", "t3-result"),
            field("", ""),
            crate::Node {
                value: Some("t3".into()),
                ..crate::Node::new("popup", "")
            },
        ];
        assert_eq!(
            crate::outline(&sheet, 2000, None),
            "dialog\n field \"\" \"/\"\n field \"Save As:\" \"t3-result\"\n field\n popup t3"
        );
    }
}
