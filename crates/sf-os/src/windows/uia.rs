use super::pure::{self, control_type};
use super::{field, window};
use ::windows::Win32::Foundation::{POINT, RECT};
use ::windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use ::windows::Win32::UI::Accessibility::*;
use ::windows::Win32::UI::WindowsAndMessaging::IsHungAppWindow;
use ::windows::core::{BSTR, IUnknown, Interface};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use sf_protocol::{ActionCommand, MouseButton, Point, Rect, UiNode, UiRole};
use std::time::Duration;

const MAX_VALUE_CHARS: usize = 4096;
const PATTERNS: [(UIA_PATTERN_ID, &str); 5] = [
    (UIA_InvokePatternId, "invoke"),
    (UIA_TogglePatternId, "toggle"),
    (UIA_SelectionItemPatternId, "select"),
    (UIA_ExpandCollapsePatternId, "expand"),
    (UIA_ValuePatternId, "set_value"),
];

const _: () = {
    assert!(control_type::BUTTON == UIA_ButtonControlTypeId.0);
    assert!(control_type::CHECK_BOX == UIA_CheckBoxControlTypeId.0);
    assert!(control_type::COMBO_BOX == UIA_ComboBoxControlTypeId.0);
    assert!(control_type::EDIT == UIA_EditControlTypeId.0);
    assert!(control_type::HYPERLINK == UIA_HyperlinkControlTypeId.0);
    assert!(control_type::IMAGE == UIA_ImageControlTypeId.0);
    assert!(control_type::LIST_ITEM == UIA_ListItemControlTypeId.0);
    assert!(control_type::LIST == UIA_ListControlTypeId.0);
    assert!(control_type::MENU_ITEM == UIA_MenuItemControlTypeId.0);
    assert!(control_type::RADIO_BUTTON == UIA_RadioButtonControlTypeId.0);
    assert!(control_type::TAB_ITEM == UIA_TabItemControlTypeId.0);
    assert!(control_type::TEXT == UIA_TextControlTypeId.0);
    assert!(control_type::TOOL_BAR == UIA_ToolBarControlTypeId.0);
    assert!(control_type::TREE == UIA_TreeControlTypeId.0);
    assert!(control_type::TREE_ITEM == UIA_TreeItemControlTypeId.0);
    assert!(control_type::GROUP == UIA_GroupControlTypeId.0);
    assert!(control_type::DATA_GRID == UIA_DataGridControlTypeId.0);
    assert!(control_type::DATA_ITEM == UIA_DataItemControlTypeId.0);
    assert!(control_type::DOCUMENT == UIA_DocumentControlTypeId.0);
    assert!(control_type::SPLIT_BUTTON == UIA_SplitButtonControlTypeId.0);
    assert!(control_type::WINDOW == UIA_WindowControlTypeId.0);
    assert!(control_type::PANE == UIA_PaneControlTypeId.0);
};

struct Client {
    automation: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    children: IUIAutomationCondition,
}

struct Walk {
    elements: Vec<IUIAutomationElement>,
    nodes: Vec<UiNode>,
    document_children: Option<i32>,
}

fn automation() -> Result<IUIAutomation> {
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation8, None::<&IUnknown>, CLSCTX_INPROC_SERVER) }
            .context("UI Automation unavailable")?;
    if let Ok(bounded) = automation.cast::<IUIAutomation2>() {
        unsafe {
            let _ = bounded.SetConnectionTimeout(2000);
            let _ = bounded.SetTransactionTimeout(3000);
        }
    }
    Ok(automation)
}

pub fn reachable() -> bool {
    automation().is_ok_and(|automation| unsafe { automation.GetRootElement() }.is_ok())
}

fn pattern<T: Interface>(element: &IUIAutomationElement, id: UIA_PATTERN_ID) -> Result<T> {
    unsafe { element.GetCurrentPatternAs::<T>(id) }.context("이 항목은 그 동작을 지원하지 않아요")
}

fn text_of(value: ::windows::core::Result<BSTR>) -> String {
    value.map(|text| text.to_string()).unwrap_or_default()
}

fn rect_of(area: ::windows::core::Result<RECT>) -> Rect {
    area.ok().map_or(Rect::new(0, 0, 0, 0), |area| {
        Rect::new(
            area.left,
            area.top,
            area.right.saturating_sub(area.left).max(0) as u32,
            area.bottom.saturating_sub(area.top).max(0) as u32,
        )
    })
}

fn holds_value(role: UiRole) -> bool {
    matches!(
        role,
        UiRole::TextField
            | UiRole::TextArea
            | UiRole::ComboBox
            | UiRole::ListItem
            | UiRole::Unknown
    )
}

impl Client {
    fn new() -> Result<Self> {
        let automation = automation()?;
        unsafe {
            let cache = automation.CreateCacheRequest()?;
            for property in [
                UIA_ControlTypePropertyId,
                UIA_NamePropertyId,
                UIA_ClassNamePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_HasKeyboardFocusPropertyId,
                UIA_IsKeyboardFocusablePropertyId,
                UIA_IsPasswordPropertyId,
                UIA_ProcessIdPropertyId,
            ] {
                cache.AddProperty(property)?;
            }
            for (id, _) in PATTERNS {
                cache.AddPattern(id)?;
            }
            let children = automation.ControlViewCondition()?;
            Ok(Self {
                automation,
                cache,
                children,
            })
        }
    }

    fn node(
        &self,
        element: &IUIAutomationElement,
        ref_id: String,
        parent: Option<usize>,
        depth: u16,
    ) -> UiNode {
        unsafe {
            let secure = element
                .CachedIsPassword()
                .map_or(true, |flag| flag.as_bool());
            let control = element.CachedControlType().map_or(0, |control| control.0);
            let read_only = control == control_type::DOCUMENT
                && pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId)
                    .and_then(|value| Ok(value.CurrentIsReadOnly()?.as_bool()))
                    .unwrap_or(false);
            let role = pure::role(control, &text_of(element.CachedClassName()), read_only);
            let mut actions: Vec<String> = PATTERNS
                .iter()
                .filter(|&&(id, _)| element.GetCachedPattern(id).is_ok())
                .map(|&(_, name)| name.into())
                .collect();
            if element
                .CachedIsKeyboardFocusable()
                .is_ok_and(|flag| flag.as_bool())
            {
                actions.push("focus".into());
            }
            let value = (!secure && holds_value(role) && actions.iter().any(|a| a == "set_value"))
                .then(|| {
                    let value =
                        pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId).ok()?;
                    let text = value.CurrentValue().ok()?.to_string();
                    Some(text.chars().take(MAX_VALUE_CHARS).collect())
                })
                .flatten();
            UiNode {
                ref_id,
                role,
                name: text_of(element.CachedName()),
                value,
                bounds: rect_of(element.CachedBoundingRectangle()),
                enabled: element.CachedIsEnabled().is_ok_and(|flag| flag.as_bool()),
                focused: element
                    .CachedHasKeyboardFocus()
                    .is_ok_and(|flag| flag.as_bool()),
                secure,
                actions,
                children_count: 0,
                parent,
                depth,
            }
        }
    }

    fn walk(&self, root: IUIAutomationElement, limit: usize) -> Walk {
        let mut walk = Walk {
            elements: Vec::new(),
            nodes: Vec::new(),
            document_children: None,
        };
        let mut pending: Vec<(IUIAutomationElement, Option<usize>, u16)> = vec![(root, None, 0)];
        while walk.nodes.len() < limit
            && let Some((element, parent, depth)) = pending.pop()
        {
            let my_idx = walk.nodes.len();
            let mut node = self.node(&element, format!("@e{}", my_idx + 1), parent, depth);
            if !node.secure && walk.nodes.len() + 1 < limit {
                let found = unsafe {
                    element.FindAllBuildCache(TreeScope_Children, &self.children, &self.cache)
                };
                let count = found
                    .as_ref()
                    .ok()
                    .and_then(|found| unsafe { found.Length() }.ok())
                    .unwrap_or(0);
                if let Ok(found) = found {
                    let wanted = i32::try_from(limit).unwrap_or(i32::MAX);
                    let child_depth = depth.saturating_add(1);
                    pending.extend(
                        (0..count.min(wanted))
                            .rev()
                            .filter_map(|index| unsafe { found.GetElement(index) }.ok())
                            .map(|child| (child, Some(my_idx), child_depth)),
                    );
                }
                node.children_count = count.max(0) as u32;
                let is_document = unsafe { element.CachedControlType() }
                    .is_ok_and(|control| control == UIA_DocumentControlTypeId);
                if is_document && walk.document_children.is_none() {
                    walk.document_children = Some(count);
                }
            }
            walk.elements.push(element);
            walk.nodes.push(node);
        }
        walk
    }

    fn read(&self, pid: u32, title: &str, limit: usize) -> Result<Walk> {
        let target = window::find(pid, title)?;
        ensure!(
            !unsafe { IsHungAppWindow(target.hwnd) }.as_bool(),
            "대상 창이 응답하지 않아요"
        );
        let builds_on_demand = {
            let class = window::class_name(target.hwnd);
            class.starts_with("Chrome_") || class == "MozillaWindowClass"
        };
        let mut attempts = 0;
        loop {
            let root = unsafe {
                self.automation
                    .ElementFromHandleBuildCache(target.hwnd, &self.cache)
            }
            .context("창의 접근성 정보를 읽지 못했어요")?;
            let walk = self.walk(root, limit);
            let empty = walk.nodes.len() < limit && walk.document_children.unwrap_or(0) == 0;
            if !builds_on_demand || !empty || attempts == 4 {
                return Ok(walk);
            }
            attempts += 1;
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

pub fn tree(pid: u32, title: &str, limit: usize) -> Result<Vec<UiNode>> {
    Ok(Client::new()?.read(pid, title, limit)?.nodes)
}

pub fn inspect_point(point: Point, app: Option<&str>) -> Result<Option<UiNode>> {
    let client = Client::new()?;
    let at = POINT {
        x: point.x,
        y: point.y,
    };
    let Ok(element) = (unsafe {
        client
            .automation
            .ElementFromPointBuildCache(at, &client.cache)
    }) else {
        return Ok(None);
    };
    let pid = unsafe { element.CachedProcessId() }.map_or(0, |pid| pid as u32);
    let app = app.unwrap_or_default().trim();
    let wanted = app.is_empty()
        || app.parse() == Ok(pid)
        || window::executable_name(pid).is_some_and(|name| name.eq_ignore_ascii_case(app));
    Ok(
        (wanted && pid != std::process::id())
            .then(|| client.node(&element, String::new(), None, 0)),
    )
}

fn is_unchanged(live: &UiNode, expected: &UiNode) -> bool {
    live.enabled
        && live.ref_id == expected.ref_id
        && live.role == expected.role
        && live.name == expected.name
        && live.secure == expected.secure
        && live.bounds == expected.bounds
}

fn activate(element: &IUIAutomationElement) -> Result<()> {
    unsafe {
        if let Ok(invoke) = pattern::<IUIAutomationInvokePattern>(element, UIA_InvokePatternId) {
            invoke.Invoke()?;
        } else if let Ok(toggle) =
            pattern::<IUIAutomationTogglePattern>(element, UIA_TogglePatternId)
        {
            toggle.Toggle()?;
        } else if let Ok(item) =
            pattern::<IUIAutomationSelectionItemPattern>(element, UIA_SelectionItemPatternId)
        {
            item.Select()?;
        } else {
            let expand = pattern::<IUIAutomationExpandCollapsePattern>(
                element,
                UIA_ExpandCollapsePatternId,
            )?;
            if expand.CurrentExpandCollapseState()? == ExpandCollapseState_Expanded {
                expand.Collapse()?;
            } else {
                expand.Expand()?;
            }
        }
    }
    Ok(())
}

fn set_value(element: &IUIAutomationElement, text: &str) -> Result<()> {
    let value = pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId)?;
    unsafe { value.SetValue(&BSTR::from(text)) }.context("입력란에 값을 넣지 못했어요")
}

pub fn act(request: &Value) -> Result<&'static str> {
    let expected: UiNode = field(request, "node")?;
    let walk = Client::new()?.read(
        field(request, "pid")?,
        request["title"].as_str().unwrap_or_default(),
        field(request, "limit")?,
    )?;
    let (Some(element), Some(live)) = (walk.elements.last(), walk.nodes.last()) else {
        bail!("stale reference");
    };
    ensure!(is_unchanged(live, &expected), "stale reference");
    match field::<ActionCommand>(request, "action")? {
        ActionCommand::ClickRef {
            button: MouseButton::Left,
            count: 1,
            ..
        } => activate(element)?,
        ActionCommand::FocusRef { .. } => {
            unsafe { element.SetFocus() }.context("포커스를 옮기지 못했어요")?
        }
        ActionCommand::TypeRef { text, .. } | ActionCommand::PasteRef { text, .. } => {
            set_value(element, &text)?
        }
        _ => bail!("백그라운드에서는 지원하지 않는 동작이에요"),
    }
    Ok("UIA")
}
