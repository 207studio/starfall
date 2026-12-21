use anyhow::{Result, bail};
use sf_protocol::StepProfile;
use std::{
    collections::VecDeque,
    process::Command,
    sync::Mutex,
};

const BROWSER_MARKERS: [&str; 7] = [
    "http://",
    "https://",
    "browser",
    "tab",
    "dom",
    "웹",
    "브라우저",
];

const SHELL_MARKERS: [&str; 11] = [
    "cargo ",
    "git ",
    "npm ",
    "ls ",
    "cat ",
    "shell",
    "terminal",
    "파일",
    "빌드",
    "테스트",
    "터미널",
];

const GUI_PROMPT: &str = "Profile: gui. Tools: click @eN, focus @eN, type @eN \"text\", press KEY+KEY, wait MS, done \"summary\". Use visible refs only.";
const BROWSER_PROMPT: &str = "Profile: browser. Tools: open \"url\", click \"selector\", fill \"selector\" \"text\", read \"selector\", done \"summary\". Act on the DOM only. Reply with tool lines only.";
const SHELL_PROMPT: &str = "Profile: shell. Tools: run \"command\", done \"summary\". One command per line. Reply with tool lines only.";

pub fn classify_step_profile(task: &str, explicit: Option<StepProfile>) -> StepProfile {
    if let Some(profile) = explicit {
        return profile;
    }
    let task = task.to_lowercase();
    let mentions = |markers: &[&str]| markers.iter().any(|marker| task.contains(marker));
    if mentions(&BROWSER_MARKERS) {
        StepProfile::Browser
    } else if mentions(&SHELL_MARKERS) {
        StepProfile::Shell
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
pub enum BrowserAction {
    Open { url: String },
    Click { selector: String },
    Fill { selector: String, text: String },
    Read { selector: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileStep {
    Shell { command: String },
    Browser(BrowserAction),
    Done { summary: String },
}

impl ProfileStep {
    pub fn describe(&self) -> String {
        match self {
            Self::Shell { command } => format!("run {command:?}"),
            Self::Browser(BrowserAction::Open { url }) => format!("open {url:?}"),
            Self::Browser(BrowserAction::Click { selector }) => format!("click {selector:?}"),
            Self::Browser(BrowserAction::Fill { selector, .. }) => format!("fill {selector:?}"),
            Self::Browser(BrowserAction::Read { selector }) => format!("read {selector:?}"),
            Self::Done { summary } => format!("done {summary:?}"),
        }
    }

    pub fn verb(&self) -> &'static str {
        match self {
            Self::Shell { .. } => "run",
            Self::Browser(BrowserAction::Open { .. }) => "open",
            Self::Browser(BrowserAction::Click { .. }) => "click",
            Self::Browser(BrowserAction::Fill { .. }) => "fill",
            Self::Browser(BrowserAction::Read { .. }) => "read",
            Self::Done { .. } => "done",
        }
    }

    pub fn guarded_text(&self) -> Option<&str> {
        match self {
            Self::Shell { command } => Some(command),
            Self::Browser(BrowserAction::Fill { text, .. }) => Some(text),
            Self::Browser(BrowserAction::Open { url }) => Some(url),
            Self::Done { summary } => Some(summary),
            Self::Browser(_) => None,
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
            let mut args = arguments(rest).into_iter();
            let first = args.next()?;
            Some(match (profile, verb.to_ascii_lowercase().as_str()) {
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepReceipt {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub output: String,
    pub state_hash: String,
    pub receipt: Option<String>,
}

impl StepReceipt {
    pub fn success(output: impl Into<String>) -> Self {
        let output = output.into();
        Self {
            ok: true,
            exit_code: Some(0),
            state_hash: fingerprint(&output),
            output,
            receipt: None,
        }
    }

    pub fn failure(exit_code: i32, output: impl Into<String>) -> Self {
        let output = output.into();
        Self {
            ok: false,
            exit_code: Some(exit_code),
            state_hash: fingerprint(&output),
            output,
            receipt: None,
        }
    }

    pub fn with_receipt(mut self, receipt: impl Into<String>) -> Self {
        self.receipt = Some(receipt.into());
        self
    }
}

pub fn fingerprint(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |acc, byte| {
        (acc ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

pub trait ShellExecutor: Send + Sync {
    fn run(&self, command: &str) -> Result<StepReceipt>;
}

pub trait BrowserExecutor: Send + Sync {
    fn perform(&self, action: &BrowserAction) -> Result<StepReceipt>;
}

#[derive(Debug, Clone, Default)]
pub struct LocalShellExecutor {
    pub cwd: Option<std::path::PathBuf>,
}

impl ShellExecutor for LocalShellExecutor {
    fn run(&self, command: &str) -> Result<StepReceipt> {
        let mut shell = if cfg!(windows) {
            let mut shell = Command::new("cmd");
            shell.args(["/C", command]);
            shell
        } else {
            let mut shell = Command::new("/bin/sh");
            shell.args(["-c", command]);
            shell
        };
        if let Some(cwd) = &self.cwd {
            shell.current_dir(cwd);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            shell.creation_flags(sf_engine::CREATE_NO_WINDOW);
        }
        let out = shell.output()?;
        let mut output = String::from_utf8_lossy(&out.stdout).into_owned();
        output.push_str(&String::from_utf8_lossy(&out.stderr));
        let code = out.status.code().unwrap_or(-1);
        Ok(if out.status.success() {
            StepReceipt::success(output)
        } else {
            StepReceipt::failure(code, output)
        })
    }
}

#[derive(Default)]
pub struct MockShellExecutor {
    script: Mutex<VecDeque<StepReceipt>>,
    calls: Mutex<Vec<String>>,
}

impl MockShellExecutor {
    pub fn new(script: impl IntoIterator<Item = StepReceipt>) -> Self {
        Self {
            script: Mutex::new(script.into_iter().collect()),
            calls: Mutex::default(),
        }
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl ShellExecutor for MockShellExecutor {
    fn run(&self, command: &str) -> Result<StepReceipt> {
        self.calls.lock().unwrap().push(command.to_owned());
        Ok(self
            .script
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| StepReceipt::success(command)))
    }
}

#[derive(Default)]
pub struct MockBrowserExecutor {
    script: Mutex<VecDeque<StepReceipt>>,
    calls: Mutex<Vec<BrowserAction>>,
}

impl MockBrowserExecutor {
    pub fn new(script: impl IntoIterator<Item = StepReceipt>) -> Self {
        Self {
            script: Mutex::new(script.into_iter().collect()),
            calls: Mutex::default(),
        }
    }

    pub fn calls(&self) -> Vec<BrowserAction> {
        self.calls.lock().unwrap().clone()
    }
}

impl BrowserExecutor for MockBrowserExecutor {
    fn perform(&self, action: &BrowserAction) -> Result<StepReceipt> {
        self.calls.lock().unwrap().push(action.clone());
        let scripted = self.script.lock().unwrap().pop_front();
        match (scripted, action) {
            (Some(receipt), _) => Ok(receipt),
            (None, BrowserAction::Open { url }) if url.is_empty() => bail!("Empty url"),
            (None, action) => Ok(StepReceipt::success(format!("{action:?}"))),
        }
    }
}
