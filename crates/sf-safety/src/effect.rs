use sf_protocol::EffectClass;

struct Vocabulary {
    class: EffectClass,
    fragments: &'static [&'static str],
    words: &'static [&'static str],
}

const VOCABULARY: [Vocabulary; 7] = [
    Vocabulary {
        class: EffectClass::Delete,
        fragments: &["delete", "remove", "erase", "terminate", "삭제"],
        words: &[],
    },
    Vocabulary {
        class: EffectClass::Pay,
        fragments: &[
            "buy", "purchase", "pay", "transfer", "결제", "송금", "이체", "구매",
        ],
        words: &["checkout", "check out", "wire"],
    },
    Vocabulary {
        class: EffectClass::Send,
        fragments: &["send", "submit", "전송", "발송"],
        words: &[],
    },
    Vocabulary {
        class: EffectClass::Publish,
        fragments: &["publish", "deploy", "게시", "배포", "등록"],
        words: &["post"],
    },
    Vocabulary {
        class: EffectClass::Install,
        fragments: &["install", "uninstall", "설치"],
        words: &[],
    },
    Vocabulary {
        class: EffectClass::SignIn,
        fragments: &[
            "sign in",
            "sign-in",
            "signin",
            "log in",
            "login",
            "authorize",
            "passkey",
            "로그인",
            "인증",
            "승인",
        ],
        words: &[],
    },
    Vocabulary {
        class: EffectClass::Settings,
        fragments: &["revoke", "permissions", "권한", "설정 변경", "설정 저장"],
        words: &["grant"],
    },
];

const DESCRIPTIVE_SUFFIXES: [&str; 6] = ["된", "됨", "됐", "되", "한", "했"];

pub(crate) fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('’', "'")
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|word| word.trim_matches('\''))
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(crate) fn word_matches(word: &str, term: &str) -> bool {
    if term.is_ascii() {
        return word == term;
    }
    word.strip_prefix(term)
        .is_some_and(|suffix| !DESCRIPTIVE_SUFFIXES.iter().any(|d| suffix.starts_with(d)))
}

pub(crate) fn mentions(text: &[String], term: &str) -> bool {
    let term = words(term);
    !term.is_empty()
        && text
            .windows(term.len())
            .any(|window| window.iter().zip(&term).all(|(w, t)| word_matches(w, t)))
}

impl Vocabulary {
    fn named_in(&self, text: &[String]) -> bool {
        self.fragments
            .iter()
            .chain(self.words)
            .any(|term| mentions(text, term))
    }
}

pub(crate) fn names_class(text: &[String], class: EffectClass) -> bool {
    VOCABULARY
        .iter()
        .any(|entry| entry.class == class && entry.named_in(text))
}

pub(crate) fn names_any_class(text: &[String]) -> bool {
    VOCABULARY.iter().any(|entry| entry.named_in(text))
}

pub fn classify_effect_label(label: &str) -> Option<EffectClass> {
    let lower = label.to_ascii_lowercase();
    let tokens = words(label);
    VOCABULARY
        .iter()
        .find(|entry| {
            entry.fragments.iter().any(|f| lower.contains(f))
                || entry.words.iter().any(|w| mentions(&tokens, w))
        })
        .map(|entry| entry.class)
}
