use sf_protocol::{ActionCommand, InputMode, StopReason};

pub const ABSOLUTE_MAX_TURNS: u32 = 64;
pub const DEFAULT_HARD_MAX_TURNS: u32 = 24;
pub const DEFAULT_EXTENSION_STEP: u32 = 4;
pub const DEFAULT_MAX_CONTEXT_TOKENS: usize = 24_000;
pub const ABSOLUTE_MAX_CONTEXT_TOKENS: usize = 128_000;
pub const DEFAULT_STAGNATION_LIMIT: u32 = 3;
pub const DEFAULT_TRANSIENT_RETRIES: u32 = 2;

const MAX_CONFIRMED_STEPS: usize = 24;
pub const COMPACT_KEEP_STEPS: usize = 8;
const MAX_NOTES: usize = 12;
const MAX_NOTE_CHARS: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskComplexity {
    Simple,
    Moderate,
    Deep,
}

impl TaskComplexity {
    pub const fn initial_turns(self) -> u32 {
        match self {
            Self::Simple => 4,
            Self::Moderate => 8,
            Self::Deep => 12,
        }
    }
}

pub fn classify_task_complexity(task: &str) -> TaskComplexity {
    let trimmed = task.trim();
    let lower = trimmed.to_ascii_lowercase();
    let connectors = [
        " then ",
        " after ",
        " next ",
        " and then ",
        " step ",
        " verify ",
        " compare ",
        " check ",
        "다음",
        "후에",
        "단계",
        "확인",
        "검증",
        "비교",
    ];
    let connector_hits = connectors
        .iter()
        .filter(|pat| lower.contains(*pat) || trimmed.contains(*pat))
        .count();
    let delimiter_hits = trimmed.matches([';', '\n']).count();
    let total_signals = connector_hits + delimiter_hits;
    if total_signals >= 2 || trimmed.len() >= 180 {
        TaskComplexity::Deep
    } else if total_signals >= 1 || trimmed.len() >= 60 {
        TaskComplexity::Moderate
    } else {
        TaskComplexity::Simple
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BudgetDecision {
    Continue,
    Extended {
        previous_limit: u32,
        new_limit: u32,
        reason: String,
    },
    Stop(StopReason),
}

#[derive(Debug, Clone)]
pub struct AdaptiveBudget {
    pub allocated_turns: u32,
    pub hard_max_turns: u32,
    pub extension_step: u32,
    pub extensions_used: u32,
    pub max_context_tokens: usize,
    pub enforce_context_limit: bool,
    pub context_tokens_used: usize,
    pub stagnation_limit: u32,
    pub consecutive_no_progress: u32,
    last_turn_signatures: Vec<String>,
}

impl AdaptiveBudget {
    pub fn new(
        initial_turns: u32,
        hard_max_turns: u32,
        extension_step: u32,
        max_context_tokens: usize,
        stagnation_limit: u32,
    ) -> Self {
        let hard = hard_max_turns.clamp(1, ABSOLUTE_MAX_TURNS);
        let initial = initial_turns.clamp(1, hard);
        Self {
            allocated_turns: initial,
            hard_max_turns: hard,
            extension_step: extension_step.clamp(1, 16),
            extensions_used: 0,
            max_context_tokens: max_context_tokens.clamp(256, ABSOLUTE_MAX_CONTEXT_TOKENS),
            enforce_context_limit: true,
            context_tokens_used: 0,
            stagnation_limit: stagnation_limit.clamp(1, 16),
            consecutive_no_progress: 0,
            last_turn_signatures: Vec::new(),
        }
    }

    pub fn with_context_limit_enforced(mut self, enforce: bool) -> Self {
        self.enforce_context_limit = enforce;
        self
    }

    pub fn record_context_tokens(&mut self, tokens: usize) -> bool {
        self.context_tokens_used = self.context_tokens_used.saturating_add(tokens);
        self.enforce_context_limit && self.context_tokens_used >= self.max_context_tokens
    }

    pub fn should_compact_history(&self) -> bool {
        self.context_tokens_used.saturating_mul(100) >= self.max_context_tokens.saturating_mul(80)
    }

    pub fn evaluate_turn_end(
        &mut self,
        turn: u32,
        mode: InputMode,
        ui_changed: bool,
        had_inspect: bool,
        had_mutating: bool,
        turn_signatures: Vec<String>,
    ) -> BudgetDecision {
        let repeated_same =
            !turn_signatures.is_empty() && turn_signatures == self.last_turn_signatures;
        let made_progress = match mode {
            InputMode::DryRun => !turn_signatures.is_empty() && !repeated_same,
            InputMode::Background | InputMode::Drive => {
                ui_changed || had_inspect || (had_mutating && !repeated_same)
            }
        };
        self.last_turn_signatures = turn_signatures;
        if made_progress {
            self.consecutive_no_progress = 0;
        } else {
            self.consecutive_no_progress = self.consecutive_no_progress.saturating_add(1);
        }

        if self.enforce_context_limit && self.context_tokens_used >= self.max_context_tokens {
            return BudgetDecision::Stop(StopReason::ContextLimitReached);
        }
        if self.consecutive_no_progress >= self.stagnation_limit {
            return BudgetDecision::Stop(StopReason::StagnationLimitReached);
        }
        if turn >= self.allocated_turns {
            if self.allocated_turns < self.hard_max_turns && made_progress {
                let previous_limit = self.allocated_turns;
                let new_limit = self
                    .allocated_turns
                    .saturating_add(self.extension_step)
                    .min(self.hard_max_turns);
                self.allocated_turns = new_limit;
                self.extensions_used = self.extensions_used.saturating_add(1);
                return BudgetDecision::Extended {
                    previous_limit,
                    new_limit,
                    reason: "sustained progress within hard budget".into(),
                };
            }
            return BudgetDecision::Stop(StopReason::TurnBudgetExhausted);
        }
        BudgetDecision::Continue
    }
}

fn parse_folded_prefix(item: &str) -> Option<usize> {
    let rest = item.strip_prefix("[+")?;
    let count_str = rest.strip_suffix(" earlier steps]")?;
    count_str.parse::<usize>().ok()
}

pub fn compact_steps(steps: &mut Vec<String>, keep_tail: usize) {
    if steps.len() <= keep_tail || keep_tail == 0 {
        return;
    }
    let split_at = steps.len() - keep_tail;
    let mut folded_count = 0usize;
    for dropped in steps.drain(..split_at) {
        if let Some(prev) = parse_folded_prefix(&dropped) {
            folded_count = folded_count.saturating_add(prev);
        } else {
            folded_count = folded_count.saturating_add(1);
        }
    }
    if let Some(first) = steps.first().and_then(|s| parse_folded_prefix(s)) {
        folded_count = folded_count.saturating_add(first);
        steps.remove(0);
    }
    steps.insert(0, format!("[+{folded_count} earlier steps]"));
}

pub fn push_bounded_step(steps: &mut Vec<String>, step: String) {
    steps.push(step);
    if steps.len() > MAX_CONFIRMED_STEPS {
        compact_steps(steps, COMPACT_KEEP_STEPS);
    }
}

pub fn push_bounded_note(notes: &mut Vec<String>, note: &str) {
    let trimmed = note.trim();
    if trimmed.is_empty() {
        return;
    }
    let mut end = trimmed.len();
    for (count, (idx, _)) in trimmed.char_indices().enumerate() {
        if count == MAX_NOTE_CHARS {
            end = idx;
            break;
        }
    }
    notes.push(trimmed[..end].to_owned());
    if notes.len() > MAX_NOTES {
        let drop_n = notes.len() - MAX_NOTES;
        notes.drain(..drop_n);
    }
}

pub fn format_step(cmd: &ActionCommand) -> String {
    match cmd {
        ActionCommand::OpenApp { app } => format!("open_app {app:?}"),
        ActionCommand::FocusApp { app } => format!("focus_app {app:?}"),
        ActionCommand::OpenUrl { url } => format!("open_url {url:?}"),
        ActionCommand::ClickTarget { target, .. } => format!("click {target:?}"),
        ActionCommand::TypeTarget { target, .. } => format!("type_at {target:?}"),
        ActionCommand::PasteTarget { target, .. } => format!("paste_at {target:?}"),
        ActionCommand::FocusTarget { target } => format!("focus {target:?}"),
        _ => match cmd.target_ref() {
            Some(target) => format!("{} {target}", cmd.verb()),
            None => cmd.verb().into(),
        },
    }
}

pub fn format_step_detail(cmd: &ActionCommand) -> String {
    match cmd {
        ActionCommand::OpenApp { app } => format!("open_app {app:?}"),
        ActionCommand::FocusApp { app } => format!("focus_app {app:?}"),
        ActionCommand::OpenUrl { url } => format!("open_url {url:?}"),
        ActionCommand::Shell { command } => format!("shell ({} chars)", command.chars().count()),
        ActionCommand::FillSecret {
            target,
            slot,
            origin,
        } => {
            format!("fill_secret {target:?} {} {origin:?}", slot.as_str())
        }
        ActionCommand::ClickTarget { target, count, .. } if *count > 1 => {
            format!("click {target:?} x{count}")
        }
        ActionCommand::ClickTarget { target, .. } => format!("click {target:?}"),
        ActionCommand::TypeTarget { target, text } => {
            format!("type_at {target:?} ({} chars)", text.chars().count())
        }
        ActionCommand::FocusTarget { target } => format!("focus {target:?}"),
        ActionCommand::ClickRef {
            target_ref, count, ..
        } if *count > 1 => {
            format!("click {target_ref} x{count}")
        }
        ActionCommand::ClickRef { target_ref, .. } => format!("click {target_ref}"),
        ActionCommand::TypeRef { target_ref, text } => {
            format!("type {target_ref} ({} chars)", text.chars().count())
        }
        ActionCommand::FocusRef { target_ref } => format!("focus {target_ref}"),
        ActionCommand::Click { x, y, count, .. } if *count > 1 => format!("click {x} {y} x{count}"),
        ActionCommand::Click { x, y, .. } => format!("click {x} {y}"),
        ActionCommand::DoubleClick { x, y } => format!("double {x} {y}"),
        ActionCommand::Move { x, y } => format!("move {x} {y}"),
        ActionCommand::Drag { x1, y1, x2, y2 } => format!("drag {x1} {y1} {x2} {y2}"),
        ActionCommand::Scroll { x, y, dx, dy } => format!("scroll {x} {y} {dx} {dy}"),
        ActionCommand::Type { text } => format!("type ({} chars)", text.chars().count()),
        ActionCommand::Paste { text } => format!("paste ({} chars)", text.chars().count()),
        ActionCommand::PasteRef { target_ref, text } => {
            format!("paste {target_ref} ({} chars)", text.chars().count())
        }
        ActionCommand::PasteTarget { target, text } => {
            format!("paste_at {target:?} ({} chars)", text.chars().count())
        }
        ActionCommand::Press { keys } => format!("press {}", keys.join("+")),
        ActionCommand::Hold { key } => format!("hold {key}"),
        ActionCommand::Release { key } => format!("release {key}"),
        ActionCommand::HoldMouse { button } => format!("hold_mouse {button:?}"),
        ActionCommand::ReleaseMouse => "release_mouse".into(),
        ActionCommand::Wait { ms } => format!("wait {ms}"),
        ActionCommand::Inspect { rect } => {
            format!("inspect {} {} {} {}", rect.x, rect.y, rect.w, rect.h)
        }
        ActionCommand::AskUser { .. } => "ask_user".into(),
        ActionCommand::Screenshot => "screenshot".into(),
        ActionCommand::Say { .. } => "say".into(),
        ActionCommand::Note { .. } => "note".into(),
        ActionCommand::Done { .. } => "done".into(),
        ActionCommand::Fail { .. } => "fail".into(),
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn command_signature(cmd: &ActionCommand) -> String {
    match cmd {
        ActionCommand::ClickRef {
            target_ref,
            button,
            count,
        } => format!("click_ref:{target_ref}:{button:?}:{count}"),
        ActionCommand::TypeRef { target_ref, text } => {
            format!(
                "type_ref:{target_ref}:{:016x}:{}",
                fnv1a64(text.as_bytes()),
                text.len()
            )
        }
        ActionCommand::FocusRef { target_ref } => format!("focus_ref:{target_ref}"),
        ActionCommand::ClickTarget {
            target,
            button,
            count,
        } => format!("click_target:{target}:{button:?}:{count}"),
        ActionCommand::TypeTarget { target, text } => {
            format!(
                "type_target:{target}:{:016x}:{}",
                fnv1a64(text.as_bytes()),
                text.len()
            )
        }
        ActionCommand::FocusTarget { target } => format!("focus_target:{target}"),
        ActionCommand::Click {
            x,
            y,
            button,
            count,
        } => format!("click:{x},{y}:{button:?}:{count}"),
        ActionCommand::DoubleClick { x, y } => format!("double:{x},{y}"),
        ActionCommand::Move { x, y } => format!("move:{x},{y}"),
        ActionCommand::Drag { x1, y1, x2, y2 } => format!("drag:{x1},{y1}->{x2},{y2}"),
        ActionCommand::Scroll { x, y, dx, dy } => format!("scroll:{x},{y}:{dx},{dy}"),
        ActionCommand::Type { text } => {
            format!("type:{:016x}:{}", fnv1a64(text.as_bytes()), text.len())
        }
        ActionCommand::Paste { text } => {
            format!("paste:{:016x}:{}", fnv1a64(text.as_bytes()), text.len())
        }
        ActionCommand::PasteRef { target_ref, text } => {
            format!(
                "paste_ref:{target_ref}:{:016x}:{}",
                fnv1a64(text.as_bytes()),
                text.len()
            )
        }
        ActionCommand::PasteTarget { target, text } => {
            format!(
                "paste_target:{target}:{:016x}:{}",
                fnv1a64(text.as_bytes()),
                text.len()
            )
        }
        ActionCommand::AskUser { prompt } => {
            format!(
                "ask_user:{:016x}:{}",
                fnv1a64(prompt.as_bytes()),
                prompt.len()
            )
        }
        ActionCommand::Press { keys } => format!("press:{}", keys.join("+")),
        ActionCommand::Hold { key } => format!("hold:{key}"),
        ActionCommand::Release { key } => format!("release:{key}"),
        ActionCommand::HoldMouse { button } => format!("hold_mouse:{button:?}"),
        ActionCommand::ReleaseMouse => "release_mouse".into(),
        ActionCommand::Wait { ms } => format!("wait:{ms}"),
        ActionCommand::Inspect { rect } => {
            format!("inspect:{},{},{},{}", rect.x, rect.y, rect.w, rect.h)
        }
        ActionCommand::OpenApp { app } => format!("open_app:{app}"),
        ActionCommand::FocusApp { app } => format!("focus_app:{app}"),
        ActionCommand::OpenUrl { url } => format!("open_url:{url}"),
        ActionCommand::Shell { command } => {
            format!(
                "shell:{:016x}:{}",
                fnv1a64(command.as_bytes()),
                command.len()
            )
        }
        ActionCommand::FillSecret {
            target,
            slot,
            origin,
        } => {
            format!("fill_secret:{target}:{}:{origin}", slot.as_str())
        }
        ActionCommand::Screenshot => "screenshot".into(),
        ActionCommand::Say { text } => format!("say:{:016x}", fnv1a64(text.as_bytes())),
        ActionCommand::Note { text } => format!("note:{:016x}", fnv1a64(text.as_bytes())),
        ActionCommand::Done { summary } => format!("done:{:016x}", fnv1a64(summary.as_bytes())),
        ActionCommand::Fail { reason } => format!("fail:{:016x}", fnv1a64(reason.as_bytes())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complexity_classifier_scales_initial_budget() {
        assert_eq!(
            classify_task_complexity("click @e2"),
            TaskComplexity::Simple
        );
        assert_eq!(TaskComplexity::Simple.initial_turns(), 4);

        assert_eq!(
            classify_task_complexity("open Directory then search for Jev"),
            TaskComplexity::Moderate
        );
        assert_eq!(TaskComplexity::Moderate.initial_turns(), 8);

        assert_eq!(
            classify_task_complexity(
                "open Settings then check billing; verify status; compare plan"
            ),
            TaskComplexity::Deep
        );
        assert_eq!(TaskComplexity::Deep.initial_turns(), 12);
    }

    #[test]
    fn adaptive_budget_extends_on_progress_and_clamps_to_absolute_max() {
        let budget = AdaptiveBudget::new(2, 999, 3, 999_999, 3);
        assert_eq!(budget.hard_max_turns, ABSOLUTE_MAX_TURNS);
        assert_eq!(budget.max_context_tokens, ABSOLUTE_MAX_CONTEXT_TOKENS);
        assert_eq!(budget.allocated_turns, 2);

        let mut capped = AdaptiveBudget::new(2, 5, 2, 10_000, 3);
        assert_eq!(
            capped.evaluate_turn_end(
                1,
                InputMode::Background,
                true,
                false,
                true,
                vec!["a".into()]
            ),
            BudgetDecision::Continue
        );
        assert_eq!(
            capped.evaluate_turn_end(
                2,
                InputMode::Background,
                true,
                false,
                true,
                vec!["b".into()]
            ),
            BudgetDecision::Extended {
                previous_limit: 2,
                new_limit: 4,
                reason: "sustained progress within hard budget".into(),
            }
        );
        assert_eq!(capped.extensions_used, 1);
        assert_eq!(
            capped.evaluate_turn_end(
                4,
                InputMode::Background,
                true,
                false,
                true,
                vec!["c".into()]
            ),
            BudgetDecision::Extended {
                previous_limit: 4,
                new_limit: 5,
                reason: "sustained progress within hard budget".into(),
            }
        );
        assert_eq!(
            capped.evaluate_turn_end(
                5,
                InputMode::Background,
                true,
                false,
                true,
                vec!["d".into()]
            ),
            BudgetDecision::Stop(StopReason::TurnBudgetExhausted)
        );
    }

    #[test]
    fn adaptive_budget_stops_on_stagnation_and_context_limit() {
        let mut stag = AdaptiveBudget::new(4, 12, 2, 10_000, 2);
        assert_eq!(
            stag.evaluate_turn_end(
                1,
                InputMode::DryRun,
                false,
                false,
                false,
                vec!["click:@e1".into()]
            ),
            BudgetDecision::Continue
        );
        assert_eq!(
            stag.evaluate_turn_end(
                2,
                InputMode::DryRun,
                false,
                false,
                false,
                vec!["click:@e1".into()]
            ),
            BudgetDecision::Continue
        );
        assert_eq!(
            stag.evaluate_turn_end(
                3,
                InputMode::DryRun,
                false,
                false,
                false,
                vec!["click:@e1".into()]
            ),
            BudgetDecision::Stop(StopReason::StagnationLimitReached)
        );

        let mut ctx = AdaptiveBudget::new(4, 12, 2, 500, 3);
        assert!(!ctx.record_context_tokens(300));
        assert!(!ctx.should_compact_history());
        assert!(!ctx.record_context_tokens(120));
        assert!(ctx.should_compact_history());
        assert!(ctx.record_context_tokens(100));
        assert_eq!(
            ctx.evaluate_turn_end(
                1,
                InputMode::Background,
                true,
                false,
                true,
                vec!["a".into()]
            ),
            BudgetDecision::Stop(StopReason::ContextLimitReached)
        );

        let mut unbounded =
            AdaptiveBudget::new(4, 12, 2, 500, 3).with_context_limit_enforced(false);
        assert!(!unbounded.record_context_tokens(50_000));
        assert!(unbounded.should_compact_history());
        assert_eq!(
            unbounded.evaluate_turn_end(1, InputMode::Drive, true, false, true, vec!["a".into()]),
            BudgetDecision::Continue
        );
    }

    #[test]
    fn step_compaction_folds_earlier_counts_accurately_and_signature_redacts_text() {
        let mut steps = (1..=26).map(|i| format!("step-{i}")).collect::<Vec<_>>();
        compact_steps(&mut steps, COMPACT_KEEP_STEPS);
        assert_eq!(steps.len(), COMPACT_KEEP_STEPS + 1);
        assert_eq!(steps[0], "[+18 earlier steps]");
        steps.extend((27..=35).map(|i| format!("step-{i}")));
        compact_steps(&mut steps, COMPACT_KEEP_STEPS);
        assert_eq!(steps.len(), COMPACT_KEEP_STEPS + 1);
        assert_eq!(steps[0], "[+27 earlier steps]");

        let sig = command_signature(&ActionCommand::TypeRef {
            target_ref: "@e1".into(),
            text: "super-secret-password".into(),
        });
        assert!(!sig.contains("super-secret-password"));
    }
}
