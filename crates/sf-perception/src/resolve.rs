use sf_protocol::{UiNode, UiRole, UiTreeSnapshot};

#[derive(Debug, Clone, PartialEq)]
pub enum TargetResolution {
    Matched { node: UiNode, score: f32 },
    Ambiguous { candidates: Vec<UiNode> },
    NotFound { suggestions: Vec<UiNode> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ordinal {
    Index(usize),
    Last,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RoleHint {
    Button,
    TextInput,
    Search,
    Link,
    Tab,
    CheckBox,
    Menu,
}

fn tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| c.is_whitespace() || c.is_ascii_punctuation())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

fn role_hint(token: &str) -> Option<RoleHint> {
    match token {
        "button" | "btn" | "버튼" => Some(RoleHint::Button),
        "field" | "input" | "box" | "입력" => Some(RoleHint::TextInput),
        "search" | "검색" => Some(RoleHint::Search),
        "link" | "링크" => Some(RoleHint::Link),
        "tab" | "탭" => Some(RoleHint::Tab),
        "checkbox" | "체크" | "체크박스" => Some(RoleHint::CheckBox),
        "menu" | "메뉴" => Some(RoleHint::Menu),
        _ => None,
    }
}

fn role_matches(role: UiRole, hint: RoleHint) -> bool {
    match hint {
        RoleHint::Button => role == UiRole::Button,
        RoleHint::TextInput => role.is_text_input(),
        RoleHint::Search => matches!(role, UiRole::SearchField | UiRole::TextField),
        RoleHint::Link => role == UiRole::Link,
        RoleHint::Tab => role == UiRole::Tab,
        RoleHint::CheckBox => role == UiRole::CheckBox,
        RoleHint::Menu => role == UiRole::MenuItem,
    }
}

fn parse_query(query: &str) -> (Option<Ordinal>, Vec<String>, Vec<RoleHint>, Vec<String>) {
    let raw = tokens(query);
    let (mut ordinal, mut non_ord, mut i) = (None, Vec::with_capacity(raw.len()), 0);
    while i < raw.len() {
        let next = raw.get(i + 1).map(String::as_str);
        if ordinal.is_none()
            && let Some((ord, step)) = match (raw[i].as_str(), next) {
                ("first" | "1st" | "첫번째", _) => Some((Ordinal::Index(0), 1)),
                ("첫", Some("번째")) => Some((Ordinal::Index(0), 2)),
                ("첫", _) => Some((Ordinal::Index(0), 1)),
                ("second" | "2nd" | "두번째", _) => Some((Ordinal::Index(1), 1)),
                ("두", Some("번째")) => Some((Ordinal::Index(1), 2)),
                ("third" | "3rd" | "세번째", _) => Some((Ordinal::Index(2), 1)),
                ("세", Some("번째")) => Some((Ordinal::Index(2), 2)),
                ("last" | "마지막", _) => Some((Ordinal::Last, 1)),
                _ => None,
            }
        {
            ordinal = Some(ord);
            i += step;
            continue;
        }
        non_ord.push(raw[i].clone());
        i += 1;
    }
    let (mut hints, mut content) = (Vec::new(), Vec::new());
    let has_specific_widget_hint = non_ord
        .iter()
        .filter_map(|tok| role_hint(tok))
        .any(|h| h != RoleHint::Search);
    for tok in &non_ord {
        if let Some(h) = role_hint(tok) {
            if h == RoleHint::Search && has_specific_widget_hint {
                content.push(tok.clone());
            } else if !hints.contains(&h) {
                hints.push(h);
            }
        } else {
            content.push(tok.clone());
        }
    }
    (ordinal, non_ord, hints, content)
}

fn text_similarity(q_tokens: &[String], q_norm: &str, t_tokens: &[String], t_norm: &str) -> f32 {
    if q_tokens.is_empty() || t_tokens.is_empty() {
        return 0.0;
    }
    if q_norm == t_norm {
        return 0.92;
    }
    let q_compact: String = q_tokens.iter().map(String::as_str).collect();
    let t_compact: String = t_tokens.iter().map(String::as_str).collect();
    if q_compact == t_compact {
        return 0.90;
    }
    let (mut recall_sum, mut matched_t) = (0.0_f32, vec![0.0_f32; t_tokens.len()]);
    for qt in q_tokens {
        let mut best = 0.0_f32;
        for (idx, tt) in t_tokens.iter().enumerate() {
            let s = if qt == tt {
                1.0
            } else {
                let (ql, tl) = (qt.chars().count(), tt.chars().count());
                let min_len = ql.min(tl);
                if min_len >= 2 && (tt.contains(qt.as_str()) || qt.contains(tt.as_str())) {
                    0.55 + 0.30 * (min_len as f32 / ql.max(tl) as f32)
                } else {
                    0.0
                }
            };
            best = best.max(s);
            matched_t[idx] = matched_t[idx].max(s);
        }
        recall_sum += best;
    }
    let mut score = 0.65 * (recall_sum / q_tokens.len() as f32)
        + 0.25 * (matched_t.iter().sum::<f32>() / t_tokens.len() as f32);
    if q_compact.chars().count() >= 2 && t_compact.contains(&q_compact) {
        let ratio = q_compact.chars().count() as f32 / t_compact.chars().count() as f32;
        score = score.max(0.60 + 0.22 * ratio);
    }
    score.min(0.90)
}

fn reading_key(node: &UiNode) -> (i32, i32) {
    (node.bounds.y.div_euclid(8), node.bounds.x)
}

fn is_candidate(node: &UiNode) -> bool {
    node.enabled
        && node.bounds.area() > 0
        && (!matches!(node.role, UiRole::Window | UiRole::Group) || !node.name.trim().is_empty())
}

fn interactive_suggestions<'a>(
    scored: &[(&'a UiNode, f32, bool)],
    candidates: &[&'a UiNode],
) -> Vec<UiNode> {
    let mut out: Vec<UiNode> = scored
        .iter()
        .filter(|(n, s, _)| *s > 0.0 && n.role.is_interactive())
        .take(5)
        .map(|(n, _, _)| (*n).clone())
        .collect();
    if out.len() < 5 {
        let mut rest: Vec<&UiNode> = candidates
            .iter()
            .copied()
            .filter(|n| n.role.is_interactive() && !out.iter().any(|e| e.ref_id == n.ref_id))
            .collect();
        rest.sort_by_key(|n| (n.name.trim().is_empty(), reading_key(n)));
        out.extend(rest.into_iter().take(5 - out.len()).cloned());
    }
    out
}

pub fn resolve_ax_target(
    query: &str,
    tree: &UiTreeSnapshot,
    prefer_text_input: bool,
) -> TargetResolution {
    let candidates: Vec<&UiNode> = tree.nodes.iter().filter(|n| is_candidate(n)).collect();
    let (ordinal, non_ord, hints, content) = parse_query(query);
    if non_ord.is_empty() {
        return TargetResolution::NotFound {
            suggestions: interactive_suggestions(&[], &candidates),
        };
    }
    let (full_query, content_query) = (non_ord.join(" "), content.join(" "));
    let mut scored: Vec<(&UiNode, f32, bool)> = candidates
        .iter()
        .map(|&node| {
            let name_toks = tokens(&node.name);
            let name_norm = name_toks.join(" ");
            let matched_hints = hints.iter().filter(|&&h| role_matches(node.role, h)).count();
            if !name_norm.is_empty() && name_norm == full_query {
                let (score, exact) = if prefer_text_input && !node.role.is_text_input() {
                    (0.85, false)
                } else {
                    (1.0, true)
                };
                return (node, score, exact);
            }
            let s_val = if name_norm.is_empty() && !node.secure {
                node.value.as_deref().map_or(0.0, |v| {
                    let vt = tokens(v);
                    let vn = vt.join(" ");
                    0.85 * text_similarity(&non_ord, &full_query, &vt, &vn)
                        .max(text_similarity(&content, &content_query, &vt, &vn))
                })
            } else {
                0.0
            };
            let text_score = text_similarity(&non_ord, &full_query, &name_toks, &name_norm)
                .max(text_similarity(&content, &content_query, &name_toks, &name_norm))
                .max(s_val);
            let mut score = if content.is_empty() && !hints.is_empty() {
                if matched_hints > 0 {
                    let extra = 0.05 * (matched_hints - 1).min(2) as f32;
                    if text_score > 0.0 {
                        (0.60 + 0.35 * text_score + extra).min(0.98)
                    } else {
                        (0.55 + extra).min(0.70)
                    }
                } else {
                    (text_score - 0.08).max(0.0)
                }
            } else if text_score == 0.0 {
                0.0
            } else {
                let role_adj = if matched_hints > 0 {
                    0.12 + 0.02 * (matched_hints - 1).min(2) as f32
                } else if !hints.is_empty() {
                    -0.18
                } else {
                    0.0
                };
                let inter_adj = if node.role.is_interactive() { 0.0 } else { -0.06 };
                text_score + role_adj + inter_adj
            };
            if score > 0.0 && prefer_text_input {
                score += if node.role.is_text_input() { 0.08 } else { -0.12 };
            }
            (node, score.clamp(0.0, 0.98), false)
        })
        .collect();
    scored.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| b.0.role.is_interactive().cmp(&a.0.role.is_interactive()))
            .then_with(|| reading_key(a.0).cmp(&reading_key(b.0)))
    });
    let Some(&(top_node, top_score, top_exact)) = scored.first() else {
        return TargetResolution::NotFound {
            suggestions: Vec::new(),
        };
    };
    if top_score < 0.50 {
        return TargetResolution::NotFound {
            suggestions: interactive_suggestions(&scored, &candidates),
        };
    }
    if let Some(ord) = ordinal {
        let mut pool: Vec<(&UiNode, f32)> = scored
            .iter()
            .filter(|(_, s, _)| *s >= 0.50 && top_score - *s <= 0.15)
            .map(|(n, s, _)| (*n, *s))
            .collect();
        pool.sort_by_key(|(n, _)| reading_key(n));
        let picked = match ord {
            Ordinal::Index(idx) => pool.get(idx).copied(),
            Ordinal::Last => pool.last().copied(),
        };
        return match picked {
            Some((node, score)) => TargetResolution::Matched {
                node: node.clone(),
                score,
            },
            None => TargetResolution::NotFound {
                suggestions: pool.into_iter().take(5).map(|(n, _)| n.clone()).collect(),
            },
        };
    }
    let exact_count = scored.iter().filter(|(_, _, ex)| *ex).count();
    let interactive_exact = scored
        .iter()
        .filter(|(n, _, ex)| *ex && n.role.is_interactive())
        .count();
    let unique_exact =
        top_exact && (exact_count == 1 || (top_node.role.is_interactive() && interactive_exact == 1));
    if !unique_exact
        && let Some(&(_, second_score, _)) = scored.get(1)
        && top_score >= 0.55
        && second_score >= 0.55
        && (top_score - second_score) <= 0.05
    {
        let candidates: Vec<UiNode> = scored
            .iter()
            .filter(|(_, s, _)| *s >= 0.50 && top_score - *s <= 0.10)
            .take(5)
            .map(|(n, _, _)| (*n).clone())
            .collect();
        return TargetResolution::Ambiguous { candidates };
    }
    TargetResolution::Matched {
        node: top_node.clone(),
        score: top_score,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sf_protocol::{DisplayInfo, Rect};

    fn node(id: &str, role: UiRole, name: &str, x: i32, y: i32) -> UiNode {
        UiNode {
            ref_id: id.into(),
            role,
            name: name.into(),
            value: None,
            bounds: Rect::new(x, y, 80, 24),
            enabled: true,
            focused: false,
            secure: false,
            actions: vec![],
            children_count: 0,
        }
    }

    fn snap(nodes: Vec<UiNode>) -> UiTreeSnapshot {
        UiTreeSnapshot {
            epoch: 1,
            seq: 1,
            timestamp_ms: 0,
            app_name: "App".into(),
            app_pid: 1,
            window_title: "Main".into(),
            display: DisplayInfo::default(),
            nodes,
            hash: String::new(),
        }
    }

    #[test]
    fn exact_match_beats_substring_and_handles_ko_en() {
        let tree = snap(vec![
            node("@e1", UiRole::Button, "Save As", 10, 10),
            node("@e2", UiRole::Button, "Save", 100, 10),
            node("@e3", UiRole::Button, "확인 후 닫기", 10, 50),
            node("@e4", UiRole::Button, "확인", 100, 50),
        ]);
        let TargetResolution::Matched { node: m, score } = resolve_ax_target("save", &tree, false)
        else {
            panic!()
        };
        assert_eq!(m.ref_id, "@e2");
        assert_eq!(score, 1.0);

        let TargetResolution::Matched {
            node: ko,
            score: ko_score,
        } = resolve_ax_target("확인", &tree, false)
        else {
            panic!()
        };
        assert_eq!(ko.ref_id, "@e4");
        assert_eq!(ko_score, 1.0);
    }

    #[test]
    fn fuzzy_and_role_word_boosts_work_in_ko_and_en() {
        let tree = snap(vec![
            node("@e1", UiRole::Button, "검색", 10, 10),
            node("@e2", UiRole::SearchField, "검색어", 100, 10),
            node("@e3", UiRole::Button, "저장하기", 10, 50),
            node("@e4", UiRole::CheckBox, "자동 로그인", 10, 90),
            node("@e5", UiRole::Tab, "환경 설정", 10, 130),
            node("@e6", UiRole::MenuItem, "파일", 10, 170),
            node("@e7", UiRole::Link, "문서", 10, 210),
        ]);
        let cases = [
            ("검색 버튼", false, "@e1"),
            ("검색 입력", false, "@e2"),
            ("저장", false, "@e3"),
            ("자동 로그인 체크", false, "@e4"),
            ("환경설정 탭", false, "@e5"),
            ("파일 메뉴", false, "@e6"),
            ("문서 링크", false, "@e7"),
        ];
        for (query, prefer_input, expected) in cases {
            let TargetResolution::Matched { node: m, .. } =
                resolve_ax_target(query, &tree, prefer_input)
            else {
                panic!("expected match for {query}");
            };
            assert_eq!(m.ref_id, expected, "query={query}");
        }
    }

    #[test]
    fn ordinal_selection_uses_reading_order_in_en_and_ko() {
        let tree = snap(vec![
            node("@e_row1_right", UiRole::Button, "삭제", 200, 14),
            node("@e_row2", UiRole::Button, "삭제", 20, 60),
            node("@e_row1_left", UiRole::Button, "삭제", 20, 12),
            node("@e_row3", UiRole::Button, "삭제", 20, 120),
        ]);
        for (query, expected) in [
            ("first 삭제", "@e_row1_left"),
            ("1st 삭제", "@e_row1_left"),
            ("첫번째 삭제", "@e_row1_left"),
            ("첫 삭제", "@e_row1_left"),
            ("second 삭제", "@e_row1_right"),
            ("2nd 삭제", "@e_row1_right"),
            ("두번째 삭제", "@e_row1_right"),
            ("third 삭제", "@e_row2"),
            ("3rd 삭제", "@e_row2"),
            ("세번째 삭제", "@e_row2"),
            ("last 삭제", "@e_row3"),
            ("마지막 삭제", "@e_row3"),
            ("second button", "@e_row1_right"),
            ("마지막 버튼", "@e_row3"),
        ] {
            let TargetResolution::Matched { node: m, .. } = resolve_ax_target(query, &tree, false)
            else {
                panic!("expected match for {query}");
            };
            assert_eq!(m.ref_id, expected, "query={query}");
        }
    }

    #[test]
    fn ambiguity_guard_catches_ties_and_prefer_text_input_breaks_role_ties() {
        let tree = snap(vec![
            node("@e1", UiRole::Button, "Delete", 10, 10),
            node("@e2", UiRole::Button, "Delete", 10, 50),
            node("@e3", UiRole::Button, "Save Copy", 10, 90),
            node("@e4", UiRole::Button, "Save Draft", 10, 130),
            node("@e5", UiRole::Button, "Email", 10, 170),
            node("@e6", UiRole::TextField, "Email", 100, 170),
        ]);
        let TargetResolution::Ambiguous { candidates } = resolve_ax_target("Delete", &tree, false)
        else {
            panic!()
        };
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].ref_id, "@e1");
        assert_eq!(candidates[1].ref_id, "@e2");

        assert!(matches!(
            resolve_ax_target("Save", &tree, false),
            TargetResolution::Ambiguous { candidates } if candidates.len() == 2
        ));

        let TargetResolution::Matched { node: m, score } =
            resolve_ax_target("Email", &tree, true)
        else {
            panic!()
        };
        assert_eq!(m.ref_id, "@e6");
        assert_eq!(score, 1.0);
    }

    #[test]
    fn disabled_zero_area_and_unnamed_containers_are_excluded() {
        let mut disabled = node("@e1", UiRole::Button, "Submit", 10, 10);
        disabled.enabled = false;
        let mut zero = node("@e2", UiRole::Button, "Submit", 10, 40);
        zero.bounds = Rect::new(10, 40, 0, 20);
        let unnamed_win = node("@e3", UiRole::Window, "", 0, 0);
        let unnamed_grp = node("@e4", UiRole::Group, "  ", 0, 0);
        let named_grp = node("@e5", UiRole::Group, "Sidebar", 0, 0);
        let fallback_btn = node("@e6", UiRole::Button, "Cancel", 10, 80);
        let tree = snap(vec![
            disabled,
            zero,
            unnamed_win,
            unnamed_grp,
            named_grp,
            fallback_btn,
        ]);
        let TargetResolution::NotFound { suggestions } = resolve_ax_target("Submit", &tree, false)
        else {
            panic!()
        };
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].ref_id, "@e6");

        let TargetResolution::Matched { node: grp, score } =
            resolve_ax_target("Sidebar", &tree, false)
        else {
            panic!()
        };
        assert_eq!(grp.ref_id, "@e5");
        assert_eq!(score, 1.0);
    }

    #[test]
    fn search_button_and_search_field_disambiguate() {
        let dual = snap(vec![
            node("@e1", UiRole::SearchField, "Search", 120, 110),
            node("@e2", UiRole::Button, "Search", 640, 110),
        ]);
        assert!(matches!(
            resolve_ax_target("Search button", &dual, false),
            TargetResolution::Matched { node, .. } if node.ref_id == "@e2"
        ));
        assert!(matches!(
            resolve_ax_target("Search field", &dual, false),
            TargetResolution::Matched { node, .. } if node.ref_id == "@e1"
        ));
    }
}
