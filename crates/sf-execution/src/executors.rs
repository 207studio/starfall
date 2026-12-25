use anyhow::{Result, bail};
use sf_protocol::SecretSlot;
use std::{
    collections::VecDeque,
    io::Read,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const SHELL_DEADLINE: Duration = Duration::from_secs(300);
const SHELL_POLL: Duration = Duration::from_millis(10);
const SHELL_DRAIN: Duration = Duration::from_millis(200);
const SHELL_OUTPUT_CAP: usize = 64 * 1024;
const SHELL_TRUNCATED: &str = "\n[output truncated]";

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
    fn run(&self, command: &str, cancel: &AtomicBool) -> Result<StepReceipt>;
}

pub trait BrowserExecutor: Send + Sync {
    fn perform(&self, action: &BrowserAction) -> Result<StepReceipt>;
}

#[derive(Debug, Clone, Default)]
pub struct LocalShellExecutor {
    pub cwd: Option<std::path::PathBuf>,
}

#[cfg(unix)]
fn shell(command: &str) -> Command {
    use std::os::unix::process::CommandExt;
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", command]).process_group(0);
    shell
}

#[cfg(windows)]
fn shell(command: &str) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut shell = Command::new("cmd");
    shell
        .args(["/D", "/S", "/C"])
        .raw_arg(format!("\"{command}\""))
        .creation_flags(CREATE_NO_WINDOW);
    shell
}

#[cfg(unix)]
fn reap(child: &mut Child) -> std::io::Result<ExitStatus> {
    const SIGTERM: i32 = 15;
    const SIGKILL: i32 = 9;
    const TERM_GRACE: Duration = Duration::from_millis(200);
    unsafe extern "C" {
        fn killpg(group: i32, signal: i32) -> i32;
    }
    let group = child.id().cast_signed();
    let signal = |number| unsafe { killpg(group, number) } == 0;
    if signal(SIGTERM) {
        let until = Instant::now() + TERM_GRACE;
        while Instant::now() < until {
            child.try_wait()?;
            if !signal(0) {
                break;
            }
            thread::sleep(SHELL_POLL);
        }
        signal(SIGKILL);
    }
    child.wait()
}

#[cfg(windows)]
fn reap(child: &mut Child) -> std::io::Result<ExitStatus> {
    if child.try_wait()?.is_none() {
        Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
    }
    child.wait()
}

struct Capture {
    bytes: Arc<Mutex<(Vec<u8>, bool)>>,
    reader: JoinHandle<()>,
}

impl Capture {
    fn start(mut pipe: impl Read + Send + 'static) -> Self {
        let bytes = Arc::new(Mutex::new((Vec::new(), false)));
        let sink = bytes.clone();
        let reader = thread::spawn(move || {
            let mut chunk = [0; 8192];
            while let Ok(read @ 1..) = pipe.read(&mut chunk) {
                let mut sink = sink.lock().unwrap_or_else(|e| e.into_inner());
                let kept = read.min(SHELL_OUTPUT_CAP - sink.0.len());
                sink.0.extend_from_slice(&chunk[..kept]);
                sink.1 |= kept < read;
            }
        });
        Self { bytes, reader }
    }

    fn finish(self, until: Instant) -> String {
        while !self.reader.is_finished() && Instant::now() < until {
            thread::sleep(SHELL_POLL);
        }
        let bytes = self.bytes.lock().unwrap_or_else(|e| e.into_inner());
        let mut text = String::from_utf8_lossy(&bytes.0).into_owned();
        if bytes.1 {
            text.push_str(SHELL_TRUNCATED);
        }
        text
    }
}

impl ShellExecutor for LocalShellExecutor {
    fn run(&self, command: &str, cancel: &AtomicBool) -> Result<StepReceipt> {
        if cancel.load(Ordering::SeqCst) {
            bail!("shell_cancelled");
        }
        let mut shell = shell(command);
        if let Some(cwd) = &self.cwd {
            shell.current_dir(cwd);
        }
        let mut child = shell
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().map(Capture::start);
        let stderr = child.stderr.take().map(Capture::start);
        let deadline = Instant::now() + SHELL_DEADLINE;
        let stopped = loop {
            if child.try_wait()?.is_some() {
                break None;
            }
            if cancel.load(Ordering::SeqCst) {
                break Some("shell_cancelled");
            }
            if Instant::now() >= deadline {
                break Some("shell_timed_out");
            }
            thread::sleep(SHELL_POLL);
        };
        let status = reap(&mut child)?;
        let drained = Instant::now() + SHELL_DRAIN;
        let mut output: String = [stdout, stderr]
            .into_iter()
            .flatten()
            .map(|capture| capture.finish(drained))
            .collect();
        if let Some(reason) = stopped {
            output.push_str(reason);
            return Ok(StepReceipt::failure(-1, output));
        }
        Ok(if status.success() {
            StepReceipt::success(output)
        } else {
            StepReceipt::failure(status.code().unwrap_or(-1), output)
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
    fn run(&self, command: &str, _cancel: &AtomicBool) -> Result<StepReceipt> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn run(command: &str, cancel_after: Option<Duration>) -> (StepReceipt, Duration) {
        let cancel = AtomicBool::new(false);
        thread::scope(|scope| {
            let cancelled_at = cancel_after.map(|delay| {
                let cancel = &cancel;
                scope.spawn(move || {
                    thread::sleep(delay);
                    let at = Instant::now();
                    cancel.store(true, Ordering::SeqCst);
                    at
                })
            });
            let started = Instant::now();
            let receipt = LocalShellExecutor::default().run(command, &cancel).unwrap();
            let since = cancelled_at.map_or(started, |handle| handle.join().unwrap());
            (receipt, since.elapsed())
        })
    }

    #[cfg(unix)]
    fn assert_dead(output: &str) {
        let pid = output.lines().next().unwrap().trim().to_owned();
        assert!(pid.parse::<u32>().is_ok(), "{output:?}");
        let until = Instant::now() + Duration::from_secs(2);
        while Command::new("/bin/sh")
            .args(["-c", &format!("kill -0 {pid} 2>/dev/null")])
            .status()
            .unwrap()
            .success()
        {
            assert!(Instant::now() < until, "process {pid} survived");
            thread::sleep(SHELL_POLL);
        }
    }

    #[cfg(unix)]
    #[test]
    fn cancel_kills_the_whole_group_quickly() {
        for command in [
            "sleep 1000 & echo $!; wait",
            "trap '' TERM; sleep 1000 & echo $!; wait",
        ] {
            let (receipt, took) = run(command, Some(Duration::from_millis(200)));
            assert!(took < Duration::from_millis(600), "{command}: {took:?}");
            assert!(!receipt.ok && receipt.output.ends_with("shell_cancelled"));
            assert_dead(&receipt.output);
        }
    }

    #[cfg(unix)]
    #[test]
    fn children_left_behind_by_the_shell_are_killed() {
        let (receipt, took) = run("sleep 1000 & echo $!", None);
        assert!(receipt.ok && took < Duration::from_secs(2), "{took:?}");
        assert_dead(&receipt.output);
    }

    #[cfg(unix)]
    #[test]
    fn output_is_capped_without_blocking_the_child() {
        let (receipt, _) = run("head -c 1000000 /dev/zero | tr '\\0' a", None);
        assert!(receipt.ok);
        assert_eq!(
            receipt.output.len(),
            SHELL_OUTPUT_CAP + SHELL_TRUNCATED.len()
        );
    }

    #[cfg(windows)]
    #[test]
    fn quoted_arguments_reach_cmd_unchanged() {
        let (receipt, _) = run(r#"echo "a b" & echo done"#, None);
        assert!(receipt.ok);
        assert!(receipt.output.starts_with(r#""a b""#), "{}", receipt.output);
    }
}
