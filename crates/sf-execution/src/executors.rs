use anyhow::{Result, bail};
use sf_protocol::SecretSlot;
use std::{collections::VecDeque, process::Command, sync::Mutex};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserAction {
    Open {
        url: String,
    },
    Click {
        selector: String,
    },
    Fill {
        selector: String,
        text: String,
    },
    FillSecret {
        selector: String,
        slot: SecretSlot,
        origin: String,
    },
    Read {
        selector: String,
    },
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
            shell.creation_flags(CREATE_NO_WINDOW);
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
            (None, BrowserAction::FillSecret { .. }) => bail!("secret filler is not configured"),
            (None, action) => Ok(StepReceipt::success(format!("{action:?}"))),
        }
    }
}
