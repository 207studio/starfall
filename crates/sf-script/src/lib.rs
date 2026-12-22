#[cfg(feature = "execution")]
pub mod adapter;
#[cfg(feature = "execution")]
pub mod export;
mod locate;
mod program;
mod run;
mod text;
mod view;

#[cfg(feature = "execution")]
pub use adapter::{OsBackendProvider, tree_from_snapshot, ui_role_to_script_role};
#[cfg(feature = "execution")]
pub use export::{ScriptDraft, export_trace_draft};
pub use locate::{Found, Locator, matches, parse_locator, resolve};
pub use program::{Step, Toward, history_line, log_line, parse_program};
pub use run::{Limits, Outcome, Provider, run};
pub use text::norm as norm_text;
pub use view::{find, outline};

pub const ROLES: [&str; 29] = [
    "button", "field", "check", "switch", "radio", "popup", "link", "tab", "option", "item",
    "slider", "text", "row", "list", "tabs", "toolbar", "nav", "main", "region", "group", "form",
    "menu", "menubar", "table", "dialog", "image", "window", "aside", "alert",
];

pub const LEAF: [&str; 11] = [
    "button", "field", "check", "switch", "radio", "popup", "link", "tab", "option", "item",
    "slider",
];

pub(crate) fn is_leaf(role: &str) -> bool {
    LEAF.contains(&role)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub checked: Option<bool>,
    pub selected: bool,
    pub expanded: bool,
    pub disabled: bool,
    pub modal: bool,
    pub popup: bool,
    pub secure: bool,
    pub focused: bool,
    pub default: bool,
    pub seen: bool,
}

#[derive(Clone, Debug)]
pub struct Node<H = ()> {
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub state: State,
    pub kids: Vec<Node<H>>,
    pub handle: H,
}

impl<H: Default> Node<H> {
    pub fn new(role: &str, name: &str) -> Self {
        Self {
            role: role.into(),
            name: name.into(),
            value: None,
            state: State::default(),
            kids: Vec::new(),
            handle: H::default(),
        }
    }
}

pub(crate) struct Tree<'a, H> {
    nodes: Vec<&'a Node<H>>,
    parent: Vec<Option<usize>>,
    kids: Vec<Vec<usize>>,
    end: Vec<usize>,
}

impl<'a, H> Tree<'a, H> {
    pub(crate) fn new(root: &'a Node<H>) -> Self {
        let mut tree = Tree {
            nodes: Vec::new(),
            parent: Vec::new(),
            kids: Vec::new(),
            end: Vec::new(),
        };
        tree.add(root, None);
        tree
    }

    fn add(&mut self, node: &'a Node<H>, parent: Option<usize>) -> usize {
        let at = self.nodes.len();
        self.nodes.push(node);
        self.parent.push(parent);
        self.kids.push(Vec::new());
        self.end.push(at + 1);
        for kid in &node.kids {
            let k = self.add(kid, Some(at));
            self.kids[at].push(k);
        }
        self.end[at] = self.nodes.len();
        at
    }

    pub(crate) fn role(&self, i: usize) -> &'a str {
        &self.nodes[i].role
    }
    pub(crate) fn name(&self, i: usize) -> &'a str {
        &self.nodes[i].name
    }
    pub(crate) fn state(&self, i: usize) -> &'a State {
        &self.nodes[i].state
    }
    pub(crate) fn value(&self, i: usize) -> Option<&'a str> {
        let n = self.nodes[i];
        if n.state.secure {
            None
        } else {
            n.value.as_deref()
        }
    }
    pub(crate) fn kids(&self, i: usize) -> &[usize] {
        &self.kids[i]
    }
    pub(crate) fn parent(&self, i: usize) -> Option<usize> {
        self.parent[i]
    }
    pub(crate) fn walk(&self, i: usize) -> std::ops::Range<usize> {
        i..self.end[i]
    }
    pub(crate) fn ancestors(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parent(i), move |&p| self.parent(p))
    }
}
