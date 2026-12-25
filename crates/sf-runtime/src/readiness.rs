use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sf_protocol::PermissionState;
use std::path::{Path, PathBuf};
use std::sync::Mutex as StdMutex;
use std::time::{Duration, Instant};

pub const READINESS_TTL: Duration = Duration::from_secs(5);
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
pub const TAILSCALE_APP_BIN: &str = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";
pub const TAILSCALE_INSTALL_URL: &str = "https://tailscale.com/download/mac";
const TAILSCALE_CLI_PATHS: [&str; 3] = [
    "/opt/homebrew/bin/tailscale",
    "/usr/local/bin/tailscale",
    "/usr/bin/tailscale",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessState {
    Ready,
    Warning,
    Blocked,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessGroup {
    Permission,
    Away,
    Live,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadinessCheck {
    pub id: String,
    pub group: ReadinessGroup,
    pub state: ReadinessState,
    pub label: String,
    pub value: String,
    pub guidance: String,
    pub setting_pane: Option<String>,
    pub required_before_leaving: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StarfallReadiness {
    pub platform: String,
    pub screen_locked: bool,
    pub ready_for_live: bool,
    pub ready_for_away: bool,
    pub missing_count: usize,
    pub away_warning_count: usize,
    pub headline: String,
    pub action_note: String,
    pub checks: Vec<ReadinessCheck>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenLockDelay {
    Off,
    Immediate,
    Seconds(u32),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostProbeSnapshot {
    pub platform: String,
    pub screen_locked: bool,
    pub sleep_minutes: Option<u32>,
    pub display_sleep_minutes: Option<u32>,
    pub screen_lock_delay: ScreenLockDelay,
    pub screen_sharing_enabled: Option<bool>,
    pub tailscale_installed: bool,
    pub tailscale_running: Option<bool>,
}

impl HostProbeSnapshot {
    #[cfg(any(test, feature = "test-support", not(target_os = "macos")))]
    pub fn unprobed(platform: &str) -> Self {
        Self {
            platform: platform.to_owned(),
            screen_locked: false,
            sleep_minutes: None,
            display_sleep_minutes: None,
            screen_lock_delay: ScreenLockDelay::Unknown,
            screen_sharing_enabled: None,
            tailscale_installed: false,
            tailscale_running: None,
        }
    }
}

pub fn current_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    }
}

pub fn parse_pmset_output(raw: &str) -> (Option<u32>, Option<u32>) {
    let mut sleep = None;
    let mut display = None;
    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        let (Some(key), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Ok(minutes) = value.parse::<u32>() else {
            continue;
        };
        match key {
            "sleep" if sleep.is_none() => sleep = Some(minutes),
            "displaysleep" if display.is_none() => display = Some(minutes),
            _ => {}
        }
    }
    (sleep, display)
}

pub fn parse_screen_lock_status(raw: &str) -> ScreenLockDelay {
    let text = raw.to_ascii_lowercase();
    let Some(at) = text.find("screenlock") else {
        return ScreenLockDelay::Unknown;
    };
    let tail = &text[at + "screenlock".len()..];
    let tail = tail.lines().next().unwrap_or("").trim();
    if tail.starts_with("is off")
        || tail.starts_with("delay is off")
        || tail.starts_with("delay is never")
    {
        return ScreenLockDelay::Off;
    }
    if tail.starts_with("is immediate") || tail.starts_with("delay is immediate") {
        return ScreenLockDelay::Immediate;
    }
    let Some(rest) = tail.strip_prefix("delay is ") else {
        return ScreenLockDelay::Unknown;
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    match digits.parse::<u32>() {
        Ok(0) => ScreenLockDelay::Immediate,
        Ok(seconds) if rest[digits.len()..].trim_start().starts_with("second") => {
            ScreenLockDelay::Seconds(seconds)
        }
        _ => ScreenLockDelay::Unknown,
    }
}

fn launchctl_entry(raw: &str, service: &str) -> Option<bool> {
    let quoted = format!("\"{service}\"");
    raw.lines().find_map(|line| {
        let line = line.trim();
        let rest = line
            .strip_prefix(&quoted)?
            .trim_start()
            .strip_prefix("=>")?
            .trim();
        match rest {
            "enabled" | "false" => Some(true),
            "disabled" | "true" => Some(false),
            _ => None,
        }
    })
}

pub fn parse_launchctl_disabled(raw: &str) -> Option<bool> {
    if launchctl_entry(raw, "com.apple.RemoteManagement") == Some(true) {
        return Some(true);
    }
    launchctl_entry(raw, "com.apple.screensharing")
}

pub fn parse_tailscale_status_json(raw: &str) -> Option<bool> {
    let value: Value = serde_json::from_str(raw.trim()).ok()?;
    let state = value.get("BackendState")?.as_str()?.trim();
    if state.is_empty() {
        return None;
    }
    Some(state == "Running")
}

fn on_off(on: bool) -> &'static str {
    if on { "켜짐" } else { "꺼짐" }
}

struct CheckSpec<'a> {
    id: &'a str,
    group: ReadinessGroup,
    state: ReadinessState,
    label: &'a str,
    value: String,
    guidance: std::borrow::Cow<'a, str>,
    setting_pane: Option<&'a str>,
    required_before_leaving: bool,
}

const DEFAULT_HOST_APP: &str = "Starfall";

fn check(spec: CheckSpec<'_>) -> ReadinessCheck {
    ReadinessCheck {
        id: spec.id.to_owned(),
        group: spec.group,
        state: spec.state,
        label: spec.label.to_owned(),
        value: spec.value,
        guidance: if spec.state == ReadinessState::Ready {
            String::new()
        } else {
            spec.guidance.into_owned()
        },
        setting_pane: spec.setting_pane.map(str::to_owned),
        required_before_leaving: spec.required_before_leaving,
    }
}

fn korean_object_particle(word: &str) -> &'static str {
    let Some(last) = word.trim().chars().last() else {
        return "을";
    };
    let code = last as u32;
    if (0xAC00..=0xD7A3).contains(&code) {
        if (code - 0xAC00).is_multiple_of(28) {
            "를"
        } else {
            "을"
        }
    } else if matches!(last.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y') {
        "를"
    } else {
        "을"
    }
}

fn permission_checks(perms: &PermissionState, macos: bool, host_app: &str) -> Vec<ReadinessCheck> {
    let app = if host_app.trim().is_empty() {
        DEFAULT_HOST_APP
    } else {
        host_app.trim()
    };
    let obj = korean_object_particle(app);
    let pane = |id: &'static str| macos.then_some(id);
    vec![
        check(CheckSpec {
            id: "screen_recording",
            group: ReadinessGroup::Permission,
            state: if perms.screen_recording { ReadinessState::Ready } else { ReadinessState::Blocked },
            label: "화면 기록",
            value: on_off(perms.screen_recording).into(),
            guidance: if macos {
                format!("시스템 설정 > 개인정보 보호 및 보안 > 화면 기록에서 {app}{obj} 켜 주세요.")
            } else {
                format!("운영체제 설정에서 {app}의 화면 캡처를 허용해 주세요.")
            }
            .into(),
            setting_pane: pane("screen_recording"),
            required_before_leaving: true,
        }),
        check(CheckSpec {
            id: "accessibility",
            group: ReadinessGroup::Permission,
            state: if perms.accessibility { ReadinessState::Ready } else { ReadinessState::Blocked },
            label: "손쉬운 사용",
            value: on_off(perms.accessibility).into(),
            guidance: if macos {
                format!("시스템 설정 > 개인정보 보호 및 보안 > 손쉬운 사용에서 {app}{obj} 켜 주세요.")
            } else {
                format!("운영체제 설정에서 {app}의 접근성 제어를 허용해 주세요.")
            }
            .into(),
            setting_pane: pane("accessibility"),
            required_before_leaving: true,
        }),
        check(CheckSpec {
            id: "input_monitoring",
            group: ReadinessGroup::Permission,
            state: if perms.input_monitoring { ReadinessState::Ready } else { ReadinessState::Warning },
            label: "입력 모니터링",
            value: on_off(perms.input_monitoring).into(),
            guidance: if macos {
                format!("시스템 설정 > 개인정보 보호 및 보안 > 입력 모니터링에서 {app}{obj} 켜 두면 키 입력 제어가 안정적이에요.")
            } else {
                format!("운영체제 설정에서 {app}의 입력 감지를 허용해 두면 키 입력 제어가 안정적이에요.")
            }
            .into(),
            setting_pane: pane("input_monitoring"),
            required_before_leaving: false,
        }),
    ]
}

fn lock_delay_label(delay: ScreenLockDelay) -> Option<String> {
    match delay {
        ScreenLockDelay::Off => Some("잠금 안 함".into()),
        ScreenLockDelay::Immediate => Some("즉시 잠금".into()),
        ScreenLockDelay::Seconds(s) if s % 60 == 0 => Some(format!("{}분 후 잠금", s / 60)),
        ScreenLockDelay::Seconds(s) => Some(format!("{s}초 후 잠금")),
        ScreenLockDelay::Unknown => None,
    }
}

fn keep_awake_check(snap: &HostProbeSnapshot) -> ReadinessCheck {
    let sleeps = snap.sleep_minutes > Some(0);
    let display_locks =
        snap.display_sleep_minutes > Some(0) && snap.screen_lock_delay != ScreenLockDelay::Off;
    let mut parts = Vec::new();
    if let Some(minutes) = snap.sleep_minutes.filter(|m| *m > 0) {
        parts.push(format!("{minutes}분 후 잠자기"));
    }
    match snap.display_sleep_minutes {
        Some(0) => parts.push("화면 끄지 않음".into()),
        Some(minutes) => parts.push(format!("{minutes}분 후 화면 끄기")),
        None => {}
    }
    parts.extend(lock_delay_label(snap.screen_lock_delay));
    let state = if sleeps || display_locks {
        ReadinessState::Warning
    } else if snap.sleep_minutes.is_none() && snap.display_sleep_minutes.is_none() {
        ReadinessState::Unknown
    } else {
        ReadinessState::Ready
    };
    let guidance = match (sleeps, display_locks) {
        (true, true) => {
            "외출 전에 에너지 설정에서 자동 잠자기를 끄고, 잠금 화면 설정에서 화면 끄기 또는 암호 요구를 '안 함'으로 바꿔 주세요."
        }
        (true, false) => "외출 전에 에너지 설정에서 자동 잠자기를 '안 함'으로 바꿔 주세요.",
        (false, true) => {
            "외출 전에 잠금 화면 설정에서 '비활성 상태일 때 디스플레이 끄기' 또는 '암호 요구'를 '안 함'으로 바꿔 주세요."
        }
        (false, false) => {
            "잠자기·화면 잠금 상태를 확인하지 못했어요. 잠금 화면 설정에서 화면 끄기를 '안 함'으로 확인해 주세요."
        }
    };
    check(CheckSpec {
        id: "keep_awake",
        group: ReadinessGroup::Away,
        state,
        label: "잠자기·화면 잠금",
        value: if parts.is_empty() {
            "확인 불가".into()
        } else {
            parts.join(" · ")
        },
        guidance: guidance.into(),
        setting_pane: Some("lock_screen"),
        required_before_leaving: true,
    })
}

fn screen_sharing_check(snap: &HostProbeSnapshot) -> ReadinessCheck {
    let (state, value, guidance) = match snap.screen_sharing_enabled {
        Some(true) => (ReadinessState::Ready, "켜짐", ""),
        Some(false) => (
            ReadinessState::Warning,
            "꺼짐",
            "외출 전에 시스템 설정 > 일반 > 공유에서 화면 공유를 켜 두면 비상시에도 직접 접속할 수 있어요.",
        ),
        None => (
            ReadinessState::Unknown,
            "확인 불가",
            "화면 공유 상태를 확인하지 못했어요. 시스템 설정 > 일반 > 공유에서 화면 공유가 켜져 있는지 확인해 주세요.",
        ),
    };
    check(CheckSpec {
        id: "screen_sharing",
        group: ReadinessGroup::Away,
        state,
        label: "화면 공유",
        value: value.into(),
        guidance: guidance.into(),
        setting_pane: Some("screen_sharing"),
        required_before_leaving: false,
    })
}

fn remote_access_check(snap: &HostProbeSnapshot) -> ReadinessCheck {
    let (state, value, guidance) = match (snap.tailscale_installed, snap.tailscale_running) {
        (_, Some(true)) => (ReadinessState::Ready, "연결됨", ""),
        (false, _) => (
            ReadinessState::Warning,
            "미설치",
            "Tailscale을 설치하고 로그인해 두면 외출 중에도 안정적으로 Mac에 접속할 수 있어요.",
        ),
        (true, Some(false)) => (
            ReadinessState::Warning,
            "중지됨",
            "외출 전에 Tailscale 앱을 열고 연결을 켜 주세요.",
        ),
        (true, None) => (
            ReadinessState::Warning,
            "확인 불가",
            "Tailscale 연결 상태를 확인하지 못했어요. 외출 전에 Tailscale 앱에서 연결을 확인해 주세요.",
        ),
    };
    check(CheckSpec {
        id: "remote_access",
        group: ReadinessGroup::Away,
        state,
        label: "원격 접속(Tailscale)",
        value: value.into(),
        guidance: guidance.into(),
        setting_pane: Some("tailscale"),
        required_before_leaving: false,
    })
}

fn screen_locked_check(locked: bool) -> ReadinessCheck {
    check(CheckSpec {
        id: "screen_locked",
        group: ReadinessGroup::Live,
        state: if locked {
            ReadinessState::Blocked
        } else {
            ReadinessState::Ready
        },
        label: "화면 잠금",
        value: if locked {
            "잠금 화면"
        } else {
            "잠금 해제됨"
        }
        .into(),
        guidance:
            "Mac 잠금을 해제해야 화면을 볼 수 있어요. 외출 전에는 화면을 잠그지 말고 나가 주세요."
                .into(),
        setting_pane: Some("lock_screen"),
        required_before_leaving: true,
    })
}

fn joined_labels<'a>(checks: impl Iterator<Item = &'a ReadinessCheck>) -> String {
    checks
        .map(|c| c.label.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn evaluate_readiness(perms: &PermissionState, snap: &HostProbeSnapshot) -> StarfallReadiness {
    evaluate_readiness_for(perms, snap, DEFAULT_HOST_APP)
}

pub fn evaluate_readiness_for(
    perms: &PermissionState,
    snap: &HostProbeSnapshot,
    host_app: &str,
) -> StarfallReadiness {
    let macos = snap.platform == "macos";
    let screen_locked = macos && snap.screen_locked;
    let mut checks = Vec::new();
    if macos {
        checks.push(screen_locked_check(screen_locked));
    }
    checks.extend(permission_checks(perms, macos, host_app));
    if macos {
        checks.push(keep_awake_check(snap));
        checks.push(screen_sharing_check(snap));
        checks.push(remote_access_check(snap));
    }
    let missing_count = checks
        .iter()
        .filter(|c| c.state == ReadinessState::Blocked)
        .count();
    let away_warnings = || {
        checks
            .iter()
            .filter(|c| c.state == ReadinessState::Warning && c.required_before_leaving)
    };
    let away_warning_count = away_warnings().count();
    let ready_for_live = !screen_locked && perms.screen_recording && perms.accessibility;
    let ready_for_away = checks
        .iter()
        .filter(|c| c.required_before_leaving)
        .all(|c| c.state == ReadinessState::Ready);
    let (headline, action_note) = if screen_locked {
        (
            "Mac 화면이 잠겨 있어요".to_owned(),
            "Mac에서 잠금을 해제하면 바로 화면을 볼 수 있어요.".to_owned(),
        )
    } else if missing_count > 0 {
        let labels = joined_labels(checks.iter().filter(|c| c.state == ReadinessState::Blocked));
        (
            format!("필수 권한 {missing_count}건을 먼저 켜 주세요"),
            format!("{labels} 권한을 켜야 화면을 보고 조작할 수 있어요."),
        )
    } else if away_warning_count > 0 {
        let labels = joined_labels(away_warnings());
        (
            format!("외출 전 설정 {away_warning_count}건을 확인하고 나가세요"),
            format!("{labels} 설정을 바꿔 두면 외출 중에도 화면이 끊기지 않아요."),
        )
    } else {
        (
            "외출 중에도 바로 볼 수 있어요".to_owned(),
            "필수 권한과 외출 전 설정이 모두 준비됐어요.".to_owned(),
        )
    };
    StarfallReadiness {
        platform: snap.platform.clone(),
        screen_locked,
        ready_for_live,
        ready_for_away,
        missing_count,
        away_warning_count,
        headline,
        action_note,
        checks,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingPane {
    ScreenRecording,
    Accessibility,
    InputMonitoring,
    LockScreen,
    Energy,
    ScreenSharing,
    Tailscale,
}

impl SettingPane {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "screen_recording" => Some(Self::ScreenRecording),
            "accessibility" => Some(Self::Accessibility),
            "input_monitoring" => Some(Self::InputMonitoring),
            "lock_screen" => Some(Self::LockScreen),
            "energy" => Some(Self::Energy),
            "screen_sharing" => Some(Self::ScreenSharing),
            "tailscale" => Some(Self::Tailscale),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::ScreenRecording => "screen_recording",
            Self::Accessibility => "accessibility",
            Self::InputMonitoring => "input_monitoring",
            Self::LockScreen => "lock_screen",
            Self::Energy => "energy",
            Self::ScreenSharing => "screen_sharing",
            Self::Tailscale => "tailscale",
        }
    }

    pub fn url(self) -> Option<&'static str> {
        match self {
            Self::ScreenRecording => Some(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
            ),
            Self::Accessibility => Some(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
            ),
            Self::InputMonitoring => {
                Some("x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent")
            }
            Self::LockScreen => {
                Some("x-apple.systempreferences:com.apple.Lock-Screen-Settings.extension")
            }
            Self::Energy => Some("x-apple.systempreferences:com.apple.Battery-Settings.extension"),
            Self::ScreenSharing => Some(
                "x-apple.systempreferences:com.apple.Sharing-Settings.extension?Services_ScreenSharing",
            ),
            Self::Tailscale => None,
        }
    }

    pub fn open_args(self) -> Vec<&'static str> {
        match self.url() {
            Some(url) => vec![url],
            None => vec!["-a", "Tailscale"],
        }
    }
}

pub fn open_setting_plan(
    pane: SettingPane,
    platform: &str,
    tailscale_installed: bool,
) -> Result<Vec<&'static str>, Value> {
    if platform != "macos" {
        return Err(
            json!({"ok": false, "opened": false, "pane": pane.id(), "note": "macOS 전용 설정 열기입니다."}),
        );
    }
    if pane == SettingPane::Tailscale && !tailscale_installed {
        return Err(json!({
            "ok": false,
            "opened": false,
            "pane": pane.id(),
            "install_url": TAILSCALE_INSTALL_URL,
            "note": "Tailscale 앱이 설치되어 있지 않아요.",
        }));
    }
    Ok(pane.open_args())
}

pub fn open_setting_reply(pane: SettingPane, launched: Result<(), String>) -> Value {
    match launched {
        Ok(()) => json!({"ok": true, "opened": true, "pane": pane.id()}),
        Err(why) => json!({"ok": false, "opened": false, "pane": pane.id(), "note": why}),
    }
}

fn path_entries() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).collect())
        .unwrap_or_default()
}

pub fn tailscale_app_installed() -> bool {
    Path::new(TAILSCALE_APP_BIN).is_file()
}

pub fn tailscale_binary() -> Option<PathBuf> {
    if tailscale_app_installed() {
        return Some(PathBuf::from(TAILSCALE_APP_BIN));
    }
    TAILSCALE_CLI_PATHS
        .iter()
        .map(PathBuf::from)
        .chain(path_entries().into_iter().map(|dir| dir.join("tailscale")))
        .find(|candidate| candidate.is_file())
}

pub async fn run_bounded(program: &Path, args: &[&str]) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(sf_engine::CREATE_NO_WINDOW);
    let child = command.spawn().ok()?;
    let output = tokio::time::timeout(PROBE_TIMEOUT, child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Some(text)
}

#[cfg(target_os = "macos")]
mod mac_session {
    use std::ffi::{c_char, c_void};

    const UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGSessionCopyCurrentDictionary() -> *const c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            text: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFBooleanGetValue(boolean: *const c_void) -> u8;
        fn CFGetTypeID(object: *const c_void) -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFRelease(object: *const c_void);
    }

    pub(super) fn screen_locked() -> bool {
        unsafe {
            let session = CGSessionCopyCurrentDictionary();
            if session.is_null() {
                return false;
            }
            let key = CFStringCreateWithCString(
                std::ptr::null(),
                c"CGSSessionScreenIsLocked".as_ptr(),
                UTF8,
            );
            let locked = !key.is_null() && {
                let value = CFDictionaryGetValue(session, key);
                !value.is_null()
                    && CFGetTypeID(value) == CFBooleanGetTypeID()
                    && CFBooleanGetValue(value) != 0
            };
            if !key.is_null() {
                CFRelease(key);
            }
            CFRelease(session);
            locked
        }
    }
}

#[cfg(target_os = "macos")]
pub fn is_macos_screen_locked() -> bool {
    mac_session::screen_locked()
}

#[cfg(not(target_os = "macos"))]
pub fn is_macos_screen_locked() -> bool {
    false
}

#[cfg(target_os = "macos")]
pub async fn probe_host_snapshot() -> HostProbeSnapshot {
    let tailscale = tailscale_binary();
    let tailscale_probe = async {
        match &tailscale {
            Some(bin) => run_bounded(bin, &["status", "--json"]).await,
            None => None,
        }
    };
    let (pmset, lock, launchctl, tailscale_status) = tokio::join!(
        run_bounded(Path::new("/usr/bin/pmset"), &["-g"]),
        run_bounded(
            Path::new("/usr/sbin/sysadminctl"),
            &["-screenLock", "status"]
        ),
        run_bounded(Path::new("/bin/launchctl"), &["print-disabled", "system"]),
        tailscale_probe,
    );
    let (sleep_minutes, display_sleep_minutes) = pmset
        .as_deref()
        .map(parse_pmset_output)
        .unwrap_or((None, None));
    HostProbeSnapshot {
        platform: "macos".into(),
        screen_locked: is_macos_screen_locked(),
        sleep_minutes,
        display_sleep_minutes,
        screen_lock_delay: lock
            .as_deref()
            .map(parse_screen_lock_status)
            .unwrap_or(ScreenLockDelay::Unknown),
        screen_sharing_enabled: launchctl.as_deref().and_then(parse_launchctl_disabled),
        tailscale_installed: tailscale.is_some(),
        tailscale_running: tailscale_status
            .as_deref()
            .and_then(parse_tailscale_status_json),
    }
}

#[cfg(not(target_os = "macos"))]
pub async fn probe_host_snapshot() -> HostProbeSnapshot {
    HostProbeSnapshot::unprobed(current_platform())
}

#[derive(Default)]
pub struct ReadinessCache {
    cached: StdMutex<Option<(Instant, StarfallReadiness)>>,
    refresh_gate: tokio::sync::Mutex<()>,
    #[cfg(any(test, feature = "test-support"))]
    fixed_snapshot: StdMutex<Option<HostProbeSnapshot>>,
    #[cfg(any(test, feature = "test-support"))]
    probe_count: std::sync::atomic::AtomicUsize,
    #[cfg(any(test, feature = "test-support"))]
    launched: StdMutex<Vec<Vec<&'static str>>>,
}

impl ReadinessCache {
    fn fresh(&self) -> Option<StarfallReadiness> {
        let guard = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .filter(|(at, _)| at.elapsed() < READINESS_TTL)
            .map(|(_, readiness)| readiness.clone())
    }

    async fn snapshot(&self) -> HostProbeSnapshot {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.probe_count
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let fixed = self
                .fixed_snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(fixed) = fixed {
                return fixed;
            }
        }
        probe_host_snapshot().await
    }

    pub async fn get<F>(&self, force: bool, permissions: F) -> StarfallReadiness
    where
        F: std::future::Future<Output = PermissionState>,
    {
        self.get_for(force, DEFAULT_HOST_APP, permissions).await
    }

    pub async fn get_for<F>(&self, force: bool, host_app: &str, permissions: F) -> StarfallReadiness
    where
        F: std::future::Future<Output = PermissionState>,
    {
        if !force && let Some(hit) = self.fresh() {
            return hit;
        }
        let _gate = self.refresh_gate.lock().await;
        if !force && let Some(hit) = self.fresh() {
            return hit;
        }
        let (perms, snap) = tokio::join!(permissions, self.snapshot());
        let readiness = evaluate_readiness_for(&perms, &snap, host_app);
        *self.cached.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((Instant::now(), readiness.clone()));
        readiness
    }

    #[cfg(not(any(test, feature = "test-support")))]
    pub async fn launch(&self, args: &[&'static str]) -> Result<(), String> {
        match run_bounded(Path::new("/usr/bin/open"), args).await {
            Some(_) => Ok(()),
            None => Err("설정을 열지 못했어요.".into()),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn launch(&self, args: &[&'static str]) -> Result<(), String> {
        self.launched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(args.to_vec());
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn launched(&self) -> Vec<Vec<&'static str>> {
        self.launched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn install_snapshot(&self, snap: HostProbeSnapshot) {
        *self
            .fixed_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(snap);
        *self.cached.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn probe_count(&self) -> usize {
        self.probe_count.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluate_readiness_for_uses_custom_host_name_and_preserves_default() {
        let perms = PermissionState {
            accessibility: false,
            screen_recording: false,
            input_monitoring: false,
            tier0_ax_ready: false,
            note: String::new(),
        };
        let snap = HostProbeSnapshot::unprobed("macos");
        let default_r = evaluate_readiness(&perms, &snap);
        let default_ax = default_r
            .checks
            .iter()
            .find(|c| c.id == "accessibility")
            .unwrap();
        assert!(default_ax.guidance.contains("Starfall을"));
        assert!(!format!("{default_r:?}").contains("Constellation"));

        let hosted = evaluate_readiness_for(&perms, &snap, "터미널");
        let hosted_ax = hosted
            .checks
            .iter()
            .find(|c| c.id == "accessibility")
            .unwrap();
        assert!(hosted_ax.guidance.contains("터미널을"));

        let linux_snap = HostProbeSnapshot::unprobed("linux");
        let linux_r = evaluate_readiness_for(&perms, &linux_snap, "Starfall");
        let linux_sr = linux_r
            .checks
            .iter()
            .find(|c| c.id == "screen_recording")
            .unwrap();
        assert!(linux_sr.guidance.contains("Starfall의"));
    }
}
