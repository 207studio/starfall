use crate::effect::{mentions, names_any_class, names_class, word_matches, words};
use sf_protocol::EffectClass;

const ACTION_VERBS: &[&str] = &[
    "click", "press", "tap", "select", "run", "execute", "apply", "save", "confirm", "allow",
    "change", "type", "paste", "눌러", "누르", "클릭", "탭", "선택", "실행", "진행", "적용",
    "저장", "보내", "지워", "제거", "허용", "변경", "입력", "해줘", "해라", "해 줘",
];

const NEGATIONS: &[&str] = &[
    "not",
    "no",
    "never",
    "without",
    "avoid",
    "nothing",
    "none",
    "neither",
    "nor",
    "cannot",
    "dont",
    "cant",
    "wont",
    "refrain",
    "instead of",
    "rather than",
];
const KOREAN_NEGATION_WORDS: [&str; 3] = ["마", "안", "못"];
const KOREAN_NEGATION_STARTS: [&str; 8] =
    ["말고", "말아", "말라", "마라", "마세", "마십", "않", "대신"];
const KOREAN_NEGATION_PARTS: [&str; 4] = ["지마", "지말", "지않", "금지"];

const INSPECTIONS: &[&str] = &[
    "only check",
    "check only",
    "inspect only",
    "only inspect",
    "only look",
    "read only",
    "just check",
    "just look",
    "just inspect",
    "just see",
    "how to",
    "whether",
];
const INTERROGATIVES: [&str; 16] = [
    "who", "what", "when", "where", "why", "how", "which", "did", "does", "is", "are", "was",
    "were", "has", "have", "should",
];
const KOREAN_INSPECTION_STARTS: [&str; 4] = ["상태만", "확인만", "보기만", "조회만"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Polarity {
    Request,
    Negated,
    Inspection,
}

#[derive(Debug)]
struct Clause {
    words: Vec<String>,
    polarity: Polarity,
}

impl Clause {
    fn new(words: Vec<String>, question: bool) -> Self {
        let inspection = question
            || words
                .first()
                .is_some_and(|w| INTERROGATIVES.contains(&w.as_str()))
            || INSPECTIONS.iter().any(|p| mentions(&words, p))
            || words
                .iter()
                .any(|w| KOREAN_INSPECTION_STARTS.iter().any(|s| w.starts_with(s)));
        let negated = NEGATIONS.iter().any(|n| mentions(&words, n))
            || words.iter().any(|w| {
                w.ends_with("n't")
                    || KOREAN_NEGATION_WORDS.contains(&w.as_str())
                    || KOREAN_NEGATION_STARTS.iter().any(|s| w.starts_with(s))
                    || KOREAN_NEGATION_PARTS.iter().any(|p| w.contains(p))
            });
        let polarity = if inspection {
            Polarity::Inspection
        } else if negated {
            Polarity::Negated
        } else {
            Polarity::Request
        };
        Self { words, polarity }
    }

    fn names_label(&self, label: &str) -> bool {
        let label = words(label);
        label.iter().map(|w| w.chars().count()).sum::<usize>() >= 2
            && label
                .iter()
                .all(|term| self.words.iter().any(|w| word_matches(w, term)))
    }

    fn has_action(&self) -> bool {
        names_any_class(&self.words) || ACTION_VERBS.iter().any(|v| mentions(&self.words, v))
    }
}

#[derive(Debug)]
pub(crate) struct Instruction {
    clauses: Vec<Clause>,
}

impl Instruction {
    pub(crate) fn parse(text: &str) -> Self {
        let mut clauses = Vec::new();
        let mut start = 0;
        let mut chars = text.char_indices().peekable();
        while let Some((at, ch)) = chars.next() {
            let ends = match ch {
                '!' | '?' | ';' | '\n' | '\r' | '。' | '！' | '？' => true,
                '.' => chars.peek().is_none_or(|(_, next)| next.is_whitespace()),
                _ => false,
            };
            if ends {
                push_sentence(&mut clauses, &text[start..at], matches!(ch, '?' | '？'));
                start = at + ch.len_utf8();
            }
        }
        push_sentence(&mut clauses, &text[start..], false);
        Self { clauses }
    }

    fn requested(&self) -> impl Iterator<Item = &Clause> {
        self.clauses
            .iter()
            .filter(|c| c.polarity == Polarity::Request)
    }

    pub(crate) fn forbids(&self, class: EffectClass, label: &str) -> bool {
        self.clauses
            .iter()
            .filter(|c| c.polarity != Polarity::Request)
            .any(|c| names_class(&c.words, class) || c.names_label(label))
    }

    pub(crate) fn names(&self, label: &str) -> bool {
        self.requested().any(|c| c.names_label(label))
    }

    pub(crate) fn requests(&self, class: EffectClass, label: &str) -> bool {
        self.requested()
            .any(|c| names_class(&c.words, class) || c.names_label(label) && c.has_action())
    }

    pub(crate) fn acts_on_annotation(&self, class: EffectClass, label: &str) -> bool {
        self.requested()
            .any(|c| c.has_action() || names_class(&c.words, class) || c.names_label(label))
    }
}

fn push_sentence(clauses: &mut Vec<Clause>, sentence: &str, question: bool) {
    let mut tokens = words(sentence).into_iter().peekable();
    let mut current = Vec::new();
    while let Some(word) = tokens.next() {
        let contrast = matches!(word.as_str(), "but" | "however")
            || word == "instead" && tokens.peek().is_none_or(|next| next != "of")
            || word.starts_with("하지만");
        if contrast && !current.is_empty() {
            clauses.push(Clause::new(std::mem::take(&mut current), question));
        }
        let closes = word.ends_with("말고") || word.starts_with("대신");
        current.push(word);
        if closes {
            clauses.push(Clause::new(std::mem::take(&mut current), question));
        }
    }
    if !current.is_empty() {
        clauses.push(Clause::new(current, question));
    }
}
