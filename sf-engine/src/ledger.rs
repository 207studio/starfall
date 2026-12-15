use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct TokenLedger {
    pub starfall_tokens: usize,
    pub freefall_baseline_tokens: usize,
    pub skydive_1fps_tokens: usize,
    pub skydive_5fps_tokens: usize,
    #[serde(default)]
    elapsed_ms: u64,
}

impl TokenLedger {
    pub fn record_turn(&mut self, tokens: usize, elapsed_ms: u64) {
        self.starfall_tokens = self.starfall_tokens.saturating_add(tokens);
        self.freefall_baseline_tokens = self.freefall_baseline_tokens.saturating_add(1400);
        self.elapsed_ms = self.elapsed_ms.saturating_add(elapsed_ms);
        let video = |rate: u128| {
            usize::try_from(u128::from(self.elapsed_ms) * rate / 1000).unwrap_or(usize::MAX)
        };
        self.skydive_1fps_tokens = video(1200);
        self.skydive_5fps_tokens = video(4800);
    }

    pub fn tokens_saved(&self) -> usize {
        self.freefall_baseline_tokens
            .saturating_sub(self.starfall_tokens)
    }

    pub fn savings_ratio(&self) -> f64 {
        self.tokens_saved() as f64 / self.freefall_baseline_tokens.max(1) as f64
    }
}

pub fn estimate_text_tokens(text: &str) -> usize {
    text.len().div_ceil(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_time_accumulates_before_rounding() {
        let mut ledger = TokenLedger::default();
        assert_eq!(ledger.savings_ratio(), 0.0);
        ledger.record_turn(100, 123);
        ledger.record_turn(180, 1377);
        assert_eq!(ledger.starfall_tokens, 280);
        assert_eq!(ledger.freefall_baseline_tokens, 2800);
        assert_eq!(ledger.skydive_1fps_tokens, 1800);
        assert_eq!(ledger.skydive_5fps_tokens, 7200);
        assert_eq!(ledger.savings_ratio(), 0.9);
        ledger.record_turn(usize::MAX, u64::MAX);
        assert_eq!(ledger.tokens_saved(), 0);
    }

    #[test]
    fn text_estimates_round_up_by_byte() {
        assert_eq!(estimate_text_tokens(""), 0);
        assert_eq!(estimate_text_tokens("1234"), 1);
        assert_eq!(estimate_text_tokens("hello"), 2);
        assert_eq!(estimate_text_tokens("안녕"), 2);
    }
}
