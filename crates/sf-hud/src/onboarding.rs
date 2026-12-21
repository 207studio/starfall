use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use sf_os::CapabilityProbe;
use sf_protocol::{DoctorReport, EngineStatus, EngineTransport};
use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const PERMISSION_POLL_INTERVAL: Duration = Duration::from_millis(1200);

const ACCESSIBILITY: &str = "accessibility";
const SCREEN_RECORDING: &str = "screen_recording";
const INPUT_MONITORING: &str = "input_monitoring";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingPlatform {
    MacOs,
    Windows,
    Linux,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadinessItem {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub ready: bool,
    pub required: bool,
    pub action_label: String,
    pub copy_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineChoice {
    pub id: String,
    pub display_name: String,
    pub installed: bool,
    pub ready: bool,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardingSnapshot {
    pub platform: OnboardingPlatform,
    pub items: Vec<ReadinessItem>,
    pub engines: Vec<EngineChoice>,
    pub can_start: bool,
    pub notice: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OnboardingAction {
    ActivateItem { id: String },
    SelectEngine { id: String },
    ConnectEngine { id: String },
    Recheck,
    Finish,
    Skip,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardingRecord {
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub skipped: bool,
    #[serde(default)]
    pub preferred_engine: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivationOutcome {
    OpenedSettings,
    CopyToClipboard(String),
    Nothing,
}

pub fn snapshot(
    report: &DoctorReport,
    probes: &[CapabilityProbe],
    preferred_engine: Option<&str>,
) -> OnboardingSnapshot {
    let platform = match report.os.as_str() {
        "macos" => OnboardingPlatform::MacOs,
        "windows" => OnboardingPlatform::Windows,
        _ => OnboardingPlatform::Linux,
    };
    let items = match platform {
        OnboardingPlatform::MacOs => permission_items(report),
        OnboardingPlatform::Windows | OnboardingPlatform::Linux => {
            probes.iter().map(probe_item).collect()
        }
    };
    let engines = engine_choices(report, preferred_engine);
    let can_start = items.iter().all(|item| item.ready || !item.required)
        && engines.iter().any(|engine| engine.ready);
    let notice = notice(platform, &items, &engines);
    OnboardingSnapshot {
        platform,
        items,
        engines,
        can_start,
        notice,
    }
}

fn permission_items(report: &DoctorReport) -> Vec<ReadinessItem> {
    let granted = &report.permissions;
    [
        (
            ACCESSIBILITY,
            "손쉬운 사용",
            "버튼과 글자를 읽고 대신 누르고 입력해요",
            granted.accessibility,
            true,
        ),
        (
            SCREEN_RECORDING,
            "화면 기록",
            "지금 화면에 무엇이 보이는지 확인해요",
            granted.screen_recording,
            true,
        ),
        (
            INPUT_MONITORING,
            "입력 모니터링",
            "직접 조작하시면 알아채고 비켜 드려요",
            granted.input_monitoring,
            false,
        ),
    ]
    .into_iter()
    .map(|(id, label, detail, ready, required)| ReadinessItem {
        id: id.into(),
        label: label.into(),
        detail: detail.into(),
        ready,
        required,
        action_label: if ready { "" } else { "설정 열기" }.into(),
        copy_text: None,
    })
    .collect()
}

fn probe_item(probe: &CapabilityProbe) -> ReadinessItem {
    let copy_text = probe.install_hint.clone();
    ReadinessItem {
        id: probe.id.clone(),
        label: probe.label.clone(),
        detail: probe.detail.clone(),
        ready: probe.ready,
        required: probe.required,
        action_label: if probe.ready || copy_text.is_none() {
            ""
        } else {
            "안내 복사"
        }
        .into(),
        copy_text,
    }
}

fn engine_choices(report: &DoctorReport, preferred: Option<&str>) -> Vec<EngineChoice> {
    let mut engines: Vec<&EngineStatus> = report
        .engines
        .iter()
        .filter(|engine| engine.transport != EngineTransport::BuiltinDemo)
        .collect();
    engines.sort_by_key(|engine| {
        let rank = match (engine.installed, engine.auth_ready) {
            (true, true) => 0,
            (true, false) => 1,
            (false, _) => 2,
        };
        (rank, Reverse(engine.priority))
    });
    let listed = |id: &&str| engines.iter().any(|engine| engine.id == *id);
    let selected = preferred
        .filter(listed)
        .or_else(|| report.recommended_engine.as_deref().filter(listed));
    engines
        .iter()
        .map(|engine| EngineChoice {
            id: engine.id.clone(),
            display_name: engine.display_name.clone(),
            installed: engine.installed,
            ready: engine.installed && engine.auth_ready,
            selected: selected == Some(engine.id.as_str()),
        })
        .collect()
}

fn notice(
    platform: OnboardingPlatform,
    items: &[ReadinessItem],
    engines: &[EngineChoice],
) -> String {
    let missing: Vec<&ReadinessItem> = items
        .iter()
        .filter(|item| item.required && !item.ready)
        .collect();
    let engine_ready = engines.iter().any(|engine| engine.ready);
    if platform == OnboardingPlatform::MacOs
        && engine_ready
        && matches!(missing.as_slice(), [only] if only.id == SCREEN_RECORDING)
    {
        return "화면 기록만 남았어요. 이미 켰다면 Starfall을 종료했다가 다시 열어 주세요.".into();
    }
    if let Some(first) = missing.first() {
        let label = &first.label;
        return match platform {
            OnboardingPlatform::MacOs => format!(
                "‘설정 열기’를 누른 뒤 Starfall을 ‘{label}’ 목록에 넣고 스위치를 켜 주세요."
            ),
            _ if first.copy_text.is_some() => {
                format!("‘{label}’ 준비가 필요해요. 안내를 복사해 따라 한 뒤 다시 확인해 주세요.")
            }
            _ => format!("‘{label}’ 준비가 필요해요. 설정한 뒤 다시 확인해 주세요."),
        };
    }
    if !engine_ready {
        let waiting = engines
            .iter()
            .find(|engine| engine.installed && engine.selected)
            .or_else(|| engines.iter().find(|engine| engine.installed));
        return match waiting {
            Some(engine) => format!(
                "{}에 ‘연결’로 로그인하면 바로 시작할 수 있어요.",
                engine.display_name
            ),
            None => "Codex나 Claude Code 같은 AI 엔진을 설치한 뒤 다시 확인해 주세요.".into(),
        };
    }
    match items.iter().find(|item| !item.ready) {
        Some(optional) => format!(
            "바로 시작할 수 있어요. ‘{}’ 항목은 나중에 준비해도 괜찮아요.",
            optional.label
        ),
        None => "모든 준비가 끝났어요. 이제 바로 시작해 보세요.".into(),
    }
}

pub fn should_open(record: &OnboardingRecord, snapshot: &OnboardingSnapshot, forced: bool) -> bool {
    let lost_required = || {
        snapshot
            .items
            .iter()
            .any(|item| item.required && !item.ready)
    };
    forced || (!record.skipped && (!record.completed || lost_required()))
}

pub fn default_record_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)?;
    Some(home.join(".cache").join("starfall").join("onboarding.json"))
}

pub fn load_record(path: &Path) -> OnboardingRecord {
    std::fs::read(path)
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

pub fn save_record(path: &Path, record: &OnboardingRecord) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let staged = path.with_extension(format!("json.tmp.{}", std::process::id()));
    std::fs::write(&staged, serde_json::to_vec_pretty(record)?)
        .with_context(|| format!("failed to write {}", staged.display()))?;
    std::fs::rename(&staged, path).with_context(|| format!("failed to persist {}", path.display()))
}

fn settings_url(item_id: &str) -> Option<&'static str> {
    match item_id {
        ACCESSIBILITY => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        }
        SCREEN_RECORDING => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
        }
        INPUT_MONITORING => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent")
        }
        _ => None,
    }
}

pub fn activate_item(snapshot: &OnboardingSnapshot, id: &str) -> anyhow::Result<ActivationOutcome> {
    if snapshot.platform == OnboardingPlatform::MacOs {
        let Some(url) = settings_url(id) else {
            return Ok(ActivationOutcome::Nothing);
        };
        let status = Command::new("open")
            .arg(url)
            .status()
            .context("시스템 설정을 열지 못했어요")?;
        if !status.success() {
            bail!("시스템 설정을 열지 못했어요");
        }
        return Ok(ActivationOutcome::OpenedSettings);
    }
    Ok(snapshot
        .items
        .iter()
        .find(|item| item.id == id)
        .and_then(|item| item.copy_text.clone())
        .map_or(
            ActivationOutcome::Nothing,
            ActivationOutcome::CopyToClipboard,
        ))
}

fn login_command(engine_id: &str) -> Option<&'static [&'static str]> {
    match engine_id {
        "codex" => Some(&["codex", "login"]),
        "claude-code" => Some(&["claude", "auth", "login"]),
        "gemini" => Some(&["gemini"]),
        "antigravity" => Some(&["agy"]),
        "opencode" => Some(&["opencode", "auth", "login"]),
        "pi" => Some(&["pi"]),
        "aether" => Some(&["aether", "auth", "login", "--provider", "openai"]),
        _ => None,
    }
}

pub fn connect_engine(engine_id: &str) -> anyhow::Result<()> {
    let command = login_command(engine_id).context("이 엔진은 여기에서 로그인할 수 없어요")?;
    open_terminal(command)
}

#[cfg(any(target_os = "macos", test))]
fn command_file(command: &[&str]) -> String {
    format!(
        "#!/bin/sh\nrm -f -- \"$0\"\nPATH=\"$PATH:$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin\"\nexec {}\n",
        command.join(" ")
    )
}

#[cfg(target_os = "macos")]
fn open_terminal(command: &[&str]) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let path = std::env::temp_dir().join(format!(
        "starfall-connect-{}-{}.command",
        command[0],
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .open(&path)?
        .write_all(command_file(command).as_bytes())?;
    let status = Command::new("open").arg(&path).status()?;
    if !status.success() {
        bail!("터미널을 열지 못했어요");
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_terminal(command: &[&str]) -> anyhow::Result<()> {
    let status = Command::new("cmd")
        .args(["/C", "start", "", "cmd", "/K"])
        .args(command)
        .status()?;
    if !status.success() {
        bail!("터미널을 열지 못했어요");
    }
    Ok(())
}

#[cfg(any(not(any(target_os = "macos", target_os = "windows")), test))]
fn terminal_invocation(search: &[PathBuf], command: &[&str]) -> Option<(PathBuf, Vec<String>)> {
    const HOLD_OPEN: [&str; 4] = ["sh", "-c", "\"$@\"; echo; read -r _", "sh"];
    [
        ("x-terminal-emulator", "-e"),
        ("gnome-terminal", "--"),
        ("konsole", "-e"),
        ("xterm", "-e"),
    ]
    .into_iter()
    .find_map(|(name, separator)| {
        let program = search
            .iter()
            .map(|dir| dir.join(name))
            .find(|path| path.is_file())?;
        let args = std::iter::once(separator)
            .chain(HOLD_OPEN)
            .chain(command.iter().copied())
            .map(String::from)
            .collect();
        Some((program, args))
    })
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn open_terminal(command: &[&str]) -> anyhow::Result<()> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let search: Vec<PathBuf> = std::env::split_paths(&path).collect();
    let (program, args) = terminal_invocation(&search, command)
        .context("터미널 앱을 찾지 못했어요. 터미널에서 직접 로그인해 주세요")?;
    let mut child = Command::new(program).args(args).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sf_protocol::PermissionState;

    fn engine(id: &str, installed: bool, auth_ready: bool, priority: u32) -> EngineStatus {
        EngineStatus {
            id: id.into(),
            display_name: id.to_uppercase(),
            binary: id.into(),
            transport: if id == "demo" {
                EngineTransport::BuiltinDemo
            } else {
                EngineTransport::JsonRpc
            },
            installed,
            auth_ready,
            subscription_zero_token: false,
            resolved_path: None,
            priority,
        }
    }

    fn report(os: &str, granted: [bool; 3], engines: Vec<EngineStatus>) -> DoctorReport {
        DoctorReport {
            os: os.into(),
            arch: "aarch64".into(),
            permissions: PermissionState {
                accessibility: granted[0],
                screen_recording: granted[1],
                input_monitoring: granted[2],
                tier0_ax_ready: granted[0],
                note: String::new(),
            },
            engines,
            recommended_engine: Some("codex".into()),
            first_run_clicks_required: 1,
        }
    }

    fn probe(id: &str, ready: bool, required: bool, hint: Option<&str>) -> CapabilityProbe {
        CapabilityProbe {
            id: id.into(),
            label: format!("{id} 도구"),
            detail: format!("{id} 설명"),
            ready,
            required,
            install_hint: hint.map(Into::into),
        }
    }

    fn ready_engines() -> Vec<EngineStatus> {
        vec![engine("codex", true, true, 100)]
    }

    #[test]
    fn mac_items_follow_permissions_and_only_the_first_two_are_required() {
        let shot = snapshot(
            &report("macos", [true, false, false], ready_engines()),
            &[],
            None,
        );
        let rows: Vec<_> = shot
            .items
            .iter()
            .map(|i| (i.id.as_str(), i.ready, i.required, i.action_label.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("accessibility", true, true, ""),
                ("screen_recording", false, true, "설정 열기"),
                ("input_monitoring", false, false, "설정 열기"),
            ]
        );
        assert!(!shot.can_start);
    }

    #[test]
    fn starting_needs_every_required_item_and_one_ready_engine() {
        let optional_missing = snapshot(
            &report("macos", [true, true, false], ready_engines()),
            &[],
            None,
        );
        assert!(optional_missing.can_start);
        assert!(optional_missing.notice.contains("입력 모니터링"));
        let signed_out = snapshot(
            &report(
                "macos",
                [true, true, true],
                vec![engine("codex", true, false, 1)],
            ),
            &[],
            None,
        );
        assert!(!signed_out.can_start);
        assert!(signed_out.notice.contains("CODEX에 ‘연결’"));
        let nothing = snapshot(&report("macos", [true, true, true], vec![]), &[], None);
        assert!(!nothing.can_start);
        assert!(nothing.notice.contains("설치"));
    }

    #[test]
    fn reopening_is_suggested_only_when_screen_recording_is_the_sole_blocker() {
        let notice_for =
            |granted, engines| snapshot(&report("macos", granted, engines), &[], None).notice;
        assert!(notice_for([true, false, true], ready_engines()).contains("다시 열어"));
        assert!(notice_for([true, false, false], ready_engines()).contains("다시 열어"));
        assert!(!notice_for([false, false, true], ready_engines()).contains("다시 열어"));
        assert!(!notice_for([true, false, true], vec![]).contains("다시 열어"));
    }

    #[test]
    fn engines_hide_the_demo_and_sort_ready_then_installed_then_missing() {
        let engines = vec![
            engine("demo", true, true, 999),
            engine("missing", false, false, 90),
            engine("signed_out", true, false, 80),
            engine("low", true, true, 10),
            engine("codex", true, true, 50),
        ];
        let report = report("macos", [true; 3], engines);
        let ids = |shot: &OnboardingSnapshot| {
            shot.engines
                .iter()
                .map(|e| e.id.clone())
                .collect::<Vec<_>>()
        };
        let selected = |shot: &OnboardingSnapshot| {
            shot.engines
                .iter()
                .filter(|e| e.selected)
                .map(|e| e.id.clone())
                .collect::<Vec<_>>()
        };
        let shot = snapshot(&report, &[], None);
        assert_eq!(ids(&shot), ["codex", "low", "signed_out", "missing"]);
        assert_eq!(selected(&shot), ["codex"]);
        assert_eq!(selected(&snapshot(&report, &[], Some("low"))), ["low"]);
        assert_eq!(selected(&snapshot(&report, &[], Some("demo"))), ["codex"]);
    }

    #[test]
    fn windows_and_linux_list_probes_without_mac_wording() {
        let probes = [
            probe("uia", true, true, None),
            probe("xdotool", false, true, Some("sudo apt install xdotool")),
            probe("ocr", false, false, None),
        ];
        for os in ["windows", "linux"] {
            let shot = snapshot(&report(os, [false; 3], ready_engines()), &probes, None);
            assert_ne!(shot.platform, OnboardingPlatform::MacOs);
            assert_eq!(shot.items.len(), 3);
            assert_eq!(
                shot.items[1].copy_text.as_deref(),
                Some("sudo apt install xdotool")
            );
            let labels: Vec<_> = shot.items.iter().map(|i| i.action_label.as_str()).collect();
            assert_eq!(labels, ["", "안내 복사", ""]);
            assert!(!shot.can_start);
            assert!(shot.notice.contains("xdotool 도구"));
            let shown = format!("{shot:?}");
            for wording in [
                "시스템 설정",
                "설정 열기",
                "손쉬운 사용",
                "화면 기록",
                "입력 모니터링",
                "드래그",
            ] {
                assert!(!shown.contains(wording), "{os}: {wording}");
            }
            assert_eq!(
                activate_item(&shot, "xdotool").unwrap(),
                ActivationOutcome::CopyToClipboard("sudo apt install xdotool".into())
            );
            assert_eq!(
                activate_item(&shot, "ocr").unwrap(),
                ActivationOutcome::Nothing
            );
        }
    }

    #[test]
    fn card_opens_for_new_users_and_lost_permissions_but_never_nags_after_skip() {
        let healthy = snapshot(&report("macos", [true; 3], ready_engines()), &[], None);
        let lost = snapshot(
            &report("macos", [false, true, true], ready_engines()),
            &[],
            None,
        );
        let optional = snapshot(
            &report("macos", [true, true, false], ready_engines()),
            &[],
            None,
        );
        let record = |completed, skipped| OnboardingRecord {
            completed,
            skipped,
            preferred_engine: None,
        };
        assert!(should_open(&record(false, false), &healthy, false));
        assert!(!should_open(&record(true, false), &healthy, false));
        assert!(!should_open(&record(true, false), &optional, false));
        assert!(should_open(&record(true, false), &lost, false));
        assert!(!should_open(&record(false, true), &lost, false));
        assert!(!should_open(&record(true, true), &lost, false));
        assert!(should_open(&record(true, true), &healthy, true));
    }

    #[test]
    fn record_round_trips_and_damage_falls_back_to_default() {
        let dir = std::env::temp_dir().join(format!("starfall-onboarding-{}", std::process::id()));
        let path = dir.join("nested").join("onboarding.json");
        assert_eq!(load_record(&path), OnboardingRecord::default());
        let record = OnboardingRecord {
            completed: true,
            skipped: false,
            preferred_engine: Some("codex".into()),
        };
        save_record(&path, &record).unwrap();
        assert_eq!(load_record(&path), record);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(load_record(&path), OnboardingRecord::default());
        std::fs::remove_dir_all(dir).unwrap();
        assert!(
            default_record_path()
                .unwrap()
                .ends_with(Path::new(".cache/starfall/onboarding.json"))
        );
    }

    #[test]
    fn each_permission_opens_its_own_settings_pane() {
        for (id, pane) in [
            ("accessibility", "Privacy_Accessibility"),
            ("screen_recording", "Privacy_ScreenCapture"),
            ("input_monitoring", "Privacy_ListenEvent"),
        ] {
            assert_eq!(
                settings_url(id).unwrap(),
                format!("x-apple.systempreferences:com.apple.preference.security?{pane}")
            );
        }
        assert_eq!(settings_url("xdotool"), None);
    }

    #[test]
    fn every_engine_with_a_sign_in_runs_its_own_binary() {
        let manifests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sf-engine/manifests");
        let mut checked = 0;
        for entry in std::fs::read_dir(manifests).unwrap() {
            let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            let field = |key: &str| {
                text.lines()
                    .find_map(|line| line.strip_prefix(key)?.trim().strip_prefix('='))
                    .map(|value| value.trim().trim_matches('"').to_string())
            };
            if field("auth_hints").is_some_and(|hints| hints != "[]") {
                let id = field("id").unwrap();
                let command = login_command(&id).unwrap_or_else(|| panic!("{id}"));
                assert_eq!(command[0], field("binary").unwrap(), "{id}");
                checked += 1;
            }
        }
        assert!(checked >= 4);
    }

    #[test]
    fn unknown_engine_ids_never_reach_a_terminal() {
        for id in ["", "demo", "ollama", "codex; rm -rf ~", "Codex"] {
            assert_eq!(login_command(id), None);
            assert!(connect_engine(id).is_err());
        }
    }

    #[test]
    fn mac_command_file_runs_exactly_the_login_command() {
        let script = command_file(login_command("claude-code").unwrap());
        assert!(script.starts_with("#!/bin/sh\n"));
        assert!(script.ends_with("\nexec claude auth login\n"));
    }

    #[test]
    fn linux_uses_the_first_terminal_present_and_passes_arguments_separately() {
        let dir = std::env::temp_dir().join(format!("starfall-terminal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let search = [dir.clone()];
        let command = login_command("codex").unwrap();
        assert_eq!(terminal_invocation(&search, command), None);
        std::fs::write(dir.join("xterm"), "").unwrap();
        std::fs::write(dir.join("gnome-terminal"), "").unwrap();
        let (program, args) = terminal_invocation(&search, command).unwrap();
        assert_eq!(program, dir.join("gnome-terminal"));
        assert_eq!(args.first().unwrap(), "--");
        assert_eq!(&args[args.len() - 2..], ["codex", "login"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
