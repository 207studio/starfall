use sf_protocol::{Rect, TaskRunRequest};
use sf_safety::UserIntent;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunIntent {
    pub user_instruction: Option<String>,
    pub bot_authored: bool,
    pub human_message_at_ms: Option<i64>,
    pub annotated_targets: Vec<String>,
    pub annotated_regions: Vec<Rect>,
}

#[derive(Clone, Debug)]
pub(crate) struct Steering {
    pub note: String,
    pub targets: Vec<String>,
    pub regions: Vec<Rect>,
}

impl RunIntent {
    pub(crate) fn from_request(request: &TaskRunRequest) -> Self {
        Self {
            annotated_targets: request.annotated_targets.clone(),
            annotated_regions: request.annotated_regions.clone(),
            ..Default::default()
        }
    }

    pub fn user_intent<'a>(&'a self, task: &'a str) -> UserIntent<'a> {
        UserIntent {
            instruction: Some(self.user_instruction.as_deref().unwrap_or(task)),
            annotated_targets: &self.annotated_targets,
            annotated_regions: &self.annotated_regions,
            secure_target_ref: None,
            ambiguous_target: false,
            bot_authored: self.bot_authored,
        }
    }

    pub(crate) fn latch_message_at(&self, now_ms: i64) -> Option<i64> {
        self.human_message_at_ms
            .filter(|_| !self.bot_authored)
            .map(|at| at.min(now_ms))
    }

    pub(crate) fn steer(&mut self, task: &str, steering: &Steering, replace: bool) {
        self.user_instruction = Some(if replace {
            steering.note.clone()
        } else {
            let base = self.user_instruction.as_deref().unwrap_or(task);
            format!("{base}\n{}", steering.note)
        });
        if !steering.targets.is_empty() || !steering.regions.is_empty() {
            self.annotated_targets.clone_from(&steering.targets);
            self.annotated_regions.clone_from(&steering.regions);
        }
    }

    pub(crate) fn inherit(&mut self, stored: &Self, same_task: bool) {
        self.bot_authored |= stored.bot_authored;
        if !same_task || self.user_instruction.is_some() {
            return;
        }
        self.user_instruction.clone_from(&stored.user_instruction);
        if self.annotated_targets.is_empty() && self.annotated_regions.is_empty() {
            self.annotated_targets.clone_from(&stored.annotated_targets);
            self.annotated_regions.clone_from(&stored.annotated_regions);
        }
    }
}
