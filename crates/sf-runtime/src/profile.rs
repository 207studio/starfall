pub use sf_execution::{
    BrowserAction, BrowserExecutor, LocalShellExecutor, MockBrowserExecutor, MockShellExecutor,
    ShellExecutor, StepReceipt, fingerprint,
};
use sf_protocol::{ActionCommand, MouseButton, SecretSlot, StepProfile};

const URL_PREFIXES: [&str; 2] = ["http://", "https://"];
const BROWSER_WORDS: [&str; 3] = ["browser", "tab", "dom"];
const BROWSER_STEMS: [&str; 2] = ["웹", "브라우저"];

const GUI_PROMPT: &str = "Profile: gui. Tools: click @eN, focus @eN, type @eN \"text\", fill_secret @eN SLOT \"origin\", press KEY+KEY, wait MS, done \"summary\". Use visible refs only.";
const BROWSER_PROMPT: &str = "Profile: browser. Tools: open \"url\", click \"selector\", fill \"selector\" \"text\", fill_secret \"selector\" SLOT \"origin\", read \"selector\", ask_user \"reason\", done \"summary\". Act on the DOM only. Use ask_user for a CAPTCHA, a payment, or a sign-in or 2FA step that fill_secret cannot complete. Reply with tool lines only.";
const SHELL_PROMPT: &str = "Profile: shell. Tools: run \"command\", ask_user \"reason\", done \"summary\". Use ask_user when only the person can complete a step. One command per line. Reply with tool lines only.";

pub fn classify_step_profile(task: &str, explicit: Option<StepProfile>) -> StepProfile {
    if let Some(profile) = explicit {
        return profile;
    }
    let task = task.to_lowercase();
    let browser = URL_PREFIXES.iter().any(|prefix| task.contains(prefix))
        || task
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| BROWSER_WORDS.contains(&word))
        || task
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| BROWSER_STEMS.iter().any(|stem| word.starts_with(stem)));
    if browser {
        StepProfile::Browser
    } else {
        StepProfile::Gui
    }
}

pub fn profile_tool_prompt(profile: StepProfile) -> &'static str {
    match profile {
        StepProfile::Gui => GUI_PROMPT,
        StepProfile::Browser => BROWSER_PROMPT,
        StepProfile::Shell => SHELL_PROMPT,
    }
}

pub fn requires_display_lock(profile: StepProfile) -> bool {
    profile == StepProfile::Gui
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileStep {
    Shell { command: String },
    Browser(BrowserAction),
    AskUser { prompt: String },
    Done { summary: String },
}

impl ProfileStep {
    pub fn describe(&self) -> String {
        match self {
            Self::Shell { command } => format!("run {command:?}"),
            Self::Browser(BrowserAction::Open { url }) => format!("open {url:?}"),
            Self::Browser(BrowserAction::Click { selector }) => format!("click {selector:?}"),
            Self::Browser(BrowserAction::Fill { selector, .. }) => format!("fill {selector:?}"),
            Self::Browser(BrowserAction::FillSecret {
                selector,
                slot,
                origin,
            }) => format!("fill_secret {selector:?} {} {origin:?}", slot.as_str()),
            Self::Browser(BrowserAction::Read { selector }) => format!("read {selector:?}"),
            Self::AskUser { prompt } => format!("ask_user {prompt:?}"),
            Self::Done { summary } => format!("done {summary:?}"),
        }
    }

    pub fn verb(&self) -> &'static str {
        match self {
            Self::Shell { .. } => "run",
            Self::Browser(BrowserAction::Open { .. }) => "open",
            Self::Browser(BrowserAction::Click { .. }) => "click",
            Self::Browser(BrowserAction::Fill { .. }) => "fill",
            Self::Browser(BrowserAction::FillSecret { .. }) => "fill_secret",
            Self::Browser(BrowserAction::Read { .. }) => "read",
            Self::AskUser { .. } => "ask_user",
            Self::Done { .. } => "done",
        }
    }

    pub fn guarded_text(&self) -> Option<&str> {
        match self {
            Self::Shell { command } => Some(command),
            Self::Browser(BrowserAction::Click { selector }) => Some(selector),
            Self::Browser(BrowserAction::Fill { text, .. }) => Some(text),
            Self::Browser(BrowserAction::Open { url }) => Some(url),
            Self::AskUser { prompt } => Some(prompt),
            Self::Done { summary } => Some(summary),
            Self::Browser(_) => None,
        }
    }

    pub fn safety_command(&self) -> ActionCommand {
        match self {
            Self::Shell { command } => ActionCommand::Shell {
                command: command.clone(),
            },
            Self::Browser(BrowserAction::Open { url }) => {
                ActionCommand::OpenUrl { url: url.clone() }
            }
            Self::Browser(BrowserAction::Click { selector }) => ActionCommand::ClickTarget {
                target: selector.clone(),
                button: MouseButton::Left,
                count: 1,
            },
            Self::Browser(BrowserAction::Fill { selector, text }) => ActionCommand::TypeTarget {
                target: selector.clone(),
                text: text.clone(),
            },
            Self::Browser(BrowserAction::FillSecret {
                selector,
                slot,
                origin,
            }) => ActionCommand::FillSecret {
                target: selector.clone(),
                slot: *slot,
                origin: origin.clone(),
            },
            Self::Browser(BrowserAction::Read { selector }) => ActionCommand::Note {
                text: selector.clone(),
            },
            Self::AskUser { prompt } => ActionCommand::AskUser {
                prompt: prompt.clone(),
            },
            Self::Done { summary } => ActionCommand::Done {
                summary: summary.clone(),
            },
        }
    }
}

fn arguments(rest: &str) -> Vec<String> {
    let rest = rest.trim();
    let parsed: Vec<String> = serde_json::Deserializer::from_str(rest)
        .into_iter::<String>()
        .map_while(Result::ok)
        .collect();
    if parsed.is_empty() && !rest.is_empty() && !rest.starts_with('"') {
        vec![rest.to_owned()]
    } else {
        parsed
    }
}

pub fn parse_profile_steps(profile: StepProfile, answer: &str) -> Vec<ProfileStep> {
    answer
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let (verb, rest) = line.split_once(char::is_whitespace)?;
            let verb_lower = verb.to_ascii_lowercase();
            if profile == StepProfile::Browser && verb_lower == "fill_secret" {
                let mut args = arguments(rest).into_iter();
                let selector = args.next()?;
                let slot = SecretSlot::parse(&args.next()?)?;
                let origin = args.next()?;
                if selector.trim().is_empty() || origin.trim().is_empty() {
                    return None;
                }
                return Some(ProfileStep::Browser(BrowserAction::FillSecret {
                    selector,
                    slot,
                    origin,
                }));
            }
            let mut args = arguments(rest).into_iter();
            let first = args.next()?;
            Some(match (profile, verb_lower.as_str()) {
                (StepProfile::Browser | StepProfile::Shell, "ask_user") => {
                    if first.trim().is_empty() {
                        return None;
                    }
                    ProfileStep::AskUser { prompt: first }
                }
                (_, "done") => ProfileStep::Done { summary: first },
                (StepProfile::Shell, "run") => ProfileStep::Shell { command: first },
                (StepProfile::Browser, "open") => {
                    ProfileStep::Browser(BrowserAction::Open { url: first })
                }
                (StepProfile::Browser, "click") => {
                    ProfileStep::Browser(BrowserAction::Click { selector: first })
                }
                (StepProfile::Browser, "read") => {
                    ProfileStep::Browser(BrowserAction::Read { selector: first })
                }
                (StepProfile::Browser, "fill") => ProfileStep::Browser(BrowserAction::Fill {
                    selector: first,
                    text: args.next()?,
                }),
                _ => return None,
            })
        })
        .collect()
}
