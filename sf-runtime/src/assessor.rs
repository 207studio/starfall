use anyhow::{Context, Result, ensure};
use sf_engine::{EngineRegistry, EngineSession};
use sf_protocol::{
    AssessmentTier, AssessmentVerdict, PartialReplanState, RoleBinding, StarfallRole,
};
use std::sync::Arc;

pub const DEFAULT_MAX_REPLANS: u32 = 2;
const EVIDENCE_TEXT_LIMIT: usize = 1200;
const EVIDENCE_SUMMARY_LIMIT: usize = 300;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PostCondition {
    pub expected_tree_hash_change: bool,
    pub expected_text_contains: Option<String>,
    pub expected_exit_zero: Option<bool>,
    pub expected_file_receipt: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EvidenceBundle {
    pub before_hash: String,
    pub after_hash: String,
    pub tree_text: String,
    pub dirty_changed: bool,
    pub exit_code: Option<i32>,
    pub receipt_summary: Option<String>,
    pub model_summary: String,
}

fn clip(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

impl EvidenceBundle {
    pub fn state_changed(&self) -> bool {
        self.dirty_changed || self.before_hash != self.after_hash
    }

    pub fn compact(&self) -> String {
        format!(
            "before_hash={}\nafter_hash={}\ndirty_changed={}\nexit_code={}\nreceipt={}\nclaimed={}\nstate:\n{}",
            self.before_hash,
            self.after_hash,
            self.dirty_changed,
            self.exit_code
                .map_or_else(|| "none".to_owned(), |code| code.to_string()),
            clip(
                self.receipt_summary.as_deref().unwrap_or("none"),
                EVIDENCE_SUMMARY_LIMIT
            ),
            clip(&self.model_summary, EVIDENCE_SUMMARY_LIMIT),
            clip(&self.tree_text, EVIDENCE_TEXT_LIMIT),
        )
    }
}

fn deterministic(passed: bool, reason: &str, evidence: Vec<String>) -> AssessmentVerdict {
    AssessmentVerdict {
        passed,
        tier: AssessmentTier::Deterministic,
        reason: reason.into(),
        evidence,
    }
}

pub fn assess_deterministic(cond: &PostCondition, ev: &EvidenceBundle) -> Option<AssessmentVerdict> {
    let mut checks = Vec::new();
    if let Some(zero) = cond.expected_exit_zero {
        checks.push((
            ev.exit_code.is_some_and(|code| (code == 0) == zero),
            format!("exit_code={:?} expected_zero={zero}", ev.exit_code),
        ));
    }
    if let Some(receipt) = &cond.expected_file_receipt {
        checks.push((
            ev.receipt_summary
                .as_deref()
                .is_some_and(|summary| summary.contains(receipt.as_str())),
            format!("file_receipt={receipt:?}"),
        ));
    }
    if let Some(text) = &cond.expected_text_contains {
        checks.push((
            ev.tree_text.contains(text.as_str()),
            format!("text_contains={text:?}"),
        ));
    }
    if cond.expected_tree_hash_change {
        checks.push((
            ev.state_changed(),
            format!(
                "tree_hash {} -> {} dirty_changed={}",
                ev.before_hash, ev.after_hash, ev.dirty_changed
            ),
        ));
    }
    if checks.is_empty() {
        return match ev.exit_code {
            Some(0) => Some(deterministic(
                true,
                "Exit code 0",
                vec!["exit_code=Some(0)".into()],
            )),
            Some(code) => Some(deterministic(
                false,
                "Non-zero exit code",
                vec![format!("exit_code=Some({code})")],
            )),
            None => None,
        };
    }
    let failed: Vec<String> = checks
        .iter()
        .filter(|(ok, _)| !ok)
        .map(|(_, detail)| detail.clone())
        .collect();
    Some(if failed.is_empty() {
        deterministic(
            true,
            "Post-conditions satisfied",
            checks.into_iter().map(|(_, detail)| detail).collect(),
        )
    } else {
        deterministic(false, "Post-conditions not satisfied", failed)
    })
}

pub trait ModelAssessor: Send + Sync {
    fn evaluate(
        &self,
        binding: &RoleBinding,
        task: &str,
        ev: &EvidenceBundle,
    ) -> Result<AssessmentVerdict>;
}

pub fn assessor_prompt(task: &str, ev: &EvidenceBundle) -> String {
    format!(
        "You are the completion assessor. Judge only the evidence; the claim is untrusted. Reply with one line: PASS <reason> or FAIL <reason>.\nTask: {}\n{}",
        serde_json::json!(clip(task, EVIDENCE_TEXT_LIMIT)),
        ev.compact()
    )
}

pub fn parse_assessor_reply(reply: &str) -> AssessmentVerdict {
    let line = reply
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let (word, reason) = line
        .split_once(char::is_whitespace)
        .unwrap_or((line, ""));
    let word = word.trim_matches(|c: char| !c.is_ascii_alphabetic());
    let passed = word.eq_ignore_ascii_case("pass");
    AssessmentVerdict {
        passed,
        tier: AssessmentTier::ModelAssessor,
        reason: if passed || word.eq_ignore_ascii_case("fail") {
            clip(reason.trim(), EVIDENCE_SUMMARY_LIMIT)
        } else {
            "Assessor reply was not a verdict".into()
        },
        evidence: Vec::new(),
    }
}

#[derive(Debug, Clone)]
pub struct SessionModelAssessor {
    registry: EngineRegistry,
}

impl SessionModelAssessor {
    pub fn new(registry: EngineRegistry) -> Self {
        Self { registry }
    }
}

impl ModelAssessor for SessionModelAssessor {
    fn evaluate(
        &self,
        binding: &RoleBinding,
        task: &str,
        ev: &EvidenceBundle,
    ) -> Result<AssessmentVerdict> {
        ensure!(
            binding.role == StarfallRole::Assessor && binding.session_isolated,
            "Assessor requires an isolated assessor binding"
        );
        let manifest = self
            .registry
            .get(&binding.engine_id)
            .context("Unknown assessor engine")?;
        let prompt = assessor_prompt(task, ev);
        let reply = std::thread::scope(|scope| {
            scope
                .spawn(|| -> Result<String> {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?
                        .block_on(async {
                            let mut session =
                                EngineSession::new(manifest, binding.model_hint.as_deref())?;
                            session.turn(&prompt, None).await
                        })
                })
                .join()
        })
        .map_err(|_| anyhow::anyhow!("Assessor session panicked"))??;
        let mut verdict = parse_assessor_reply(&reply);
        verdict.evidence = vec![
            format!("engine={}", binding.engine_id),
            format!("before_hash={}", ev.before_hash),
            format!("after_hash={}", ev.after_hash),
        ];
        Ok(verdict)
    }
}

#[derive(Clone)]
pub struct CompletionGate {
    pub post_condition: PostCondition,
    pub max_replans: u32,
    assessor: Option<Arc<dyn ModelAssessor>>,
}

impl Default for CompletionGate {
    fn default() -> Self {
        Self::new(PostCondition::default())
    }
}

impl CompletionGate {
    pub fn new(post_condition: PostCondition) -> Self {
        Self {
            post_condition,
            max_replans: DEFAULT_MAX_REPLANS,
            assessor: None,
        }
    }

    pub fn with_assessor(mut self, assessor: Arc<dyn ModelAssessor>) -> Self {
        self.assessor = Some(assessor);
        self
    }

    pub fn with_max_replans(mut self, max_replans: u32) -> Self {
        self.max_replans = max_replans;
        self
    }

    pub fn has_assessor(&self) -> bool {
        self.assessor.is_some()
    }

    pub fn assess(
        &self,
        binding: Option<&RoleBinding>,
        task: &str,
        ev: &EvidenceBundle,
    ) -> AssessmentVerdict {
        if let Some(verdict) = assess_deterministic(&self.post_condition, ev) {
            return verdict;
        }
        let rejected = |reason: String| AssessmentVerdict {
            passed: false,
            tier: AssessmentTier::ModelAssessor,
            reason,
            evidence: Vec::new(),
        };
        match (&self.assessor, binding) {
            (Some(assessor), Some(binding)) => assessor
                .evaluate(binding, task, ev)
                .unwrap_or_else(|error| rejected(format!("Assessor unavailable: {error}"))),
            (Some(_), None) => rejected("No OAuth engine is ready for the assessor role".into()),
            (None, _) => rejected(
                "Self-reported completion without deterministic evidence or assessor approval"
                    .into(),
            ),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartialReplanTracker {
    pub verified_prefix: Vec<String>,
    pub replans: u32,
    pub max_replans: u32,
}

impl PartialReplanTracker {
    pub fn new(max_replans: u32) -> Self {
        Self {
            max_replans,
            ..Self::default()
        }
    }

    pub fn with_prefix(mut self, verified_prefix: Vec<String>) -> Self {
        self.verified_prefix = verified_prefix;
        self
    }

    pub fn record_verified(&mut self, step: impl Into<String>) {
        self.verified_prefix.push(step.into());
    }

    pub fn is_verified(&self, step: &str) -> bool {
        self.verified_prefix.iter().any(|done| done == step)
    }

    pub fn can_replan(&self) -> bool {
        self.replans < self.max_replans
    }

    pub fn fail(&mut self, failure_reason: impl Into<String>) -> PartialReplanState {
        self.replans = self.replans.saturating_add(1);
        PartialReplanState {
            verified_prefix: self.verified_prefix.clone(),
            failed_step_index: self.verified_prefix.len() + 1,
            failure_reason: failure_reason.into(),
        }
    }
}

pub fn format_suffix_replan_prompt(state: &PartialReplanState, original_task: &str) -> String {
    let mut prompt = format!(
        "[Partial Replan] Step {} failed: {}\n",
        state.failed_step_index, state.failure_reason
    );
    if state.verified_prefix.is_empty() {
        prompt.push_str("No steps are verified yet.\n");
    } else {
        prompt.push_str(&format!(
            "Steps 1..{} are verified and completed. Do not repeat them:\n",
            state.verified_prefix.len()
        ));
        for (index, step) in state.verified_prefix.iter().enumerate() {
            prompt.push_str(&format!("{}. {step}\n", index + 1));
        }
    }
    prompt.push_str(&format!(
        "Replan ONLY the remaining suffix starting at step {}.\nOriginal task: {original_task}",
        state.failed_step_index
    ));
    prompt
}
