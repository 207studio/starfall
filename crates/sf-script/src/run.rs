use crate::locate::{LocateError, Locator, at_path, child_path, resolve_in};
use crate::program::{FillSlot, Step, Toward, history_line, log_line, parse_program};
use crate::text::{chars, cut, norm, q};
use crate::view::{find_in, outline_in};
use crate::{Node, Tree};
use std::collections::HashSet;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepError {
    Failed(String),
    NeedsPerson(String),
    Cancelled,
}

impl fmt::Display for StepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Failed(why) | Self::NeedsPerson(why) => f.write_str(why),
            Self::Cancelled => f.write_str("the run was cancelled"),
        }
    }
}

impl std::error::Error for StepError {}

pub trait Provider {
    type Handle;
    fn tree(&mut self) -> Node<Self::Handle>;
    fn check(&mut self, kind: &str) -> Result<(), StepError>;
    fn begin_step(&mut self, _index: usize, _total: usize, _step: &Step) {}
    fn check_choice(&mut self, _name: &str) -> Result<(), StepError> {
        Ok(())
    }
    fn press(&mut self, node: &Node<Self::Handle>) -> Result<(), StepError>;
    fn set(&mut self, node: &Node<Self::Handle>, text: &str) -> Result<(), StepError>;
    fn type_text(&mut self, text: &str) -> Result<(), StepError>;
    fn key(&mut self, name: &str, command: bool) -> Result<(), StepError>;
    fn fill(
        &mut self,
        _node: &Node<Self::Handle>,
        _what: FillSlot,
        _place: &str,
    ) -> Result<(), StepError> {
        Err(StepError::Failed(
            "no saved sign-in can be filled here".into(),
        ))
    }
    fn passkey(&mut self, _place: &str) -> Result<(), StepError> {
        Err(StepError::Failed("no passkey can be used here".into()))
    }
    fn scroll(&mut self, node: Option<&Node<Self::Handle>>, lines: i64) -> Result<(), StepError>;
    fn swipe(
        &mut self,
        _node: Option<&Node<Self::Handle>>,
        _toward: Toward,
    ) -> Result<(), StepError> {
        Err(StepError::Failed("this surface cannot swipe".into()))
    }
    fn wait(&mut self, ms: u64) -> bool;
    fn now_ms(&mut self) -> u64;
}

#[derive(Clone, Debug)]
pub struct Limits {
    pub steps: usize,
    pub wait_ms: u64,
    pub scroll: i64,
    pub find_ms: u64,
    pub option_ms: u64,
    pub settle_ms: u64,
    pub look_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            steps: 40,
            wait_ms: 5000,
            scroll: 50,
            find_ms: 720,
            option_ms: 800,
            settle_ms: 120,
            look_ms: 10,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub text: String,
    pub values: Vec<String>,
    pub done: usize,
    pub total: usize,
    pub log: Vec<String>,
    pub history: Vec<String>,
    pub needs_person: bool,
}

const FILL: [&str; 8] = [
    "field", "popup", "check", "switch", "radio", "slider", "list", "table",
];

fn layers<H>(t: &Tree<H>) -> Vec<usize> {
    t.walk(0)
        .filter(|&n| matches!(t.role(n), "dialog" | "alert"))
        .collect()
}

fn key_of<H>(t: &Tree<H>, n: usize) -> String {
    format!("{} {}", t.role(n), t.name(n))
}

fn alert_like<H>(t: &Tree<H>, n: usize) -> bool {
    t.role(n) == "alert" || !t.walk(n).skip(1).any(|k| FILL.contains(&t.role(k)))
}

fn says<H>(t: &Tree<H>, n: usize) -> String {
    let value = t.value(n);
    match (t.state(n).checked, value) {
        (Some(on), None | Some("")) => (if on { "on" } else { "off" }).to_string(),
        (_, Some(v)) => v.to_string(),
        (_, None) => t.name(n).to_string(),
    }
}

fn fold(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mapped: String = text
        .nfc()
        .collect::<String>()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            '’' | '‘' | '‚' | '′' => "'".into(),
            '“' | '”' | '„' | '″' => "\"".into(),
            '—' => "--".into(),
            '–' | '−' => "-".into(),
            '…' => "...".into(),
            c => c.to_string(),
        })
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn type_back<H>(before: &Tree<H>, after: &Node<H>, step: &Step) -> Option<bool> {
    let Step::Type { text, .. } = step else {
        return None;
    };
    if text.contains(['\t', '\n']) || !text.chars().any(|c| !c.is_whitespace()) {
        return None;
    }
    let held = before.walk(0).find(|&i| {
        before.state(i).focused
            && !before.state(i).secure
            && before.role(i) == "field"
            && before.value(i).is_some()
    })?;
    let now = at_path(after, &child_path(before, held))?;
    if now.role != before.role(held) || now.name != before.name(held) || now.state.secure {
        return None;
    }
    let was = before.value(held)?;
    let has = now.value.as_deref()?;
    if chars(was) >= 2000 || chars(has) >= 2000 {
        return None;
    }
    let (was, has, typed) = (fold(was), fold(has), fold(text));
    if has == was && !was.contains(&typed) {
        return Some(false);
    }
    (!has.contains(&typed)).then_some(true)
}

fn article(role: &str) -> &'static str {
    if role.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    }
}

fn state_wanted(role: &str, text: &str) -> Result<bool, String> {
    match (role, norm(text).as_str()) {
        ("radio", "off") => Err("a radio is turned off by choosing another".into()),
        (_, "on") => Ok(true),
        (_, "off") => Ok(false),
        ("radio", _) => Err("a radio takes \"on\"".into()),
        (_, _) => Err(format!("a {role} takes \"on\" or \"off\"")),
    }
}

fn taken_back<H>(
    before: &Tree<H>,
    after: &Node<H>,
    step: &Step,
    chosen: Option<&str>,
) -> Result<(), String> {
    let t = Tree::new(after);
    let Some(loc) = step.loc() else {
        return Ok(());
    };
    let Ok((i, _)) = resolve_in(&t, loc) else {
        return Ok(());
    };
    match step {
        Step::Set { text, .. } => {
            let Ok((old, _)) = resolve_in(before, loc) else {
                return Ok(());
            };
            if matches!(before.role(old), "check" | "switch" | "radio") {
                let want = state_wanted(before.role(old), text)?;
                if before.state(old).checked != Some(want)
                    && let Some(has) = t.state(i).checked
                    && has != want
                {
                    return Err(format!(
                        "it still says {} after the press",
                        if want { "off" } else { "on" }
                    ));
                }
            } else if let Some(has) = t.value(i)
                && norm(has) != norm(text)
            {
                return Err(format!(
                    "the field holds {} characters after the set, not the {} that were set",
                    chars(has),
                    chars(text)
                ));
            }
        }
        Step::Choose { .. } => {
            let was = resolve_in(before, loc)
                .ok()
                .and_then(|(i, _)| before.value(i));
            if let (Some(was), Some(has), Some(chosen)) = (was, t.value(i), chosen)
                && !norm(was).is_empty()
                && norm(was) == norm(has)
                && norm(was) != norm(chosen)
            {
                return Err("the choice did not take: it shows what it showed before".into());
            }
        }
        _ => {}
    }
    Ok(())
}

fn step_log(step: &Step, entered: bool, inexact: bool) -> String {
    let mut line = log_line(step);
    if entered {
        line.push_str(", a sheet entered");
    }
    if inexact {
        line.push_str(", inexact");
    }
    line
}

fn same<H>(a: &Node<H>, b: &Node<H>) -> bool {
    a.role == b.role
        && a.name == b.name
        && a.value == b.value
        && a.state == b.state
        && a.kids.len() == b.kids.len()
        && a.kids.iter().zip(&b.kids).all(|(x, y)| same(x, y))
}

fn look<P: Provider>(
    provider: &mut P,
    first: Node<P::Handle>,
    budget_ms: u64,
    limits: &Limits,
    mut done: impl FnMut(&Node<P::Handle>) -> bool,
) -> Node<P::Handle> {
    let start = provider.now_ms();
    let mut now = first;
    for _ in 0..budget_ms.div_ceil(limits.look_ms.max(1)) {
        if done(&now) || provider.now_ms().saturating_sub(start) >= budget_ms {
            break;
        }
        if !provider.wait(limits.look_ms) {
            break;
        }
        now = provider.tree();
    }
    now
}

fn settled<H>(
    before: &Node<H>,
    now: &Node<H>,
    step: &Step,
    chosen: Option<&str>,
    known: &HashSet<String>,
) -> bool {
    let t = Tree::new(now);
    if layers(&t)
        .into_iter()
        .any(|n| !known.contains(&key_of(&t, n)))
    {
        return true;
    }
    let was = Tree::new(before);
    match step {
        Step::Set { .. } | Step::Choose { .. } => {
            taken_back(&was, now, step, chosen).is_ok() && !same(before, now)
        }
        Step::Type { .. } => type_back(&was, now, step) != Some(false) && !same(before, now),
        Step::Enter { .. } => true,
        _ => !same(before, now),
    }
}

fn located<H>(root: &Node<H>, loc: &Locator) -> Result<(Vec<usize>, Option<String>), LocateError> {
    let t = Tree::new(root);
    resolve_in(&t, loc).map(|(i, took)| (child_path(&t, i), took))
}

fn list_key<H>(t: &Tree<H>, n: usize) -> (Vec<usize>, String, String) {
    (child_path(t, n), t.role(n).into(), t.name(n).into())
}
fn is_list(role: &str) -> bool {
    matches!(role, "list" | "menu")
}

fn offered<H>(
    root: &Node<H>,
    loc: &Locator,
    option: &str,
    before: &HashSet<(Vec<usize>, String, String)>,
) -> Result<(Vec<usize>, Option<String>), String> {
    let t = Tree::new(root);
    let mut tops = Vec::new();
    if let Ok((n, _)) = resolve_in(&t, loc) {
        tops.push(n);
    }
    for n in t.walk(0) {
        if is_list(t.role(n))
            && (t.state(n).popup || !before.contains(&list_key(&t, n)))
            && !tops.contains(&n)
        {
            tops.push(n);
        }
    }
    let want = Locator {
        role: None,
        name: Some(option.into()),
        within: None,
        nth: None,
        default: false,
        text: q(option),
    };
    for &top in &tops {
        let mut path = child_path(&t, top);
        let scope = at_path(root, &path).expect("offer scope is in the tree");
        if let Ok((relative, took)) = located(scope, &want) {
            path.extend(relative);
            return Ok((path, took));
        }
    }
    let mut names = Vec::new();
    for top in tops {
        for n in t.walk(top).skip(1) {
            let name = t.name(n);
            if !name.is_empty()
                && t.role(n) != "button"
                && !is_list(t.role(n))
                && !names.contains(&name)
            {
                names.push(name);
            }
        }
    }
    if names.is_empty() {
        Err("no list opened".into())
    } else {
        Err(format!(
            "no {} in what it offers: {}{}",
            q(option),
            names
                .iter()
                .take(8)
                .map(|n| q(n))
                .collect::<Vec<_>>()
                .join(", "),
            if names.len() > 8 { ", …" } else { "" }
        ))
    }
}

fn choose<P: Provider>(
    provider: &mut P,
    root: &Node<P::Handle>,
    path: &[usize],
    loc: &Locator,
    option: &str,
    limits: &Limits,
    taken: &mut Option<String>,
) -> Result<String, StepError> {
    provider.check_choice(option)?;
    let popup = at_path(root, path).expect("resolved popup");
    let t = Tree::new(root);
    let before = t
        .walk(0)
        .filter(|&n| is_list(t.role(n)))
        .map(|n| list_key(&t, n))
        .collect();
    let open = popup.state.expanded || t.walk(0).any(|n| is_list(t.role(n)) && t.state(n).popup);
    let mut found = if open {
        offered(root, loc, option, &before)
    } else {
        Err("no list opened".into())
    };
    let mut now = None;
    if found.is_err() {
        let buttons: Vec<_> = popup.kids.iter().filter(|n| n.role == "button").collect();
        let opener = if buttons.len() == 1 {
            buttons[0]
        } else {
            popup
        };
        provider.press(opener)?;
        let first = provider.tree();
        let tree = look(provider, first, limits.option_ms, limits, |t| {
            offered(t, loc, option, &before).is_ok()
        });
        found = offered(&tree, loc, option, &before);
        now = Some(tree);
    }
    let (path, took) = found.map_err(StepError::Failed)?;
    let opt = at_path(now.as_ref().unwrap_or(root), &path).expect("resolved offered option");
    *taken = took;
    provider.press(opt)?;
    Ok(opt.name.clone())
}

pub fn run<P: Provider>(program: &str, provider: &mut P, limits: &Limits) -> Outcome {
    let steps = parse_program(program);
    let total = steps.len();
    let first = provider.tree();
    let (mut known, before): (HashSet<String>, HashSet<String>) = {
        let t = Tree::new(&first);
        let l = layers(&t);
        (
            l.iter().map(|&n| key_of(&t, n)).collect(),
            l.iter().map(|&n| t.name(n).to_string()).collect(),
        )
    };
    if total > limits.steps {
        return Outcome {
            ok: false,
            text: format!("a program is {} steps at most", limits.steps),
            values: Vec::new(),
            done: 0,
            total,
            log: Vec::new(),
            history: Vec::new(),
            needs_person: false,
        };
    }
    let (mut done, mut stopped): (usize, Option<String>) = (0, None);
    let (mut reads, mut values, mut log, mut history) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut entered: Vec<usize> = Vec::new();
    let mut needs_person = false;
    let mut took_lines = Vec::new();
    let mut latest = Some(first);
    for (at, step) in steps.iter().enumerate() {
        provider.begin_step(at, steps.len(), step);
        let failed = |why: &str| format!("stopped at {}: {} — {why}", done + 1, history_line(step));
        if let Step::Bad { src } = step {
            let form = if src.trim_start().starts_with("type") {
                r#"type needs its text in double quotes: type "…""#
            } else {
                r#"use a step such as press button "name", type "text", or read <thing>"#
            };
            stopped = Some(format!(
                "stopped at {}: {src} — not a step; {form}",
                done + 1
            ));
            break;
        }
        if let Err(why) = provider.check(step.kind()) {
            needs_person = matches!(why, StepError::NeedsPerson(_));
            stopped = Some(failed(&why.to_string()));
            break;
        }
        let mut root = latest.take().unwrap_or_else(|| provider.tree());
        let mut path: Option<Vec<usize>> = None;
        let mut inexact = false;
        if let Some(loc) = step.loc() {
            if let Step::Until { gone, .. } = step {
                root = look(provider, root, limits.wait_ms, limits, |t| {
                    let got = located(t, loc);
                    if *gone {
                        matches!(got, Err(LocateError::Missing { .. }))
                    } else {
                        got.is_ok()
                    }
                });
            } else if !matches!(step, Step::Expect { .. }) {
                root = look(provider, root, limits.find_ms, limits, |t| {
                    located(t, loc).is_ok()
                });
            }
            let got = located(&root, loc);
            if let Step::Until { gone, .. } = step {
                let why = match (*gone, &got) {
                    (true, Err(LocateError::Missing { .. })) | (false, Ok(_)) => None,
                    (true, Err(why @ LocateError::OutOfRange { .. })) | (false, Err(why)) => {
                        Some(why.to_string())
                    }
                    (true, _) => Some("still there after 5 s".to_string()),
                };
                if let Some(why) = why {
                    stopped = Some(failed(&why));
                    break;
                }
                if let Ok((_, Some(took))) = &got {
                    took_lines.push(format!("took: {} {took}", at + 1));
                    inexact = true;
                }
                if !*gone {
                    let t = Tree::new(&root);
                    let fresh: Vec<_> = layers(&t)
                        .into_iter()
                        .filter(|&n| !known.contains(&key_of(&t, n)))
                        .collect();
                    if fresh.len() == 1
                        && !alert_like(&t, fresh[0])
                        && loc.role.as_deref() == Some("dialog")
                        && loc.name.as_deref().is_some_and(|name| {
                            !norm(name).is_empty() && norm(name) == norm(t.name(fresh[0]))
                        })
                        && got
                            .as_ref()
                            .is_ok_and(|(p, _)| index_of(&t, p) == Some(fresh[0]))
                    {
                        known.insert(key_of(&t, fresh[0]));
                        entered.push(at);
                    }
                }
                done += 1;
                log.push(step_log(step, entered.contains(&at), inexact));
                history.push(history_line(step));
                latest = Some(root);
                continue;
            }
            match got {
                Err(why) => {
                    stopped = Some(failed(&why.to_string()));
                    break;
                }
                Ok((p, took)) => {
                    path = Some(p);
                    if let Some(took) = took {
                        took_lines.push(format!("took: {} {took}", at + 1));
                        inexact = true;
                    }
                }
            }
        }
        let node = path.as_ref().and_then(|p| at_path(&root, p));
        let tree = Tree::new(&root);
        let idx = path.as_ref().and_then(|p| index_of(&tree, p));
        for n in layers(&tree) {
            known.insert(key_of(&tree, n));
        }
        if matches!(
            step,
            Step::Press { .. } | Step::Set { .. } | Step::Choose { .. } | Step::Fill { .. }
        ) && let (Some(_), Some(i)) = (node, idx)
        {
            if i == 0 {
                stopped = Some(failed(
                    "the window itself is not pressed, set or chosen from: name a thing in it",
                ));
                break;
            }
            if tree.state(i).disabled {
                stopped = Some(failed("it is disabled"));
                break;
            }
        }
        let secure = node.is_some_and(|n| n.state.secure);
        if let Step::Fill { what, .. } = step
            && *what != FillSlot::Code
            && (*what == FillSlot::Password) != secure
        {
            stopped = Some(failed(if secure {
                "a password field takes only the saved password"
            } else {
                "a saved password goes only into a password field"
            }));
            break;
        }
        let mut chosen_name: Option<String> = None;
        let why: Result<(), StepError> = match step {
            Step::Press { passkey, .. } => {
                let n = node.expect("a press has its thing");
                passkey
                    .as_deref()
                    .map_or(Ok(()), |place| provider.passkey(place))
                    .and_then(|()| provider.press(n))
            }
            Step::Set { text, .. } => {
                let n = node.expect("a set has its thing");
                match n.role.as_str() {
                    "check" | "switch" | "radio" => state_wanted(&n.role, text)
                        .map_err(StepError::Failed)
                        .and_then(|want| {
                            let has = n.state.checked.ok_or_else(|| {
                                StepError::Failed("it does not say on or off".into())
                            })?;
                            if has == want {
                                Ok(())
                            } else {
                                provider.press(n)
                            }
                        }),
                    "field" | "popup" => provider.set(n, text),
                    role => Err(StepError::Failed(format!(
                        "{} {role} takes no text",
                        article(role)
                    ))),
                }
            }
            Step::Type { text, .. } => provider.type_text(text),
            Step::Fill { what, place, .. } => {
                let n = node.expect("a fill has its thing");
                if n.role == "field" {
                    provider.fill(n, *what, place)
                } else {
                    Err(StepError::Failed(format!(
                        "{} {} takes no sign-in",
                        article(&n.role),
                        n.role
                    )))
                }
            }
            Step::Key { name, command, .. } => provider.key(name, *command),
            Step::Scroll { lines, .. } => {
                if lines.unsigned_abs() > limits.scroll.unsigned_abs() {
                    Err(StepError::Failed(format!(
                        "a scroll is {} lines at most",
                        limits.scroll
                    )))
                } else {
                    provider.scroll(node, *lines)
                }
            }
            Step::Swipe { toward, .. } => provider.swipe(node, *toward),
            Step::Wait { ms, .. } => {
                if *ms > limits.wait_ms {
                    Err(StepError::Failed(format!(
                        "a wait is {} ms at most",
                        limits.wait_ms
                    )))
                } else if provider.wait(*ms) {
                    Ok(())
                } else {
                    Err(StepError::Cancelled)
                }
            }
            Step::Choose { option, loc, .. } => {
                let mut took = None;
                let result = choose(
                    provider,
                    &root,
                    path.as_deref().expect("a choice has its popup"),
                    loc,
                    option,
                    limits,
                    &mut took,
                )
                .map(|name| chosen_name = Some(name));
                if let Some(took) = took {
                    took_lines.push(format!("took: {} {took}", at + 1));
                    inexact = true;
                }
                result
            }
            Step::Read { loc, .. } => {
                let i = idx.expect("a read has its thing");
                if tree.value(i).is_none()
                    && tree.state(i).checked.is_none()
                    && loc
                        .name
                        .as_ref()
                        .is_some_and(|name| norm(name) == norm(tree.name(i)))
                {
                    Err(StepError::Failed(
                        "it has no value to read: the window gives only its name".into(),
                    ))
                } else {
                    let said = says(&tree, i);
                    reads.push(format!("{} = {}", loc.text, q(&cut(&said, 2000))));
                    values.push(said);
                    Ok(())
                }
            }
            Step::Expect { want, .. } => {
                let has = says(&tree, idx.expect("an expectation has its thing"));
                match want {
                    Some(want) if norm(&has) != norm(want) => Err(StepError::Failed(format!(
                        "it is {}, not {}",
                        q(&cut(&has, 80)),
                        q(want)
                    ))),
                    _ => Ok(()),
                }
            }
            Step::Find { words, .. } => {
                reads.push(find_in(&tree, words, 8));
                Ok(())
            }
            Step::Outline { loc, .. } => {
                reads.push(outline_in(&tree, 600, loc.as_ref()));
                Ok(())
            }
            Step::Enter { .. } | Step::Until { .. } | Step::Bad { .. } => Ok(()),
        };
        if let Err(why) = why {
            needs_person = matches!(why, StepError::NeedsPerson(_));
            stopped = Some(failed(&why.to_string()));
            break;
        }
        let now = if matches!(
            step,
            Step::Press { .. }
                | Step::Set { .. }
                | Step::Choose { .. }
                | Step::Fill { .. }
                | Step::Type { .. }
                | Step::Key { .. }
                | Step::Enter { .. }
        ) {
            let first = provider.tree();
            Some(look(provider, first, limits.settle_ms, limits, |now| {
                settled(&root, now, step, chosen_name.as_deref(), &known)
            }))
        } else {
            None
        };
        let fresh = now
            .as_ref()
            .map(|now| {
                let t = Tree::new(now);
                layers(&t)
                    .into_iter()
                    .filter(|&n| !known.contains(&key_of(&t, n)))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if fresh.is_empty()
            && let Some(now) = &now
            && let Err(why) = taken_back(&tree, now, step, chosen_name.as_deref())
        {
            stopped = Some(failed(&why));
            break;
        }
        let back = if fresh.is_empty() {
            now.as_ref().and_then(|now| type_back(&tree, now, step))
        } else {
            None
        };
        if back == Some(false) {
            stopped = Some(failed(
                "nothing arrived: the field in focus holds what it held",
            ));
            break;
        }
        done += 1;
        log.push(step_log(step, false, inexact));
        history.push(history_line(step));
        if back == Some(true) {
            stopped = Some(format!(
                "stopped after {done}: the field in focus does not hold what was typed{}",
                if steps.get(at + 1).is_some() {
                    " — the rest was not carried out"
                } else {
                    ""
                }
            ));
            break;
        }
        if let Some(now) = now {
            if !fresh.is_empty() {
                let t = Tree::new(&now);
                for n in fresh {
                    known.insert(key_of(&t, n));
                }
                entered.push(at + 1);
            }
            latest = Some(now);
        } else if matches!(
            step,
            Step::Read { .. } | Step::Expect { .. } | Step::Find { .. } | Step::Outline { .. }
        ) {
            latest = Some(root);
        }
    }
    let mut out = vec![format!("{done}/{total} ok")];
    if let Some(s) = &stopped {
        out.push(s.clone());
    }
    out.extend(took_lines);
    out.extend(reads);
    let after = latest.take().unwrap_or_else(|| provider.tree());
    let t = Tree::new(&after);
    for n in t.walk(0) {
        if matches!(t.role(n), "dialog" | "alert") && !before.contains(t.name(n)) {
            let scope = Locator {
                role: Some(t.role(n).to_string()),
                name: Some(t.name(n).to_string()),
                within: None,
                nth: None,
                default: false,
                text: t.role(n).to_string(),
            };
            out.push(format!(
                "new: {}",
                flatten(&outline_in(&t, 400, Some(&scope)))
            ));
        }
    }
    Outcome {
        ok: stopped.is_none(),
        text: out.join("\n"),
        values,
        done,
        total,
        log,
        history,
        needs_person,
    }
}

fn index_of<H>(t: &Tree<H>, path: &[usize]) -> Option<usize> {
    path.iter()
        .try_fold(0usize, |i, &k| t.kids(i).get(k).copied())
}

fn flatten(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' {
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
            out.push_str("; ");
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Clocked {
        clock: u64,
        reads: usize,
        waits: Vec<u64>,
        arrives_at: u64,
        presses: usize,
        swipes: Vec<(Option<String>, Toward)>,
        cancelled: bool,
        refusal: Option<StepError>,
        shows: fn(&Clocked) -> Node,
    }

    impl Clocked {
        fn new(arrives_at: u64, shows: fn(&Clocked) -> Node) -> Self {
            Self {
                clock: 0,
                reads: 0,
                waits: Vec::new(),
                arrives_at,
                presses: 0,
                swipes: Vec::new(),
                cancelled: false,
                refusal: None,
                shows,
            }
        }
    }

    impl Provider for Clocked {
        type Handle = ();
        fn tree(&mut self) -> Node {
            self.reads += 1;
            (self.shows)(self)
        }
        fn check(&mut self, _kind: &str) -> Result<(), StepError> {
            Ok(())
        }
        fn press(&mut self, _node: &Node) -> Result<(), StepError> {
            self.presses += 1;
            self.refusal.clone().map_or(Ok(()), Err)
        }
        fn set(&mut self, _node: &Node, _text: &str) -> Result<(), StepError> {
            Ok(())
        }
        fn type_text(&mut self, _text: &str) -> Result<(), StepError> {
            Ok(())
        }
        fn key(&mut self, _name: &str, _command: bool) -> Result<(), StepError> {
            Ok(())
        }
        fn scroll(&mut self, _node: Option<&Node>, _lines: i64) -> Result<(), StepError> {
            Ok(())
        }
        fn swipe(&mut self, node: Option<&Node>, toward: Toward) -> Result<(), StepError> {
            self.swipes.push((node.map(|n| n.name.clone()), toward));
            Ok(())
        }
        fn wait(&mut self, ms: u64) -> bool {
            self.clock += ms;
            self.waits.push(ms);
            !self.cancelled
        }
        fn now_ms(&mut self) -> u64 {
            self.clock
        }
    }

    fn display(fake: &Clocked) -> Node {
        let arrived = fake.clock >= fake.arrives_at;
        let mut window = Node::new("window", "calc");
        let mut out = Node::new("field", "out");
        out.value = Some(if arrived { "5" } else { "0" }.into());
        window.kids = vec![Node::new("button", "go"), out];
        window
    }

    fn sheet(fake: &Clocked) -> Node {
        let arrived = fake.clock >= fake.arrives_at;
        let mut window = Node::new("window", "doc");
        window.kids.push(Node::new("button", "go"));
        if arrived {
            window.kids.push(Node::new("button", "Done"));
        }
        window
    }

    fn counter(fake: &Clocked) -> Node {
        let mut window = Node::new("window", "count");
        let mut out = Node::new("field", "out");
        out.value = Some(fake.presses.to_string());
        window.kids = vec![Node::new("button", "go"), out];
        window
    }

    fn loading(_: &Clocked) -> Node {
        let mut window = Node::new("window", "doc");
        window.kids = vec![Node::new("text", "Loading"), Node::new("text", "Loading")];
        window
    }

    fn typed(fake: &Clocked) -> Node {
        let mut window = Node::new("window", "chat");
        let mut field = Node::new("field", "message");
        field.state.focused = true;
        field.value = Some(if fake.reads > 1 { "second" } else { "" }.into());
        window.kids = vec![field];
        window
    }

    #[test]
    fn a_wait_gone_passes_only_when_nothing_matches() {
        for program in [
            "wait gone text \"Loading\"",
            "wait gone text \"Loading\" #3",
        ] {
            let outcome = run(program, &mut Clocked::new(0, loading), &Limits::default());
            assert!(!outcome.ok && outcome.done == 0, "{}", outcome.text);
        }
        let outcome = run(
            "wait gone text \"Saving\"",
            &mut Clocked::new(0, loading),
            &Limits::default(),
        );
        assert!(outcome.ok, "{}", outcome.text);
    }

    #[test]
    fn only_the_error_variant_asks_for_the_person() {
        let missing = run(
            "press button \"needs the person\"",
            &mut Clocked::new(0, counter),
            &Limits::default(),
        );
        assert!(!missing.ok && !missing.needs_person, "{}", missing.text);
        for (refusal, needs_person) in [
            (StepError::Failed("needs the person (pay)".into()), false),
            (StepError::NeedsPerson("payment".into()), true),
        ] {
            let mut fake = Clocked::new(0, counter);
            fake.refusal = Some(refusal);
            let outcome = run("press button \"go\"", &mut fake, &Limits::default());
            assert!(!outcome.ok, "{}", outcome.text);
            assert_eq!(outcome.needs_person, needs_person, "{}", outcome.text);
        }
    }

    #[test]
    fn a_cancelled_wait_stops_the_run() {
        let mut fake = Clocked::new(0, counter);
        fake.cancelled = true;
        let outcome = run(
            "wait 100\npress button \"go\"",
            &mut fake,
            &Limits::default(),
        );
        assert!(
            !outcome.ok
                && outcome.done == 0
                && outcome.text.contains(&StepError::Cancelled.to_string()),
            "{}",
            outcome.text
        );
        assert_eq!(fake.presses, 0);
    }

    #[test]
    fn text_with_a_newline_is_not_read_back_from_the_field() {
        let outcome = run(
            "type \"first\\nsecond\"",
            &mut Clocked::new(0, typed),
            &Limits::default(),
        );
        assert!(outcome.ok, "{}", outcome.text);
    }

    #[test]
    fn an_act_returns_on_the_first_read_that_shows_its_effect() {
        let mut fake = Clocked::new(40, display);
        let outcome = run(
            "press button \"go\"\nread field \"out\"",
            &mut fake,
            &Limits::default(),
        );
        assert!(outcome.ok, "{}", outcome.text);
        assert_eq!(outcome.values, ["5"]);
        assert_eq!(fake.clock, 40);
        assert!(fake.waits.iter().all(|ms| *ms == 10), "{:?}", fake.waits);
    }

    #[test]
    fn the_tree_read_after_an_act_is_the_next_steps_tree() {
        let mut fake = Clocked::new(0, counter);
        let outcome = run(
            "press button \"go\"\npress button \"go\"\npress button \"go\"\nread field \"out\"",
            &mut fake,
            &Limits::default(),
        );
        assert!(outcome.ok, "{}", outcome.text);
        assert_eq!(outcome.values, ["3"]);
        assert_eq!((fake.reads, fake.clock), (1 + 3, 0));
    }

    #[test]
    fn a_swipe_reaches_the_surface_on_its_thing_or_from_the_edge() {
        let mut fake = Clocked::new(0, counter);
        let outcome = run(
            "swipe left on button \"go\"\nswipe right on button \"go\"\nswipe back",
            &mut fake,
            &Limits::default(),
        );
        assert!(outcome.ok, "{}", outcome.text);
        assert_eq!(
            fake.swipes,
            [
                (Some("go".into()), Toward::Left),
                (Some("go".into()), Toward::Right),
                (None, Toward::Right)
            ]
        );
        let mut fake = Clocked::new(0, counter);
        let missing = run(
            "swipe left on row \"nowhere\"",
            &mut fake,
            &Limits::default(),
        );
        assert!(!missing.ok && fake.swipes.is_empty(), "{}", missing.text);
    }

    #[test]
    fn a_wait_for_returns_when_the_thing_appears_not_on_a_poll_tick() {
        let mut fake = Clocked::new(200, sheet);
        let outcome = run("wait for button \"Done\"", &mut fake, &Limits::default());
        assert!(outcome.ok, "{}", outcome.text);
        assert_eq!(fake.clock, 200);
    }

    #[test]
    fn a_thing_a_press_opened_is_found_as_soon_as_it_is_there() {
        let mut fake = Clocked::new(30, sheet);
        let outcome = run("press button \"Done\"", &mut fake, &Limits::default());
        assert!(outcome.ok, "{}", outcome.text);
        assert_eq!(fake.clock, 30 + Limits::default().settle_ms);
    }
}
