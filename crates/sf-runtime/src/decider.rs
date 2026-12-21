#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoneCheck {
    Accept,
    Reject { reason: String },
}

pub struct LocalDecider;

const FAILURE_PHRASES: &[&str] = &[
    "못 열",
    "열지 못",
    "실행하지 못",
    "수행하지 못",
    "완료하지 못",
    "찾지 못",
    "할 수 없",
    "접근할 수 없",
    "화면이 안 보",
    "권한이 없",
    "불가능",
    "실패했",
    "실패하였",
    "could not",
    "couldn't",
    "unable to",
    "failed to",
    "cannot complete",
    "can't complete",
    "cannot access",
    "can't access",
    "permission denied",
    "not possible",
    "impossible",
];

const ALLOW_FAILURE_TASK_HINTS: &[&str] = &[
    "verify fail",
    "check fail",
    "expect fail",
    "test fail",
    "실패 확인",
    "불가능 확인",
];

const ACTION_TASK_VERBS: &[&str] = &[
    "open ",
    "launch ",
    "click ",
    "type ",
    "paste ",
    "enter ",
    "write ",
    "create ",
    "save ",
    "compute ",
    "calculate ",
    "열고",
    "열어",
    "실행",
    "클릭",
    "입력",
    "붙여",
    "작성",
    "저장",
    "계산",
];

const ALREADY_SATISFIED_HINTS: &[&str] = &[
    "already",
    "no change needed",
    "already shows",
    "already open",
    "already done",
    "이미",
    "표시되어 있",
    "열려 있",
];

impl LocalDecider {
    pub fn check_done(task: &str, summary: &str) -> DoneCheck {
        Self::check_done_with_context(task, summary, 1)
    }

    pub fn check_done_with_context(
        task: &str,
        summary: &str,
        commands_executed: u32,
    ) -> DoneCheck {
        let trimmed = summary.trim();
        if trimmed.is_empty() {
            return DoneCheck::Accept;
        }
        let task_lower = task.to_lowercase();
        if ALLOW_FAILURE_TASK_HINTS
            .iter()
            .any(|hint| task_lower.contains(hint))
        {
            return DoneCheck::Accept;
        }
        let lower = trimmed.to_lowercase();
        if FAILURE_PHRASES.iter().any(|p| lower.contains(p)) {
            return DoneCheck::Reject {
                reason: "done summary reports failure; try another approach (open_app, coordinates, screenshot, shortcuts) or emit fail \"reason\"".into(),
            };
        }
        if commands_executed == 0
            && ACTION_TASK_VERBS.iter().any(|v| task_lower.contains(v))
            && !ALREADY_SATISFIED_HINTS.iter().any(|h| lower.contains(h))
        {
            return DoneCheck::Reject {
                reason: "done emitted with zero executed actions for an action task; execute the steps first or verify the target state on screen".into(),
            };
        }
        DoneCheck::Accept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_fake_done_admissions_and_accepts_real_completions() {
        assert!(matches!(
            LocalDecider::check_done("계산기 열고 137 x 29", "계산기를 열지 못했습니다"),
            DoneCheck::Reject { .. }
        ));
        assert!(matches!(
            LocalDecider::check_done("Open Calculator", "Unable to open Calculator app"),
            DoneCheck::Reject { .. }
        ));
        assert!(matches!(
            LocalDecider::check_done("Open Settings", "Permission denied when accessing Settings"),
            DoneCheck::Reject { .. }
        ));
        assert_eq!(
            LocalDecider::check_done("계산기 열고 137 x 29", "계산기에 3,973을 표시했습니다."),
            DoneCheck::Accept
        );
        assert_eq!(
            LocalDecider::check_done("Open Calculator", "Calculator already shows 3,973"),
            DoneCheck::Accept
        );
        assert_eq!(
            LocalDecider::check_done("test fail path", "Unable to open app as expected"),
            DoneCheck::Accept
        );
    }

    #[test]
    fn rejects_zero_action_done_for_mutating_tasks_unless_already_satisfied() {
        assert!(matches!(
            LocalDecider::check_done_with_context(
                "계산기 열고 12 x 34 계산해줘",
                "계산 결과는 408입니다.",
                0
            ),
            DoneCheck::Reject { .. }
        ));
        assert_eq!(
            LocalDecider::check_done_with_context(
                "계산기 열고 12 x 34 계산해줘",
                "계산기에 이미 408이 표시되어 있습니다.",
                0
            ),
            DoneCheck::Accept
        );
        assert_eq!(
            LocalDecider::check_done_with_context(
                "What app is currently open?",
                "Finder is active.",
                0
            ),
            DoneCheck::Accept
        );
        assert_eq!(
            LocalDecider::check_done_with_context(
                "계산기 열고 12 x 34 계산해줘",
                "계산 결과는 408입니다.",
                3
            ),
            DoneCheck::Accept
        );
    }
}
