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
    "불가능",
    "실패했",
    "실패하였",
    "could not",
    "couldn't",
    "unable to",
    "failed to",
    "cannot complete",
    "can't complete",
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

impl LocalDecider {
    pub fn check_done(task: &str, summary: &str) -> DoneCheck {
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
}
