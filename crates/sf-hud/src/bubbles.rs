use crate::state::{HudChatMessage, HudChatRole, HudMemoItem, HudState};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BubbleTone {
    Reply,
    Step,
    Pin,
}

impl BubbleTone {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reply => "reply",
            Self::Step => "step",
            Self::Pin => "pin",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HudBubble {
    pub id: String,
    pub tone: BubbleTone,
    pub label: String,
    pub text: String,
    pub status: String,
    pub ok: bool,
    pub failed: bool,
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinRequest {
    Create { message_id: String, text: String },
    Repin { message_id: String, memo_id: String },
    Unpin { memo_id: String, text: String },
}

const REPLY_LABEL: &str = "Starfall";

pub fn project_bubbles(state: &HudState) -> Vec<HudBubble> {
    let pinned = state
        .memos
        .iter()
        .filter(|memo| memo.pinned && has_visible_text(&memo.text))
        .map(pin_bubble);
    let replies = state
        .messages
        .iter()
        .rev()
        .filter(|message| is_bubble_message(state, message))
        .map(message_bubble);
    pinned.chain(replies).collect()
}

pub fn pin_request(state: &HudState, bubble_id: &str) -> Option<PinRequest> {
    if let Some(memo) = pinned_memo(state, bubble_id) {
        return Some(PinRequest::Unpin {
            memo_id: memo.id.clone(),
            text: memo.text.clone(),
        });
    }
    let message = state
        .messages
        .iter()
        .find(|message| message.id == bubble_id && is_bubble_message(state, message))?;
    let existing_memo_id = message
        .memo_id
        .as_ref()
        .filter(|memo_id| state.memos.iter().any(|memo| memo.id == **memo_id));
    Some(match existing_memo_id {
        Some(memo_id) => PinRequest::Repin {
            message_id: message.id.clone(),
            memo_id: memo_id.clone(),
        },
        None => PinRequest::Create {
            message_id: message.id.clone(),
            text: message.text.clone(),
        },
    })
}

fn has_visible_text(text: &str) -> bool {
    !text.trim().is_empty()
}

fn pinned_memo<'a>(state: &'a HudState, memo_id: &str) -> Option<&'a HudMemoItem> {
    state
        .memos
        .iter()
        .find(|memo| memo.pinned && memo.id == memo_id)
}

fn is_bubble_message(state: &HudState, message: &HudChatMessage) -> bool {
    message.role.is_agent()
        && has_visible_text(&message.text)
        && message
            .memo_id
            .as_deref()
            .is_none_or(|memo_id| pinned_memo(state, memo_id).is_none())
}

fn pin_bubble(memo: &HudMemoItem) -> HudBubble {
    HudBubble {
        id: memo.id.clone(),
        tone: BubbleTone::Pin,
        label: memo.kind.label_ko().to_string(),
        text: memo.text.clone(),
        status: String::new(),
        ok: false,
        failed: false,
        pinned: true,
    }
}

fn message_bubble(message: &HudChatMessage) -> HudBubble {
    let is_step = message.role == HudChatRole::Step;
    HudBubble {
        id: message.id.clone(),
        tone: if is_step {
            BubbleTone::Step
        } else {
            BubbleTone::Reply
        },
        label: if is_step {
            message.badge.clone()
        } else {
            REPLY_LABEL.to_string()
        },
        text: message.text.clone(),
        status: if is_step {
            message.status.clone()
        } else {
            String::new()
        },
        ok: is_step && message.ok,
        failed: is_step && message.failed,
        pinned: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::HudMemoKind;

    fn state(messages: Vec<HudChatMessage>, memos: Vec<HudMemoItem>) -> HudState {
        let mut state = HudState::default();
        state.messages = messages;
        state.memos = memos;
        state
    }

    #[test]
    fn pinned_memos_lead_and_messages_follow_newest_first() {
        let projected = project_bubbles(&state(
            vec![
                HudChatMessage::assistant("오래된 답"),
                HudChatMessage::step("#2 click", "click 완료", "ax", true, false),
            ],
            vec![
                HudMemoItem::new(HudMemoKind::Note, "고정 안 함"),
                HudMemoItem::new(HudMemoKind::Discovery, "발견 고정"),
                HudMemoItem {
                    pinned: true,
                    ..HudMemoItem::new(HudMemoKind::Discovery, "핀")
                },
            ],
        ));

        let texts: Vec<&str> = projected.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(texts, ["핀", "click 완료", "오래된 답"]);
        assert_eq!(projected[0].tone, BubbleTone::Pin);
        assert_eq!(projected[0].label, "발견");
        assert!(projected[0].pinned);
        assert_eq!(projected[1].tone, BubbleTone::Step);
        assert_eq!(projected[1].label, "#2 click");
        assert_eq!(projected[1].status, "ax");
        assert!(projected[1].ok && !projected[1].failed);
        assert_eq!(projected[2].tone, BubbleTone::Reply);
        assert_eq!(projected[2].label, "Starfall");
    }

    #[test]
    fn owner_messages_and_blank_text_never_become_bubbles() {
        let projected = project_bubbles(&state(
            vec![
                HudChatMessage::user("내 말"),
                HudChatMessage::steer("조정"),
                HudChatMessage::assistant(" \n\t"),
            ],
            vec![HudMemoItem::new(HudMemoKind::Pinned, "  ")],
        ));
        assert!(projected.is_empty());
    }

    #[test]
    fn system_messages_project_as_replies() {
        let mut system = HudChatMessage::assistant("알림");
        system.role = HudChatRole::System;
        let projected = project_bubbles(&state(vec![system], Vec::new()));
        assert_eq!(projected[0].tone, BubbleTone::Reply);
        assert_eq!(projected[0].label, "Starfall");
    }

    #[test]
    fn a_message_backed_by_a_pinned_memo_appears_once() {
        let memo = HudMemoItem::new(HudMemoKind::Pinned, "같은 내용");
        let message = HudChatMessage::assistant("같은 내용").with_memo_id(memo.id.clone());
        let message_id = message.id.clone();
        let subject = state(vec![message], vec![memo]);

        assert_eq!(project_bubbles(&subject).len(), 1);
        assert_eq!(subject.bubble_count(), 1);
        assert_eq!(pin_request(&subject, &message_id), None);
    }

    #[test]
    fn pin_request_matches_how_the_bubble_is_backed() {
        let pinned = HudMemoItem::new(HudMemoKind::Pinned, "핀");
        let unpinned = HudMemoItem::new(HudMemoKind::Note, "메모");
        let plain = HudChatMessage::assistant("새 답");
        let linked = HudChatMessage::assistant("메모").with_memo_id(unpinned.id.clone());
        let orphaned = HudChatMessage::assistant("고아").with_memo_id("gone");
        let subject = state(
            vec![plain.clone(), linked.clone(), orphaned.clone()],
            vec![pinned.clone(), unpinned.clone()],
        );

        assert_eq!(
            pin_request(&subject, &plain.id),
            Some(PinRequest::Create {
                message_id: plain.id.clone(),
                text: "새 답".to_string(),
            })
        );
        assert_eq!(
            pin_request(&subject, &linked.id),
            Some(PinRequest::Repin {
                message_id: linked.id.clone(),
                memo_id: unpinned.id.clone(),
            })
        );
        assert_eq!(
            pin_request(&subject, &orphaned.id),
            Some(PinRequest::Create {
                message_id: orphaned.id.clone(),
                text: "고아".to_string(),
            })
        );
        assert_eq!(
            pin_request(&subject, &pinned.id),
            Some(PinRequest::Unpin {
                memo_id: pinned.id.clone(),
                text: "핀".to_string(),
            })
        );
        assert_eq!(pin_request(&subject, &unpinned.id), None);
        assert_eq!(pin_request(&subject, "missing"), None);
    }
}
